//! The recording session: prepare, start (with timeout and retry), the
//! sample callbacks, pause and resume, markers, the monitor thread that
//! notices a recording ending on its own, and finishing.
//!
//! Threads: ScreenCaptureKit delivers video, system audio and mic on one
//! serial dispatch queue; the callbacks and the public methods share one
//! [`State`] behind a mutex. A monitor thread (one per recording) ticks
//! about 15 times a second for levels and auto-stop checks.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use screencapturekit::cm::{CMSampleBuffer, CMSampleBufferSCExt, SCFrameStatus};
use screencapturekit::dispatch_queue::{DispatchQoS, DispatchQueue};
use screencapturekit::stream::SCStream;
use screencapturekit::stream::configuration::SCStreamConfiguration;
use screencapturekit::stream::configuration::colors::{color_matrix, color_space};
use screencapturekit::stream::configuration::pixel_format::PixelFormat;
use screencapturekit::stream::delegate_trait::StreamCallbacks;
use screencapturekit::stream::output_type::SCStreamOutputType;
use showoff_audio::{MIC_RATE, MicNormalizer, PeakMeter};
use showoff_capture::StreamFilter;

use crate::av::{Append, LiveConfig, LiveWriter, Track};
use crate::sys::{Asbd, Format, Sample, host_ns};
use crate::timeline::{AudioClock, AudioStep, Timeline, frames_in, frames_ns};
use crate::{
    CaptureFrame, Codec, EndReason, Finished, KEY_FRAME_INTERVAL, MicChoice, RecordError,
    RecordEvents, RecordOptions, Tracks, Tuning,
};

/// Bound on one `startCapture`; then one retry (decision 2).
const START_TIMEOUT: Duration = Duration::from_secs(3);
/// Bound on `stopCapture` before finishing the file anyway.
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
/// Bound on `finishWriting`; measured 8 to 70 ms in M0.
const FINISH_TIMEOUT: Duration = Duration::from_secs(20);
/// Monitor tick: levels go out at this rate.
const TICK: Duration = Duration::from_millis(66);
/// Auto-stop checks run every this many ticks (about 4 Hz).
const CHECK_EVERY: u32 = 4;
/// Longest silence buffer written at once.
const MAX_SILENCE_FRAMES: usize = 48_000;
/// A track this far (ns) behind file time is starving: fill it.
const STARVED_NS: i64 = 250_000_000;
/// Fill a starving track up to this far behind file time, beyond what a
/// late buffer can claim (delivery lag measured 12 to 34 ms plus a buffer).
const FILL_BEHIND_NS: i64 = 150_000_000;
/// With no new frame for this long (a still screen sends none), the last
/// frame is written again.
const VIDEO_STILL_NS: i64 = 500_000_000;
const FRAGMENT_S: f64 = 1.0;
const INITIAL_FRAGMENT_S: f64 = 0.25;

/// Average bitrate for screen content: bits per pixel per frame, HEVC.
/// 3440x1440 at 60 fps gives about 15 Mbit/s (M0 used 16).
const HEVC_BITS_PER_PIXEL: f64 = 0.05;
const H264_BITS_PER_PIXEL: f64 = 0.08;

fn bitrate(width: u32, height: u32, fps: u32, codec: Codec) -> u32 {
    let bpp = match codec {
        Codec::Hevc => HEVC_BITS_PER_PIXEL,
        Codec::H264 => H264_BITS_PER_PIXEL,
    };
    let bits = f64::from(width) * f64::from(height) * f64::from(fps) * bpp;
    // Clamped to a sane range, so a tiny region still looks right and a
    // huge display does not starve the disk.
    let bits = bits.clamp(2_000_000.0, 60_000_000.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bits = bits as u32;
    bits
}

/// Frame size and source rectangle actually streamed and encoded.
///
/// 4:2:0 video needs even sizes: given 333x221 the H.264 encoder silently
/// wrote 332x220 (measured). So sizes are rounded down to even; a region
/// gives up its last pixel column or row (the source rectangle shrinks with
/// it, so nothing is scaled); a window of odd size is scaled by under one
/// pixel.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Geometry {
    width: u32,
    height: u32,
    source_rect: Option<showoff_capture::Rect>,
}

fn geometry(f: &StreamFilter) -> Geometry {
    let width = f.width_px & !1;
    let height = f.height_px & !1;
    let source_rect = f.source_rect.map(|r| {
        let scale = if f.scale > 0.0 { f.scale } else { 1.0 };
        showoff_capture::Rect::new(
            r.x,
            r.y,
            r.w - f64::from(f.width_px - width) / scale,
            r.h - f64::from(f.height_px - height) / scale,
        )
    });
    Geometry {
        width,
        height,
        source_rect,
    }
}

fn io(e: &std::io::Error) -> RecordError {
    RecordError::Io(e.to_string())
}

/// Entry points.
#[derive(Debug, Clone, Copy)]
pub struct Recorder;

impl Recorder {
    /// Creates the writer for `opts` (file, encoder session, inputs) so
    /// that [`Prepared::start`] only has to start the stream. This is the
    /// slow part of a start (about 100 ms warm, seconds cold).
    ///
    /// # Errors
    /// [`RecordError::InvalidOptions`] or [`RecordError::Writer`].
    pub fn prepare(opts: RecordOptions) -> Result<Prepared, RecordError> {
        Self::prepare_tuned(opts, Tuning::default())
    }

    /// [`Recorder::prepare`] with encoder settings other than the defaults
    /// (for measurements).
    ///
    /// # Errors
    /// As [`Recorder::prepare`].
    pub fn prepare_tuned(opts: RecordOptions, tuning: Tuning) -> Result<Prepared, RecordError> {
        Self::prepare_with(opts, tuning, true)
    }

    /// The writer for one recording; `audio_tracks` false makes a video-only
    /// file (a show's sources after the first, which carries the audio).
    pub(crate) fn prepare_with(
        opts: RecordOptions,
        tuning: Tuning,
        audio_tracks: bool,
    ) -> Result<Prepared, RecordError> {
        let f = &opts.filter;
        let g = geometry(f);
        if g.width == 0 || g.height == 0 {
            return Err(RecordError::InvalidOptions("empty frame size".into()));
        }
        if !(1..=120).contains(&opts.fps) {
            return Err(RecordError::InvalidOptions(format!("fps {}", opts.fps)));
        }
        let cfg = LiveConfig {
            path: opts.path.clone(),
            width: g.width,
            height: g.height,
            fps: opts.fps,
            codec: opts.codec,
            bitrate: bitrate(g.width, g.height, opts.fps, opts.codec),
            system_audio: audio_tracks && opts.system_audio,
            mic: audio_tracks,
            fragment_s: FRAGMENT_S,
            initial_fragment_s: INITIAL_FRAGMENT_S,
            key_interval_s: tuning.key_frame_interval.as_secs_f64().max(0.05),
        };
        let t0 = Instant::now();
        let writer = LiveWriter::create(&cfg).map_err(RecordError::Writer)?;
        Ok(Prepared {
            opts: Some(opts),
            writer: Some(writer),
            prepare_time: t0.elapsed(),
        })
    }

    /// Loads and warms the encoders (video, AAC) with a throwaway 64x64
    /// writer in `dir`, so a later [`Recorder::prepare`] costs its warm
    /// time. For when the target is not known yet. Returns how long it took.
    ///
    /// # Errors
    /// [`RecordError::Writer`] if the encoders cannot start.
    pub fn prewarm(codec: Codec, dir: &Path) -> Result<Duration, RecordError> {
        let t0 = Instant::now();
        let path = dir.join(format!(".showoff-prewarm-{}.mp4", std::process::id()));
        let cfg = LiveConfig {
            path,
            width: 64,
            height: 64,
            fps: 30,
            codec,
            bitrate: 1_000_000,
            system_audio: true,
            mic: true,
            fragment_s: FRAGMENT_S,
            initial_fragment_s: INITIAL_FRAGMENT_S,
            key_interval_s: KEY_FRAME_INTERVAL.as_secs_f64(),
        };
        let w = LiveWriter::create(&cfg).map_err(RecordError::Writer)?;
        w.cancel();
        let _ = std::fs::remove_file(&cfg.path);
        Ok(t0.elapsed())
    }
}

/// A writer ready to record; nothing is captured yet. Dropping it deletes
/// the file.
pub struct Prepared {
    opts: Option<RecordOptions>,
    writer: Option<LiveWriter>,
    prepare_time: Duration,
}

impl std::fmt::Debug for Prepared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Prepared")
            .field("path", &self.opts.as_ref().map(|o| &o.path))
            .field("prepare_time", &self.prepare_time)
            .finish_non_exhaustive()
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if let Some(w) = self.writer.take() {
            w.cancel();
        }
        if let Some(o) = &self.opts {
            let _ = std::fs::remove_file(&o.path);
        }
    }
}

impl Prepared {
    /// Starts like [`Prepared::start`], but samples are kept from host time
    /// `start_after_ns` (the end of a show's countdown, shared by all its
    /// sources) instead of the call plus this recording's own countdown.
    pub(crate) fn start_after(
        mut self,
        events: Arc<dyn RecordEvents>,
        start_after_ns: u64,
    ) -> Result<Recording, RecordError> {
        let (Some(opts), Some(writer)) = (self.opts.take(), self.writer.take()) else {
            return Err(RecordError::NotNow("already started"));
        };
        match start_recording(opts, writer, events, Some(start_after_ns)) {
            Ok(r) => Ok(r),
            Err((e, path)) => {
                let _ = std::fs::remove_file(path);
                Err(e)
            }
        }
    }

    /// Where the file is being written.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.opts.as_ref().map(|o| o.path.as_path())
    }

    /// How long [`Recorder::prepare`] took.
    #[must_use]
    pub const fn prepare_time(&self) -> Duration {
        self.prepare_time
    }

    /// The target's filter.
    #[must_use]
    pub fn filter(&self) -> Option<&StreamFilter> {
        self.opts.as_ref().map(|o| &o.filter)
    }

    /// Moves the file to `path` (same volume) before start, e.g. from a
    /// staging name into the capture bundle created at `record.start`. The
    /// writer keeps writing to the moved file.
    ///
    /// # Errors
    /// [`RecordError::Io`] if the rename fails.
    pub fn relocate(&mut self, path: &Path) -> Result<(), RecordError> {
        let Some(o) = self.opts.as_mut() else {
            return Err(RecordError::NotNow("already started"));
        };
        std::fs::rename(&o.path, path).map_err(|e| io(&e))?;
        o.path = path.to_path_buf();
        Ok(())
    }

    /// Starts the stream and the recording. The countdown (if any) starts
    /// now. `startCapture` is given 3 s, then retried once on a new stream.
    ///
    /// # Errors
    /// [`RecordError::StartTimeout`] or [`RecordError::Stream`]; the file is
    /// deleted.
    pub fn start(mut self, events: impl RecordEvents) -> Result<Recording, RecordError> {
        let (Some(opts), Some(writer)) = (self.opts.take(), self.writer.take()) else {
            return Err(RecordError::NotNow("already started"));
        };
        match start_recording(opts, writer, Arc::new(events), None) {
            Ok(r) => Ok(r),
            Err((e, path)) => {
                let _ = std::fs::remove_file(path);
                Err(e)
            }
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct Stats {
    complete: u64,
    idle: u64,
    appended: u64,
    dropped: u64,
    late: u64,
    paused_dropped: u64,
    out_of_order: u64,
    sys_buffers: u64,
    mic_chunks: u64,
    audio_dropped: u64,
    silence_frames: u64,
    repeated: u64,
}

struct AudioTrack {
    clock: AudioClock,
    format: Option<Format>,
    written: bool,
}

impl AudioTrack {
    const fn new() -> Self {
        Self {
            clock: AudioClock { expected_ns: 0 },
            format: None,
            written: false,
        }
    }
}

struct State {
    writer: Option<LiveWriter>,
    timeline: Timeline,
    /// The latest complete video frame (original timing).
    held: Option<Sample>,
    last_video_t: Option<i64>,
    last_complete_pts: Option<u64>,
    sys: AudioTrack,
    mic: AudioTrack,
    normalizer: MicNormalizer,
    mic_format: Option<Format>,
    mic_enabled: bool,
    mic_peak: PeakMeter,
    sys_peak: PeakMeter,
    stats: Stats,
    failure: Option<String>,
    done: bool,
    markers: Vec<Duration>,
    geom: GeomTrack,
}

struct Shared {
    state: Mutex<State>,
    events: Arc<dyn RecordEvents>,
    frame_ns: i64,
    stop: AtomicBool,
    stream_error: Mutex<Option<String>>,
}

/// Sends what the callbacks found, outside the state lock: the first frame
/// first, then the capture geometry.
fn emit(shared: &Shared, first: Option<u64>, frames: Vec<(u64, CaptureFrame)>) {
    if let Some(h) = first {
        shared.events.first_video_frame(h);
    }
    for (t, f) in frames {
        shared.events.capture_frame(t, f);
    }
}

/// Follows what part of the screen the video shows (wave 20261130221546
/// decision 7). Display and region recordings are fixed; a window
/// recording is followed from each frame's `SCStreamFrameInfo`.
struct GeomTrack {
    /// Display or region: the whole time. `None` for a window.
    fixed: Option<CaptureFrame>,
    /// Window: the frame computed from the latest complete frame.
    current: Option<CaptureFrame>,
    /// Output size in pixels.
    size: (u32, u32),
    /// The last frame reported.
    reported: Option<CaptureFrame>,
    /// Waiting to be sent.
    pending: Vec<(u64, CaptureFrame)>,
}

/// Two geometries that map points to the same pixels within a hundredth
/// of a pixel.
fn same_frame(a: &CaptureFrame, b: &CaptureFrame) -> bool {
    let close = |p: f64, q: f64| (p - q).abs() <= 0.01;
    close(a.x * a.scale, b.x * b.scale)
        && close(a.y * a.scale, b.y * b.scale)
        && close(a.w * a.scale, b.w * b.scale)
        && close(a.h * a.scale, b.h * b.scale)
}

impl GeomTrack {
    fn new(filter: &StreamFilter, g: Geometry) -> Self {
        let fixed = filter.window.is_none().then(|| {
            let r = filter.screen_rect;
            // A region lost its odd pixel column or row with the source
            // rectangle; a whole display of odd pixel size is scaled.
            let (w, h) = g.source_rect.map_or((r.w, r.h), |s| (s.w, s.h));
            let scale = if filter.scale > 0.0 {
                filter.scale
            } else {
                1.0
            };
            CaptureFrame {
                x: r.x,
                y: r.y,
                w,
                h,
                scale,
            }
        });
        Self {
            fixed,
            current: None,
            size: (g.width, g.height),
            reported: None,
            pending: Vec::new(),
        }
    }

    fn now(&self) -> Option<CaptureFrame> {
        self.fixed.or(self.current)
    }

    /// Reports the geometry at file time zero.
    fn open(&mut self, origin: u64) {
        if let Some(f) = self.now() {
            self.reported = Some(f);
            self.pending.push((origin, f));
        }
    }

    /// A complete frame arrived; `open` says the recording has started.
    fn on_frame(&mut self, sb: &CMSampleBuffer, pts: u64, open: bool) {
        if self.fixed.is_some() {
            return;
        }
        let Some(f) = window_frame(&RawFrameInfo::of(sb), self.size) else {
            return;
        };
        self.current = Some(f);
        if !open {
            return;
        }
        match self.reported {
            Some(r) if same_frame(&r, &f) => {}
            Some(_) => {
                self.reported = Some(f);
                self.pending.push((pts, f));
            }
            // A window whose first frames carried no information.
            None => {
                self.reported = Some(f);
                self.pending.push((pts, f));
            }
        }
    }
}

/// The `SCStreamFrameInfo` values that place a window's content.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RawFrameInfo {
    /// `screenRect`: the window on screen, global points.
    screen: Option<(f64, f64, f64, f64)>,
    /// `contentRect`: where the content sits in the output frame.
    content: Option<(f64, f64, f64, f64)>,
    /// `contentScale`: how much the content was scaled to fit.
    content_scale: Option<f64>,
    /// `scaleFactor`: pixels per point of the display.
    scale_factor: Option<f64>,
}

impl RawFrameInfo {
    fn of(sb: &CMSampleBuffer) -> Self {
        let r =
            |r: screencapturekit::cg::CGRect| (r.origin.x, r.origin.y, r.size.width, r.size.height);
        Self {
            screen: sb.screen_rect().map(r),
            content: sb.content_rect().map(r),
            content_scale: sb.content_scale(),
            scale_factor: sb.scale_factor(),
        }
    }
}

/// The global-point rectangle the whole output frame covers, from a window
/// frame's information. `None` when the information is missing or empty.
fn window_frame(info: &RawFrameInfo, size: (u32, u32)) -> Option<CaptureFrame> {
    // Measured (`examples/record.rs geometry`, 1x and 2x displays):
    // `screenRect` is the window's frame in global points; ScreenCaptureKit
    // scales a window that outgrows the fixed output down to fit, keeping
    // its aspect, top-left aligned: `contentRect` (output points, origin
    // 0,0 in every frame seen) is where it lands and `contentScale` the
    // factor; `scaleFactor` is the display's pixels per point.
    let (sx, sy, sw, sh) = info.screen?;
    let (cx, cy, cw, ch) = info.content?;
    let f = info.scale_factor.filter(|v| *v > 0.0)?;
    let k = info.content_scale.filter(|v| *v > 0.0)?;
    if sw <= 0.0 || sh <= 0.0 || cw <= 0.0 || ch <= 0.0 {
        return None;
    }
    // Output pixels per point of the window.
    let scale = f * k;
    Some(CaptureFrame {
        x: sx - cx * f / scale,
        y: sy - cy * f / scale,
        w: f64::from(size.0) / scale,
        h: f64::from(size.1) / scale,
        scale,
    })
}

impl State {
    fn note_failure(&mut self, e: String) {
        self.failure.get_or_insert(e);
    }

    fn append_video(&mut self, sample: &Sample, t: i64) {
        if self.last_video_t.is_some_and(|last| t <= last) {
            self.stats.out_of_order += 1;
            return;
        }
        let Some(writer) = self.writer.as_ref() else {
            return;
        };
        let Some(retimed) = sample.retimed(t) else {
            self.stats.dropped += 1;
            return;
        };
        match writer.append(Track::Video, &retimed) {
            Append::Ok => {
                self.stats.appended += 1;
                self.last_video_t = Some(t);
            }
            Append::NotReady | Append::NoTrack => self.stats.dropped += 1,
            Append::Failed(e) => {
                self.stats.dropped += 1;
                self.note_failure(e);
            }
        }
    }

    /// Opens the recording: file time zero is `origin`. A frame held from
    /// the countdown is written at zero.
    fn open(&mut self, origin: u64) -> u64 {
        self.timeline.origin_ns = Some(origin);
        self.geom.open(origin);
        if let Some(held) = self.held.take() {
            self.append_video(&held, 0);
            self.held = Some(held);
        }
        origin
    }

    fn on_video(&mut self, sb: &CMSampleBuffer, frame_ns: i64) -> Option<u64> {
        match sb.frame_status() {
            Some(SCFrameStatus::Complete) => {}
            Some(SCFrameStatus::Idle) => {
                self.stats.idle += 1;
                return None;
            }
            _ => return None,
        }
        let sample = Sample::from_sck(sb)?;
        let pts = u64::try_from(sample.pts_ns()?).ok()?;
        self.stats.complete += 1;
        if let Some(prev) = self.last_complete_pts
            && pts.saturating_sub(prev) > u64::try_from(frame_ns * 3 / 2).unwrap_or(u64::MAX)
        {
            self.stats.late += 1;
        }
        self.last_complete_pts = Some(pts);
        if self.done {
            return None;
        }
        let mut first = None;
        if self.timeline.origin_ns.is_none() {
            if pts < self.timeline.start_after_ns {
                // Countdown: keep the latest frame to open with.
                self.geom.on_frame(sb, pts, false);
                self.held = Some(sample);
                return None;
            }
            // The geometry the first frame shows, before it is reported.
            self.geom.on_frame(sb, pts, false);
            let origin = if self.held.is_some() {
                self.timeline.start_after_ns
            } else {
                pts
            };
            first = Some(self.open(origin));
        }
        self.geom.on_frame(sb, pts, true);
        match self.timeline.place(pts) {
            Some(t) => self.append_video(&sample, t),
            None => self.stats.paused_dropped += 1,
        }
        self.held = Some(sample);
        first
    }

    /// Writes one audio buffer (already in the track's format) placed at
    /// file time `t`, filling a gap before it with silence.
    fn write_audio(&mut self, track: Track, sample: &Sample, t: i64, rate: f64) {
        let dur = frames_ns(sample.num_samples(), rate);
        let at = match track {
            Track::System => &mut self.sys,
            _ => &mut self.mic,
        };
        let step = at.clock.step(t, dur);
        let format = at.format.clone();
        match step {
            AudioStep::Drop => self.stats.audio_dropped += 1,
            AudioStep::Append { at } => self.append_audio(track, sample, at),
            AudioStep::FillThenAppend { silence_ns, at } => {
                if let Some(fmt) = format {
                    self.silence(track, &fmt, at - silence_ns, silence_ns, rate);
                }
                self.append_audio(track, sample, at);
            }
        }
    }

    fn silence(&mut self, track: Track, fmt: &Format, from: i64, len_ns: i64, rate: f64) {
        let mut frames = frames_in(len_ns, rate);
        let mut at = from;
        while frames > 0 {
            let n = frames.min(MAX_SILENCE_FRAMES);
            if let Some(s) = fmt.audio_buffer(n, at, None) {
                self.append_audio(track, &s, at);
                self.stats.silence_frames += n as u64;
            }
            at += frames_ns(n, rate);
            frames -= n;
        }
    }

    /// Writes silence on `track` from where it stands up to file time
    /// `until`, and moves its clock there. Used while a track starves (mic
    /// off, a device switching, a source sending nothing) and at the end.
    fn fill_to(&mut self, track: Track, until: i64) {
        if !self.writer.as_ref().is_some_and(|w| w.has(track)) {
            return;
        }
        // Silence before any buffer came is made in ScreenCaptureKit's own
        // system-audio format (48 kHz float, 2 channels, non-interleaved,
        // measured), so the input never sees a format change.
        let (expected, fmt) = match track {
            Track::System => (
                self.sys.clock.expected_ns,
                self.sys
                    .format
                    .clone()
                    .or_else(|| Format::audio(&Asbd::float_planar(48_000.0, 2))),
            ),
            _ => (self.mic.clock.expected_ns, self.mic.format.clone()),
        };
        if until <= expected {
            return;
        }
        let Some(fmt) = fmt else {
            return;
        };
        let rate = fmt.asbd().map_or(48_000.0, |a| a.sample_rate);
        let frames = frames_in(until - expected, rate);
        if frames == 0 {
            return;
        }
        self.silence(track, &fmt, expected, until - expected, rate);
        let end = expected + frames_ns(frames, rate);
        match track {
            Track::System => {
                self.sys.clock.expected_ns = end;
                self.sys.format.get_or_insert(fmt);
            }
            _ => self.mic.clock.expected_ns = end,
        }
    }

    /// Keeps every track moving while nothing arrives, so the writer can
    /// cut fragments: AVAssetWriter holds a fragment back until every input
    /// has data past it (a recording with the mic off had no `moov` at all
    /// after 3 s until this). Video repeats its last frame.
    fn keep_moving(&mut self, now_t: i64) {
        for track in [Track::System, Track::Mic] {
            let expected = match track {
                Track::System => self.sys.clock.expected_ns,
                _ => self.mic.clock.expected_ns,
            };
            if now_t - expected > STARVED_NS {
                self.fill_to(track, now_t - FILL_BEHIND_NS);
            }
        }
        let repeat_at = now_t - FILL_BEHIND_NS;
        if let (Some(last), Some(held)) = (self.last_video_t, self.held.take()) {
            if now_t - last > VIDEO_STILL_NS && repeat_at > last {
                self.append_video(&held, repeat_at);
                self.stats.repeated += 1;
            }
            self.held = Some(held);
        }
    }

    fn append_audio(&mut self, track: Track, sample: &Sample, at: i64) {
        let Some(writer) = self.writer.as_ref() else {
            return;
        };
        let Some(retimed) = sample.retimed(at) else {
            self.stats.audio_dropped += 1;
            return;
        };
        match writer.append(track, &retimed) {
            Append::Ok => {}
            Append::NotReady | Append::NoTrack => self.stats.audio_dropped += 1,
            Append::Failed(e) => self.note_failure(e),
        }
    }

    fn on_system_audio(&mut self, sb: &CMSampleBuffer) {
        if let Ok(db) = showoff_audio::buffer_level_dbfs(sb) {
            self.sys_peak.push_amplitude(10f32.powf(db / 20.0));
        }
        if self.done || self.timeline.origin_ns.is_none() {
            return;
        }
        let Some(sample) = Sample::from_sck(sb) else {
            return;
        };
        let Some(asbd) = sample.asbd() else {
            return;
        };
        let Some(pts) = sample.pts_ns().and_then(|p| u64::try_from(p).ok()) else {
            return;
        };
        let Some(t) = self.timeline.place(pts) else {
            return;
        };
        self.stats.sys_buffers += 1;
        self.sys.written = true;
        if self.sys.format.is_none() {
            self.sys.format = sample.format();
        }
        self.write_audio(Track::System, &sample, t, asbd.sample_rate);
    }

    fn on_mic(&mut self, sb: &CMSampleBuffer) {
        if !self.mic_enabled {
            return;
        }
        let chunk = match self.normalizer.push_sample_buffer(sb) {
            Ok(Some(c)) => c,
            _ => return,
        };
        self.mic_peak
            .push(&chunk.samples[chunk.silence_frames.min(chunk.samples.len())..]);
        if self.done || self.timeline.origin_ns.is_none() {
            return;
        }
        // The normaliser fills holes with leading silence; this crate fills
        // gaps itself (also from the monitor while a track starves), so only
        // the real samples are taken, at their real time.
        let skip = chunk.silence_frames.min(chunk.samples.len());
        let real = &chunk.samples[skip..];
        if real.is_empty() {
            return;
        }
        let Ok(lead) = u64::try_from(frames_ns(skip, f64::from(MIC_RATE))) else {
            return;
        };
        let host = chunk.host_ns.saturating_add(lead);
        let Some(t) = self.timeline.place(host) else {
            return;
        };
        let Some(fmt) = self.mic_format.clone() else {
            return;
        };
        let bytes: Vec<u8> = real.iter().flat_map(|s| s.to_le_bytes()).collect();
        let Ok(host) = i64::try_from(host) else {
            return;
        };
        let Some(sample) = fmt.audio_buffer(real.len(), host, Some(&bytes)) else {
            return;
        };
        self.stats.mic_chunks += 1;
        self.mic.written = true;
        self.write_audio(Track::Mic, &sample, t, f64::from(MIC_RATE));
    }
}

/// A running recording.
pub struct Recording {
    shared: Arc<Shared>,
    stream: Arc<Mutex<StreamHolder>>,
    monitor: Option<JoinHandle<()>>,
    path: PathBuf,
    width_px: u32,
    height_px: u32,
    started_host_ns: u64,
    countdown: Duration,
    mic: MicChoice,
    finished: bool,
}

struct StreamHolder {
    stream: SCStream,
    config: SCStreamConfiguration,
    mic_handler: bool,
    queue: DispatchQueue,
}

impl std::fmt::Debug for Recording {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Recording")
            .field("path", &self.path)
            .field("width_px", &self.width_px)
            .field("height_px", &self.height_px)
            .finish_non_exhaustive()
    }
}

/// What [`Recording::status`] reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingStatus {
    /// Counting down; nothing is recorded yet.
    pub countdown: bool,
    /// Countdown left.
    pub countdown_left: Duration,
    /// Paused.
    pub paused: bool,
    /// Recorded so far, pauses excluded.
    pub elapsed: Duration,
    /// Current microphone choice.
    pub mic: MicChoice,
    /// Markers so far.
    pub markers: Vec<Duration>,
    /// Bytes written so far (for the disk guard).
    pub bytes: u64,
    /// Video frames written.
    pub frames: u64,
}

fn stream_config(
    filter: &StreamFilter,
    fps: u32,
    system_audio: bool,
    mic: &MicChoice,
) -> Result<SCStreamConfiguration, RecordError> {
    let g = geometry(filter);
    let mut cfg = SCStreamConfiguration::new()
        .with_width(g.width)
        .with_height(g.height)
        .with_pixel_format(PixelFormat::YCbCr_420v)
        .with_shows_cursor(false)
        .with_fps(fps)
        .with_queue_depth(8);
    if let Some(r) = g.source_rect {
        cfg.set_source_rect(screencapturekit::cg::CGRect::new(r.x, r.y, r.w, r.h));
    }
    let bad = |e: &dyn std::fmt::Display| RecordError::Stream(e.to_string());
    cfg.set_color_matrix(color_matrix::ITU_R_709_2)
        .map_err(|e| bad(&e))?;
    cfg.set_color_space_name(color_space::SRGB)
        .map_err(|e| bad(&e))?;
    if system_audio {
        cfg.set_captures_audio(true);
        cfg.set_excludes_current_process_audio(true);
    }
    cfg.set_sample_rate(48_000);
    cfg.set_channel_count(2);
    apply_mic(&mut cfg, mic)?;
    Ok(cfg)
}

fn apply_mic(cfg: &mut SCStreamConfiguration, mic: &MicChoice) -> Result<(), RecordError> {
    let bad = |e: &dyn std::fmt::Display| RecordError::Stream(e.to_string());
    match mic {
        MicChoice::Off => {
            cfg.set_captures_microphone(false).map_err(|e| bad(&e))?;
        }
        MicChoice::Default => {
            cfg.set_captures_microphone(true).map_err(|e| bad(&e))?;
            match showoff_audio::default_input_device() {
                Some(uid) => {
                    cfg.set_microphone_capture_device_id(&uid)
                        .map_err(|e| bad(&e))?;
                }
                None => {
                    cfg.clear_microphone_capture_device_id()
                        .map_err(|e| bad(&e))?;
                }
            }
        }
        MicChoice::Device(uid) => {
            cfg.set_captures_microphone(true).map_err(|e| bad(&e))?;
            cfg.set_microphone_capture_device_id(uid)
                .map_err(|e| bad(&e))?;
        }
    }
    Ok(())
}

fn add_handler(
    stream: &mut SCStream,
    shared: &Arc<Shared>,
    live: &Arc<AtomicBool>,
    ty: SCStreamOutputType,
    queue: &DispatchQueue,
) -> Result<(), RecordError> {
    let shared = Arc::clone(shared);
    let live = Arc::clone(live);
    stream
        .add_output_handler_with_queue(
            move |sb: CMSampleBuffer, ty: SCStreamOutputType| {
                if !live.load(Ordering::Acquire) {
                    return;
                }
                let (first, frames) = {
                    let mut st = shared.state.lock();
                    let first = match ty {
                        SCStreamOutputType::Screen => st.on_video(&sb, shared.frame_ns),
                        SCStreamOutputType::Audio => {
                            st.on_system_audio(&sb);
                            None
                        }
                        SCStreamOutputType::Microphone => {
                            st.on_mic(&sb);
                            None
                        }
                    };
                    (first, std::mem::take(&mut st.geom.pending))
                };
                emit(&shared, first, frames);
            },
            ty,
            Some(queue),
        )
        .map(|_| ())
        .map_err(|e| RecordError::Stream(format!("{ty:?} output: {e}")))
}

/// Creates a stream and starts it, bounded by [`START_TIMEOUT`], with one
/// retry on a new stream when the first never answers.
fn start_stream(
    filter: &StreamFilter,
    config: &SCStreamConfiguration,
    shared: &Arc<Shared>,
    system_audio: bool,
    mic_on: bool,
) -> Result<StreamHolder, RecordError> {
    let mut last = RecordError::StartTimeout;
    for _attempt in 0..2 {
        let live = Arc::new(AtomicBool::new(true));
        let err_shared = Arc::clone(shared);
        let err_live = Arc::clone(&live);
        let delegate = StreamCallbacks::new().on_error(move |e| {
            if err_live.load(Ordering::Acquire) {
                err_shared.stream_error.lock().get_or_insert(e.to_string());
            }
        });
        let mut stream = SCStream::new_with_delegate(filter.content_filter(), config, delegate)
            .map_err(|e| RecordError::Stream(e.to_string()))?;
        let queue = DispatchQueue::new("app.fabier.showoff.record", DispatchQoS::UserInteractive);
        add_handler(
            &mut stream,
            shared,
            &live,
            SCStreamOutputType::Screen,
            &queue,
        )?;
        if system_audio {
            add_handler(
                &mut stream,
                shared,
                &live,
                SCStreamOutputType::Audio,
                &queue,
            )?;
        }
        // The mic output can only be added while the configuration
        // captures the mic; otherwise it is added when the mic is turned on.
        let mic_handler = mic_on
            && add_handler(
                &mut stream,
                shared,
                &live,
                SCStreamOutputType::Microphone,
                &queue,
            )
            .is_ok();

        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("showoff-record-start".into())
            .spawn(move || {
                let r = stream.start_capture();
                if let Err(mpsc::SendError((r, stream))) = tx.send((r, stream)) {
                    // Given up on: stop it if it started late, then drop it.
                    if r.is_ok() {
                        let _ = stream.stop_capture();
                    }
                }
            })
            .map_err(|e| RecordError::Stream(e.to_string()))?;
        match rx.recv_timeout(START_TIMEOUT) {
            Ok((Ok(()), stream)) => {
                return Ok(StreamHolder {
                    stream,
                    config: config.clone(),
                    mic_handler,
                    queue,
                });
            }
            Ok((Err(e), _stream)) => {
                live.store(false, Ordering::Release);
                return Err(RecordError::Stream(e.to_string()));
            }
            Err(_) => {
                live.store(false, Ordering::Release);
                // It may have answered just now.
                if let Ok((Ok(()), stream)) = rx.try_recv() {
                    let _ = stream.stop_capture();
                }
                last = RecordError::StartTimeout;
            }
        }
    }
    Err(last)
}

fn start_recording(
    opts: RecordOptions,
    writer: LiveWriter,
    events: Arc<dyn RecordEvents>,
    start_after: Option<u64>,
) -> Result<Recording, (RecordError, PathBuf)> {
    let t_call = host_ns();
    let countdown_ns = u64::try_from(opts.countdown.as_nanos()).unwrap_or(u64::MAX);
    let start_after = start_after.unwrap_or_else(|| t_call.saturating_add(countdown_ns));
    let mic_on = opts.mic != MicChoice::Off;
    let shared = Arc::new(Shared {
        state: Mutex::new(State {
            writer: Some(writer),
            timeline: Timeline::new(start_after),
            held: None,
            last_video_t: None,
            last_complete_pts: None,
            sys: AudioTrack::new(),
            mic: AudioTrack::new(),
            normalizer: MicNormalizer::new(),
            mic_format: Format::audio(&Asbd::float_interleaved(f64::from(MIC_RATE), 1)),
            mic_enabled: mic_on,
            mic_peak: PeakMeter::new(),
            sys_peak: PeakMeter::new(),
            stats: Stats::default(),
            failure: None,
            done: false,
            markers: Vec::new(),
            geom: GeomTrack::new(&opts.filter, geometry(&opts.filter)),
        }),
        events,
        frame_ns: 1_000_000_000 / i64::from(opts.fps.max(1)),
        stop: AtomicBool::new(false),
        stream_error: Mutex::new(None),
    });
    {
        let mut st = shared.state.lock();
        st.mic.format = st.mic_format.clone();
    }
    let path = opts.path.clone();
    let fail = |e: RecordError, shared: &Arc<Shared>| {
        if let Some(w) = shared.state.lock().writer.take() {
            w.cancel();
        }
        (e, path.clone())
    };
    let config = match stream_config(&opts.filter, opts.fps, opts.system_audio, &opts.mic) {
        Ok(c) => c,
        Err(e) => return Err(fail(e, &shared)),
    };
    let holder = match start_stream(&opts.filter, &config, &shared, opts.system_audio, mic_on) {
        Ok(h) => h,
        Err(e) => return Err(fail(e, &shared)),
    };
    let stream = Arc::new(Mutex::new(holder));
    let monitor = {
        let shared = Arc::clone(&shared);
        let stream = Arc::clone(&stream);
        let filter_target = opts.filter.target;
        let window = opts.filter.window;
        let display = opts.filter.display;
        let excludes_own = opts.filter.excludes_own_app;
        let system_audio = opts.system_audio;
        std::thread::Builder::new()
            .name("showoff-record-monitor".into())
            .spawn(move || {
                monitor(
                    &shared,
                    &stream,
                    Watched {
                        target: filter_target,
                        window,
                        display,
                        excludes_own,
                        system_audio,
                    },
                );
            })
            .ok()
    };
    Ok(Recording {
        shared,
        stream,
        monitor,
        path: opts.path,
        width_px: geometry(&opts.filter).width,
        height_px: geometry(&opts.filter).height,
        started_host_ns: t_call,
        countdown: Duration::from_nanos(start_after.saturating_sub(t_call)),
        mic: opts.mic,
        finished: false,
    })
}

struct Watched {
    target: showoff_capture::Target,
    window: Option<u32>,
    display: u32,
    excludes_own: bool,
    system_audio: bool,
}

fn monitor(shared: &Arc<Shared>, stream: &Arc<Mutex<StreamHolder>>, w: Watched) {
    let mut tick = 0u32;
    let mut reported = false;
    let mut exclusion_fixed = w.excludes_own;
    let mut stream_error_seen = false;
    while !shared.stop.load(Ordering::Acquire) {
        std::thread::sleep(TICK);
        tick = tick.wrapping_add(1);
        let now = host_ns();
        // Levels, and opening at the end of the countdown when the screen
        // is still (ScreenCaptureKit sends no new frame for a still screen).
        let (first, levels, failure, frames) = {
            let mut st = shared.state.lock();
            let mut first = None;
            if st.timeline.origin_ns.is_none()
                && !st.done
                && st.held.is_some()
                && now >= st.timeline.start_after_ns
            {
                let origin = st.timeline.start_after_ns;
                first = Some(st.open(origin));
            }
            if !st.done && st.timeline.origin_ns.is_some() && !st.timeline.is_paused() {
                let now_t = i64::try_from(st.timeline.elapsed_at(now)).unwrap_or(0);
                st.keep_moving(now_t);
            }
            let mic = if st.mic_enabled {
                Some(
                    st.mic_peak
                        .take_dbfs()
                        .unwrap_or(showoff_audio::SILENCE_DBFS),
                )
            } else {
                let _ = st.mic_peak.take_dbfs();
                None
            };
            let sys = if w.system_audio {
                Some(
                    st.sys_peak
                        .take_dbfs()
                        .unwrap_or(showoff_audio::SILENCE_DBFS),
                )
            } else {
                None
            };
            let failure = st
                .failure
                .clone()
                .or_else(|| st.writer.as_ref().and_then(LiveWriter::failure));
            let frames = std::mem::take(&mut st.geom.pending);
            (first, (mic, sys), failure, frames)
        };
        emit(shared, first, frames);
        if levels.0.is_some() || levels.1.is_some() {
            shared.events.levels(levels.0, levels.1);
        }
        if reported || !tick.is_multiple_of(CHECK_EVERY) {
            continue;
        }
        // The cause first: ScreenCaptureKit fails the stream ("no capture
        // source") when the window closes or the display goes, often
        // before the window list says so; a stream error is reported as
        // such only once it has stood for a full check cycle.
        let gone = match w.window {
            Some(win) => (!showoff_capture::window_exists(win)).then_some(EndReason::WindowClosed),
            None => {
                (!showoff_capture::display_online(w.display)).then_some(EndReason::DisplayRemoved)
            }
        };
        let stream_error = shared.stream_error.lock().clone();
        let reason = if gone.is_some() {
            gone
        } else if let Some(e) = failure {
            Some(EndReason::WriterFailed(e))
        } else if let Some(e) = stream_error {
            if stream_error_seen {
                Some(EndReason::StreamFailed(e))
            } else {
                stream_error_seen = true;
                None
            }
        } else {
            None
        };
        if let Some(r) = reason {
            reported = true;
            shared.events.ended(r);
            continue;
        }
        // A display filter built while this process had no window cannot
        // exclude windows it opens later: rebuild it once they exist.
        if !exclusion_fixed && showoff_capture::own_windows_exist() {
            exclusion_fixed = true;
            if let Ok(f) = showoff_capture::stream_filter_blocking(&w.target) {
                let _ = stream
                    .lock()
                    .stream
                    .update_content_filter(f.content_filter());
            }
        }
    }
}

impl Recording {
    /// Where the file is being written.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Video size in pixels.
    #[must_use]
    pub const fn size_px(&self) -> (u32, u32) {
        (self.width_px, self.height_px)
    }

    /// Host time of file time zero, once the first frame is written.
    #[must_use]
    pub fn origin_host_ns(&self) -> Option<u64> {
        self.shared.state.lock().timeline.origin_ns
    }

    /// Bytes written so far: the disk guard's input.
    #[must_use]
    pub fn bytes_written(&self) -> u64 {
        std::fs::metadata(&self.path).map_or(0, |m| m.len())
    }

    /// Recorded so far, pauses excluded; zero during the countdown.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        Duration::from_nanos(self.shared.state.lock().timeline.elapsed_at(host_ns()))
    }

    /// The state for `record.state`.
    #[must_use]
    pub fn status(&self) -> RecordingStatus {
        let now = host_ns();
        let (countdown, left, paused, elapsed, markers, frames) = {
            let st = self.shared.state.lock();
            let left = st.timeline.start_after_ns.saturating_sub(now);
            (
                // Only while countdown time is left: with no countdown (or
                // once it ran out) the take is recording even if its first
                // frame has not arrived yet.
                st.timeline.origin_ns.is_none() && left > 0,
                Duration::from_nanos(left),
                st.timeline.is_paused(),
                Duration::from_nanos(st.timeline.elapsed_at(now)),
                st.markers.clone(),
                st.stats.appended,
            )
        };
        RecordingStatus {
            countdown,
            countdown_left: left,
            paused,
            elapsed,
            mic: self.mic.clone(),
            markers,
            bytes: self.bytes_written(),
            frames,
        }
    }

    /// Pauses: samples are dropped until [`Recording::resume`], and later
    /// ones are shifted back so the file has no hole. Returns the elapsed
    /// time.
    ///
    /// # Errors
    /// [`RecordError::NotNow`] during the countdown or when already paused.
    pub fn pause(&self) -> Result<Duration, RecordError> {
        let now = host_ns();
        let mut st = self.shared.state.lock();
        if st.timeline.origin_ns.is_none() {
            return Err(RecordError::NotNow("counting down"));
        }
        if !st.timeline.pause(now) {
            return Err(RecordError::NotNow("already paused"));
        }
        Ok(Duration::from_nanos(st.timeline.elapsed_at(now)))
    }

    /// Resumes after [`Recording::pause`]. Returns the elapsed time.
    ///
    /// # Errors
    /// [`RecordError::NotNow`] when not paused.
    pub fn resume(&self) -> Result<Duration, RecordError> {
        let now = host_ns();
        let mut st = self.shared.state.lock();
        if !st.timeline.resume(now) {
            return Err(RecordError::NotNow("not paused"));
        }
        Ok(Duration::from_nanos(st.timeline.elapsed_at(now)))
    }

    /// Pauses at host time `host_ns` (which may be a little in the past,
    /// e.g. the key event that asked for it). Samples stamped from then on
    /// are dropped until [`Recording::resume_at`]. Samples already written
    /// past `host_ns` stay; later ones that would land on them are dropped,
    /// so the file has no hole either way.
    ///
    /// # Errors
    /// [`RecordError::NotNow`] during the countdown or when already paused.
    pub fn pause_at(&self, host_ns: u64) -> Result<Duration, RecordError> {
        let mut st = self.shared.state.lock();
        if st.timeline.origin_ns.is_none() {
            return Err(RecordError::NotNow("counting down"));
        }
        if !st.timeline.pause(host_ns) {
            return Err(RecordError::NotNow("already paused"));
        }
        Ok(Duration::from_nanos(st.timeline.elapsed_at(host_ns)))
    }

    /// Resumes at host time `host_ns` after [`Recording::pause_at`].
    ///
    /// # Errors
    /// [`RecordError::NotNow`] when not paused.
    pub fn resume_at(&self, host_ns: u64) -> Result<Duration, RecordError> {
        let mut st = self.shared.state.lock();
        if !st.timeline.resume(host_ns) {
            return Err(RecordError::NotNow("not paused"));
        }
        Ok(Duration::from_nanos(st.timeline.elapsed_at(host_ns)))
    }

    /// A show's pause: applied to this source's clock whether or not its
    /// first frame came yet, so all sources share the same pauses.
    pub(crate) fn clock_pause(&self, host_ns: u64) -> bool {
        self.shared.state.lock().timeline.pause(host_ns)
    }

    /// A show's resume (see [`Recording::clock_pause`]).
    pub(crate) fn clock_resume(&self, host_ns: u64) -> bool {
        self.shared.state.lock().timeline.resume(host_ns)
    }

    /// Video frames delivered complete by ScreenCaptureKit, written, and
    /// dropped in our pipeline.
    pub(crate) fn frame_counts(&self) -> (u64, u64, u64) {
        let s = self.shared.state.lock().stats;
        (s.complete, s.appended, s.dropped)
    }

    /// Stops like [`Recording::stop`], with the file ending at host time
    /// `stop_at` (a show stops every source at one time).
    pub(crate) fn stop_at(mut self, stop_at: u64) -> Result<Finished, RecordError> {
        self.finish_at(stop_at)
    }

    /// Drops a marker at the current file time and returns it.
    pub fn marker(&self) -> Duration {
        let now = host_ns();
        let mut st = self.shared.state.lock();
        let at = Duration::from_nanos(st.timeline.elapsed_at(now));
        st.markers.push(at);
        at
    }

    /// Changes the microphone mid-take (`updateConfiguration`, 140 to 410
    /// ms). The mic track continues: the switch's hole becomes silence.
    /// Call it again with [`MicChoice::Default`] when the system default
    /// input changes and the choice is `Default`.
    ///
    /// # Errors
    /// [`RecordError::Stream`] if ScreenCaptureKit refuses.
    pub fn set_mic(&mut self, mic: MicChoice) -> Result<(), RecordError> {
        let on = mic != MicChoice::Off;
        let mut holder = self.stream.lock();
        let mut cfg = holder.config.clone();
        apply_mic(&mut cfg, &mic)?;
        if !on {
            // Stop writing first so nothing half-switched lands in the file.
            self.shared.state.lock().mic_enabled = false;
        }
        holder
            .stream
            .update_configuration(&cfg)
            .map_err(|e| RecordError::Stream(e.to_string()))?;
        holder.config = cfg;
        if on && !holder.mic_handler {
            // The live flag of the stream that started is always true.
            let live = Arc::new(AtomicBool::new(true));
            let queue = holder.queue.clone();
            add_handler(
                &mut holder.stream,
                &self.shared,
                &live,
                SCStreamOutputType::Microphone,
                &queue,
            )?;
            holder.mic_handler = true;
        }
        if on {
            let mut st = self.shared.state.lock();
            if !st.mic_enabled {
                st.normalizer.reset();
                st.mic_enabled = true;
            }
        }
        self.mic = mic;
        Ok(())
    }

    fn stop_stream(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
        let stream = Arc::clone(&self.stream);
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("showoff-record-stop".into())
            .spawn(move || {
                let r = stream.lock().stream.stop_capture();
                let _ = tx.send(r);
            });
        if spawned.is_ok() {
            let _ = rx.recv_timeout(STOP_TIMEOUT);
        }
        if let Some(m) = self.monitor.take() {
            let _ = m.join();
        }
    }

    /// Stops the stream and finishes the file: a plain MP4, safe on disk.
    /// Paused or not, the file ends at the moment of the call.
    ///
    /// # Errors
    /// [`RecordError::Empty`] if nothing was recorded yet (the file is
    /// deleted); [`RecordError::Writer`] if finishing fails (the fragmented
    /// file is left for [`crate::recover`]).
    pub fn stop(mut self) -> Result<Finished, RecordError> {
        self.finish_now()
    }

    fn finish_now(&mut self) -> Result<Finished, RecordError> {
        self.finish_at(host_ns())
    }

    fn finish_at(&mut self, stop_at: u64) -> Result<Finished, RecordError> {
        self.finished = true;
        // Nothing stamped after the stop goes in, even while the stream
        // takes its time to stop.
        self.shared.state.lock().timeline.end_ns = Some(stop_at);
        self.stop_stream();
        let mut st = self.shared.state.lock();
        st.done = true;
        let Some(origin) = st.timeline.origin_ns else {
            if let Some(w) = st.writer.take() {
                w.cancel();
            }
            drop(st);
            let _ = std::fs::remove_file(&self.path);
            return Err(RecordError::Empty);
        };
        let end = i64::try_from(st.timeline.elapsed_at(stop_at)).unwrap_or(i64::MAX);
        // Hold the last picture to the end, so a still screen does not end
        // the video early.
        let frame = self.shared.frame_ns;
        if let (Some(held), Some(last)) = (st.held.take(), st.last_video_t)
            && end - frame > last
        {
            st.append_video(&held, end - frame);
        }
        // Audio tracks end with the video. A track that got nothing (mic off
        // all along, or a source that never sent a buffer) becomes silence,
        // so every input has samples and every track spans the video.
        st.fill_to(Track::System, end);
        st.fill_to(Track::Mic, end);
        let stats = st.stats;
        let tracks = Tracks {
            system_audio: st.sys.written,
            mic: st.mic.written,
        };
        let markers = st.markers.clone();
        let writer = st.writer.take();
        drop(st);
        let writer = writer.ok_or_else(|| RecordError::Writer("no writer".into()))?;
        writer
            .finish(Some(end), FINISH_TIMEOUT)
            .map_err(RecordError::Writer)?;
        let start_latency = origin
            .checked_sub(self.started_host_ns)
            .map(Duration::from_nanos)
            .map(|d| d.saturating_sub(self.countdown));
        Ok(Finished {
            path: self.path.clone(),
            duration: Duration::from_nanos(u64::try_from(end).unwrap_or(0)),
            width_px: self.width_px,
            height_px: self.height_px,
            frames: stats.appended,
            dropped: stats.dropped,
            late: stats.late,
            tracks,
            markers,
            bytes: self.bytes_written(),
            start_latency,
        })
    }

    /// Stops and deletes the file.
    pub fn discard(mut self) {
        self.finished = true;
        self.stop_stream();
        let writer = {
            let mut st = self.shared.state.lock();
            st.done = true;
            st.writer.take()
        };
        if let Some(w) = writer {
            w.cancel();
        }
        let _ = std::fs::remove_file(&self.path);
    }

    /// Counters for measurements: `(complete frames delivered, idle frames,
    /// written, dropped, late, dropped while paused, system audio buffers,
    /// mic chunks, audio buffers dropped, silence frames written, frames
    /// repeated for a still screen)`.
    #[must_use]
    pub fn counters(&self) -> [u64; 11] {
        let s = self.shared.state.lock().stats;
        [
            s.complete,
            s.idle,
            s.appended,
            s.dropped,
            s.late,
            s.paused_dropped,
            s.sys_buffers,
            s.mic_chunks,
            s.audio_dropped,
            s.silence_frames,
            s.repeated,
        ]
    }
}

impl Drop for Recording {
    /// A recording dropped without [`Recording::stop`] or
    /// [`Recording::discard`] is finished, so it is kept.
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.finish_now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(
        screen: (f64, f64, f64, f64),
        content: (f64, f64, f64, f64),
        k: f64,
        f: f64,
    ) -> RawFrameInfo {
        RawFrameInfo {
            screen: Some(screen),
            content: Some(content),
            content_scale: Some(k),
            scale_factor: Some(f),
        }
    }

    /// The values measured with `examples/record.rs geometry --offset
    /// 3500,100` on the 2x display: a 240x160 pt window recorded at
    /// 480x320 px, then resized to 480x200 and 200x300 pt.
    #[test]
    fn window_frames_from_measured_frame_info() {
        let size = (480, 320);
        let f = window_frame(
            &info(
                (3620.0, 220.0, 240.0, 160.0),
                (0.0, 0.0, 240.0, 160.0),
                1.0,
                2.0,
            ),
            size,
        );
        assert_eq!(
            f,
            Some(CaptureFrame {
                x: 3620.0,
                y: 220.0,
                w: 240.0,
                h: 160.0,
                scale: 2.0
            })
        );
        let f = window_frame(
            &info(
                (3800.0, 310.0, 480.0, 200.0),
                (0.0, 0.0, 240.0, 100.0),
                0.5,
                2.0,
            ),
            size,
        );
        assert_eq!(
            f,
            Some(CaptureFrame {
                x: 3800.0,
                y: 310.0,
                w: 480.0,
                h: 320.0,
                scale: 1.0
            })
        );
        let f = window_frame(
            &info(
                (3700.0, 250.0, 200.0, 300.0),
                (0.0, 0.0, 106.666_672, 160.000_008),
                0.533_333_361,
                2.0,
            ),
            size,
        )
        .unwrap();
        // The window's 200 pt width lands on 213.3 of the 480 px.
        assert!(
            ((3700.0 + 200.0 - f.x) * 480.0 / f.w - 213.33).abs() < 0.01,
            "{f:?}"
        );
        assert!((f.h * f.scale - 320.0).abs() < 1e-6);
    }

    #[test]
    fn missing_or_empty_info_gives_nothing() {
        let size = (480, 320);
        let mut i = info((0.0, 0.0, 240.0, 160.0), (0.0, 0.0, 240.0, 160.0), 1.0, 2.0);
        i.content_scale = None;
        assert!(window_frame(&i, size).is_none());
        let i = info((0.0, 0.0, 0.0, 160.0), (0.0, 0.0, 240.0, 160.0), 1.0, 2.0);
        assert!(window_frame(&i, size).is_none());
    }

    #[test]
    fn frames_count_as_the_same_within_a_hundredth_of_a_pixel() {
        let a = CaptureFrame {
            x: 10.0,
            y: 20.0,
            w: 240.0,
            h: 160.0,
            scale: 2.0,
        };
        assert!(same_frame(&a, &CaptureFrame { x: 10.004, ..a }));
        assert!(!same_frame(&a, &CaptureFrame { x: 10.5, ..a }));
        assert!(!same_frame(
            &a,
            &CaptureFrame {
                w: 480.0,
                h: 320.0,
                scale: 1.0,
                ..a
            }
        ));
    }
}
