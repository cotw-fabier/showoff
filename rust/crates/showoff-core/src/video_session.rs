//! Video edit sessions: the document, its history, autosave, and the
//! engine preview (wave 20261130221546, decisions 1 to 3 and 8).
//!
//! # One thread
//!
//! Every video session lives on one worker thread, `showoff-video`, the
//! only place a session's engine side ([`VideoPreview`]) is called from.
//! The thread starts at the first `video.open`. The preview itself plays on
//! its own render loop (inside the engine); this thread only syncs it and
//! routes play, pause, seek and step to it.
//!
//! # A drag does not queue up
//!
//! As for stills: the worker takes everything waiting in one go, applies
//! every command to the history, syncs each changed session's project
//! **once**, and only then answers. A reply to `video.apply` means "the
//! change is in the project (and on screen when paused)".
//!
//! # Saving
//!
//! `project.json` is written 400 ms after the last change, and at the
//! latest 2 s after the first unsaved one, through one ordered queue.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

use parking_lot::{Mutex, RwLock};
use showoff_annot::{ObjectId, Point, Rect};
use showoff_dest::Image;
use showoff_timeline::{History, VideoCommand, VideoDocument};
use showoff_types::{CoreError, ErrorCode, Event, VideoState};
use tokio::sync::{broadcast, oneshot};

use crate::edit::{AUTOSAVE_MAX, AUTOSAVE_QUIET, SurfacePresenter, engine_error};
use crate::services::LibraryService;
use crate::video_backend::{AngleView, PlayheadSink, VideoBackend, VideoPreview};
use crate::video_fx::{Fx, FxLayers, FxSource};

type Reply<T> = oneshot::Sender<Result<T, CoreError>>;

/// Told when a queued save has been written.
pub(crate) type Saved = oneshot::Receiver<Result<(), CoreError>>;

/// Where the poster frame is taken from: half a second in, or the middle of
/// a shorter timeline.
pub(crate) fn poster_time(duration_us: i64) -> i64 {
    500_000.min(duration_us / 2).max(0)
}

fn no_session(op: &str, session: u64) -> CoreError {
    CoreError::new(
        ErrorCode::NotFound,
        format!("{op}: there is no video session {session}"),
    )
}

fn invalid(op: &str, message: impl std::fmt::Display) -> CoreError {
    CoreError::new(ErrorCode::InvalidArgument, format!("{op}: {message}"))
}

/// Whether two documents say the same thing (ids handed out aside).
pub(crate) fn same_content(a: &VideoDocument, b: &VideoDocument) -> bool {
    let mut b = b.clone();
    b.next_id = a.next_id;
    b.annotations.next_id = a.annotations.next_id;
    *a == b
}

/// What a session starts from.
pub(crate) struct OpenArgs {
    pub id: String,
    pub bundle: PathBuf,
    /// The document a never-edited recording gets (and `video.revert`
    /// returns to).
    pub fresh: VideoDocument,
    /// `project.json`, when there is one.
    pub stored: Option<String>,
    /// The primary video's size in pixels.
    pub video_px: (u32, u32),
    /// The display's frame, for a display recording without geometry.
    pub fallback: Option<showoff_fx::RectPt>,
}

/// What `video.close` leaves for the core to store.
pub(crate) struct Closed {
    pub id: String,
    /// How many changes the session made.
    pub revision: u64,
    /// Whether the document differs from the fresh one.
    pub edited: bool,
    /// Resolves once the document is in the bundle; `None` when it was.
    pub saved: Option<Saved>,
    /// The poster of the edited timeline, when the session changed it.
    pub poster: Option<Result<Image, CoreError>>,
}

/// An open session's document, for an export.
pub(crate) struct Snapshot {
    pub document: VideoDocument,
    pub layers: FxLayers,
    pub saved: Option<Saved>,
}

/// Step-like ops on a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    EndGesture,
    Undo,
    Redo,
    Revert,
}

/// Playback ops.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Transport {
    Play(f64),
    Pause,
    Seek { at_us: i64, scrub: bool },
    Frames(i32),
}

struct Save {
    id: String,
    /// A storyboard's length (ms), slide count and output size.
    storyboard: Option<(u64, u32, (u32, u32))>,
    /// A show's length (ms) and output size.
    show: Option<(u64, (u32, u32))>,
    json: String,
    edited: bool,
    changed_unix_ms: u64,
    done: Option<oneshot::Sender<Result<(), CoreError>>>,
}

async fn saver(
    library: Arc<dyn LibraryService>,
    mut saves: tokio::sync::mpsc::UnboundedReceiver<Save>,
) {
    while let Some(save) = saves.recv().await {
        let result = library
            .save_project(
                save.id.clone(),
                save.json,
                save.edited,
                save.changed_unix_ms,
            )
            .await
            .map(|_| ());
        if let Err(err) = &result {
            log::warn!("video: saving the project of {} failed: {err}", save.id);
        } else if let Some((duration_ms, slides, size)) = save.storyboard
            && let Err(err) = library
                .set_storyboard_info(save.id.clone(), duration_ms, slides, size)
                .await
        {
            log::warn!("video: storyboard info of {}: {err}", save.id);
        } else if let Some((duration_ms, size)) = save.show
            && let Err(err) = library
                .set_show_info(save.id.clone(), duration_ms, size)
                .await
        {
            log::warn!("video: show info of {}: {err}", save.id);
        }
        if let Some(done) = save.done {
            let _ = done.send(result);
        }
    }
}

type Work = Box<dyn FnOnce(&mut Worker) + Send>;

/// The core's handle on the video thread. Creating it starts nothing.
pub(crate) struct VideoHub {
    library: Arc<dyn LibraryService>,
    backend: Arc<dyn VideoBackend>,
    events: broadcast::Sender<Event>,
    presenter: Arc<RwLock<Option<SurfacePresenter>>>,
    cache_dir: PathBuf,
    worker: Mutex<Option<mpsc::Sender<Work>>>,
}

impl VideoHub {
    pub fn new(
        library: Arc<dyn LibraryService>,
        backend: Arc<dyn VideoBackend>,
        events: broadcast::Sender<Event>,
        presenter: Arc<RwLock<Option<SurfacePresenter>>>,
        cache_dir: PathBuf,
    ) -> Self {
        Self {
            library,
            backend,
            events,
            presenter,
            cache_dir,
            worker: Mutex::new(None),
        }
    }

    pub fn backend(&self) -> Arc<dyn VideoBackend> {
        self.backend.clone()
    }

    /// Whether the video thread runs.
    pub fn started(&self) -> bool {
        self.worker.lock().is_some()
    }

    fn sender(&self, start: bool) -> Result<Option<mpsc::Sender<Work>>, CoreError> {
        let mut slot = self.worker.lock();
        if let Some(sender) = &*slot {
            return Ok(Some(sender.clone()));
        }
        if !start {
            return Ok(None);
        }
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|e| engine_error("starting the video editor", e))?;
        let (jobs, inbox) = mpsc::channel::<Work>();
        let (saves, save_inbox) = tokio::sync::mpsc::unbounded_channel();
        let worker = Worker {
            sessions: HashMap::new(),
            next_session: 1,
            saves,
            events: self.events.clone(),
            presenter: self.presenter.clone(),
            backend: self.backend.clone(),
            cache_dir: self.cache_dir.clone(),
        };
        std::thread::Builder::new()
            .name("showoff-video".to_owned())
            .spawn(move || worker.run(inbox))
            .map_err(|e| engine_error("starting the video thread", e))?;
        runtime.spawn(saver(self.library.clone(), save_inbox));
        log::info!("video: thread started");
        *slot = Some(jobs.clone());
        Ok(Some(jobs))
    }

    /// Run `work` on the video thread and wait for what it sends back.
    /// `None` when the thread is not running and `start` is false.
    async fn ask<T: Send + 'static>(
        &self,
        start: bool,
        work: impl FnOnce(&mut Worker, Reply<T>) + Send + 'static,
    ) -> Result<Option<T>, CoreError> {
        let Some(sender) = self.sender(start)? else {
            return Ok(None);
        };
        let (reply, answer) = oneshot::channel();
        let job: Work = Box::new(move |worker| work(worker, reply));
        if sender.send(job).is_err() {
            *self.worker.lock() = None;
            return Err(engine_error("the video editor", "its thread has stopped"));
        }
        match answer.await {
            Ok(result) => result.map(Some),
            Err(_) => Err(engine_error("the video editor", "it dropped the call")),
        }
    }

    /// Work on one session; without a thread there are no sessions.
    async fn in_session<T: Send + 'static>(
        &self,
        op: &'static str,
        session: u64,
        work: impl FnOnce(&mut Worker, Reply<T>) + Send + 'static,
    ) -> Result<T, CoreError> {
        match self.ask(false, work).await? {
            Some(value) => Ok(value),
            None => Err(no_session(op, session)),
        }
    }

    pub async fn open(&self, args: OpenArgs) -> Result<VideoState, CoreError> {
        match self
            .ask(true, move |w, reply| {
                let result = w.open(args);
                let opened = result.as_ref().ok().map(|s| s.session);
                let _ = reply.send(result);
                // In the app the editor attaches a texture next.
                if let Some(session) = opened
                    && w.presenter.read().is_some()
                    && let Err(err) = w.ensure_preview(session)
                {
                    log::warn!("video: {err}");
                }
            })
            .await?
        {
            Some(state) => Ok(state),
            None => Err(engine_error("the video editor", "it is not running")),
        }
    }

    pub async fn apply(
        &self,
        session: u64,
        command: VideoCommand,
        gesture: Option<u64>,
    ) -> Result<VideoState, CoreError> {
        self.in_session("video.apply", session, move |w, reply| {
            match w.sessions.get_mut(&session) {
                Some(s) => {
                    let result = s.apply(&command, gesture);
                    s.deferred.push(Box::new(move || {
                        let _ = reply.send(result);
                    }));
                }
                None => {
                    let _ = reply.send(Err(no_session("video.apply", session)));
                }
            }
        })
        .await
    }

    pub async fn step(
        &self,
        op: &'static str,
        session: u64,
        step: Step,
    ) -> Result<VideoState, CoreError> {
        self.in_session(op, session, move |w, reply| {
            match w.sessions.get_mut(&session) {
                Some(s) => {
                    let state = s.step(step);
                    s.deferred.push(Box::new(move || {
                        let _ = reply.send(Ok(state));
                    }));
                }
                None => {
                    let _ = reply.send(Err(no_session(op, session)));
                }
            }
        })
        .await
    }

    pub async fn attach_texture(&self, session: u64, texture: i64) -> Result<(), CoreError> {
        self.in_session("video.attach_texture", session, move |w, reply| {
            let result = w.ensure_preview(session).and_then(|()| {
                let presenter = w.presenter.read().clone();
                let s = w.session("video.attach_texture", session)?;
                s.texture = Some(texture);
                match s.preview.as_mut() {
                    Some(preview) => preview.attach(texture, presenter),
                    None => Ok(()),
                }
            });
            let _ = reply.send(result);
        })
        .await
    }

    pub async fn hit_test(
        &self,
        session: u64,
        point: Point,
        tolerance: f64,
    ) -> Result<Vec<u64>, CoreError> {
        self.in_session("video.hit_test", session, move |w, reply| {
            let result = w
                .session("video.hit_test", session)
                .map(|s| s.hit_test(point, tolerance));
            let _ = reply.send(result);
        })
        .await
    }

    pub async fn transport(
        &self,
        op: &'static str,
        session: u64,
        transport: Transport,
    ) -> Result<VideoState, CoreError> {
        self.in_session(op, session, move |w, reply| {
            let _ = reply.send(w.transport(op, session, transport));
        })
        .await
    }

    pub async fn waveform(
        &self,
        session: u64,
        track: u64,
        buckets: u32,
    ) -> Result<Vec<f32>, CoreError> {
        self.in_session("video.waveform", session, move |w, reply| {
            let result = w.with_preview("video.waveform", session, |_, preview| {
                preview.waveform(track, buckets)
            });
            let _ = reply.send(result);
        })
        .await
    }

    pub async fn filmstrip(
        &self,
        session: u64,
        count: u32,
        height_px: u32,
    ) -> Result<Vec<(i64, PathBuf)>, CoreError> {
        self.in_session("video.filmstrip", session, move |w, reply| {
            let dir = w.cache_dir.join(format!("filmstrip-{session}"));
            let result = std::fs::create_dir_all(&dir)
                .map_err(|e| CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display())))
                .and_then(|()| {
                    w.with_preview("video.filmstrip", session, |_, preview| {
                        preview.filmstrip(count, height_px, &dir)
                    })
                });
            let _ = reply.send(result);
        })
        .await
    }

    /// The preview's render counters since the last call (benchmarks).
    pub async fn take_stats(&self, session: u64) -> Result<Option<String>, CoreError> {
        self.in_session("video.stats", session, move |w, reply| {
            let result = w
                .session("video.stats", session)
                .map(|s| s.preview.as_mut().and_then(|p| p.take_stats()));
            let _ = reply.send(result);
        })
        .await
    }

    pub async fn close(&self, session: u64) -> Result<Closed, CoreError> {
        self.in_session("video.close", session, move |w, reply| {
            let _ = reply.send(w.close(session));
        })
        .await
    }

    /// Show `document` in the session's preview instead of the history's
    /// (a voiceover mutes the voice track this way, outside undo); `None`
    /// goes back to the history's document.
    pub async fn preview_override(
        &self,
        op: &'static str,
        session: u64,
        document: Option<VideoDocument>,
    ) -> Result<(), CoreError> {
        self.in_session(op, session, move |w, reply| {
            let result = w.with_preview(op, session, |s, preview| match document {
                Some(document) => {
                    s.fx.refresh(&document);
                    preview.sync(&document, &s.fx.layers)
                }
                None => {
                    s.sync_due = true;
                    Ok(())
                }
            });
            let _ = reply.send(result);
        })
        .await
    }

    /// When the preview's sound for timeline `t_us` is heard (host ns), if
    /// it can tell.
    pub async fn heard_at(&self, session: u64, t_us: i64) -> Option<u64> {
        self.in_session("voice", session, move |w, reply| {
            let at = w
                .session("voice", session)
                .ok()
                .and_then(|s| s.preview.as_ref())
                .and_then(|p| p.heard_at_host_ns(t_us));
            let _ = reply.send(Ok(at));
        })
        .await
        .ok()
        .flatten()
    }

    /// A session's capture id, bundle and document as they are now.
    pub async fn document(
        &self,
        op: &'static str,
        session: u64,
    ) -> Result<(String, PathBuf, VideoDocument), CoreError> {
        self.in_session(op, session, move |w, reply| {
            let result = w
                .session(op, session)
                .map(|s| (s.id.clone(), s.bundle.clone(), s.history.document().clone()));
            let _ = reply.send(result);
        })
        .await
    }

    /// The document of `id` as an open session has it (save queued first).
    pub async fn snapshot(&self, id: &str) -> Result<Option<Snapshot>, CoreError> {
        let id = id.to_owned();
        Ok(self
            .ask(false, move |w, reply| {
                let saves = w.saves.clone();
                let found = w.sessions.values_mut().find(|s| s.id == id).map(|s| {
                    s.fx.refresh(s.history.document());
                    let saved = s.unsaved().then(|| s.queue_save(&saves, true)).flatten();
                    Snapshot {
                        document: s.history.document().clone(),
                        layers: s.fx.layers.clone(),
                        saved,
                    }
                });
                let _ = reply.send(Ok(found));
            })
            .await?
            .flatten())
    }

    /// Open a show session's angle viewer into `texture`
    /// (`video.angles_attach`); drawn at the playhead now, then on every
    /// playhead move and edit.
    pub async fn angles_attach(
        &self,
        session: u64,
        texture: i64,
        width: u32,
    ) -> Result<showoff_types::AnglesInfo, CoreError> {
        let op = "video.angles_attach";
        self.in_session(op, session, move |w, reply| {
            let backend = w.backend.clone();
            let presenter = w.presenter.read().clone();
            let result = w.session(op, session).and_then(|s| {
                let document = s.history.document();
                if !document.is_show() {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        format!("{op}: only a show has angles"),
                    ));
                }
                // The old grid lets go of its texture first.
                *s.angles.write() = None;
                let grid = backend.angle_grid(&s.bundle, document, width)?;
                if presenter.is_some() {
                    grid.attach(texture, presenter)?;
                }
                let at = match &s.preview {
                    Some(preview) => preview.position().0,
                    None => s.playhead_us,
                };
                grid.render(at)?;
                let layout = grid.layout();
                *s.angles.write() = Some(grid);
                Ok(layout)
            });
            let _ = reply.send(result);
        })
        .await
    }

    /// Stop drawing the angle viewer (`video.angles_detach`).
    pub async fn angles_detach(&self, session: u64) -> Result<(), CoreError> {
        let op = "video.angles_detach";
        self.in_session(op, session, move |w, reply| {
            let result = w.session(op, session).map(|s| {
                *s.angles.write() = None;
            });
            let _ = reply.send(result);
        })
        .await
    }

    /// The session that has `id` open, if one has.
    pub async fn session_of(&self, id: &str) -> Option<u64> {
        let id = id.to_owned();
        self.ask(false, move |w, reply| {
            let found = w.sessions.values().find(|s| s.id == id).map(|s| s.session);
            let _ = reply.send(Ok(found));
        })
        .await
        .ok()
        .flatten()
        .flatten()
    }

    /// Whether a session has `id` open with a document that differs from
    /// the fresh one. `None` when no session has it.
    pub async fn edited(&self, id: &str) -> Option<bool> {
        let id = id.to_owned();
        self.ask(false, move |w, reply| {
            let found = w
                .sessions
                .values()
                .find(|s| s.id == id)
                .map(|s| !same_content(s.history.document(), &s.fresh));
            let _ = reply.send(Ok(found));
        })
        .await
        .ok()
        .flatten()
        .flatten()
    }

    /// End the session editing `id` without saving (it was deleted).
    pub async fn discard(&self, id: &str) -> Option<u64> {
        let id = id.to_owned();
        self.ask(false, move |w, reply| {
            let session = w.sessions.values().find(|s| s.id == id).map(|s| s.session);
            if let Some(mut gone) = session.and_then(|session| w.sessions.remove(&session)) {
                for deferred in gone.deferred.drain(..) {
                    deferred();
                }
                w.remove_cache(gone.session);
            }
            let _ = reply.send(Ok(session));
        })
        .await
        .ok()
        .flatten()
        .flatten()
    }
}

// ------------------------------------------------------------------ worker

struct VSession {
    session: u64,
    id: String,
    bundle: PathBuf,
    history: History,
    fresh: VideoDocument,
    fx: Fx,
    revision: u64,
    saved_revision: u64,
    first_unsaved: Option<Instant>,
    last_change: Option<Instant>,
    last_change_unix_ms: u64,
    announced_revision: u64,
    preview: Option<Box<dyn VideoPreview>>,
    texture: Option<i64>,
    /// The project lags the document.
    sync_due: bool,
    /// Where the playhead is when there is no preview, and the last rate.
    playhead_us: i64,
    rate: f64,
    deferred: Vec<Box<dyn FnOnce() + Send>>,
    /// A show's angle viewer, also told every playhead move.
    angles: AngleSlot,
}

/// Where a session's angle viewer is, shared with its playhead sink.
type AngleSlot = Arc<RwLock<Option<Arc<dyn AngleView>>>>;

impl VSession {
    fn state(&self, full: bool) -> VideoState {
        let document = self.history.document();
        let (playhead_us, playing) = match &self.preview {
            Some(preview) => preview.position(),
            None => (self.playhead_us, false),
        };
        VideoState {
            session: self.session,
            id: self.id.clone(),
            revision: self.revision,
            document: full.then(|| {
                serde_json::from_str(&document.to_json()).unwrap_or(serde_json::Value::Null)
            }),
            duration_us: document.duration_us(),
            playhead_us,
            playing,
            rate: self.rate,
            output_width_px: document.output.width_px,
            output_height_px: document.output.height_px,
            bounds: full.then(|| self.bounds(playhead_us)),
            touched: None,
            cursor_available: self.fx.available,
            cursor_note: self.fx.note.clone().filter(|_| !self.fx.available),
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
        }
    }

    /// Bounds of the annotations visible at timeline `t_us`, as drawn
    /// there (their keyframed motion applied), in source pixels.
    fn bounds(&self, t_us: i64) -> std::collections::BTreeMap<u64, Rect> {
        let document = self.history.document();
        let visible = document.visible_annotations(t_us);
        showoff_craft::measured_bounds(&document.annotations)
            .into_iter()
            .filter(|(id, _)| visible.contains(id))
            .map(|(id, rect)| {
                // Each annotation in its own media's source time (a
                // storyboard has no primary recording).
                let rect = annotation_source_us(document, id, t_us)
                    .and_then(|source_us| document.annotation_transform(id, source_us))
                    .map_or(rect, |t| t.apply_rect(rect));
                (id.0, rect)
            })
            .collect()
    }

    fn hit_test(&self, point: Point, tolerance: f64) -> Vec<u64> {
        let document = self.history.document();
        let t_us = match &self.preview {
            Some(preview) => preview.position().0,
            None => self.playhead_us,
        };
        let rest: HashMap<ObjectId, Rect> = showoff_craft::measured_bounds(&document.annotations)
            .into_iter()
            .collect();
        let mut hits = Vec::new();
        for id in document.visible_annotations(t_us).into_iter().rev() {
            let Some(bounds) = rest.get(&id) else {
                continue;
            };
            let transform = annotation_source_us(document, id, t_us)
                .and_then(|source_us| document.annotation_transform(id, source_us));
            let local = match transform {
                Some(t) => t.inverse_point(point, bounds.center()),
                None => point,
            };
            let mut one = document.annotations.clone();
            one.objects.retain(|o| o.id == id);
            if !showoff_craft::hit_test(&one, local, tolerance).is_empty() {
                hits.push(id.0);
            }
        }
        hits
    }

    fn changed(&mut self, now: Instant) {
        self.revision += 1;
        self.sync_due = true;
        self.first_unsaved.get_or_insert(now);
        self.last_change = Some(now);
        self.last_change_unix_ms = crate::now_unix_ms();
    }

    fn unsaved(&self) -> bool {
        self.revision != self.saved_revision
    }

    fn save_at(&self) -> Option<Instant> {
        if !self.unsaved() {
            return None;
        }
        let quiet = self.last_change.map(|at| at + AUTOSAVE_QUIET);
        let latest = self.first_unsaved.map(|at| at + AUTOSAVE_MAX);
        match (quiet, latest) {
            (Some(quiet), Some(latest)) => Some(quiet.min(latest)),
            (one, other) => one.or(other),
        }
    }

    fn apply(
        &mut self,
        command: &VideoCommand,
        gesture: Option<u64>,
    ) -> Result<VideoState, CoreError> {
        let before = self.history.document().clone();
        // Effects need fresh layers when the command itself needs them
        // (auto zoom reads the cursor path).
        self.fx.refresh(&before);
        let applied = self
            .history
            .apply_in_gesture_with(command, gesture, &self.fx)
            .map_err(|e| invalid("video.apply", e))?;
        if *self.history.document() != before {
            self.changed(Instant::now());
            self.fx.refresh(self.history.document());
        }
        let mut state = self.state(gesture.is_none());
        state.touched = Some(applied.touched);
        Ok(state)
    }

    fn step(&mut self, step: Step) -> VideoState {
        let now = Instant::now();
        let changed = match step {
            Step::EndGesture => {
                self.history.end_gesture();
                false
            }
            Step::Undo => self.history.undo(),
            Step::Redo => self.history.redo(),
            Step::Revert => {
                self.history.end_gesture();
                let fresh = self.fresh.clone();
                let changed = self.history.replace(fresh);
                self.history.end_gesture();
                changed
            }
        };
        if changed {
            self.changed(now);
            self.fx.refresh(self.history.document());
        }
        self.state(true)
    }

    fn queue_save(
        &mut self,
        saves: &tokio::sync::mpsc::UnboundedSender<Save>,
        acknowledge: bool,
    ) -> Option<Saved> {
        let document = self.history.document();
        let (done, saved) = if acknowledge {
            let (done, saved) = oneshot::channel();
            (Some(done), Some(saved))
        } else {
            (None, None)
        };
        let save = Save {
            id: self.id.clone(),
            storyboard: document.is_storyboard().then(|| {
                (
                    u64::try_from(document.duration_us() / 1000).unwrap_or(0),
                    u32::try_from(document.slides().len()).unwrap_or(u32::MAX),
                    (document.output.width_px, document.output.height_px),
                )
            }),
            show: document.is_show().then(|| {
                (
                    u64::try_from(document.duration_us() / 1000).unwrap_or(0),
                    (document.output.width_px, document.output.height_px),
                )
            }),
            json: document.to_json(),
            edited: !same_content(document, &self.fresh),
            changed_unix_ms: self.last_change_unix_ms,
            done,
        };
        if saves.send(save).is_err() {
            log::warn!("video: the save task is gone; {} was not saved", self.id);
        }
        self.saved_revision = self.revision;
        self.first_unsaved = None;
        saved
    }

    /// Bring the preview's project in line with the document.
    fn sync(&mut self) {
        if !self.sync_due {
            return;
        }
        self.sync_due = false;
        let Some(preview) = self.preview.as_mut() else {
            return;
        };
        let document = self.history.document();
        self.fx.refresh(document);
        let started = Instant::now();
        if let Err(err) = preview.sync(document, &self.fx.layers) {
            log::warn!("video: session {}: sync failed: {err}", self.session);
        }
        if let Some(grid) = self.angles.read().as_ref() {
            match grid.sync(document) {
                Ok(_) => grid.request(preview.position().0),
                Err(err) => log::warn!("video: session {}: angles: {err}", self.session),
            }
        }
        log::debug!(
            "video: session {} synced in {:.1} ms",
            self.session,
            started.elapsed().as_secs_f64() * 1000.0
        );
    }
}

/// The document a session starts from: the stored one when it is usable,
/// otherwise the fresh one.
fn starting_document(args: &OpenArgs) -> VideoDocument {
    if let Some(stored) = &args.stored {
        match VideoDocument::from_json(stored) {
            Ok(document) if document.primary == args.fresh.primary => return document,
            Ok(_) => log::warn!(
                "video: the project of {} is for other media; starting afresh",
                args.id
            ),
            Err(e) => log::warn!(
                "video: the project of {} is unusable ({e}); starting afresh",
                args.id
            ),
        }
    }
    args.fresh.clone()
}

struct Worker {
    sessions: HashMap<u64, VSession>,
    next_session: u64,
    saves: tokio::sync::mpsc::UnboundedSender<Save>,
    events: broadcast::Sender<Event>,
    presenter: Arc<RwLock<Option<SurfacePresenter>>>,
    backend: Arc<dyn VideoBackend>,
    cache_dir: PathBuf,
}

impl Worker {
    fn run(mut self, inbox: mpsc::Receiver<Work>) {
        loop {
            let mut batch = Vec::new();
            let first = match self.next_deadline() {
                Some(deadline) => {
                    inbox.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                }
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match first {
                Ok(job) => batch.push(job),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            batch.extend(inbox.try_iter());
            let round = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.round(batch);
            }));
            if round.is_err() {
                log::error!("video: the engine panicked; previews are reopened when needed");
                for s in self.sessions.values_mut() {
                    s.preview = None;
                    s.sync_due = false;
                    s.deferred.clear();
                }
            }
        }
        for s in self.sessions.values_mut() {
            if s.unsaved() {
                s.queue_save(&self.saves, false);
            }
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.sessions.values().filter_map(VSession::save_at).min()
    }

    fn round(&mut self, batch: Vec<Work>) {
        for work in batch {
            work(self);
        }
        for s in self.sessions.values_mut() {
            s.sync();
            for deferred in std::mem::take(&mut s.deferred) {
                deferred();
            }
        }
        self.housekeeping();
    }

    fn housekeeping(&mut self) {
        let now = Instant::now();
        for s in self.sessions.values_mut() {
            if s.revision != s.announced_revision {
                s.announced_revision = s.revision;
                let _ = self.events.send(Event::VideoChanged {
                    session: s.session,
                    revision: s.revision,
                    can_undo: s.history.can_undo(),
                    can_redo: s.history.can_redo(),
                });
            }
            if s.save_at().is_some_and(|at| at <= now) {
                s.queue_save(&self.saves, false);
            }
        }
    }

    fn session(&mut self, op: &str, session: u64) -> Result<&mut VSession, CoreError> {
        self.sessions
            .get_mut(&session)
            .ok_or_else(|| no_session(op, session))
    }

    fn open(&mut self, args: OpenArgs) -> Result<VideoState, CoreError> {
        if let Some(open) = self.sessions.values().find(|s| s.id == args.id) {
            return Ok(open.state(true));
        }
        let document = starting_document(&args);
        let source = FxSource::load(&args.bundle, args.video_px, args.fallback);
        let fx = source.layers(&document);
        let session = self.next_session;
        self.next_session += 1;
        let opened = VSession {
            session,
            id: args.id,
            bundle: args.bundle,
            history: History::new(document),
            fresh: args.fresh,
            fx,
            revision: 0,
            saved_revision: 0,
            first_unsaved: None,
            last_change: None,
            last_change_unix_ms: 0,
            announced_revision: 0,
            preview: None,
            texture: None,
            sync_due: false,
            playhead_us: 0,
            rate: 1.0,
            deferred: Vec::new(),
            angles: Arc::default(),
        };
        let state = opened.state(true);
        log::info!("video: session {session} opened on {}", opened.id);
        self.sessions.insert(session, opened);
        Ok(state)
    }

    /// Open the session's preview if it has none: builds the engine
    /// project, which takes a while the first time.
    fn ensure_preview(&mut self, session: u64) -> Result<(), CoreError> {
        let backend = self.backend.clone();
        let events = self.events.clone();
        let s = self.session("video", session)?;
        if s.preview.is_some() {
            return Ok(());
        }
        let started = Instant::now();
        let angles = s.angles.clone();
        let playhead: PlayheadSink = Arc::new(move |at_us, playing| {
            if let Some(grid) = angles.read().as_ref() {
                grid.request(at_us);
            }
            let _ = events.send(Event::VideoPlayhead {
                session,
                at_us,
                playing,
            });
        });
        s.fx.refresh(s.history.document());
        let mut preview = backend.open(&s.bundle, s.history.document(), &s.fx.layers, playhead)?;
        if s.playhead_us > 0
            && let Err(err) = preview.seek(s.playhead_us, false)
        {
            log::warn!("video: session {session}: {err}");
        }
        log::info!(
            "video: preview of session {session} opened in {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        s.preview = Some(preview);
        s.sync_due = false;
        Ok(())
    }

    /// Run `work` on the session's preview, opening it and syncing first.
    fn with_preview<T>(
        &mut self,
        op: &str,
        session: u64,
        work: impl FnOnce(&mut VSession, &mut dyn VideoPreview) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        self.ensure_preview(session)?;
        let s = self.session(op, session)?;
        s.sync();
        let mut preview = s
            .preview
            .take()
            .ok_or_else(|| engine_error(op, "the preview is gone"))?;
        let result = work(s, preview.as_mut());
        s.preview = Some(preview);
        result
    }

    fn transport(
        &mut self,
        op: &'static str,
        session: u64,
        transport: Transport,
    ) -> Result<VideoState, CoreError> {
        let duration = self.session(op, session)?.history.document().duration_us();
        if let Transport::Play(rate) = transport
            && !(rate.is_finite() && rate != 0.0 && (-8.0..=8.0).contains(&rate))
        {
            return Err(invalid(op, "rate must be -8 to 8 and not 0"));
        }
        self.with_preview(op, session, |s, preview| {
            match transport {
                Transport::Play(rate) => {
                    s.rate = rate;
                    preview.play(rate)?;
                }
                Transport::Pause => preview.pause()?,
                Transport::Seek { at_us, scrub } => {
                    preview.seek(at_us.clamp(0, duration.max(0)), scrub)?;
                }
                Transport::Frames(frames) => preview.step(frames)?,
            }
            s.playhead_us = preview.position().0;
            Ok(())
        })?;
        Ok(self.session(op, session)?.state(false))
    }

    fn remove_cache(&self, session: u64) {
        let dir = self.cache_dir.join(format!("filmstrip-{session}"));
        if dir.exists()
            && let Err(e) = std::fs::remove_dir_all(&dir)
        {
            log::debug!("video: {}: {e}", dir.display());
        }
    }

    fn close(&mut self, session: u64) -> Result<Closed, CoreError> {
        let mut s = self
            .sessions
            .remove(&session)
            .ok_or_else(|| no_session("video.close", session))?;
        for deferred in s.deferred.drain(..) {
            deferred();
        }
        // The preview's memory back before the poster render takes its own.
        *s.angles.write() = None;
        s.preview = None;
        self.remove_cache(session);
        let saved = s
            .unsaved()
            .then(|| s.queue_save(&self.saves, true))
            .flatten();
        let document = s.history.document();
        let edited = !same_content(document, &s.fresh);
        let poster = (s.revision > 0).then(|| {
            s.fx.refresh(document);
            let at = poster_time(document.duration_us());
            self.backend.frame(&s.bundle, document, &s.fx.layers, at)
        });
        log::info!("video: session {session} closed at revision {}", s.revision);
        Ok(Closed {
            id: s.id,
            revision: s.revision,
            edited,
            saved,
            poster,
        })
    }
}

/// The source time of an annotation's own media at timeline `t_us` (the
/// primary recording when it names none).
fn annotation_source_us(document: &VideoDocument, id: ObjectId, t_us: i64) -> Option<i64> {
    let object = document.annotations.object(id)?;
    let media = object.media.as_deref().or(document.primary.as_deref())?;
    document.timeline_to_source_in(media, t_us)
}
