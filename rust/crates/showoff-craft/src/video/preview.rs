//! The video preview: a render loop on its own thread that plans the whole
//! sequence at the playhead, composites it on the GPU (adjustment layers
//! included: `FramePlan::Composite`) and hands a pooled IOSurface to the
//! presenter, with the sound played by `showoff-audio`'s output (wave
//! decision 8).
//!
//! **Clock.** While playing at rate 1 the output's played-frame count is
//! the master clock and video follows it; with no output device the output
//! runs on a host clock at the same pace. At any other rate (J/K/L
//! shuttle) the sound is muted and a host clock runs at the rate.
//!
//! **Edits** reach the loop as new project snapshots (see
//! `VideoProject::sync`): while playing the next frame uses the newest one,
//! while paused the current frame is drawn again at once.

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use filmcraft_frame::VideoFrame;
use filmcraft_geom::Affine;
use filmcraft_gpu::GpuCompositor;
use filmcraft_render::plan::{FramePlan, PlanLayer, PlanStep, plan_frame};
use filmcraft_render::{Blend, RenderOptions};
use showoff_audio::{Output, OutputConfig};

use super::audio::{self, Feed, SAMPLE_RATE};
use super::project::{Shared, VideoProject};
use super::time::tick;
use crate::error::CraftError;
use crate::gpu::Gpu;
use crate::surface::{Blit, Surface, SurfacePool};

/// Receives each finished frame (the GPU is done with it). Called on the
/// render thread; copy what you need and return.
pub type Present = Arc<dyn Fn(Surface) + Send + Sync>;

/// Receives the playhead: `(at_us, playing)`, about 30 times a second while
/// playing and once after each seek, step, pause or stop. Called on the
/// render thread.
pub type PlayheadSink = Arc<dyn Fn(i64, bool) + Send + Sync>;

/// How many uploads the engine's compositor keeps (its own constant; see
/// the still preview). Every frame is padded to this many layers with
/// one-pixel fillers, so decoded frames of earlier frames are dropped from
/// the cache at once instead of piling up (24 decoded 4K frames with their
/// CPU copies would be about 600 MB).
const UPLOAD_CACHE: usize = 24;
/// Least time between two playhead events while playing.
const PLAYHEAD_EVERY: Duration = Duration::from_millis(33);

/// Where the sound goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioMode {
    /// The default output device; a host clock when there is none.
    #[default]
    Device,
    /// No device: a host clock pulling the mix at the sample rate and
    /// dropping it (tests, benchmarks).
    Null,
    /// No sound at all: the host clock, nothing mixed (benchmarks of the
    /// picture alone).
    Off,
}

/// How a [`VideoPreview`] is opened.
#[derive(Clone, Default)]
pub struct PreviewOptions {
    /// Device to composite on; the shared one when `None`.
    pub gpu: Option<Arc<Gpu>>,
    /// Where the sound goes.
    pub audio: AudioMode,
    /// Plan the whole sequence on every frame instead of keeping the layers
    /// of tracks that do not change. Same picture, more work; for
    /// comparison and debugging.
    pub plan_whole: bool,
}

/// Where the playhead is and what it does.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PlaybackState {
    /// Timeline time of the frame on screen, microseconds.
    pub playhead_us: i64,
    /// Playing.
    pub playing: bool,
    /// Play rate (1 = normal; negative = reverse).
    pub rate: f64,
}

/// Counters of the render loop since it was opened (or since
/// [`VideoPreview::reset_stats`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PreviewStats {
    /// Frames drawn.
    pub frames: u64,
    /// Frames drawn while playing.
    pub played: u64,
    /// Frames that playback skipped (the loop was late by a frame or more).
    pub dropped: u64,
    /// Frames finished after their own display time had passed.
    pub late: u64,
    /// Milliseconds per drawn frame (plan, composite, GPU wait), most
    /// recent last, at most 4096.
    pub frame_ms: Vec<f64>,
    /// Milliseconds the plan alone took (decode and rasterising included).
    pub plan_ms: Vec<f64>,
    /// Whether the clock is the output device (false: host clock).
    pub audio_device: bool,
}

enum Cmd {
    Attach(Option<Present>, Sender<()>),
    Sink(Option<PlayheadSink>),
    Play(f64, Sender<PlaybackState>),
    Pause(Sender<PlaybackState>),
    Seek(i64, bool, Sender<Result<PlaybackState, CraftError>>),
    Step(i32, Sender<Result<PlaybackState, CraftError>>),
    Refresh(Sender<Result<PlaybackState, CraftError>>),
    Changed,
    Stats(bool, Sender<PreviewStats>),
    Surface(Sender<Option<Surface>>),
    HostNs(i64, Sender<Option<u64>>),
    Quit,
}

/// The live preview of a [`VideoProject`]. All calls are messages to the
/// render thread; those that answer with a state block until it is true
/// (a seek's reply means the frame is on screen).
///
/// Dropping it stops the thread and the sound, and frees the compositor and
/// its surfaces.
pub struct VideoPreview {
    tx: Sender<Cmd>,
    shared: Arc<Shared>,
    state: Arc<Mutex<PlaybackState>>,
    thread: Option<JoinHandle<()>>,
}

impl VideoPreview {
    /// Start the render loop for `project` and draw the first frame.
    /// Blocks until it is drawn (about the cost of one seek).
    pub fn open(project: &VideoProject, options: PreviewOptions) -> Result<Self, CraftError> {
        Self::open_with(project, options, false)
    }

    /// [`VideoPreview::open`]; with `parallel`, each video track is planned
    /// (decoded) on its own thread, for scenes of several independent
    /// pictures (the angle grid).
    pub(crate) fn open_with(
        project: &VideoProject,
        options: PreviewOptions,
        parallel: bool,
    ) -> Result<Self, CraftError> {
        let gpu = match options.gpu {
            Some(g) => g,
            None => Gpu::shared()?,
        };
        let shared = project.shared();
        let (tx, rx) = mpsc::channel();
        let state = Arc::new(Mutex::new(PlaybackState {
            rate: 1.0,
            ..PlaybackState::default()
        }));
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = {
            let shared = Arc::clone(&shared);
            let state = Arc::clone(&state);
            let tx2 = tx.clone();
            std::thread::Builder::new()
                .name("showoff-video-preview".into())
                .spawn(move || {
                    let mut lp =
                        match Loop::new(gpu, shared, state, options.audio, options.plan_whole) {
                            Ok(lp) => lp,
                            Err(e) => {
                                let _ = ready_tx.send(Err(e));
                                return;
                            }
                        };
                    lp.parallel = parallel;
                    let first = lp.draw(0);
                    let _ = ready_tx.send(first.map(|_| ()));
                    lp.run(rx, tx2);
                })
                .map_err(|e| CraftError::Gpu(format!("cannot start the preview thread: {e}")))?
        };
        let preview = Self {
            tx,
            shared: Arc::clone(&shared),
            state,
            thread: Some(thread),
        };
        ready_rx
            .recv()
            .map_err(|_| CraftError::Gpu("the preview thread stopped".into()))??;
        // Every sync of the project wakes the loop.
        let notify_tx = Mutex::new(preview.tx.clone());
        shared.set_notify(Some(Arc::new(move || {
            let _ = notify_tx
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .send(Cmd::Changed);
        })));
        Ok(preview)
    }

    fn ask<T>(&self, make: impl FnOnce(Sender<T>) -> Cmd) -> Result<T, CraftError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(make(tx))
            .map_err(|_| CraftError::Gpu("the preview thread stopped".into()))?;
        rx.recv()
            .map_err(|_| CraftError::Gpu("the preview thread stopped".into()))
    }

    /// Hand every frame from now on to `present` (`None`: stop), starting
    /// with the frame on screen.
    pub fn attach(&self, present: Option<Present>) -> Result<(), CraftError> {
        self.ask(|tx| Cmd::Attach(present, tx))
    }

    /// Receive playhead events (`None`: stop).
    pub fn on_playhead(&self, sink: Option<PlayheadSink>) {
        let _ = self.tx.send(Cmd::Sink(sink));
    }

    /// Play from the playhead at `rate` (1 = normal, -8 to 8; other rates
    /// than 1 are silent). At the end of the timeline playback stops.
    pub fn play(&self, rate: f64) -> Result<PlaybackState, CraftError> {
        let rate = if rate.is_finite() && rate != 0.0 {
            rate.clamp(-8.0, 8.0)
        } else {
            1.0
        };
        self.ask(|tx| Cmd::Play(rate, tx))
    }

    /// Stop at the frame on screen.
    pub fn pause(&self) -> Result<PlaybackState, CraftError> {
        self.ask(Cmd::Pause)
    }

    /// Move the playhead to `at_us` (clamped to the timeline) and answer
    /// once that frame is on screen. Playback, if on, goes on from there.
    /// `scrub`: the caller is dragging; seeks queued behind this one are
    /// coalesced and only the last is drawn.
    pub fn seek(&self, at_us: i64, scrub: bool) -> Result<PlaybackState, CraftError> {
        self.ask(|tx| Cmd::Seek(at_us, scrub, tx))?
    }

    /// Move by `frames` frames of the sequence (negative: back) and pause.
    pub fn step(&self, frames: i32) -> Result<PlaybackState, CraftError> {
        self.ask(|tx| Cmd::Step(frames, tx))?
    }

    /// Draw the newest state of the project at the playhead and answer when
    /// it is on screen (edits are drawn by themselves too; this is for a
    /// caller that must know).
    pub fn refresh(&self) -> Result<PlaybackState, CraftError> {
        self.ask(Cmd::Refresh)?
    }

    /// The playback state now.
    pub fn state(&self) -> PlaybackState {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The surface holding the frame on screen.
    pub fn surface(&self) -> Option<Surface> {
        self.ask(Cmd::Surface).ok().flatten()
    }

    /// The host time (mach clock, ns: `showoff_audio::host_time_ns`) at
    /// which the program sound for timeline time `timeline_us` is (or was)
    /// heard, from the output's clock (its latency included). `None` while
    /// paused, at rates other than 1 (silent), or before the output's first
    /// callback. Extrapolated at the sample rate, so it holds while playback
    /// runs on without a pause, seek or underrun until then.
    pub fn host_ns_at(&self, timeline_us: i64) -> Option<u64> {
        self.ask(|tx| Cmd::HostNs(timeline_us, tx)).ok().flatten()
    }

    /// Render loop counters.
    pub fn stats(&self) -> PreviewStats {
        self.ask(|tx| Cmd::Stats(false, tx)).unwrap_or_default()
    }

    /// Render loop counters, then zero them.
    pub fn reset_stats(&self) -> PreviewStats {
        self.ask(|tx| Cmd::Stats(true, tx)).unwrap_or_default()
    }
}

impl Drop for VideoPreview {
    fn drop(&mut self) {
        self.shared.set_notify(None);
        let _ = self.tx.send(Cmd::Quit);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// How playback is clocked right now.
enum Clock {
    /// Paused.
    Stopped,
    /// The output's played frames: `t = base_us + (played - base_frames) / rate`.
    Audio { base_us: i64, base_frames: u64 },
    /// A host clock at `rate`.
    Host {
        base_us: i64,
        since: Instant,
        rate: f64,
    },
}

/// The render thread's state.
struct Loop {
    gpu: Arc<Gpu>,
    shared: Arc<Shared>,
    state: Arc<Mutex<PlaybackState>>,
    compositor: GpuCompositor,
    blit: Blit,
    pool: Option<SurfacePool>,
    fillers: Vec<PlanLayer>,
    present: Option<Present>,
    sink: Option<PlayheadSink>,
    current: Option<Surface>,
    output: Option<Output>,
    feed: Arc<Feed>,
    clock: Clock,
    rate: f64,
    /// Timeline time of the frame on screen, and the frame's index.
    playhead_us: i64,
    shown: Option<(i64, u64)>,
    last_event: Instant,
    stats: PreviewStats,
    /// How the sequence is planned for the current revision.
    runs: Option<Runs>,
    /// Bytes of CPU-made layers planned since the engine's raster cache was
    /// last emptied.
    raster_bytes: u64,
    plan_whole: bool,
    /// Plan each video track on its own thread (see `open_with`).
    parallel: bool,
    /// One copy of the project per video track, for `parallel`.
    per_track: Option<(u64, Vec<Arc<filmcraft_project::Project>>)>,
    /// Warms the decoders of clips about to start (see [`Warmer`]).
    warmer: Warmer,
}

/// The sequence's video tracks in runs, bottom first, for one revision. A
/// still run is one track whose picture never changes (a drawing without
/// keys): it is planned once per clip and its layers are kept, so the
/// compositor finds them in its upload cache instead of receiving a fresh
/// raster every frame. A live run is planned every frame, on a copy of the
/// project with only its tracks enabled. Concatenating the runs' plans is
/// the same picture as planning the whole sequence: the compositor draws a
/// plan's steps onto one canvas in order, and an adjustment layer acts on
/// the canvas as it is when its step comes.
struct Runs {
    revision: u64,
    runs: Vec<Run>,
}

enum Run {
    Live(Arc<filmcraft_project::Project>),
    Still {
        track: usize,
        project: Arc<filmcraft_project::Project>,
        cache: Vec<(filmcraft_project::ClipId, Vec<PlanLayer>)>,
    },
}

impl Loop {
    fn new(
        gpu: Arc<Gpu>,
        shared: Arc<Shared>,
        state: Arc<Mutex<PlaybackState>>,
        audio_mode: AudioMode,
        plan_whole: bool,
    ) -> Result<Self, CraftError> {
        let (compositor, blit) = {
            let _device = gpu.exclusive();
            (
                GpuCompositor::new(&gpu.device, &gpu.queue),
                Blit::new(&gpu.device),
            )
        };
        let feed = Arc::new(Feed::default());
        let cfg = OutputConfig {
            sample_rate: SAMPLE_RATE,
            channels: 2,
            start_paused: true,
            ..OutputConfig::default()
        };
        let source = audio::source(Arc::clone(&shared), Arc::clone(&feed));
        let output = match audio_mode {
            AudioMode::Device => match Output::start_with(cfg, source) {
                Ok(o) => Some(o),
                Err(_) => {
                    Output::null(cfg, audio::source(Arc::clone(&shared), Arc::clone(&feed))).ok()
                }
            },
            AudioMode::Null => Output::null(cfg, source).ok(),
            AudioMode::Off => None,
        };
        if let Some(o) = &output {
            o.pause();
        }
        let fillers = (0..UPLOAD_CACHE)
            .map(|_| {
                PlanLayer::new(
                    Arc::new(VideoFrame::transparent_f32(1, 1)),
                    Affine::IDENTITY,
                    1.0,
                    Blend::Normal,
                )
            })
            .collect();
        let audio_device = output.as_ref().is_some_and(|o| !o.is_null());
        Ok(Self {
            gpu,
            shared,
            state,
            compositor,
            blit,
            pool: None,
            fillers,
            present: None,
            sink: None,
            current: None,
            output,
            feed,
            clock: Clock::Stopped,
            rate: 1.0,
            playhead_us: 0,
            shown: None,
            last_event: Instant::now(),
            stats: PreviewStats {
                audio_device,
                ..PreviewStats::default()
            },
            runs: None,
            raster_bytes: 0,
            plan_whole,
            parallel: false,
            per_track: None,
            warmer: Warmer::default(),
        })
    }

    fn run(&mut self, rx: Receiver<Cmd>, _tx: Sender<Cmd>) {
        loop {
            let cmd = if self.playing() {
                // Wake for the next frame, or earlier for a command. A frame
                // that is already due (the last one took long) is drawn at
                // once rather than skipped.
                let due = self.shown.map(|s| s.1) != Some(self.frame_index(self.clock_us()));
                let wait = if due {
                    Duration::ZERO
                } else {
                    self.until_next_frame()
                };
                match rx.recv_timeout(wait) {
                    Ok(c) => Some(c),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };
            match cmd {
                None => self.tick(),
                Some(Cmd::Quit) => return,
                Some(cmd) => {
                    // Coalesce: of queued seeks only the last counts, and any
                    // number of change notices is one redraw.
                    let mut cmds = vec![cmd];
                    while let Ok(c) = rx.try_recv() {
                        cmds.push(c);
                    }
                    if !self.handle_all(cmds) {
                        return;
                    }
                }
            }
        }
    }

    /// Handle a batch of commands. False to stop.
    fn handle_all(&mut self, cmds: Vec<Cmd>) -> bool {
        let last_seek = cmds.iter().rposition(|c| matches!(c, Cmd::Seek(..)));
        let mut redraw = false;
        for (i, cmd) in cmds.into_iter().enumerate() {
            match cmd {
                Cmd::Quit => return false,
                Cmd::Changed => redraw = true,
                Cmd::Seek(at, scrub, reply) if scrub && Some(i) != last_seek => {
                    // Superseded by a later seek: answer with where it lands
                    // without drawing.
                    let _ = at;
                    let _ = reply.send(Ok(self.public_state()));
                }
                cmd => {
                    // A command that draws uses the newest snapshot: a
                    // change notice before it needs no second drawing.
                    if matches!(cmd, Cmd::Seek(..) | Cmd::Step(..) | Cmd::Refresh(..)) {
                        redraw = false;
                    }
                    self.handle(cmd);
                }
            }
        }
        if redraw && !self.playing() {
            let at = self.playhead_us;
            let _ = self.draw(at);
        }
        true
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Attach(present, reply) => {
                self.present = present;
                if let (Some(p), Some(s)) = (&self.present, &self.current) {
                    p(s.clone());
                }
                let _ = reply.send(());
            }
            Cmd::Sink(sink) => self.sink = sink,
            Cmd::Play(rate, reply) => {
                self.start(rate);
                let _ = reply.send(self.public_state());
            }
            Cmd::Pause(reply) => {
                self.stop();
                self.event(true);
                let _ = reply.send(self.public_state());
            }
            Cmd::Seek(at, _scrub, reply) => {
                let r = self.seek(at);
                let _ = reply.send(r.map(|_| self.public_state()));
            }
            Cmd::Step(n, reply) => {
                self.stop();
                let frame = self.frame_index(self.playhead_us) as i64 + i64::from(n);
                let at = self.frame_time(frame.max(0) as u64);
                let r = self.draw(at).map(|_| {
                    self.event(true);
                    self.public_state()
                });
                let _ = reply.send(r);
            }
            Cmd::Refresh(reply) => {
                let at = self.playhead_us;
                let r = self.draw(at).map(|_| self.public_state());
                let _ = reply.send(r);
            }
            Cmd::Stats(reset, reply) => {
                let s = self.stats.clone();
                if reset {
                    self.stats = PreviewStats {
                        audio_device: s.audio_device,
                        ..PreviewStats::default()
                    };
                }
                let _ = reply.send(s);
            }
            Cmd::Surface(reply) => {
                let _ = reply.send(self.current.clone());
            }
            Cmd::HostNs(t, reply) => {
                let _ = reply.send(self.host_ns_at(t));
            }
            Cmd::Changed | Cmd::Quit => {}
        }
    }

    fn playing(&self) -> bool {
        !matches!(self.clock, Clock::Stopped)
    }

    fn public_state(&self) -> PlaybackState {
        PlaybackState {
            playhead_us: self.playhead_us,
            playing: self.playing(),
            rate: self.rate,
        }
    }

    fn publish_state(&self) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = self.public_state();
    }

    fn event(&mut self, force: bool) {
        if !force && self.last_event.elapsed() < PLAYHEAD_EVERY {
            return;
        }
        self.last_event = Instant::now();
        if let Some(s) = &self.sink {
            s(self.playhead_us, self.playing());
        }
    }

    fn fps(&self) -> (i64, i64) {
        let f = self.shared.snapshot().fps;
        (f.0.max(1), f.1.max(1))
    }

    /// Index of the frame showing at `t_us`.
    fn frame_index(&self, t_us: i64) -> u64 {
        let (n, d) = self.fps();
        (t_us.max(0) as i128 * i128::from(n) / (i128::from(d) * 1_000_000)) as u64
    }

    /// Start time of frame `i`, rounded up to the next microsecond so that
    /// it maps back to frame `i`.
    fn frame_time(&self, i: u64) -> i64 {
        let (n, d) = self.fps();
        let num = i128::from(i) * i128::from(d) * 1_000_000;
        ((num + i128::from(n) - 1) / i128::from(n)) as i64
    }

    fn duration_us(&self) -> i64 {
        self.shared.snapshot().duration_us
    }

    /// The time of the last frame (the timeline's end itself shows nothing).
    fn last_frame_us(&self) -> i64 {
        let d = self.duration_us();
        let last = self.frame_index((d - 1).max(0));
        self.frame_time(last).min(d.max(0))
    }

    /// Where the clock says the playhead is now.
    fn clock_us(&self) -> i64 {
        match &self.clock {
            Clock::Stopped => self.playhead_us,
            Clock::Audio {
                base_us,
                base_frames,
            } => {
                let played = self
                    .output
                    .as_ref()
                    .map_or(*base_frames, |o| o.played_frames());
                let rate = self
                    .output
                    .as_ref()
                    .map_or(SAMPLE_RATE, |o| o.sample_rate())
                    .max(1);
                base_us
                    + (played.saturating_sub(*base_frames) as i128 * 1_000_000 / i128::from(rate))
                        as i64
            }
            Clock::Host {
                base_us,
                since,
                rate,
            } => base_us + (since.elapsed().as_secs_f64() * 1e6 * rate) as i64,
        }
    }

    /// See [`VideoPreview::host_ns_at`].
    fn host_ns_at(&self, t_us: i64) -> Option<u64> {
        let Clock::Audio {
            base_us,
            base_frames,
        } = self.clock
        else {
            return None;
        };
        let o = self.output.as_ref()?;
        let rate = i128::from(o.sample_rate().max(1));
        let frame = i128::from(base_frames) + i128::from(t_us - base_us) * rate / 1_000_000;
        o.host_ns_of_frame(u64::try_from(frame).ok()?)
    }

    fn until_next_frame(&self) -> Duration {
        let now = self.clock_us();
        let next = if self.rate >= 0.0 {
            self.frame_time(self.frame_index(now) + 1)
        } else {
            self.frame_time(self.frame_index(now))
        };
        let wall = ((next - now).unsigned_abs() as f64 / self.rate.abs().max(0.01)) as u64;
        Duration::from_micros(wall.clamp(500, 20_000))
    }

    fn start(&mut self, rate: f64) {
        self.stop();
        self.rate = rate;
        // Clips passed before are warmed again when reached again.
        self.warmer.done.clear();
        // At the end, play from the start (as players do).
        if rate > 0.0 && self.playhead_us >= self.last_frame_us() {
            self.playhead_us = 0;
        }
        let at = self.playhead_us;
        match (&self.output, rate == 1.0) {
            (Some(o), true) => {
                self.feed.muted.store(false, Ordering::Release);
                self.feed.seek_us(at);
                o.flush();
                let base_frames = o.played_frames();
                o.resume();
                self.clock = Clock::Audio {
                    base_us: at,
                    base_frames,
                };
            }
            _ => {
                self.feed.muted.store(true, Ordering::Release);
                self.clock = Clock::Host {
                    base_us: at,
                    since: Instant::now(),
                    rate,
                };
            }
        }
        self.publish_state();
        self.event(true);
    }

    fn stop(&mut self) {
        if let Some(o) = &self.output {
            o.pause();
        }
        self.clock = Clock::Stopped;
        self.publish_state();
    }

    fn seek(&mut self, at: i64) -> Result<(), CraftError> {
        let at = at.clamp(0, self.last_frame_us().max(0));
        let playing = self.playing();
        let rate = self.rate;
        if playing {
            self.stop();
        }
        self.draw(at)?;
        if playing {
            self.start(rate);
        } else {
            self.event(true);
        }
        Ok(())
    }

    /// While playing: draw the frame the clock has reached, if it is not on
    /// screen yet.
    fn tick(&mut self) {
        let mut now = self.clock_us();
        let end = self.last_frame_us();
        let finished = (self.rate > 0.0 && now >= end) || (self.rate < 0.0 && now <= 0);
        if finished {
            now = now.clamp(0, end);
        }
        let index = self.frame_index(now);
        let rev = self.shared.revision();
        let fresh = self.shown != Some((rev as i64, index));
        if fresh {
            if let Some((_, prev)) = self.shown
                && self.stats.played > 0
            {
                let step = index.abs_diff(prev);
                if step > 1 {
                    self.stats.dropped += step - 1;
                }
            }
            let at = self.frame_time(index).min(end);
            if self.draw(at).is_ok() {
                self.stats.played += 1;
                if self.rate > 0.0 {
                    self.warm_ahead(at);
                }
                // Late: the clock passed the next frame's start while drawing.
                let after = self.clock_us();
                let next_frame = if self.rate >= 0.0 {
                    index + 1
                } else {
                    index.saturating_sub(1)
                };
                let next_start = self.frame_time(next_frame);
                if (self.rate > 0.0 && after >= next_start + (next_start - at) / 2)
                    || (self.rate < 0.0 && after < at - (next_start - at).abs() / 2)
                {
                    self.stats.late += 1;
                }
            }
        }
        if finished {
            self.stop();
            self.event(true);
        } else {
            self.event(false);
        }
    }

    /// Draw the frame at `at_us` and hand it to the presenter.
    fn draw(&mut self, at_us: i64) -> Result<(), CraftError> {
        let t0 = Instant::now();
        let snap = self.shared.snapshot();
        let provider = self.shared.provider(&snap.project);
        let (w, h) = snap.frame;
        if self.pool.as_ref().map(SurfacePool::size) != Some((w, h)) {
            let max = self.gpu.max_texture_side();
            if w > max || h > max {
                return Err(CraftError::Gpu(format!(
                    "a {w}x{h} frame is larger than the device's {max} pixel texture limit"
                )));
            }
            let _device = self.gpu.exclusive();
            self.pool = Some(SurfacePool::new(&self.gpu.device, w, h)?);
        }
        let plan = self.plan(&snap, &provider, at_us);
        let plan_ms = ms(t0);
        let plan = self.padded(plan);
        let surface = {
            let gpu = Arc::clone(&self.gpu);
            let _device = gpu.exclusive();
            let (view, _) = self.compositor.composite(&plan);
            let Some(pool) = self.pool.as_mut() else {
                return Err(CraftError::Gpu("no surface pool".into()));
            };
            let (target, surface) = pool.next();
            self.blit.run(&gpu.device, &gpu.queue, &view, target);
            gpu.wait();
            surface
        };
        self.current = Some(surface.clone());
        if let Some(p) = &self.present {
            p(surface);
        }
        self.playhead_us = at_us;
        self.shown = Some((snap.revision as i64, self.frame_index(at_us)));
        self.publish_state();
        self.stats.frames += 1;
        push_capped(&mut self.stats.frame_ms, ms(t0));
        push_capped(&mut self.stats.plan_ms, plan_ms);
        Ok(())
    }

    /// Plan the frame at `at_us`, run by run (see [`Runs`]).
    fn plan(
        &mut self,
        snap: &super::project::Snapshot,
        provider: &filmcraft_engine::media_pool::PoolProvider,
        at_us: i64,
    ) -> FramePlan {
        let caps = self.compositor.caps();
        let t = tick(at_us);
        let whole = || {
            plan_frame(
                &snap.project,
                snap.seq,
                t,
                RenderOptions::default(),
                caps,
                provider,
            )
        };
        if self.plan_whole {
            return whole();
        }
        if self.parallel {
            return self
                .plan_parallel(snap, provider, at_us)
                .unwrap_or_else(whole);
        }
        if self.runs.as_ref().map(|r| r.revision) != Some(snap.revision) {
            self.runs = Some(make_runs(snap));
            if self.raster_bytes > RASTER_BUDGET_BYTES {
                crate::preview::flush_engine_rasters();
                self.raster_bytes = 0;
            }
        }
        let Some(runs) = self.runs.as_mut() else {
            return whole();
        };
        if runs.runs.len() == 1 && matches!(runs.runs[0], Run::Live(_)) {
            let plan = whole();
            self.raster_bytes += cpu_bytes(&plan);
            return plan;
        }
        let Some(seq) = snap.project.sequence(snap.seq) else {
            return whole();
        };
        let mut steps: Vec<PlanStep> = Vec::new();
        let mut layered = true;
        let mut fresh_bytes = 0u64;
        for run in &mut runs.runs {
            match run {
                Run::Live(project) => {
                    match plan_frame(
                        project,
                        snap.seq,
                        t,
                        RenderOptions::default(),
                        caps,
                        provider,
                    ) {
                        FramePlan::Layers { layers, .. } => {
                            fresh_bytes += layers_cpu_bytes(&layers);
                            push_layers(&mut steps, layers);
                        }
                        FramePlan::Composite { steps: s, .. } => {
                            layered = false;
                            for step in s {
                                match step {
                                    PlanStep::Layers(l) => {
                                        fresh_bytes += layers_cpu_bytes(&l);
                                        push_layers(&mut steps, l);
                                    }
                                    other => steps.push(other),
                                }
                            }
                        }
                        // Planned on the CPU (something the device cannot
                        // run): the whole frame on the CPU as well.
                        FramePlan::Image(_) => return whole(),
                    }
                }
                Run::Still {
                    track,
                    project,
                    cache,
                } => {
                    let Some(item) = seq
                        .video_tracks
                        .get(*track)
                        .and_then(|tr| tr.item_at(t))
                        .filter(|i| i.enabled)
                    else {
                        continue;
                    };
                    let layers = match cache.iter().find(|c| c.0 == item.id) {
                        Some(c) => c.1.clone(),
                        None => {
                            match plan_frame(
                                project,
                                snap.seq,
                                t,
                                RenderOptions::default(),
                                caps,
                                provider,
                            ) {
                                FramePlan::Layers { layers, .. } => {
                                    fresh_bytes += layers_cpu_bytes(&layers);
                                    cache.push((item.id, layers.clone()));
                                    layers
                                }
                                _ => return whole(),
                            }
                        }
                    };
                    push_layers(&mut steps, layers);
                }
            }
        }
        self.raster_bytes += fresh_bytes;
        let (width, height) = (snap.frame.0 as usize, snap.frame.1 as usize);
        if layered {
            let layers = steps
                .into_iter()
                .flat_map(|s| match s {
                    PlanStep::Layers(l) => l,
                    _ => Vec::new(),
                })
                .collect();
            FramePlan::Layers {
                width,
                height,
                layers,
            }
        } else {
            FramePlan::Composite {
                width,
                height,
                steps,
            }
        }
    }

    /// While playing forward: start decoding, on the warmer's thread, the
    /// first frame of every media clip that starts within [`WARM_AHEAD`]
    /// of `at_us` and whose file is not on screen now (a cut to another
    /// angle), so the cut does not wait for a seek of that file's decoder.
    fn warm_ahead(&mut self, at_us: i64) {
        let snap = self.shared.snapshot();
        let Some(seq) = snap.project.sequence(snap.seq) else {
            return;
        };
        let t = tick(at_us);
        let horizon = tick(at_us + (WARM_AHEAD.as_micros() as f64 * self.rate) as i64);
        let showing: Vec<filmcraft_project::ItemId> = seq
            .video_tracks
            .iter()
            .filter_map(|tr| tr.item_at(t))
            .map(|i| i.item)
            .collect();
        for tr in seq.video_tracks.iter().filter(|tr| tr.enabled) {
            for item in &tr.items {
                if item.start <= t || item.start > horizon || !item.enabled {
                    continue;
                }
                if showing.contains(&item.item) || self.warmer.done.contains(&item.id) {
                    continue;
                }
                let is_video = snap
                    .project
                    .item(item.item)
                    .and_then(|i| i.as_media())
                    .is_some_and(|m| m.info.video.is_some());
                if !is_video {
                    continue;
                }
                self.warmer.done.insert(item.id);
                let time = item
                    .frame_hold
                    .unwrap_or_else(|| item.source_time_at(item.start));
                let provider = self.shared.provider(&snap.project);
                if let Some(src) = filmcraft_render::SourceProvider::source(&provider, item.item) {
                    self.warmer.warm(src, time);
                }
            }
        }
        if self.warmer.done.len() > 4096 {
            self.warmer.done.clear();
        }
    }

    /// Plan every video track at `at_us` on its own thread and stack the
    /// layers bottom first. `None` when a track does not plan as plain
    /// layers (the caller plans the whole sequence instead).
    fn plan_parallel(
        &mut self,
        snap: &super::project::Snapshot,
        provider: &filmcraft_engine::media_pool::PoolProvider,
        at_us: i64,
    ) -> Option<FramePlan> {
        if self.per_track.as_ref().map(|p| p.0) != Some(snap.revision) {
            let seq = snap.project.sequence(snap.seq)?;
            let n = seq.video_tracks.len();
            let copies = (0..n)
                .filter(|&i| !seq.video_tracks[i].items.is_empty())
                .map(|i| {
                    let mut p: filmcraft_project::Project = (*snap.project).clone();
                    if let Some(q) = p.sequence_mut(snap.seq) {
                        for (j, t) in q.video_tracks.iter_mut().enumerate() {
                            t.enabled = t.enabled && j == i;
                        }
                    }
                    Arc::new(p)
                })
                .collect();
            self.per_track = Some((snap.revision, copies));
        }
        let projects = &self.per_track.as_ref()?.1;
        let caps = self.compositor.caps();
        let t = tick(at_us);
        let seq_id = snap.seq;
        let plans: Vec<FramePlan> = std::thread::scope(|scope| {
            let handles: Vec<_> = projects
                .iter()
                .map(|p| {
                    scope.spawn(move || {
                        plan_frame(p, seq_id, t, RenderOptions::default(), caps, provider)
                    })
                })
                .collect();
            handles.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        if plans.len() != projects.len() {
            return None;
        }
        let mut layers = Vec::new();
        for plan in plans {
            match plan {
                FramePlan::Layers { layers: l, .. } => layers.extend(l),
                _ => return None,
            }
        }
        Some(FramePlan::Layers {
            width: snap.frame.0 as usize,
            height: snap.frame.1 as usize,
            layers,
        })
    }

    /// The plan with one-pixel fillers on top, so that the compositor's
    /// upload cache holds only this frame's layers.
    fn padded(&self, plan: FramePlan) -> FramePlan {
        match plan {
            FramePlan::Layers {
                width,
                height,
                mut layers,
            } => {
                let fill = UPLOAD_CACHE.saturating_sub(layers.len());
                layers.extend(self.fillers.iter().take(fill).cloned());
                FramePlan::Layers {
                    width,
                    height,
                    layers,
                }
            }
            FramePlan::Composite {
                width,
                height,
                mut steps,
            } => {
                let used: usize = steps
                    .iter()
                    .map(|s| match s {
                        PlanStep::Layers(l) => l.len(),
                        PlanStep::Transition { inputs, .. } => inputs[0].len() + inputs[1].len(),
                        PlanStep::Adjust { .. } => 0,
                    })
                    .sum();
                let fill = UPLOAD_CACHE.saturating_sub(used);
                if fill > 0 {
                    steps.push(PlanStep::Layers(
                        self.fillers.iter().take(fill).cloned().collect(),
                    ));
                }
                FramePlan::Composite {
                    width,
                    height,
                    steps,
                }
            }
            image => image,
        }
    }
}

/// How far ahead of the playhead [`Loop::warm_ahead`] looks.
const WARM_AHEAD: Duration = Duration::from_millis(500);

/// Decodes frames ahead of need on its own thread, so a file's decoder is
/// already at a clip's first frame when the clip starts.
#[derive(Default)]
struct Warmer {
    tx: Option<Sender<(filmcraft_media::SharedSource, filmcraft_time::Tick)>>,
    thread: Option<JoinHandle<()>>,
    /// Clips already warmed.
    done: std::collections::HashSet<filmcraft_project::ClipId>,
}

impl Warmer {
    fn warm(&mut self, src: filmcraft_media::SharedSource, time: filmcraft_time::Tick) {
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<(filmcraft_media::SharedSource, filmcraft_time::Tick)>();
            self.thread = std::thread::Builder::new()
                .name("showoff-decode-ahead".into())
                .spawn(move || {
                    while let Ok((src, time)) = rx.recv() {
                        let _ = src.video_frame_unturned(filmcraft_media::FrameRequest {
                            time,
                            scale: 1.0,
                        });
                    }
                })
                .ok();
            self.tx = Some(tx);
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send((src, time));
        }
    }
}

impl Drop for Warmer {
    fn drop(&mut self) {
        self.tx = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// How many bytes of CPU-made layers the engine's raster cache may have
/// taken in before it is emptied (see the still preview).
const RASTER_BUDGET_BYTES: u64 = 256 << 20;

/// The runs of a snapshot's sequence.
fn make_runs(snap: &super::project::Snapshot) -> Runs {
    let single = |project: Arc<filmcraft_project::Project>| Runs {
        revision: snap.revision,
        runs: vec![Run::Live(project)],
    };
    let Some(seq) = snap.project.sequence(snap.seq) else {
        return single(Arc::clone(&snap.project));
    };
    let n = seq.video_tracks.len();
    let still = |i: usize| snap.still.get(i).copied().unwrap_or(false);
    if !(0..n).any(still) {
        return single(Arc::clone(&snap.project));
    }
    // Consecutive tracks that are not still form one live run.
    let mut groups: Vec<(bool, Vec<usize>)> = Vec::new();
    for i in 0..n {
        let s = still(i);
        match groups.last_mut() {
            Some((false, tracks)) if !s => tracks.push(i),
            _ => groups.push((s, vec![i])),
        }
    }
    let only = |tracks: &[usize]| {
        let mut p: filmcraft_project::Project = (*snap.project).clone();
        if let Some(q) = p.sequence_mut(snap.seq) {
            for (i, t) in q.video_tracks.iter_mut().enumerate() {
                t.enabled = t.enabled && tracks.contains(&i);
            }
        }
        Arc::new(p)
    };
    let runs = groups
        .into_iter()
        .map(|(s, tracks)| {
            if s {
                Run::Still {
                    track: tracks[0],
                    project: only(&tracks),
                    cache: Vec::new(),
                }
            } else {
                Run::Live(only(&tracks))
            }
        })
        .collect();
    Runs {
        revision: snap.revision,
        runs,
    }
}

/// Append layers to the last step if it is a layer run, else as a new one.
fn push_layers(steps: &mut Vec<PlanStep>, layers: Vec<PlanLayer>) {
    if layers.is_empty() {
        return;
    }
    match steps.last_mut() {
        Some(PlanStep::Layers(l)) => l.extend(layers),
        _ => steps.push(PlanStep::Layers(layers)),
    }
}

/// Bytes of float layers (rasterised graphics, CPU effects) in a plan.
fn cpu_bytes(plan: &FramePlan) -> u64 {
    match plan {
        FramePlan::Layers { layers, .. } => layers_cpu_bytes(layers),
        FramePlan::Composite { steps, .. } => steps
            .iter()
            .map(|s| match s {
                PlanStep::Layers(l) => layers_cpu_bytes(l),
                _ => 0,
            })
            .sum(),
        FramePlan::Image(_) => 0,
    }
}

fn layers_cpu_bytes(layers: &[PlanLayer]) -> u64 {
    layers
        .iter()
        .filter(|l| matches!(l.frame.data, filmcraft_frame::PixelData::RgbaF32(_)))
        .map(|l| u64::from(l.frame.width) * u64::from(l.frame.height) * 16)
        .sum()
}

fn push_capped(v: &mut Vec<f64>, x: f64) {
    if v.len() >= 4096 {
        v.remove(0);
    }
    v.push(x);
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}
