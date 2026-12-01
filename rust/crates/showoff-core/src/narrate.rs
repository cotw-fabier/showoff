//! The narration pass (ops 150 to 159, `WAVE_20261201002821.md` decision 6):
//! a storyboard shown slide by slide in the presenter while the microphone
//! records and annotations are drawn live; stopping turns the pass into the
//! storyboard's timeline (one undo step).
//!
//! # Pass time
//!
//! One clock, running while the pass is live (not during the countdown, not
//! while paused). The microphone writes exactly while the clock runs (it is
//! resumed and paused at the same host instants), so file time is pass
//! time and the take's offset is 0. Each slide shown is a `Shown` from the
//! pass time it came on to the time it left; each live annotation is in from
//! when it was drawn to when its slide left or the screen was cleared.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use showoff_annot::{Command, Document as AnnotDocument, ObjectId};
use showoff_timeline::{
    LiveAnnotation, Media, MediaKind, NarrationTake, Shown, VideoCommand, VideoDocument,
};
use showoff_types::{
    CoreError, EditHitTestReply, ErrorCode, Event, NarrateAnnotReply, NarrateAnnotRequest,
    NarrateHitTestRequest, NarratePhase, NarrateStartRequest, NarrateState, VideoState,
};

use crate::Core;
use crate::mic::MicTake;
use crate::video_backend::LivePresenter;
use crate::video_session::Step;
use crate::voice::{level_cell, next_take, read_level};

/// A pass shorter than this is discarded (decision 6).
const MIN_PASS_US: i64 = 1_000_000;
/// `narrate.state` while live: once a second.
const TICK: Duration = Duration::from_secs(1);
/// The default countdown.
const COUNTDOWN_S: u32 = 3;
/// The longest countdown taken.
const MAX_COUNTDOWN_S: u32 = 10;

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidArgument, message)
}

fn no_pass(op: &str, session: u64) -> CoreError {
    CoreError::new(
        ErrorCode::NotFound,
        format!("{op}: no narration pass runs in session {session}"),
    )
}

/// One slide of the storyboard as the pass shows it.
#[derive(Debug, Clone)]
pub(crate) struct Slide {
    media: String,
    source_in_us: i64,
    notes: Option<String>,
    size_px: (u32, u32),
}

/// The pass clock: microseconds while running.
#[derive(Debug, Default)]
struct Clock {
    total_us: i64,
    since: Option<Instant>,
}

impl Clock {
    fn now_us(&self) -> i64 {
        let running = self.since.map_or(0, |s| {
            i64::try_from(s.elapsed().as_micros()).unwrap_or(i64::MAX)
        });
        self.total_us.saturating_add(running)
    }
    fn start(&mut self) {
        self.since.get_or_insert_with(Instant::now);
    }
    fn stop(&mut self) {
        self.total_us = self.now_us();
        self.since = None;
    }
}

/// A narration pass in progress.
pub(crate) struct Pass {
    session: u64,
    slides: Vec<Slide>,
    phase: NarratePhase,
    countdown_until: Option<Instant>,
    clock: Clock,
    current: usize,
    /// When the current slide came on, pass time.
    slide_from_us: i64,
    shown: Vec<Shown>,
    live: AnnotDocument,
    /// When each live object was first drawn, pass time.
    drawn_at: HashMap<ObjectId, i64>,
    left: Vec<LiveAnnotation>,
    mic: Option<Box<dyn MicTake>>,
    media_id: String,
    media_rel: String,
    level: Arc<AtomicU32>,
    presenter: Option<Box<dyn LivePresenter>>,
    ticker: Option<tokio::task::JoinHandle<()>>,
}

impl Pass {
    fn state(&self) -> NarrateState {
        let elapsed = self.clock.now_us();
        let slide = self.slides.get(self.current);
        NarrateState {
            session: self.session,
            state: self.phase,
            slide: u32::try_from(self.current).unwrap_or(u32::MAX),
            slides: u32::try_from(self.slides.len()).unwrap_or(u32::MAX),
            elapsed_ms: u64::try_from(elapsed / 1000).unwrap_or(0),
            slide_elapsed_ms: u64::try_from((elapsed - self.slide_from_us).max(0) / 1000)
                .unwrap_or(0),
            notes: slide.and_then(|s| s.notes.clone()),
            next_notes: self
                .slides
                .get(self.current + 1)
                .and_then(|s| s.notes.clone()),
            annotations: u32::try_from(self.live.objects.len()).unwrap_or(u32::MAX),
            level_dbfs: (self.phase == NarratePhase::Live)
                .then(|| read_level(&self.level))
                .flatten(),
            countdown_ms: self.countdown_until.map(|until| {
                u64::try_from(until.saturating_duration_since(Instant::now()).as_millis())
                    .unwrap_or(u64::MAX)
            }),
        }
    }

    /// A fresh live document in the current slide's pixels.
    fn blank(&self) -> AnnotDocument {
        let (w, h) = self
            .slides
            .get(self.current)
            .map_or((1920, 1080), |s| s.size_px);
        AnnotDocument::new(w.max(1), h.max(1), 1.0)
    }

    /// Every live annotation leaves now.
    fn clear_live(&mut self) {
        let now = self.clock.now_us();
        let media = self.slides[self.current].media.clone();
        for object in std::mem::take(&mut self.live.objects) {
            let in_us = self.drawn_at.remove(&object.id).unwrap_or(now);
            if now > in_us {
                self.left.push(LiveAnnotation {
                    media: media.clone(),
                    object,
                    in_us,
                    out_us: now,
                });
            }
        }
        self.drawn_at.clear();
        self.live = self.blank();
    }

    /// The current slide leaves now (its annotations with it).
    fn end_showing(&mut self) {
        self.clear_live();
        let now = self.clock.now_us();
        if now > self.slide_from_us {
            let slide = &self.slides[self.current];
            self.shown.push(Shown {
                media: slide.media.clone(),
                from_us: self.slide_from_us,
                to_us: now,
                source_in_us: slide.source_in_us,
            });
        }
        self.slide_from_us = now;
    }

    /// Put slide `index` on screen.
    fn go_to(&mut self, index: usize) {
        self.end_showing();
        self.current = index;
        self.live = self.blank();
        self.show_current();
    }

    fn show_current(&mut self) {
        let slide = self.slides[self.current].clone();
        if let Some(presenter) = self.presenter.as_mut()
            && let Err(err) = presenter.show(&slide.media, slide.source_in_us, &self.live)
        {
            log::warn!("narrate: {err}");
        }
    }

    /// Countdown over: the clock and the mic start together.
    fn go_live(&mut self) {
        if self.phase != NarratePhase::Countdown {
            return;
        }
        self.phase = NarratePhase::Live;
        self.countdown_until = None;
        self.clock.start();
        self.slide_from_us = 0;
        if let Some(mic) = &self.mic {
            mic.resume_at(showoff_audio::host_time_ns());
        }
    }
}

/// The slides of a storyboard document, in order.
pub(crate) fn slides_of(document: &VideoDocument) -> Vec<Slide> {
    document
        .slides()
        .into_iter()
        .map(|clip| {
            let media = document.media(&clip.media);
            let size_px = media
                .and_then(|m| Some((m.width_px?, m.height_px?)))
                .unwrap_or((document.output.width_px, document.output.height_px));
            let source_in_us = match media.map(|m| m.kind) {
                Some(MediaKind::Video) => clip.source_in_us,
                _ => 0,
            };
            Slide {
                media: clip.media.clone(),
                source_in_us,
                notes: clip.notes.clone().filter(|n| !n.is_empty()),
                size_px,
            }
        })
        .collect()
}

impl Core {
    fn pass(&self, op: &str, session: u64) -> Result<Arc<Mutex<Pass>>, CoreError> {
        self.live
            .passes
            .lock()
            .get(&session)
            .cloned()
            .ok_or_else(|| no_pass(op, session))
    }

    fn narrate_emit(&self, state: NarrateState) {
        self.emit(Event::NarrateState { state: Some(state) });
    }

    /// Whether a narration pass runs on `session`.
    pub(crate) fn narration_running(&self, session: u64) -> bool {
        self.live.passes.lock().contains_key(&session)
    }

    /// End a narration pass on `session`, if one runs, changing nothing.
    pub(crate) async fn end_narration(&self, session: u64) {
        if self.narration_running(session)
            && let Err(err) = self.narrate_end(session, false, "narrate.cancel").await
        {
            log::warn!("narrate: {err}");
        }
    }

    /// Start a narration pass over a storyboard (`narrate.start`).
    pub async fn narrate_start(
        &self,
        request: NarrateStartRequest,
    ) -> Result<NarrateState, CoreError> {
        let op = "narrate.start";
        let session = request.session;
        if self.narration_running(session) {
            return Err(CoreError::new(
                ErrorCode::Busy,
                format!("{op}: a pass is running"),
            ));
        }
        if self.live.voices.lock().contains_key(&session) {
            return Err(CoreError::new(
                ErrorCode::Busy,
                format!("{op}: a voiceover take is running"),
            ));
        }
        if self.any_show_running() {
            return Err(CoreError::new(
                ErrorCode::Busy,
                format!("{op}: a show is live"),
            ));
        }
        let countdown = request.countdown_s.unwrap_or(COUNTDOWN_S);
        if countdown > MAX_COUNTDOWN_S {
            return Err(invalid(format!("{op}: countdown_s must be 0 to 10")));
        }
        let (_, bundle, document) = self.video.document(op, session).await?;
        if !document.is_storyboard() {
            return Err(invalid(format!("{op}: only a storyboard can be narrated")));
        }
        let slides = slides_of(&document);
        if slides.is_empty() {
            return Err(invalid(format!("{op}: the storyboard has no slides")));
        }
        self.ensure_mic_permission().await?;
        let (media_id, media_rel) = next_take(&bundle, &document, self.services.mic.extension());
        let path = bundle.join(&media_rel);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display())))?;
        }
        let (level, sink) = level_cell();
        let mic_service = self.services.mic.clone();
        let device = self.settings.get().record_mic_device;
        let mic_path = path.clone();
        let mic = crate::real::blocking(move || {
            mic_service.start(device.as_deref(), &mic_path, true, sink)
        });
        let backend = self.video.backend();
        let surface = self.engine.presenter_slot().read().clone();
        let texture = request.texture;
        let presenter_bundle = bundle.clone();
        let presenter_doc = document.clone();
        let presenter = crate::real::blocking(move || {
            let mut presenter = backend.presenter(&presenter_bundle, &presenter_doc)?;
            if surface.is_some() {
                presenter.attach(texture, surface)?;
            }
            Ok(presenter)
        });
        let (mic, presenter) = tokio::join!(mic, presenter);
        let presenter = match presenter {
            Ok(presenter) => Some(presenter),
            Err(err) => {
                // The pass is still recorded; the window just shows nothing.
                log::warn!("narrate: no presenter: {err}");
                None
            }
        };
        let mic = mic?;
        let mut pass = Pass {
            session,
            slides,
            phase: NarratePhase::Countdown,
            countdown_until: Some(Instant::now() + Duration::from_secs(u64::from(countdown))),
            clock: Clock::default(),
            current: 0,
            slide_from_us: 0,
            shown: Vec::new(),
            live: AnnotDocument::new(1, 1, 1.0),
            drawn_at: HashMap::new(),
            left: Vec::new(),
            mic: Some(mic),
            media_id,
            media_rel,
            level,
            presenter,
            ticker: None,
        };
        pass.live = pass.blank();
        pass.show_current();
        if countdown == 0 {
            pass.go_live();
        }
        let state = pass.state();
        let pass = Arc::new(Mutex::new(pass));
        self.live.passes.lock().insert(session, pass.clone());
        self.narrate_emit(state.clone());
        let events = self.events.clone();
        let ticking = pass.clone();
        let handle = tokio::spawn(async move {
            loop {
                let wait = {
                    let p = ticking.lock();
                    match (p.phase, p.countdown_until) {
                        (NarratePhase::Countdown, Some(until)) => {
                            until.saturating_duration_since(Instant::now()).min(TICK)
                        }
                        _ => TICK,
                    }
                };
                tokio::time::sleep(wait).await;
                let state = {
                    let mut p = ticking.lock();
                    if p.phase == NarratePhase::Stopping {
                        break;
                    }
                    if p.phase == NarratePhase::Countdown
                        && p.countdown_until.is_some_and(|u| u <= Instant::now())
                    {
                        p.go_live();
                    }
                    p.state()
                };
                let _ = events.send(Event::NarrateState { state: Some(state) });
            }
        });
        pass.lock().ticker = Some(handle);
        Ok(state)
    }

    /// Run `change` on a running pass and announce the state.
    fn narrate_change(
        &self,
        op: &str,
        session: u64,
        change: impl FnOnce(&mut Pass) -> Result<(), CoreError>,
    ) -> Result<NarrateState, CoreError> {
        let pass = self.pass(op, session)?;
        let state = {
            let mut p = pass.lock();
            if p.phase == NarratePhase::Stopping {
                return Err(no_pass(op, session));
            }
            change(&mut p)?;
            p.state()
        };
        self.narrate_emit(state.clone());
        Ok(state)
    }

    /// Next slide (`narrate.next`); at the last one the pass ends as
    /// `narrate.stop` and the reply is the pass's last state (`stopping`).
    pub async fn narrate_next(&self, session: u64) -> Result<NarrateState, CoreError> {
        let op = "narrate.next";
        let pass = self.pass(op, session)?;
        let last = {
            let mut p = pass.lock();
            // A key during the countdown starts the pass.
            p.go_live();
            p.current + 1 >= p.slides.len()
        };
        if last {
            let mut state = pass.lock().state();
            state.state = NarratePhase::Stopping;
            self.narrate_end(session, true, op).await?;
            return Ok(state);
        }
        self.narrate_change(op, session, |p| {
            let next = p.current + 1;
            p.go_to(next);
            Ok(())
        })
    }

    /// Previous slide (`narrate.prev`); at the first, nothing.
    pub async fn narrate_prev(&self, session: u64) -> Result<NarrateState, CoreError> {
        self.narrate_change("narrate.prev", session, |p| {
            p.go_live();
            if p.current > 0 {
                let previous = p.current - 1;
                p.go_to(previous);
            }
            Ok(())
        })
    }

    /// Draw on the current slide (`narrate.annot`), in its pixels. An
    /// object is live from the first command that made it.
    pub async fn narrate_annot(
        &self,
        request: NarrateAnnotRequest,
    ) -> Result<NarrateAnnotReply, CoreError> {
        let op = "narrate.annot";
        if matches!(request.command, Command::SetCrop { .. }) {
            return Err(invalid(format!("{op}: no crop on a live slide")));
        }
        let mut touched = Vec::new();
        let state = self.narrate_change(op, request.session, |p| {
            let result = p
                .live
                .apply(&request.command)
                .map_err(|e| invalid(format!("{op}: {e}")))?;
            let now = p.clock.now_us();
            if let Some(id) = result {
                p.drawn_at.entry(id).or_insert(now);
                touched.push(id.0);
            }
            // Erased objects leave no trace.
            let objects: Vec<ObjectId> = p.live.objects.iter().map(|o| o.id).collect();
            p.drawn_at.retain(|id, _| objects.contains(id));
            let live = p.live.clone();
            if let Some(presenter) = p.presenter.as_mut() {
                presenter.set_live(&live);
            }
            Ok(())
        })?;
        Ok(NarrateAnnotReply { state, touched })
    }

    /// Every live annotation leaves now (`narrate.clear`).
    pub async fn narrate_clear(&self, session: u64) -> Result<NarrateState, CoreError> {
        self.narrate_change("narrate.clear", session, |p| {
            p.clear_live();
            let live = p.live.clone();
            if let Some(presenter) = p.presenter.as_mut() {
                presenter.set_live(&live);
            }
            Ok(())
        })
    }

    /// Pause the mic and the clock (`narrate.pause`); no gap is left.
    pub async fn narrate_pause(&self, session: u64) -> Result<NarrateState, CoreError> {
        self.narrate_change("narrate.pause", session, |p| {
            if p.phase == NarratePhase::Live {
                if let Some(mic) = &p.mic {
                    mic.pause_at(showoff_audio::host_time_ns());
                }
                p.clock.stop();
                p.phase = NarratePhase::Paused;
                if let Some(presenter) = p.presenter.as_mut()
                    && let Err(err) = presenter.pause()
                {
                    log::warn!("narrate: {err}");
                }
            }
            Ok(())
        })
    }

    /// Resume (`narrate.resume`).
    pub async fn narrate_resume(&self, session: u64) -> Result<NarrateState, CoreError> {
        self.narrate_change("narrate.resume", session, |p| {
            if p.phase == NarratePhase::Paused {
                if let Some(mic) = &p.mic {
                    mic.resume_at(showoff_audio::host_time_ns());
                }
                p.clock.start();
                p.phase = NarratePhase::Live;
                if let Some(presenter) = p.presenter.as_mut()
                    && let Err(err) = presenter.resume()
                {
                    log::warn!("narrate: {err}");
                }
            }
            Ok(())
        })
    }

    /// End the pass and replace the timeline (`narrate.stop`), one undo
    /// step; a pass under 1 s changes nothing.
    pub async fn narrate_stop(&self, session: u64) -> Result<VideoState, CoreError> {
        self.narrate_end(session, true, "narrate.stop").await
    }

    /// End the pass and change nothing (`narrate.cancel`); the take is
    /// deleted.
    pub async fn narrate_cancel(&self, session: u64) -> Result<VideoState, CoreError> {
        self.narrate_end(session, false, "narrate.cancel").await
    }

    async fn narrate_end(
        &self,
        session: u64,
        keep: bool,
        op: &'static str,
    ) -> Result<VideoState, CoreError> {
        let Some(pass) = self.live.passes.lock().remove(&session) else {
            return Err(no_pass(op, session));
        };
        let (mic, mut take, total_us, media_id, media_rel, state, presenter) = {
            let mut p = pass.lock();
            if p.phase != NarratePhase::Countdown {
                p.end_showing();
            }
            if let Some(mic) = &p.mic
                && p.phase == NarratePhase::Live
            {
                mic.pause_at(showoff_audio::host_time_ns());
            }
            p.clock.stop();
            p.phase = NarratePhase::Stopping;
            if let Some(ticker) = p.ticker.take() {
                ticker.abort();
            }
            let take = NarrationTake {
                voice: None,
                voice_offset_us: 0,
                shown: std::mem::take(&mut p.shown),
                annotations: std::mem::take(&mut p.left),
            };
            (
                p.mic.take(),
                take,
                p.clock.now_us(),
                p.media_id.clone(),
                p.media_rel.clone(),
                p.state(),
                p.presenter.take(),
            )
        };
        self.narrate_emit(state);
        // The presenter's threads and sound stop now.
        drop(presenter);
        let keep = keep && total_us >= MIN_PASS_US && !take.shown.is_empty();
        let done = match mic {
            Some(mic) if keep => Some(crate::real::blocking(move || mic.stop()).await),
            Some(mic) => {
                let _ = crate::real::blocking(move || {
                    mic.cancel();
                    Ok(())
                })
                .await;
                None
            }
            None => None,
        };
        self.emit(Event::NarrateState { state: None });
        if !keep {
            if total_us < MIN_PASS_US && op != "narrate.cancel" {
                log::info!("narrate: a pass of {total_us} us is discarded (under 1 s)");
            }
            return self.video.step(op, session, Step::EndGesture).await;
        }
        match done {
            Some(Ok(done)) if done.duration_us > 0 => {
                take.voice = Some(Media::voice(&media_id, &media_rel, done.duration_us));
            }
            Some(Ok(done)) => {
                let _ = std::fs::remove_file(&done.path);
            }
            Some(Err(err)) => log::warn!("narrate: the take is lost: {err}"),
            None => {}
        }
        let started = Instant::now();
        let state = self
            .video
            .apply(session, VideoCommand::Narration { take }, None)
            .await?;
        log::info!(
            "narrate: the pass is the timeline in {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        Ok(state)
    }

    /// The live annotations under a point on the current slide
    /// (`narrate.hit_test`), topmost first.
    pub async fn narrate_hit_test(
        &self,
        request: NarrateHitTestRequest,
    ) -> Result<EditHitTestReply, CoreError> {
        let op = "narrate.hit_test";
        if !(request.point.is_finite() && request.tolerance.is_finite()) {
            return Err(invalid(format!(
                "{op}: the point and the tolerance must be finite"
            )));
        }
        let pass = self.pass(op, request.session)?;
        let live = pass.lock().live.clone();
        let ids = showoff_craft::hit_test(&live, request.point, request.tolerance.max(0.0))
            .into_iter()
            .map(|id| id.0)
            .collect();
        Ok(EditHitTestReply { ids })
    }
}
