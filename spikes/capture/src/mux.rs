//! AVAssetWriter muxer: CMSampleBuffers straight from ScreenCaptureKit go
//! into AVAssetWriterInputs. Video is encoded by the hardware HEVC encoder
//! inside AVAssetWriter (VideoToolbox), fed the IOSurface-backed pixel buffer
//! by reference. No pixel bytes are touched in this process.
#![allow(non_upper_case_globals, improper_ctypes)]

use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{class, define_class, msg_send, AnyThread, DefinedClass};
use objc2_av_foundation::{
    AVAssetSegmentType, AVAssetWriter, AVAssetWriterDelegate, AVAssetWriterInput,
    AVAssetWriterStatus,
};
use objc2_core_media::{CMSampleBuffer, CMTime, CMTimeFlags};
use objc2_foundation::{NSData, NSDictionary, NSMutableDictionary, NSNumber, NSString, NSURL};

use crate::sys::RawCMTime;

#[link(name = "AVFoundation", kind = "framework")]
extern "C" {
    static AVVideoCodecKey: &'static NSString;
    static AVVideoCodecTypeHEVC: &'static NSString;
    static AVVideoCodecTypeH264: &'static NSString;
    static AVVideoWidthKey: &'static NSString;
    static AVVideoHeightKey: &'static NSString;
    static AVVideoCompressionPropertiesKey: &'static NSString;
    static AVVideoAverageBitRateKey: &'static NSString;
    static AVVideoExpectedSourceFrameRateKey: &'static NSString;
    static AVVideoMaxKeyFrameIntervalDurationKey: &'static NSString;
    static AVVideoAllowFrameReorderingKey: &'static NSString;
    static AVVideoEncoderSpecificationKey: &'static NSString;
    static AVVideoColorPropertiesKey: &'static NSString;
    static AVVideoColorPrimariesKey: &'static NSString;
    static AVVideoTransferFunctionKey: &'static NSString;
    static AVVideoYCbCrMatrixKey: &'static NSString;
    static AVVideoColorPrimaries_ITU_R_709_2: &'static NSString;
    static AVVideoTransferFunction_ITU_R_709_2: &'static NSString;
    static AVVideoYCbCrMatrix_ITU_R_709_2: &'static NSString;
    static AVMediaTypeVideo: &'static NSString;
    static AVMediaTypeAudio: &'static NSString;
    static AVFileTypeMPEG4: &'static NSString;
    static AVFileTypeQuickTimeMovie: &'static NSString;
    static AVFileTypeProfileMPEG4AppleHLS: &'static NSString;
    static AVFormatIDKey: &'static NSString;
    static AVSampleRateKey: &'static NSString;
    static AVNumberOfChannelsKey: &'static NSString;
    static AVEncoderBitRateKey: &'static NSString;
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Container {
    /// QuickTime movie + movieFragmentInterval
    Mov,
    /// MPEG-4 file + movieFragmentInterval
    Mp4,
    /// initWithContentType(mp4) + AppleHLS profile + delegate segments,
    /// concatenated by us into one fMP4 file
    Seg,
}

#[derive(Clone, Debug)]
pub struct MuxConfig {
    pub path: String,
    pub container: Container,
    pub width: usize,
    pub height: usize,
    pub fps: f64,
    pub bitrate: i64,
    pub frag_s: f64,
    /// 0 = leave initialMovieFragmentInterval unset
    pub initial_frag_s: f64,
    pub keyint_s: f64,
    pub h264: bool,
    pub sys_audio: bool,
    pub mic: bool,
    pub require_hw: bool,
}

pub fn cmtime(t: RawCMTime) -> CMTime {
    CMTime { value: t.value, timescale: t.timescale, flags: CMTimeFlags(t.flags), epoch: t.epoch }
}
pub fn cmtime_s(seconds: f64) -> CMTime {
    CMTime {
        value: (seconds * 600.0).round() as i64,
        timescale: 600,
        flags: CMTimeFlags(1),
        epoch: 0,
    }
}

fn dict(pairs: &[(&NSString, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let d: Retained<NSMutableDictionary<NSString, AnyObject>> = NSMutableDictionary::new();
    for (k, v) in pairs {
        let _: () = unsafe { msg_send![&d, setObject: *v, forKey: *k] };
    }
    Retained::into_super(d)
}

pub struct SegIvars {
    file: Mutex<File>,
    pub segments: AtomicU64,
    pub bytes: AtomicU64,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "SpikeSegmentSink"]
    #[ivars = SegIvars]
    pub struct SegSink;

    unsafe impl NSObjectProtocol for SegSink {}

    unsafe impl AVAssetWriterDelegate for SegSink {
        #[unsafe(method(assetWriter:didOutputSegmentData:segmentType:))]
        fn did_output(&self, _w: &AVAssetWriter, data: &NSData, _ty: AVAssetSegmentType) {
            let bytes = data.to_vec();
            let iv = self.ivars();
            let mut f = iv.file.lock().unwrap();
            let _ = f.write_all(&bytes);
            iv.segments.fetch_add(1, Ordering::Relaxed);
            iv.bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        }
    }
);

impl SegSink {
    fn new(file: File) -> Retained<Self> {
        let this = Self::alloc().set_ivars(SegIvars {
            file: Mutex::new(file),
            segments: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
        });
        unsafe { msg_send![super(this), init] }
    }
}

#[derive(Debug, PartialEq)]
pub enum Append {
    Ok,
    NotReady,
    Failed(String),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Track {
    Video,
    SysAudio,
    Mic,
}

pub struct Mux {
    pub cfg: MuxConfig,
    writer: Retained<AVAssetWriter>,
    vin: Retained<AVAssetWriterInput>,
    asys: Option<Retained<AVAssetWriterInput>>,
    amic: Option<Retained<AVAssetWriterInput>>,
    sink: Option<Retained<SegSink>>,
    writing: bool,
    pub session_started: bool,
    pub notes: Vec<String>,
}
// The writer is only ever touched under the recorder's mutex.
unsafe impl Send for Mux {}

fn catch<R>(what: &str, f: impl FnOnce() -> R) -> Result<R, String> {
    objc2::exception::catch(std::panic::AssertUnwindSafe(f))
        .map_err(|e| format!("{what}: NSException {:?}", e))
}

impl Mux {
    pub fn new(cfg: MuxConfig) -> Result<Self, String> {
        unsafe {
            let mut notes = Vec::new();
            let _ = std::fs::remove_file(&cfg.path);
            let mut sink = None;
            let writer: Retained<AVAssetWriter> = match cfg.container {
                Container::Seg => {
                    let ut: Retained<AnyObject> = msg_send![class!(UTType), typeWithIdentifier: &*NSString::from_str("public.mpeg-4")];
                    let w: Retained<AVAssetWriter> =
                        msg_send![AVAssetWriter::alloc(), initWithContentType: &*ut];
                    let _: () = msg_send![&w, setOutputFileTypeProfile: AVFileTypeProfileMPEG4AppleHLS];
                    w.setPreferredOutputSegmentInterval(cmtime_s(cfg.frag_s));
                    let s = SegSink::new(File::create(&cfg.path).map_err(|e| e.to_string())?);
                    let _: () = msg_send![&w, setDelegate: &*s];
                    sink = Some(s);
                    w
                }
                c => {
                    let url = NSURL::fileURLWithPath(&NSString::from_str(&cfg.path));
                    let ft = if c == Container::Mov { AVFileTypeQuickTimeMovie } else { AVFileTypeMPEG4 };
                    let w = AVAssetWriter::initWithURL_fileType_error(AVAssetWriter::alloc(), &url, ft)
                        .map_err(|e| format!("AVAssetWriter init: {e:?}"))?;
                    w.setMovieFragmentInterval(cmtime_s(cfg.frag_s));
                    if cfg.initial_frag_s > 0.0 {
                        w.setInitialMovieFragmentInterval(cmtime_s(cfg.initial_frag_s));
                    }
                    w
                }
            };

            // ---- video input: hardware HEVC
            let comp = {
                let br = NSNumber::new_i64(cfg.bitrate);
                let fr = NSNumber::new_f64(cfg.fps);
                let ki = NSNumber::new_f64(cfg.keyint_s);
                let no = NSNumber::new_bool(false);
                dict(&[
                    (AVVideoAverageBitRateKey, &br),
                    (AVVideoExpectedSourceFrameRateKey, &fr),
                    (AVVideoMaxKeyFrameIntervalDurationKey, &ki),
                    (AVVideoAllowFrameReorderingKey, &no),
                ])
            };
            let color = dict(&[
                (AVVideoColorPrimariesKey, AVVideoColorPrimaries_ITU_R_709_2),
                (AVVideoTransferFunctionKey, AVVideoTransferFunction_ITU_R_709_2),
                (AVVideoYCbCrMatrixKey, AVVideoYCbCrMatrix_ITU_R_709_2),
            ]);
            let w = NSNumber::new_i64(cfg.width as i64);
            let h = NSNumber::new_i64(cfg.height as i64);
            let yes = NSNumber::new_bool(true);
            let hw_key = NSString::from_str("RequireHardwareAcceleratedVideoEncoder");
            let spec = dict(&[(&hw_key, &yes)]);
            let codec = if cfg.h264 { AVVideoCodecTypeH264 } else { AVVideoCodecTypeHEVC };
            let mut pairs: Vec<(&NSString, &AnyObject)> = vec![
                (AVVideoCodecKey, codec),
                (AVVideoWidthKey, &w),
                (AVVideoHeightKey, &h),
                (AVVideoCompressionPropertiesKey, &comp),
                (AVVideoColorPropertiesKey, &color),
            ];
            if cfg.require_hw {
                pairs.push((AVVideoEncoderSpecificationKey, &spec));
            }
            let vsettings = dict(&pairs);
            let vin = catch("video input", || {
                AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    AVMediaTypeVideo,
                    Some(&vsettings),
                )
            })?;
            vin.setExpectsMediaDataInRealTime(true);
            if !writer.canAddInput(&vin) {
                return Err("writer cannot add video input".into());
            }
            writer.addInput(&vin);

            // ---- audio inputs: AAC, one per source
            let mk_audio = |channels: i64| -> Result<Retained<AVAssetWriterInput>, String> {
                let fmt = NSNumber::new_u32(0x6161_6320); // 'aac '
                let sr = NSNumber::new_f64(48000.0);
                let ch = NSNumber::new_i64(channels);
                let br = NSNumber::new_i64(if channels == 2 { 160_000 } else { 96_000 });
                let s = dict(&[
                    (AVFormatIDKey, &fmt),
                    (AVSampleRateKey, &sr),
                    (AVNumberOfChannelsKey, &ch),
                    (AVEncoderBitRateKey, &br),
                ]);
                let a = catch("audio input", || {
                    AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                        AVMediaTypeAudio,
                        Some(&s),
                    )
                })?;
                a.setExpectsMediaDataInRealTime(true);
                Ok(a)
            };
            let mut asys = None;
            let mut amic = None;
            if cfg.sys_audio {
                let a = mk_audio(2)?;
                if writer.canAddInput(&a) {
                    catch("add sys audio", || writer.addInput(&a))?;
                    asys = Some(a);
                } else {
                    notes.push("canAddInput(system audio) = false".into());
                }
            }
            if cfg.mic {
                let a = mk_audio(1)?;
                if writer.canAddInput(&a) {
                    match catch("add mic audio", || writer.addInput(&a)) {
                        Ok(()) => amic = Some(a),
                        Err(e) => notes.push(format!("second audio input rejected: {e}")),
                    }
                } else {
                    notes.push("canAddInput(mic audio) = false (second audio input)".into());
                }
            }

            let mut m = Mux { cfg, writer, vin, asys, amic, sink, writing: false, session_started: false, notes };
            if m.cfg.container != Container::Seg {
                m.start_writing()?;
            }
            Ok(m)
        }
    }

    fn start_writing(&mut self) -> Result<(), String> {
        let ok = catch("startWriting", || unsafe { self.writer.startWriting() })?;
        if !ok {
            return Err(format!("startWriting failed: {}", self.error()));
        }
        self.writing = true;
        Ok(())
    }

    pub fn error(&self) -> String {
        unsafe {
            match self.writer.error() {
                Some(e) => format!("{e:?}"),
                None => "none".into(),
            }
        }
    }

    pub fn has(&self, t: Track) -> bool {
        match t {
            Track::Video => true,
            Track::SysAudio => self.asys.is_some(),
            Track::Mic => self.amic.is_some(),
        }
    }

    /// Start the session at `pts` (the first video frame).
    pub fn begin(&mut self, pts: RawCMTime) -> Result<(), String> {
        unsafe {
            if self.cfg.container == Container::Seg {
                // Segment mode needs initialSegmentStartTime before startWriting,
                // so the writer starts lazily at the first frame.
                catch("setInitialSegmentStartTime", || self.writer.setInitialSegmentStartTime(cmtime(pts)))?;
                self.start_writing()?;
            }
            catch("startSession", || self.writer.startSessionAtSourceTime(cmtime(pts)))?;
        }
        self.session_started = true;
        Ok(())
    }

    /// Append a sample buffer by reference. `sb` is a CMSampleBufferRef.
    pub fn append(&mut self, t: Track, sb: *mut c_void) -> Append {
        let input = match t {
            Track::Video => &self.vin,
            Track::SysAudio => match &self.asys {
                Some(a) => a,
                None => return Append::NotReady,
            },
            Track::Mic => match &self.amic {
                Some(a) => a,
                None => return Append::NotReady,
            },
        };
        unsafe {
            if !input.isReadyForMoreMediaData() {
                return Append::NotReady;
            }
            let sbr: &CMSampleBuffer = &*(sb as *const CMSampleBuffer);
            match catch("append", || input.appendSampleBuffer(sbr)) {
                Ok(true) => Append::Ok,
                Ok(false) => Append::Failed(format!(
                    "append false, status {:?}, error {}",
                    self.writer.status().0,
                    self.error()
                )),
                Err(e) => Append::Failed(e),
            }
        }
    }

    /// markAsFinished + finishWriting; blocks until the file is closed.
    pub fn finish(&mut self) -> Result<(), String> {
        if !self.writing {
            return Err("writer never started".into());
        }
        unsafe {
            self.vin.markAsFinished();
            if let Some(a) = &self.asys {
                a.markAsFinished();
            }
            if let Some(a) = &self.amic {
                a.markAsFinished();
            }
            let (tx, rx) = mpsc::channel::<()>();
            let block = RcBlock::new(move || {
                let _ = tx.send(());
            });
            self.writer.finishWritingWithCompletionHandler(&block);
            rx.recv_timeout(std::time::Duration::from_secs(20))
                .map_err(|_| "finishWriting timed out".to_string())?;
            if self.writer.status() != AVAssetWriterStatus::Completed {
                return Err(format!("finish status {:?}: {}", self.writer.status().0, self.error()));
            }
            if let Some(s) = &self.sink {
                let iv = s.ivars();
                let _ = iv.file.lock().unwrap().sync_all();
                self.notes.push(format!(
                    "segment sink: {} segments, {} bytes",
                    iv.segments.load(Ordering::Relaxed),
                    iv.bytes.load(Ordering::Relaxed)
                ));
            }
        }
        Ok(())
    }
}
