//! AVFoundation: the live writer, the passthrough remux used by recovery,
//! and a decoded frame for posters.
//!
//! Every Objective-C call in the crate is here. AVFoundation raises
//! `NSException` on misuse (adding an input at the wrong time, appending
//! after finishing, settings it does not accept); an uncaught exception
//! aborts the process, so every call that can raise goes through
//! [`catch`], and inputs are checked with `canAddInput` first.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, msg_send};
use objc2_av_foundation::{
    AVAsset, AVAssetReader, AVAssetReaderOutput, AVAssetReaderStatus, AVAssetReaderTrackOutput,
    AVAssetTrack, AVAssetWriter, AVAssetWriterInput, AVAssetWriterStatus, AVURLAsset,
};
use objc2_core_media::{CMFormatDescription, CMSampleBuffer, CMTimeFlags, CMTimeRange};
use objc2_foundation::{NSArray, NSDictionary, NSMutableDictionary, NSNumber, NSString, NSURL};

use crate::Codec;
use crate::sys::{CMTime, Sample};

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVVideoCodecKey: &'static NSString;
    static AVVideoCodecTypeHEVC: &'static NSString;
    static AVVideoCodecTypeH264: &'static NSString;
    static AVVideoWidthKey: &'static NSString;
    static AVVideoHeightKey: &'static NSString;
    static AVVideoCompressionPropertiesKey: &'static NSString;
    static AVVideoAverageBitRateKey: &'static NSString;
    static AVVideoExpectedSourceFrameRateKey: &'static NSString;
    static AVVideoMaxKeyFrameIntervalKey: &'static NSString;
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
    static AVFormatIDKey: &'static NSString;
    static AVSampleRateKey: &'static NSString;
    static AVNumberOfChannelsKey: &'static NSString;
    static AVEncoderBitRateKey: &'static NSString;
}

#[link(name = "CoreVideo", kind = "framework")]
unsafe extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: &'static NSString;
    static kCVPixelBufferWidthKey: &'static NSString;
    static kCVPixelBufferHeightKey: &'static NSString;
    fn CVPixelBufferLockBaseAddress(pb: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferUnlockBaseAddress(pb: *mut c_void, flags: u64) -> i32;
    fn CVPixelBufferGetBaseAddress(pb: *mut c_void) -> *mut c_void;
    fn CVPixelBufferGetBytesPerRow(pb: *mut c_void) -> usize;
    fn CVPixelBufferGetWidth(pb: *mut c_void) -> usize;
    fn CVPixelBufferGetHeight(pb: *mut c_void) -> usize;
    fn CVPixelBufferGetPixelFormatType(pb: *mut c_void) -> u32;
}

#[link(name = "CoreMedia", kind = "framework")]
unsafe extern "C" {
    fn CMSampleBufferGetImageBuffer(sbuf: *mut c_void) -> *mut c_void;
}

// The hardware encoders and AAC live in these; AVFoundation loads them
// lazily, linking keeps the symbols resolvable.
#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {}
#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {}

const K_CV_PIXEL_FORMAT_BGRA: u32 = u32::from_be_bytes(*b"BGRA");
const K_CV_LOCK_READ_ONLY: u64 = 1;
const K_AUDIO_FORMAT_MPEG4_AAC: u32 = u32::from_be_bytes(*b"aac ");

/// Runs `f`, turning an Objective-C exception into an error.
fn catch<R>(what: &str, f: impl FnOnce() -> R) -> Result<R, String> {
    objc2::exception::catch(std::panic::AssertUnwindSafe(f)).map_err(|e| match e {
        Some(e) => format!("{what}: NSException {e:?}"),
        None => format!("{what}: NSException (nil)"),
    })
}

const fn cm(t: CMTime) -> objc2_core_media::CMTime {
    objc2_core_media::CMTime {
        value: t.value,
        timescale: t.timescale,
        flags: CMTimeFlags(t.flags),
        epoch: t.epoch,
    }
}

fn seconds(s: f64) -> objc2_core_media::CMTime {
    // Fragment intervals are fractions of a second; 600 is the classic
    // timescale for those.
    #[allow(clippy::cast_possible_truncation)]
    let value = (s * 600.0).round() as i64;
    cm(CMTime {
        value,
        timescale: 600,
        flags: 1,
        epoch: 0,
    })
}

fn dict(pairs: &[(&NSString, &AnyObject)]) -> Retained<NSDictionary<NSString, AnyObject>> {
    let d: Retained<NSMutableDictionary<NSString, AnyObject>> = NSMutableDictionary::new();
    for (k, v) in pairs {
        // SAFETY: `setObject:forKey:` on a mutable dictionary with an
        // NSString key (which conforms to NSCopying) and an object value.
        let () = unsafe { msg_send![&d, setObject: *v, forKey: *k] };
    }
    Retained::into_super(d)
}

fn nserror(e: Option<Retained<objc2_foundation::NSError>>) -> String {
    e.map_or_else(
        || "no error reported".to_owned(),
        |e| e.localizedDescription().to_string() + &format!(" ({e:?})"),
    )
}

fn url(path: &Path) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}

/// Which input of the live writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Track {
    Video,
    System,
    Mic,
}

/// Outcome of one append.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Append {
    Ok,
    /// The input could not take more data right now; the sample is lost.
    NotReady,
    /// This input does not exist.
    NoTrack,
    Failed(String),
}

/// Settings of the live writer.
#[derive(Debug, Clone)]
pub(crate) struct LiveConfig {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub codec: Codec,
    pub bitrate: u32,
    pub system_audio: bool,
    pub mic: bool,
    pub fragment_s: f64,
    pub initial_fragment_s: f64,
    /// Longest distance between key frames, seconds.
    pub key_interval_s: f64,
}

/// The recording writer: hardware HEVC or H.264, AAC, fragmented MP4.
pub(crate) struct LiveWriter {
    writer: Retained<AVAssetWriter>,
    video: Retained<AVAssetWriterInput>,
    system: Option<Retained<AVAssetWriterInput>>,
    mic: Option<Retained<AVAssetWriterInput>>,
}

// SAFETY: AVAssetWriter and its inputs may be used from any thread as long
// as calls are not concurrent; the crate only touches a writer under the
// recording's mutex (or from the single thread that owns it).
unsafe impl Send for LiveWriter {}

fn video_settings(cfg: &LiveConfig) -> Retained<NSDictionary<NSString, AnyObject>> {
    // SAFETY: the statics are NSString constants exported by AVFoundation,
    // valid for the life of the process.
    unsafe {
        let bitrate = NSNumber::new_u32(cfg.bitrate);
        let fps = NSNumber::new_u32(cfg.fps);
        // Both limits: frames (at the nominal rate) and seconds, because the
        // capture is variable frame rate.
        let frames = (f64::from(cfg.fps.max(1)) * cfg.key_interval_s)
            .round()
            .max(1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let key_frames = NSNumber::new_u32(frames as u32);
        let key_s = NSNumber::new_f64(cfg.key_interval_s);
        let no = NSNumber::new_bool(false);
        let compression = dict(&[
            (AVVideoAverageBitRateKey, &bitrate),
            (AVVideoExpectedSourceFrameRateKey, &fps),
            (AVVideoMaxKeyFrameIntervalKey, &key_frames),
            (AVVideoMaxKeyFrameIntervalDurationKey, &key_s),
            (AVVideoAllowFrameReorderingKey, &no),
        ]);
        let color = dict(&[
            (AVVideoColorPrimariesKey, AVVideoColorPrimaries_ITU_R_709_2),
            (
                AVVideoTransferFunctionKey,
                AVVideoTransferFunction_ITU_R_709_2,
            ),
            (AVVideoYCbCrMatrixKey, AVVideoYCbCrMatrix_ITU_R_709_2),
        ]);
        let yes = NSNumber::new_bool(true);
        // kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder
        let hw_key = NSString::from_str("RequireHardwareAcceleratedVideoEncoder");
        let spec = dict(&[(&hw_key, &yes)]);
        let w = NSNumber::new_u32(cfg.width);
        let h = NSNumber::new_u32(cfg.height);
        let codec = match cfg.codec {
            Codec::Hevc => AVVideoCodecTypeHEVC,
            Codec::H264 => AVVideoCodecTypeH264,
        };
        dict(&[
            (AVVideoCodecKey, codec),
            (AVVideoWidthKey, &w),
            (AVVideoHeightKey, &h),
            (AVVideoCompressionPropertiesKey, &compression),
            (AVVideoColorPropertiesKey, &color),
            (AVVideoEncoderSpecificationKey, &spec),
        ])
    }
}

fn audio_input(channels: u32) -> Result<Retained<AVAssetWriterInput>, String> {
    // SAFETY: AVFoundation constant keys; the dictionary is fully specified
    // as `assetWriterInputWithMediaType:outputSettings:` requires (format,
    // rate, channel count), which is checked by `catch`.
    unsafe {
        let fmt = NSNumber::new_u32(K_AUDIO_FORMAT_MPEG4_AAC);
        let rate = NSNumber::new_f64(48_000.0);
        let ch = NSNumber::new_u32(channels);
        let br = NSNumber::new_u32(if channels >= 2 { 160_000 } else { 96_000 });
        let settings = dict(&[
            (AVFormatIDKey, &fmt),
            (AVSampleRateKey, &rate),
            (AVNumberOfChannelsKey, &ch),
            (AVEncoderBitRateKey, &br),
        ]);
        let input = catch("audio input", || {
            AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                AVMediaTypeAudio,
                Some(&settings),
            )
        })?;
        input.setExpectsMediaDataInRealTime(true);
        Ok(input)
    }
}

fn add_input(writer: &AVAssetWriter, input: &AVAssetWriterInput, what: &str) -> Result<(), String> {
    // SAFETY: `canAddInput` is checked first, and the add is guarded by
    // `catch` in case AVFoundation still objects.
    unsafe {
        if !writer.canAddInput(input) {
            return Err(format!("the writer cannot add the {what} input"));
        }
        catch(what, || writer.addInput(input))
    }
}

impl LiveWriter {
    /// Creates the writer, starts writing (this creates the file and the
    /// encoder session: the slow part) and starts the session at zero.
    pub(crate) fn create(cfg: &LiveConfig) -> Result<Self, String> {
        if cfg.path.exists() {
            std::fs::remove_file(&cfg.path).map_err(|e| format!("removing old file: {e}"))?;
        }
        let settings = video_settings(cfg);
        // SAFETY: standard AVAssetWriter set-up on one thread; each call that
        // can raise is wrapped in `catch`; the file type and media type are
        // AVFoundation constants.
        unsafe {
            let writer = AVAssetWriter::initWithURL_fileType_error(
                AVAssetWriter::alloc(),
                &url(&cfg.path),
                AVFileTypeMPEG4,
            )
            .map_err(|e| format!("AVAssetWriter: {}", nserror(Some(e))))?;
            writer.setMovieFragmentInterval(seconds(cfg.fragment_s));
            writer.setInitialMovieFragmentInterval(seconds(cfg.initial_fragment_s));

            let video = catch("video input", || {
                AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings(
                    AVMediaTypeVideo,
                    Some(&settings),
                )
            })?;
            video.setExpectsMediaDataInRealTime(true);
            add_input(&writer, &video, "video")?;

            let system = if cfg.system_audio {
                let a = audio_input(2)?;
                add_input(&writer, &a, "system audio")?;
                Some(a)
            } else {
                None
            };
            let mic = if cfg.mic {
                let a = audio_input(1)?;
                add_input(&writer, &a, "microphone")?;
                Some(a)
            } else {
                None
            };

            let started = catch("startWriting", || writer.startWriting())?;
            if !started {
                return Err(format!(
                    "startWriting failed (is a hardware encoder free?): {}",
                    nserror(writer.error())
                ));
            }
            catch("startSession", || {
                writer.startSessionAtSourceTime(cm(CMTime::from_ns(0)));
            })?;
            Ok(Self {
                writer,
                video,
                system,
                mic,
            })
        }
    }

    fn input(&self, track: Track) -> Option<&AVAssetWriterInput> {
        match track {
            Track::Video => Some(&self.video),
            Track::System => self.system.as_deref(),
            Track::Mic => self.mic.as_deref(),
        }
    }

    pub(crate) fn has(&self, track: Track) -> bool {
        self.input(track).is_some()
    }

    /// Appends by reference: the pixel buffer or audio data is not copied.
    pub(crate) fn append(&self, track: Track, sample: &Sample) -> Append {
        let Some(input) = self.input(track) else {
            return Append::NoTrack;
        };
        // SAFETY: `sample` holds a live CMSampleBufferRef for the call, and
        // objc2's CMSampleBuffer is that same CF type; the append is guarded
        // by `catch`.
        unsafe {
            if !input.isReadyForMoreMediaData() {
                return Append::NotReady;
            }
            let sb: &CMSampleBuffer = &*sample.as_ptr().cast::<CMSampleBuffer>();
            match catch("append", || input.appendSampleBuffer(sb)) {
                Ok(true) => Append::Ok,
                Ok(false) => Append::Failed(format!(
                    "append refused, writer status {}: {}",
                    self.writer.status().0,
                    nserror(self.writer.error())
                )),
                Err(e) => Append::Failed(e),
            }
        }
    }

    /// The writer's error, once it has failed.
    pub(crate) fn failure(&self) -> Option<String> {
        // SAFETY: plain property reads.
        unsafe {
            (self.writer.status() == AVAssetWriterStatus::Failed)
                .then(|| nserror(self.writer.error()))
        }
    }

    /// Marks every input finished, ends the session at `end_ns` (file time)
    /// and closes the file. Blocks until AVFoundation reports completion or
    /// `timeout` passes. `used` says which inputs received samples; an input
    /// that received none is marked finished too.
    pub(crate) fn finish(self, end_ns: Option<i64>, timeout: Duration) -> Result<(), String> {
        // SAFETY: called once, from the owning thread, after the last append;
        // every raising call is wrapped in `catch`. The completion block only
        // sends on a channel and may run on any thread.
        unsafe {
            if let Some(e) = self.failure() {
                return Err(format!("the writer had failed: {e}"));
            }
            catch("markAsFinished", || {
                self.video.markAsFinished();
                if let Some(a) = &self.system {
                    a.markAsFinished();
                }
                if let Some(a) = &self.mic {
                    a.markAsFinished();
                }
            })?;
            if let Some(end) = end_ns {
                catch("endSession", || {
                    self.writer.endSessionAtSourceTime(cm(CMTime::from_ns(end)));
                })?;
            }
            let (tx, rx) = mpsc::channel::<()>();
            let block = RcBlock::new(move || {
                let _ = tx.send(());
            });
            catch("finishWriting", || {
                self.writer.finishWritingWithCompletionHandler(&block);
            })?;
            rx.recv_timeout(timeout)
                .map_err(|_| format!("finishWriting did not complete within {timeout:?}"))?;
            if self.writer.status() == AVAssetWriterStatus::Completed {
                Ok(())
            } else {
                Err(format!(
                    "finishWriting ended in status {}: {}",
                    self.writer.status().0,
                    nserror(self.writer.error())
                ))
            }
        }
    }

    /// Abandons the file. AVFoundation deletes what it wrote.
    pub(crate) fn cancel(self) {
        // SAFETY: `cancelWriting` is valid in any state but raises if called
        // twice; `self` is consumed so it is called once.
        let _ = catch("cancelWriting", || unsafe { self.writer.cancelWriting() });
    }
}

/// One track of a source file, for the remux.
struct SourceTrack {
    video: bool,
    output: Retained<AVAssetReaderTrackOutput>,
    input: Retained<AVAssetWriterInput>,
    done: bool,
    samples: u64,
    /// File time (ns) where the last sample written ends.
    end_ns: i64,
}

/// What a passthrough remux produced.
#[derive(Debug, Clone, Default)]
pub(crate) struct Remuxed {
    pub video_frames: u64,
    pub audio_tracks: u32,
    /// File time of the end of the last video frame written.
    pub video_end_ns: i64,
    /// Samples the reader gave but were not written (after the video end,
    /// or without data).
    pub skipped: u64,
    /// Why reading stopped early, if it did.
    pub read_error: Option<String>,
}

fn open_asset(
    path: &Path,
) -> Result<(Retained<AVURLAsset>, Retained<NSArray<AVAssetTrack>>), String> {
    // SAFETY: creating an asset from a file URL with no options; `tracks`
    // loads synchronously, which is fine for a local file on a background
    // thread.
    unsafe {
        let asset = AVURLAsset::URLAssetWithURL_options(&url(path), None);
        let tracks = catch("tracks", || asset.tracks())?;
        Ok((asset, tracks))
    }
}

fn media_type_is(track: &AVAssetTrack, media: &NSString) -> bool {
    // SAFETY: plain property read.
    unsafe { track.mediaType().isEqualToString(media) }
}

/// The first format description of a track.
fn track_format(track: &AVAssetTrack) -> Option<Retained<CMFormatDescription>> {
    // SAFETY: `formatDescriptions` is an NSArray of CMFormatDescriptionRef
    // (toll-free objects); the element is retained for the returned owner.
    unsafe {
        let all: Retained<NSArray> = track.formatDescriptions();
        if all.count() == 0 {
            return None;
        }
        let first: Retained<AnyObject> = all.objectAtIndex(0);
        Some(Retained::cast_unchecked(first))
    }
}

/// Copies every readable sample of `src` into a plain (not fragmented) MP4
/// at `dst`, with no re-encoding. Video ends at the last video sample the
/// reader could deliver with data; audio is cut at the same point.
pub(crate) fn remux(src: &Path, dst: &Path) -> Result<Remuxed, String> {
    let (asset, tracks) = open_asset(src)?;
    if dst.exists() {
        std::fs::remove_file(dst).map_err(|e| format!("removing {}: {e}", dst.display()))?;
    }
    // SAFETY: standard reader/writer set-up and pull loop on one thread;
    // every call that can raise is wrapped in `catch`; sample buffers come
    // back +1 from `copyNextSampleBuffer` and are released by `Retained`.
    unsafe {
        let asset_ref: &AVAsset = &asset;
        let reader = AVAssetReader::assetReaderWithAsset_error(asset_ref)
            .map_err(|e| format!("AVAssetReader: {}", nserror(Some(e))))?;
        let writer = AVAssetWriter::initWithURL_fileType_error(
            AVAssetWriter::alloc(),
            &url(dst),
            AVFileTypeMPEG4,
        )
        .map_err(|e| format!("AVAssetWriter: {}", nserror(Some(e))))?;
        // Not `shouldOptimizeForNetworkUse`: it rewrites the file through a
        // `.sb-*` intermediate that AVFoundation was seen to leave behind.

        let mut sources = Vec::new();
        for i in 0..tracks.count() {
            let track = tracks.objectAtIndex(i);
            let video = media_type_is(&track, AVMediaTypeVideo);
            if !video && !media_type_is(&track, AVMediaTypeAudio) {
                continue;
            }
            let output = catch("reader output", || {
                AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                    &track, None,
                )
            })?;
            output.setAlwaysCopiesSampleData(false);
            let as_output: &AVAssetReaderOutput = &output;
            if !reader.canAddOutput(as_output) {
                return Err("the reader cannot add a track output".into());
            }
            catch("addOutput", || reader.addOutput(as_output))?;
            let format = track_format(&track);
            let media = track.mediaType();
            let input = catch("writer input", || {
                AVAssetWriterInput::assetWriterInputWithMediaType_outputSettings_sourceFormatHint(
                    &media,
                    None,
                    format.as_deref(),
                )
            })?;
            input.setExpectsMediaDataInRealTime(false);
            add_input(&writer, &input, if video { "video" } else { "audio" })?;
            sources.push(SourceTrack {
                video,
                output,
                input,
                done: false,
                samples: 0,
                end_ns: 0,
            });
        }
        if !sources.iter().any(|s| s.video) {
            return Err("no video track".into());
        }
        if !catch("startReading", || reader.startReading())? {
            return Err(format!("startReading failed: {}", nserror(reader.error())));
        }
        if !catch("startWriting", || writer.startWriting())? {
            return Err(format!("startWriting failed: {}", nserror(writer.error())));
        }
        let mut out = Remuxed::default();
        let mut session_started = false;
        // Video first in each round so its end is known before audio
        // samples past it arrive.
        sources.sort_by_key(|s| !s.video);
        loop {
            let mut progressed = false;
            let video_done = sources.iter().filter(|s| s.video).all(|s| s.done);
            let video_end = sources
                .iter()
                .filter(|s| s.video)
                .map(|s| s.end_ns)
                .max()
                .unwrap_or(0);
            for s in &mut sources {
                // Audio may run ahead of the video only up to the video's
                // end once the video is complete.
                while !s.done && s.input.isReadyForMoreMediaData() {
                    let next = catch("copyNextSampleBuffer", || s.output.copyNextSampleBuffer());
                    let next = match next {
                        Ok(n) => n,
                        Err(e) => {
                            out.read_error.get_or_insert(e);
                            None
                        }
                    };
                    let Some(sb) = next else {
                        s.done = true;
                        catch("markAsFinished", || s.input.markAsFinished())?;
                        progressed = true;
                        break;
                    };
                    let raw = Retained::into_raw(sb).cast::<c_void>();
                    let Some(sample) = Sample::adopt(raw) else {
                        continue;
                    };
                    progressed = true;
                    if sample.num_samples() == 0 {
                        continue; // marker-only buffer
                    }
                    let Some(pts) = sample.pts_ns() else {
                        out.skipped += 1;
                        continue;
                    };
                    if !sample.data_ready() || sample.total_size() == 0 {
                        out.skipped += 1;
                        continue;
                    }
                    if !s.video && video_done && pts >= video_end {
                        out.skipped += 1;
                        continue;
                    }
                    if !session_started {
                        catch("startSession", || {
                            writer.startSessionAtSourceTime(cm(CMTime::from_ns(0)));
                        })?;
                        session_started = true;
                    }
                    let sb: &CMSampleBuffer = &*sample.as_ptr().cast::<CMSampleBuffer>();
                    let ok = catch("append", || s.input.appendSampleBuffer(sb))?;
                    if !ok {
                        return Err(format!("append refused: {}", nserror(writer.error())));
                    }
                    s.samples += 1;
                    let dur = sample.duration_ns().unwrap_or(0).max(0);
                    s.end_ns = s.end_ns.max(pts + dur);
                }
            }
            if sources.iter().all(|s| s.done) {
                break;
            }
            if !progressed {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        if reader.status() == AVAssetReaderStatus::Failed {
            out.read_error
                .get_or_insert_with(|| nserror(reader.error()));
        }
        out.video_frames = sources.iter().filter(|s| s.video).map(|s| s.samples).sum();
        out.video_end_ns = sources
            .iter()
            .filter(|s| s.video)
            .map(|s| s.end_ns)
            .max()
            .unwrap_or(0);
        out.audio_tracks =
            u32::try_from(sources.iter().filter(|s| !s.video && s.samples > 0).count())
                .unwrap_or(0);
        if out.video_frames == 0 {
            catch("cancelWriting", || writer.cancelWriting())?;
            return Ok(out);
        }
        catch("endSession", || {
            writer.endSessionAtSourceTime(cm(CMTime::from_ns(out.video_end_ns)));
        })?;
        let (tx, rx) = mpsc::channel::<()>();
        let block = RcBlock::new(move || {
            let _ = tx.send(());
        });
        catch("finishWriting", || {
            writer.finishWritingWithCompletionHandler(&block)
        })?;
        rx.recv_timeout(Duration::from_secs(120))
            .map_err(|_| "finishWriting timed out".to_owned())?;
        if writer.status() != AVAssetWriterStatus::Completed {
            return Err(format!("finishWriting: {}", nserror(writer.error())));
        }
        Ok(out)
    }
}

/// A decoded video frame.
#[derive(Debug, Clone)]
pub(crate) struct Frame {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA, 8 bits per channel, tightly packed, top row first.
    pub rgba: Vec<u8>,
}

/// Decodes the first video frame at or after `at_ns`, scaled to fit in
/// `max` pixels (no scaling if `None`; never scaled up).
pub(crate) fn decode_frame(path: &Path, at_ns: i64, max: Option<u32>) -> Result<Frame, String> {
    let (asset, tracks) = open_asset(path)?;
    // SAFETY: as in `remux`: one thread, raising calls wrapped, sample
    // buffers owned by `Retained`/`Sample`. The pixel buffer is locked
    // read-only while its bytes are copied, within `rows * stride` bytes.
    unsafe {
        let track = (0..tracks.count())
            .map(|i| tracks.objectAtIndex(i))
            .find(|t| media_type_is(t, AVMediaTypeVideo))
            .ok_or("no video track")?;
        let size = track.naturalSize();
        let mut pairs: Vec<(&NSString, Retained<AnyObject>)> = vec![(
            kCVPixelBufferPixelFormatTypeKey,
            Retained::into_super(Retained::into_super(NSNumber::new_u32(
                K_CV_PIXEL_FORMAT_BGRA,
            )))
            .into(),
        )];
        if let Some(max) = max {
            let (w, h) = (size.width, size.height);
            let longest = w.max(h);
            if longest > f64::from(max) && longest > 0.0 {
                let k = f64::from(max) / longest;
                let sw = (w * k).round().max(2.0);
                let sh = (h * k).round().max(2.0);
                pairs.push((
                    kCVPixelBufferWidthKey,
                    Retained::into_super(Retained::into_super(NSNumber::new_f64(sw))).into(),
                ));
                pairs.push((
                    kCVPixelBufferHeightKey,
                    Retained::into_super(Retained::into_super(NSNumber::new_f64(sh))).into(),
                ));
            }
        }
        let refs: Vec<(&NSString, &AnyObject)> = pairs.iter().map(|(k, v)| (*k, &**v)).collect();
        let settings = dict(&refs);
        let asset_ref: &AVAsset = &asset;
        let reader = AVAssetReader::assetReaderWithAsset_error(asset_ref)
            .map_err(|e| format!("AVAssetReader: {}", nserror(Some(e))))?;
        let output = catch("reader output", || {
            AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                &track,
                Some(&settings),
            )
        })?;
        let as_output: &AVAssetReaderOutput = &output;
        if !reader.canAddOutput(as_output) {
            return Err("the reader cannot add the decoding output".into());
        }
        catch("addOutput", || reader.addOutput(as_output))?;
        let range = CMTimeRange {
            start: cm(CMTime::from_ns(at_ns.max(0))),
            // kCMTimePositiveInfinity
            duration: objc2_core_media::CMTime {
                value: 0,
                timescale: 0,
                flags: CMTimeFlags(1 | 4),
                epoch: 0,
            },
        };
        catch("setTimeRange", || reader.setTimeRange(range))?;
        if !catch("startReading", || reader.startReading())? {
            return Err(format!("startReading failed: {}", nserror(reader.error())));
        }
        loop {
            let Some(sb) = catch("copyNextSampleBuffer", || output.copyNextSampleBuffer())? else {
                return Err(format!(
                    "no frame at or after {} ms ({})",
                    at_ns / 1_000_000,
                    nserror(reader.error())
                ));
            };
            let raw = Retained::into_raw(sb).cast::<c_void>();
            let Some(sample) = Sample::adopt(raw) else {
                continue;
            };
            let pb = CMSampleBufferGetImageBuffer(sample.as_ptr());
            if pb.is_null() {
                continue;
            }
            if CVPixelBufferGetPixelFormatType(pb) != K_CV_PIXEL_FORMAT_BGRA {
                return Err("decoder did not deliver BGRA".into());
            }
            if CVPixelBufferLockBaseAddress(pb, K_CV_LOCK_READ_ONLY) != 0 {
                return Err("cannot lock the decoded frame".into());
            }
            let width = CVPixelBufferGetWidth(pb);
            let height = CVPixelBufferGetHeight(pb);
            let stride = CVPixelBufferGetBytesPerRow(pb);
            let base = CVPixelBufferGetBaseAddress(pb).cast::<u8>();
            let mut rgba = Vec::with_capacity(width * height * 4);
            if !base.is_null() && stride >= width * 4 {
                let bytes = std::slice::from_raw_parts(base, stride * height);
                for row in bytes.chunks_exact(stride) {
                    for px in row[..width * 4].as_chunks::<4>().0 {
                        // Video is opaque: premultiplied and straight agree.
                        rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(pb, K_CV_LOCK_READ_ONLY);
            reader.cancelReading();
            if rgba.len() != width * height * 4 {
                return Err("could not read the decoded frame".into());
            }
            return Ok(Frame {
                width: u32::try_from(width).map_err(|e| e.to_string())?,
                height: u32::try_from(height).map_err(|e| e.to_string())?,
                rgba,
            });
        }
    }
}

/// Facts about a finished file, read back through AVFoundation.
#[derive(Debug, Clone, Default)]
pub(crate) struct Probe {
    pub video_frames: u64,
    pub video_first_ns: Option<i64>,
    pub video_end_ns: i64,
    pub audio_tracks: Vec<i64>,
    pub width: u32,
    pub height: u32,
    pub decode_error: Option<String>,
}

/// Decodes every video frame (hardware) and reads every audio sample of a
/// file: the check that a file is whole.
pub(crate) fn probe(path: &Path) -> Result<Probe, String> {
    let (asset, tracks) = open_asset(path)?;
    // SAFETY: as in `remux`. One reader per track, so tracks can be read
    // one after the other without the reader buffering the others.
    unsafe {
        let asset_ref: &AVAsset = &asset;
        let mut probe = Probe::default();
        for i in 0..tracks.count() {
            let reader = AVAssetReader::assetReaderWithAsset_error(asset_ref)
                .map_err(|e| format!("AVAssetReader: {}", nserror(Some(e))))?;
            let track = tracks.objectAtIndex(i);
            let video = media_type_is(&track, AVMediaTypeVideo);
            if !video && !media_type_is(&track, AVMediaTypeAudio) {
                continue;
            }
            let settings = if video {
                let size = track.naturalSize();
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    probe.width = size.width.round() as u32;
                    probe.height = size.height.round() as u32;
                }
                let fmt = NSNumber::new_u32(u32::from_be_bytes(*b"420v"));
                Some(dict(&[(kCVPixelBufferPixelFormatTypeKey, &fmt)]))
            } else {
                None
            };
            let output = catch("reader output", || {
                AVAssetReaderTrackOutput::assetReaderTrackOutputWithTrack_outputSettings(
                    &track,
                    settings.as_deref(),
                )
            })?;
            output.setAlwaysCopiesSampleData(false);
            let as_output: &AVAssetReaderOutput = &output;
            if !reader.canAddOutput(as_output) {
                continue;
            }
            catch("addOutput", || reader.addOutput(as_output))?;
            if !catch("startReading", || reader.startReading())? {
                return Err(format!("startReading failed: {}", nserror(reader.error())));
            }
            let mut end = 0i64;
            loop {
                let Some(sb) = catch("copyNextSampleBuffer", || output.copyNextSampleBuffer())?
                else {
                    break;
                };
                let raw = Retained::into_raw(sb).cast::<c_void>();
                let Some(sample) = Sample::adopt(raw) else {
                    continue;
                };
                if sample.num_samples() == 0 {
                    continue;
                }
                let pts = sample.pts_ns().unwrap_or(0);
                end = end.max(pts + sample.duration_ns().unwrap_or(0).max(0));
                if video {
                    probe.video_frames += 1;
                    probe.video_first_ns.get_or_insert(pts);
                }
            }
            if video {
                probe.video_end_ns = end;
            } else {
                probe.audio_tracks.push(end);
            }
            if reader.status() == AVAssetReaderStatus::Failed {
                probe
                    .decode_error
                    .get_or_insert_with(|| nserror(reader.error()));
            }
        }
        Ok(probe)
    }
}
