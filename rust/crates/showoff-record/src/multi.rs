//! Several sources recorded at once for a live show (wave 20261201054417
//! decisions 3 to 5 and 10): one `SCStream` and one writer per source, all
//! on the host clock.
//!
//! - **One clock.** Show time 0 is the end of the countdown (the start call
//!   plus [`ShowOptions::countdown`]); every source keeps samples from then
//!   on. A source that delivered a frame during the countdown opens its file
//!   exactly at show time 0; one that started late opens at its first frame,
//!   and [`ShowRecording::source_offsets_us`] says where that is in show
//!   time.
//! - **Audio once.** Mic and system audio ride on source 0's stream, as two
//!   tracks of its file (M2's path); the other files are video only.
//! - **Pause** applies one host time to every source and to the show's own
//!   clock, so pauses are cut out of every file at the same instant and no
//!   file has a hole.
//! - **A source that fails** (window closed, display gone, stream error)
//!   finishes its own file and input track at once; the others go on.
//! - **Input**: one event tap fans out to one input track per source, each
//!   with that source's own `video_start` and `capture_frame` records
//!   ([`showoff_input::MultiInputRecorder`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use showoff_input::{InputOptions, InputSummary, Mark, MultiInputRecorder};

use crate::session::{Prepared, Recorder, Recording};
use crate::sys::host_ns;
use crate::timeline::Timeline;
use crate::{
    CaptureFrame, Codec, EndReason, Finished, MicChoice, RecordError, RecordEvents, RecordOptions,
    Recovered, StreamFilter, Tuning,
};

/// Most live sources a show records (decision 10). Half of what an M4 Max
/// sustained (six), because it has a second media engine most Macs lack:
/// the limits are set for the average Mac, not the machine measured.
pub const MAX_SOURCES: usize = 3;

/// Frames per second each source of a show is recorded at by default
/// (decision 10, measured in `docs/notes/20261201054417-2.md`).
pub const DEFAULT_SHOW_FPS: u32 = 60;

/// Most pixels per frame, summed over a show's sources, that hold
/// [`DEFAULT_SHOW_FPS`]: three 1080p sources. Measured on an M4 Max: six
/// 1920x1080 windows at 60 fps delivered 56 to 57 fps each, 0 dropped, at
/// most 1.2 % late; a 3840x2160 display plus three 1080p windows, 14.5 Mpx,
/// fell to 50 fps with 5 to 36 % late frames, and held at 30 fps. The
/// baseline is half of that (the M4 Max has a second media engine most Macs
/// lack), so a single 4K source records at 30 fps.
pub const SHOW_PIXELS_AT_60: u64 = 3 * 1920 * 1080;

/// The frame rate to record a show's sources at: `wanted`, or 30 when the
/// sources together are more pixels per frame than [`SHOW_PIXELS_AT_60`]
/// (decision 10's fallback). `sizes` are the sources' pixel sizes
/// ([`PreparedShow::size_px`], or the filters' `width_px` x `height_px`).
#[must_use]
pub fn show_fps_for(sizes: &[(u32, u32)], wanted: u32) -> u32 {
    let total: u64 = sizes
        .iter()
        .map(|&(w, h)| u64::from(w) * u64::from(h))
        .sum();
    if total > SHOW_PIXELS_AT_60 && wanted > 30 {
        30
    } else {
        wanted
    }
}

/// One live source of a show.
#[derive(Debug)]
pub struct SourceOptions {
    /// What to capture, from [`showoff_capture::stream_filter`].
    pub filter: StreamFilter,
    /// The `.mp4` to write (`sources/<n>/recording.mp4`).
    pub path: PathBuf,
    /// The input track to write (`sources/<n>/input.soit`), when
    /// [`ShowOptions::input`] is set.
    pub input_path: Option<PathBuf>,
}

/// The show's audio, recorded on source 0's stream.
#[derive(Debug, Clone, Default)]
pub struct AudioOptions {
    /// Record system audio (this process's own sound excluded).
    pub system_audio: bool,
    /// Record the microphone.
    pub mic: MicChoice,
}

/// What a show records.
#[derive(Debug)]
pub struct ShowOptions {
    /// The live sources, 1 to [`MAX_SOURCES`]. The audio rides on the
    /// first, so put the one least likely to vanish first (a display rather
    /// than a window): when the audio source ends, the audio ends with it.
    pub sources: Vec<SourceOptions>,
    /// Mic and system audio, on `sources[0]`.
    pub audio: AudioOptions,
    /// Video codec for every source.
    pub codec: Codec,
    /// Frames per second asked of every source.
    pub fps: u32,
    /// The streams start at once and keep samples from the end of this, so
    /// every source is already running at show time 0. Zero for none.
    pub countdown: Duration,
    /// Input tracks (one per source, at each `input_path`); `None` for none.
    /// The tap is created only when clicks or keys are wanted and Input
    /// Monitoring is already granted; otherwise the cursor alone is polled.
    pub input: Option<InputOptions>,
}

/// Receives what happens during a show. Called from capture threads: keep
/// it short. Every method has an empty default.
pub trait ShowEvents: Send + Sync + 'static {
    /// Source `source` wrote its first frame: `host_ns` is its file time 0.
    fn source_started(&self, source: usize, host_ns: u64) {
        let _ = (source, host_ns);
    }
    /// What part of the screen source `source` shows from `host_ns` on.
    /// Already written to its input track when there is one.
    fn capture_frame(&self, source: usize, host_ns: u64, frame: CaptureFrame) {
        let _ = (source, host_ns, frame);
    }
    /// Peak levels of source 0's mic and system audio, about 15 times a
    /// second (`None` for one that is off).
    fn levels(&self, mic_dbfs: Option<f32>, system_dbfs: Option<f32>) {
        let _ = (mic_dbfs, system_dbfs);
    }
    /// Source `source` ended on its own and its file is already finished;
    /// the other sources go on.
    fn source_ended(&self, source: usize, reason: EndReason) {
        let _ = (source, reason);
    }
}

/// Events that go nowhere.
impl ShowEvents for crate::NoEvents {}

/// Entry point.
#[derive(Debug, Clone, Copy)]
pub struct MultiRecorder;

impl MultiRecorder {
    /// Creates every source's writer (file, encoder session) so that
    /// [`PreparedShow::start`] only has to start the streams.
    ///
    /// # Errors
    /// [`RecordError::InvalidOptions`] for no source, more than
    /// [`MAX_SOURCES`], or a source's bad options; [`RecordError::Writer`]
    /// if an encoder session cannot be created. Writers already created are
    /// cancelled and their files deleted.
    pub fn prepare(opts: ShowOptions) -> Result<PreparedShow, RecordError> {
        Self::prepare_tuned(opts, Tuning::default())
    }

    /// [`MultiRecorder::prepare`] with encoder settings other than the
    /// defaults (for measurements).
    ///
    /// # Errors
    /// As [`MultiRecorder::prepare`].
    pub fn prepare_tuned(opts: ShowOptions, tuning: Tuning) -> Result<PreparedShow, RecordError> {
        let n = opts.sources.len();
        if n == 0 {
            return Err(RecordError::InvalidOptions(
                "a show needs a live source".into(),
            ));
        }
        if n > MAX_SOURCES {
            return Err(RecordError::InvalidOptions(format!(
                "too many sources: {n} (at most {MAX_SOURCES})"
            )));
        }
        if opts.input.is_some() && opts.sources.iter().any(|s| s.input_path.is_none()) {
            return Err(RecordError::InvalidOptions(
                "input tracks asked for but a source has no input_path".into(),
            ));
        }
        let mut prepared = Vec::with_capacity(n);
        let mut input_paths = Vec::with_capacity(n);
        for (i, s) in opts.sources.into_iter().enumerate() {
            if let Some(p) = &s.input_path {
                input_paths.push(p.clone());
            }
            let audio = i == 0;
            let ro = RecordOptions {
                filter: s.filter,
                codec: opts.codec,
                fps: opts.fps,
                system_audio: audio && opts.audio.system_audio,
                mic: if audio {
                    opts.audio.mic.clone()
                } else {
                    MicChoice::Off
                },
                path: s.path,
                countdown: Duration::ZERO,
            };
            // On error the ones already made are dropped: cancelled and
            // deleted.
            prepared.push(Recorder::prepare_with(ro, tuning, audio)?);
        }
        Ok(PreparedShow {
            prepared,
            input_paths,
            input: opts.input,
            countdown: opts.countdown,
            fps: opts.fps,
            system_audio: opts.audio.system_audio,
            mic: opts.audio.mic,
        })
    }
}

/// Every source's writer, ready; nothing is captured yet. Dropping it
/// deletes the files.
#[derive(Debug)]
pub struct PreparedShow {
    prepared: Vec<Prepared>,
    input_paths: Vec<PathBuf>,
    input: Option<InputOptions>,
    countdown: Duration,
    fps: u32,
    system_audio: bool,
    mic: MicChoice,
}

/// A show that could not start: which source failed, and why. Every
/// stream already started was stopped and every file deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShowStartError {
    /// Index of the source that failed (in [`ShowOptions::sources`]);
    /// `usize::MAX` for a failure of the show itself (the input tracks).
    pub source: usize,
    /// What went wrong.
    pub error: RecordError,
}

impl std::fmt::Display for ShowStartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "source {}: {}", self.source, self.error)
    }
}

// Written out rather than derived: `thiserror` would take a field named
// `source` for the error's cause.
impl std::error::Error for ShowStartError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

impl PreparedShow {
    /// Number of sources.
    #[must_use]
    pub fn len(&self) -> usize {
        self.prepared.len()
    }

    /// Always false: a show has at least one source.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.prepared.is_empty()
    }

    /// Where source `index` is being written.
    #[must_use]
    pub fn path(&self, index: usize) -> Option<&Path> {
        self.prepared.get(index).and_then(Prepared::path)
    }

    /// The size source `index` is recorded at, in pixels (even).
    #[must_use]
    pub fn size_px(&self, index: usize) -> Option<(u32, u32)> {
        let f = self.prepared.get(index)?.filter()?;
        Some((f.width_px & !1, f.height_px & !1))
    }

    /// Moves source `index`'s file before start (same volume), as
    /// [`Prepared::relocate`].
    ///
    /// # Errors
    /// [`RecordError::InvalidOptions`] for a bad index, [`RecordError::Io`]
    /// if the rename fails.
    pub fn relocate(&mut self, index: usize, path: &Path) -> Result<(), RecordError> {
        self.prepared
            .get_mut(index)
            .ok_or_else(|| RecordError::InvalidOptions(format!("no source {index}")))?
            .relocate(path)
    }

    /// Starts the input tracks, then every stream at once (in parallel).
    /// The countdown starts now; show time 0 is its end.
    ///
    /// # Errors
    /// [`ShowStartError`] naming the first source that failed to start
    /// (`StartTimeout` or `Stream`); the others are stopped and every file
    /// is deleted.
    pub fn start(self, events: impl ShowEvents) -> Result<ShowRecording, ShowStartError> {
        let t_call = host_ns();
        let countdown_ns = u64::try_from(self.countdown.as_nanos()).unwrap_or(u64::MAX);
        let origin = t_call.saturating_add(countdown_ns);
        let n = self.prepared.len();
        let input = match self.input {
            Some(options) => {
                let started = if options.clicks || options.keys {
                    MultiInputRecorder::start(&self.input_paths, options)
                } else {
                    MultiInputRecorder::start_without_tap(&self.input_paths, options)
                };
                Some(started.map_err(|e| ShowStartError {
                    source: usize::MAX,
                    error: RecordError::Io(format!("input tracks: {e}")),
                })?)
            }
            None => None,
        };
        let (tx, rx) = mpsc::channel::<(usize, EndReason)>();
        let shared = Arc::new(ShowShared {
            events: Box::new(events),
            input: Mutex::new(input),
            clock: Mutex::new(Timeline::new(origin)),
            ended_tx: Mutex::new(Some(tx)),
        });
        {
            // Show time 0 is fixed: the clock's origin is known now.
            shared.clock.lock().origin_ns = Some(origin);
        }

        // Start every stream in parallel; each `startCapture` takes 45 to
        // 250 ms (up to 6 s with the retry).
        let results: Vec<Result<Recording, RecordError>> = std::thread::scope(|scope| {
            let handles: Vec<_> = self
                .prepared
                .into_iter()
                .enumerate()
                .map(|(i, p)| {
                    let ev: Arc<dyn RecordEvents> = Arc::new(SourceEvents {
                        index: i,
                        show: Arc::clone(&shared),
                    });
                    scope.spawn(move || p.start_after(ev, origin))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(RecordError::Stream("start panicked".into())))
                })
                .collect()
        });
        if let Some((i, e)) = results
            .iter()
            .enumerate()
            .find_map(|(i, r)| r.as_ref().err().map(|e| (i, e.clone())))
        {
            for r in results.into_iter().flatten() {
                r.discard();
            }
            if let Some(input) = shared.input.lock().take() {
                let _ = input.stop();
            }
            for p in &self.input_paths {
                let _ = std::fs::remove_file(p);
            }
            return Err(ShowStartError {
                source: i,
                error: e,
            });
        }
        let slots: Vec<Slot> = results
            .into_iter()
            .flatten()
            .map(|r| Slot {
                size: r.size_px(),
                path: r.path().to_path_buf(),
                state: SlotState::Running(r),
                origin: None,
                ended: None,
                fps: FpsMeter::default(),
            })
            .collect();
        debug_assert_eq!(slots.len(), n);
        let slots = Arc::new(Mutex::new(slots));
        let quit = Arc::new(AtomicBool::new(false));
        let supervisor = {
            let slots = Arc::clone(&slots);
            let shared = Arc::clone(&shared);
            let quit = Arc::clone(&quit);
            std::thread::Builder::new()
                .name("showoff-show-supervisor".into())
                .spawn(move || supervise(&rx, &slots, &shared, &quit))
                .ok()
        };
        Ok(ShowRecording {
            shared,
            slots,
            supervisor,
            quit,
            origin,
            fps: self.fps,
            system_audio: self.system_audio,
            mic: Mutex::new(self.mic),
            input_paths: self.input_paths,
            done: false,
        })
    }
}

/// State every source's events and the show share.
struct ShowShared {
    events: Box<dyn ShowEvents>,
    input: Mutex<Option<MultiInputRecorder>>,
    /// The show's clock: origin = show time 0, the show's pauses.
    clock: Mutex<Timeline>,
    /// Sources that ended on their own go to the supervisor.
    ended_tx: Mutex<Option<mpsc::Sender<(usize, EndReason)>>>,
}

/// One source's [`RecordEvents`]: routes to the input track and the show.
struct SourceEvents {
    index: usize,
    show: Arc<ShowShared>,
}

impl RecordEvents for SourceEvents {
    fn first_video_frame(&self, host_ns: u64) {
        if let Some(input) = self.show.input.lock().as_ref() {
            input.video_start(self.index, host_ns);
        }
        self.show.events.source_started(self.index, host_ns);
    }

    fn levels(&self, mic_dbfs: Option<f32>, system_dbfs: Option<f32>) {
        if self.index == 0 {
            self.show.events.levels(mic_dbfs, system_dbfs);
        }
    }

    fn capture_frame(&self, host_ns: u64, frame: CaptureFrame) {
        if let Some(input) = self.show.input.lock().as_ref() {
            input.capture_frame(self.index, host_ns, frame);
        }
        self.show.events.capture_frame(self.index, host_ns, frame);
    }

    fn ended(&self, reason: EndReason) {
        if let Some(tx) = self.show.ended_tx.lock().as_ref() {
            let _ = tx.send((self.index, reason));
        }
    }
}

enum SlotState {
    Running(Recording),
    /// Being finished by the supervisor.
    Ending,
    Done(Result<Finished, RecordError>, Option<InputSummary>),
}

struct Slot {
    state: SlotState,
    /// File time 0 in host time, kept once the recording is gone.
    origin: Option<u64>,
    ended: Option<EndReason>,
    size: (u32, u32),
    path: PathBuf,
    fps: FpsMeter,
}

impl Slot {
    fn origin(&self) -> Option<u64> {
        match &self.state {
            SlotState::Running(r) => r.origin_host_ns(),
            _ => self.origin,
        }
    }
}

/// Delivered frames per second, over the time between two status calls
/// (at least half a second).
#[derive(Default)]
struct FpsMeter {
    last: Option<(Instant, u64)>,
    fps: f32,
}

impl FpsMeter {
    fn update(&mut self, delivered: u64) -> f32 {
        let now = Instant::now();
        match self.last {
            None => self.last = Some((now, delivered)),
            Some((t, d)) => {
                let dt = now.duration_since(t).as_secs_f64();
                if dt >= 0.5 {
                    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                    let fps = (delivered.saturating_sub(d) as f64 / dt) as f32;
                    self.fps = fps;
                    self.last = Some((now, delivered));
                }
            }
        }
        self.fps
    }
}

/// Finishes sources that ended on their own, one at a time, while the
/// others go on.
fn supervise(
    rx: &mpsc::Receiver<(usize, EndReason)>,
    slots: &Mutex<Vec<Slot>>,
    shared: &ShowShared,
    quit: &AtomicBool,
) {
    loop {
        let (index, reason) = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(v) => v,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if quit.load(Ordering::Acquire) {
                    return;
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        let rec = {
            let mut slots = slots.lock();
            let Some(slot) = slots.get_mut(index) else {
                continue;
            };
            match std::mem::replace(&mut slot.state, SlotState::Ending) {
                SlotState::Running(r) => {
                    slot.origin = r.origin_host_ns();
                    slot.ended = Some(reason.clone());
                    r
                }
                other => {
                    slot.state = other;
                    continue;
                }
            }
        };
        let result = rec.stop();
        let input = shared
            .input
            .lock()
            .as_mut()
            .and_then(|i| i.close(index).ok());
        if let Some(slot) = slots.lock().get_mut(index) {
            slot.state = SlotState::Done(result, input);
        }
        shared.events.source_ended(index, reason);
    }
}

/// A running show.
pub struct ShowRecording {
    shared: Arc<ShowShared>,
    slots: Arc<Mutex<Vec<Slot>>>,
    supervisor: Option<JoinHandle<()>>,
    quit: Arc<AtomicBool>,
    origin: u64,
    fps: u32,
    system_audio: bool,
    mic: Mutex<MicChoice>,
    input_paths: Vec<PathBuf>,
    done: bool,
}

impl std::fmt::Debug for ShowRecording {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShowRecording")
            .field("origin", &self.origin)
            .field("fps", &self.fps)
            .field("sources", &self.slots.lock().len())
            .finish_non_exhaustive()
    }
}

/// One source in [`ShowRecording::status`].
#[derive(Debug, Clone, PartialEq)]
pub struct SourceStatus {
    /// Index in [`ShowOptions::sources`].
    pub index: usize,
    /// Frames per second ScreenCaptureKit delivered complete, measured
    /// between status calls (a still screen delivers none: 0 is not a
    /// fault by itself).
    pub fps: f32,
    /// Video frames written (including repeats of a still screen).
    pub frames: u64,
    /// Frames lost in our pipeline (writer not ready, or refused).
    pub dropped: u64,
    /// Still recording.
    pub ok: bool,
    /// Why it ended on its own, if it did.
    pub ended: Option<EndReason>,
    /// Bytes written so far.
    pub bytes: u64,
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// Show time of its file time 0 (`None` before its first frame).
    pub offset_us: Option<i64>,
}

/// What [`ShowRecording::status`] reports.
#[derive(Debug, Clone, PartialEq)]
pub struct ShowStatus {
    /// Countdown left (zero once live).
    pub countdown_left: Duration,
    /// Paused.
    pub paused: bool,
    /// Show time so far, pauses excluded.
    pub elapsed: Duration,
    /// Every source, in order.
    pub sources: Vec<SourceStatus>,
}

/// One finished source.
#[derive(Debug, Clone)]
pub struct SourceFinished {
    /// Index in [`ShowOptions::sources`].
    pub index: usize,
    /// The file, or why there is none ([`RecordError::Empty`]: no frame
    /// ever came).
    pub result: Result<Finished, RecordError>,
    /// Show time of its file time 0: the media's `show_offset_us`.
    pub offset_us: Option<i64>,
    /// Why it ended before the show did, if it did.
    pub ended: Option<EndReason>,
    /// Its input track, when there is one.
    pub input: Option<InputSummary>,
}

/// A finished show.
#[derive(Debug, Clone)]
pub struct ShowFinished {
    /// Show length (from show time 0 to the stop, pauses excluded).
    pub duration: Duration,
    /// Host time of show time 0.
    pub origin_host_ns: u64,
    /// The pauses, host time `[from, to)`.
    pub pauses: Vec<(u64, u64)>,
    /// Every source, in order.
    pub sources: Vec<SourceFinished>,
}

/// Show time (µs) of `host_ns` on a clock with show time 0 at
/// `origin_host_ns` and these pauses (host time `[from, to)`, in order):
/// pauses taken out, frozen inside a pause, 0 before the origin. For
/// rebuilding a crashed show from its log.
#[must_use]
pub fn show_time_us(origin_host_ns: u64, pauses: &[(u64, u64)], host_ns: u64) -> i64 {
    let mut t = Timeline::new(origin_host_ns);
    t.origin_ns = Some(origin_host_ns);
    for &(from, to) in pauses {
        t.pause(from);
        t.resume(to);
    }
    i64::try_from(t.elapsed_at(host_ns) / 1000).unwrap_or(i64::MAX)
}

fn us(ns: u64) -> i64 {
    i64::try_from(ns / 1000).unwrap_or(i64::MAX)
}

impl ShowRecording {
    /// Host time of show time 0 (the end of the countdown).
    #[must_use]
    pub const fn origin_host_ns(&self) -> u64 {
        self.origin
    }

    /// Show time of `host_ns` in µs: pauses taken out, frozen while paused,
    /// 0 before show time 0.
    #[must_use]
    pub fn show_time_us(&self, host_ns: u64) -> i64 {
        us(self.shared.clock.lock().elapsed_at(host_ns))
    }

    /// Show time so far.
    #[must_use]
    pub fn elapsed(&self) -> Duration {
        Duration::from_nanos(self.shared.clock.lock().elapsed_at(host_ns()))
    }

    /// Paused now.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.shared.clock.lock().is_paused()
    }

    /// The show time of each source's file time 0 (its first frame), in
    /// µs; `None` for a source with no frame yet. 0 for every source that
    /// was running at the end of the countdown.
    #[must_use]
    pub fn source_offsets_us(&self) -> Vec<Option<i64>> {
        let origins: Vec<Option<u64>> = self.slots.lock().iter().map(Slot::origin).collect();
        let clock = self.shared.clock.lock();
        origins
            .into_iter()
            .map(|o| o.map(|o| us(clock.elapsed_at(o))))
            .collect()
    }

    /// Pauses every source and the show's clock at host time `host_ns` (a
    /// key event's time; a time before show time 0 or before the last
    /// resume is moved up to it). Returns the host time used.
    ///
    /// # Errors
    /// [`RecordError::NotNow`] during the countdown or when already paused.
    pub fn pause_at(&self, host_ns: u64) -> Result<u64, RecordError> {
        let now = crate::sys::host_ns();
        let at = {
            let mut clock = self.shared.clock.lock();
            if now < self.origin {
                return Err(RecordError::NotNow("counting down"));
            }
            if clock.is_paused() {
                return Err(RecordError::NotNow("already paused"));
            }
            let last_resume = clock.pauses().last().map_or(0, |p| p.1);
            let at = host_ns.max(self.origin).max(last_resume);
            clock.pause(at);
            at
        };
        for slot in self.slots.lock().iter() {
            if let SlotState::Running(r) = &slot.state {
                r.clock_pause(at);
            }
        }
        if let Some(input) = self.shared.input.lock().as_ref() {
            input.mark_at(Mark::Pause, at);
        }
        Ok(at)
    }

    /// Resumes every source and the clock at host time `host_ns` (moved up
    /// to the pause's start if earlier). Returns the host time used.
    ///
    /// # Errors
    /// [`RecordError::NotNow`] when not paused.
    pub fn resume_at(&self, host_ns: u64) -> Result<u64, RecordError> {
        let at = {
            let mut clock = self.shared.clock.lock();
            let Some(from) = clock.paused_since() else {
                return Err(RecordError::NotNow("not paused"));
            };
            let at = host_ns.max(from);
            clock.resume(at);
            at
        };
        for slot in self.slots.lock().iter() {
            if let SlotState::Running(r) = &slot.state {
                r.clock_resume(at);
            }
        }
        if let Some(input) = self.shared.input.lock().as_ref() {
            input.mark_at(Mark::Resume, at);
        }
        Ok(at)
    }

    /// Writes a marker on every input track now and returns its show time.
    pub fn marker(&self, label: Option<String>) -> Duration {
        let now = crate::sys::host_ns();
        if let Some(input) = self.shared.input.lock().as_ref() {
            input.mark_at(Mark::Marker(label), now);
        }
        Duration::from_nanos(self.shared.clock.lock().elapsed_at(now))
    }

    /// Changes the microphone (on source 0) mid-show, as
    /// [`Recording::set_mic`].
    ///
    /// # Errors
    /// [`RecordError::NotNow`] when source 0 has ended;
    /// [`RecordError::Stream`] if ScreenCaptureKit refuses.
    pub fn set_mic(&self, mic: MicChoice) -> Result<(), RecordError> {
        let mut slots = self.slots.lock();
        let Some(Slot {
            state: SlotState::Running(r),
            ..
        }) = slots.get_mut(0)
        else {
            return Err(RecordError::NotNow("the audio source has ended"));
        };
        r.set_mic(mic.clone())?;
        *self.mic.lock() = mic;
        Ok(())
    }

    /// The microphone choice now.
    #[must_use]
    pub fn mic(&self) -> MicChoice {
        self.mic.lock().clone()
    }

    /// Whether source 0 records system audio.
    #[must_use]
    pub const fn system_audio(&self) -> bool {
        self.system_audio
    }

    /// The state for `show.state`: the clock and every source.
    #[must_use]
    pub fn status(&self) -> ShowStatus {
        let now = crate::sys::host_ns();
        let (paused, elapsed_ns) = {
            let c = self.shared.clock.lock();
            (c.is_paused(), c.elapsed_at(now))
        };
        let mut slots = self.slots.lock();
        let mut sources = Vec::with_capacity(slots.len());
        for (index, slot) in slots.iter_mut().enumerate() {
            let (delivered, frames, dropped, ok, bytes) = match &slot.state {
                SlotState::Running(r) => {
                    let (c, a, d) = r.frame_counts();
                    (c, a, d, true, r.bytes_written())
                }
                SlotState::Ending => (0, 0, 0, false, file_len(&slot.path)),
                SlotState::Done(res, _) => {
                    let (f, d) = res.as_ref().map_or((0, 0), |f| (f.frames, f.dropped));
                    (0, f, d, false, file_len(&slot.path))
                }
            };
            let fps = if ok { slot.fps.update(delivered) } else { 0.0 };
            sources.push(SourceStatus {
                index,
                fps,
                frames,
                dropped,
                ok,
                ended: slot.ended.clone(),
                bytes,
                width_px: slot.size.0,
                height_px: slot.size.1,
                // Filled below, under the clock's lock.
                offset_us: None,
            });
        }
        let origins: Vec<Option<u64>> = slots.iter().map(Slot::origin).collect();
        drop(slots);
        {
            let c = self.shared.clock.lock();
            for (s, o) in sources.iter_mut().zip(origins) {
                s.offset_us = o.map(|o| us(c.elapsed_at(o)));
            }
        }
        ShowStatus {
            countdown_left: Duration::from_nanos(self.origin.saturating_sub(now)),
            paused,
            elapsed: Duration::from_nanos(elapsed_ns),
            sources,
        }
    }

    fn quit_supervisor(&mut self) {
        // No new endings are reported; the supervisor finishes the one it
        // may be on, then quits.
        self.shared.ended_tx.lock().take();
        self.quit.store(true, Ordering::Release);
        if let Some(s) = self.supervisor.take() {
            let _ = s.join();
        }
    }

    /// Stops every source at one host time (in parallel) and finishes every
    /// file and input track. Sources that ended earlier keep their result.
    ///
    /// # Errors
    /// [`RecordError::Empty`] when stopped during the countdown (nothing
    /// was recorded; every file is deleted). Per-source failures are in
    /// [`SourceFinished::result`].
    pub fn stop(mut self) -> Result<ShowFinished, RecordError> {
        self.done = true;
        let stop_at = crate::sys::host_ns();
        if stop_at < self.origin {
            self.discard_all();
            return Err(RecordError::Empty);
        }
        self.quit_supervisor();
        let running: Vec<(usize, Recording)> = {
            let mut slots = self.slots.lock();
            slots
                .iter_mut()
                .enumerate()
                .filter_map(
                    |(i, s)| match std::mem::replace(&mut s.state, SlotState::Ending) {
                        SlotState::Running(r) => {
                            s.origin = r.origin_host_ns();
                            Some((i, r))
                        }
                        other => {
                            s.state = other;
                            None
                        }
                    },
                )
                .collect()
        };
        let results: Vec<(usize, Result<Finished, RecordError>)> = std::thread::scope(|scope| {
            let handles: Vec<_> = running
                .into_iter()
                .map(|(i, r)| (i, scope.spawn(move || r.stop_at(stop_at))))
                .collect();
            handles
                .into_iter()
                .map(|(i, h)| {
                    (
                        i,
                        h.join()
                            .unwrap_or_else(|_| Err(RecordError::Writer("stop panicked".into()))),
                    )
                })
                .collect()
        });
        let (duration_ns, pauses) = {
            let mut c = self.shared.clock.lock();
            if c.is_paused() {
                // The show ends inside the pause: close it there.
                c.resume(stop_at);
            }
            (c.elapsed_at(stop_at), c.pauses().to_vec())
        };
        let inputs: Vec<Option<InputSummary>> = match self.shared.input.lock().take() {
            Some(mut input) => {
                let mut v = vec![None; input.len()];
                for (i, slot) in v.iter_mut().enumerate() {
                    *slot = input.close(i).ok();
                }
                let _ = input.stop();
                v
            }
            None => Vec::new(),
        };
        let mut slots = self.slots.lock();
        for (i, r) in results {
            if let Some(s) = slots.get_mut(i) {
                s.state = SlotState::Done(r, None);
            }
        }
        let clock = self.shared.clock.lock();
        let sources = slots
            .iter_mut()
            .enumerate()
            .map(|(index, s)| {
                let (result, early_input) = match std::mem::replace(&mut s.state, SlotState::Ending)
                {
                    SlotState::Done(r, inp) => (r, inp),
                    _ => (Err(RecordError::Empty), None),
                };
                SourceFinished {
                    index,
                    result,
                    offset_us: s.origin.map(|o| us(clock.elapsed_at(o))),
                    ended: s.ended.clone(),
                    input: early_input.or_else(|| inputs.get(index).cloned().flatten()),
                }
            })
            .collect();
        Ok(ShowFinished {
            duration: Duration::from_nanos(duration_ns),
            origin_host_ns: self.origin,
            pauses,
            sources,
        })
    }

    fn discard_all(&mut self) {
        self.quit_supervisor();
        let running: Vec<Recording> = {
            let mut slots = self.slots.lock();
            slots
                .iter_mut()
                .filter_map(
                    |s| match std::mem::replace(&mut s.state, SlotState::Ending) {
                        SlotState::Running(r) => Some(r),
                        SlotState::Done(Ok(f), _) => {
                            let _ = std::fs::remove_file(&f.path);
                            None
                        }
                        _ => None,
                    },
                )
                .collect()
        };
        std::thread::scope(|scope| {
            for r in running {
                scope.spawn(move || r.discard());
            }
        });
        for s in self.slots.lock().iter() {
            let _ = std::fs::remove_file(&s.path);
        }
        if let Some(input) = self.shared.input.lock().take() {
            let _ = input.stop();
        }
        for p in &self.input_paths {
            let _ = std::fs::remove_file(p);
        }
    }

    /// Stops every source and deletes every file and input track.
    pub fn discard(mut self) {
        self.done = true;
        self.discard_all();
    }
}

impl Drop for ShowRecording {
    /// A show dropped without [`ShowRecording::stop`] or
    /// [`ShowRecording::discard`] is stopped, so its files are kept.
    fn drop(&mut self) {
        if !self.done {
            self.done = true;
            self.quit_supervisor();
            let running: Vec<Recording> = self
                .slots
                .lock()
                .iter_mut()
                .filter_map(
                    |s| match std::mem::replace(&mut s.state, SlotState::Ending) {
                        SlotState::Running(r) => Some(r),
                        _ => None,
                    },
                )
                .collect();
            let stop_at = crate::sys::host_ns();
            std::thread::scope(|scope| {
                for r in running {
                    scope.spawn(move || r.stop_at(stop_at));
                }
            });
            if let Some(input) = self.shared.input.lock().take() {
                let _ = input.stop();
            }
        }
    }
}

fn file_len(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len())
}

/// What [`recover_dir`] found in one source's directory.
#[derive(Debug, Clone)]
pub struct RecoveredSource {
    /// The video, as [`crate::recover`] left it.
    pub video: Recovered,
    /// Bytes cut off the input track by `showoff_input::repair`; `None`
    /// when there is no (readable) input track.
    pub input_cut: Option<u64>,
    /// The source's file time 0 in host time, from its input track's
    /// `video_start` record: with the show's origin and pauses (from
    /// `show.log`), [`show_time_us`] gives its `show_offset_us`.
    pub first_frame_host_ns: Option<u64>,
}

/// File names inside a source's directory (`sources/<n>/`).
pub const SOURCE_VIDEO_FILE: &str = "recording.mp4";
/// The input track inside a source's directory.
pub const SOURCE_INPUT_FILE: &str = "input.soit";

/// Recovers one source of a crashed show (`sources/<n>/`): the video as
/// M2's [`crate::recover`] does, the input track trimmed to its last whole
/// record, and the source's first-frame host time read back from it.
///
/// # Errors
/// As [`crate::recover`] for the video.
pub fn recover_dir(dir: &Path) -> Result<RecoveredSource, RecordError> {
    let video = crate::recover(&dir.join(SOURCE_VIDEO_FILE))?;
    let input = dir.join(SOURCE_INPUT_FILE);
    let input_cut = showoff_input::repair(&input).ok();
    let first_frame_host_ns = input_cut
        .and_then(|_| showoff_input::read(&input).ok())
        .and_then(|t| t.video_start());
    Ok(RecoveredSource {
        video,
        input_cut,
        first_frame_host_ns,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: u64 = 1_000_000;

    #[test]
    fn show_time_takes_pauses_out() {
        let pauses = [(2000 * MS, 3000 * MS), (5000 * MS, 5500 * MS)];
        assert_eq!(show_time_us(1000 * MS, &pauses, 500 * MS), 0);
        assert_eq!(show_time_us(1000 * MS, &pauses, 1500 * MS), 500_000);
        assert_eq!(show_time_us(1000 * MS, &pauses, 2500 * MS), 1_000_000);
        assert_eq!(show_time_us(1000 * MS, &pauses, 4000 * MS), 2_000_000);
        assert_eq!(show_time_us(1000 * MS, &pauses, 6000 * MS), 3_500_000);
    }

    #[test]
    fn fps_meter_waits_half_a_second() {
        let mut m = FpsMeter::default();
        assert!((m.update(0)).abs() < f32::EPSILON);
        assert!((m.update(100)).abs() < f32::EPSILON);
        m.last = Some((Instant::now() - Duration::from_secs(1), 0));
        let fps = m.update(60);
        assert!((fps - 60.0).abs() < 2.0, "{fps}");
    }

    #[test]
    fn fps_falls_to_30_past_three_1080p_sources() {
        let hd = (1920, 1080);
        assert_eq!(show_fps_for(&[hd; 3], 60), 60);
        assert_eq!(show_fps_for(&[hd; 4], 60), 30);
        assert_eq!(show_fps_for(&[(3840, 2160), hd, hd], 60), 30);
        assert_eq!(show_fps_for(&[(3840, 2160), hd, hd], 24), 24);
        assert_eq!(show_fps_for(&[(3840, 2160)], 60), 30);
        assert_eq!(show_fps_for(&[(2560, 1440)], 60), 60);
    }

    #[test]
    fn a_show_needs_a_source() {
        let r = MultiRecorder::prepare(ShowOptions {
            sources: Vec::new(),
            audio: AudioOptions::default(),
            codec: Codec::Hevc,
            fps: DEFAULT_SHOW_FPS,
            countdown: Duration::ZERO,
            input: None,
        });
        assert!(matches!(r, Err(RecordError::InvalidOptions(_))));
    }

    #[test]
    fn handles_can_move_between_threads() {
        fn assert_send<T: Send>() {}
        assert_send::<PreparedShow>();
        assert_send::<ShowRecording>();
        assert_send::<ShowFinished>();
    }
}
