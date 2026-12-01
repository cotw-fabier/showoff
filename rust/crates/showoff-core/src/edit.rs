//! Edit sessions: the document, its history and its picture.
//!
//! The core owns the document (wave 20261130164613, decision 1). A session
//! holds one capture's `showoff_annot::History` and, once a texture is
//! attached, a `showoff_craft::StillPreview` that draws it.
//!
//! # One thread
//!
//! Everything in `showoff-craft` blocks, and two threads compositing on one
//! wgpu device panic. So every session lives on a single worker thread,
//! `showoff-engine`, which is the only place the engine is ever called from:
//! previews, the export render and the render at close. The thread starts at
//! the first edit op or the first export of an edited capture, never before;
//! capturing does not know it exists.
//!
//! # A drag does not queue up
//!
//! A drag sends `edit.apply` at up to 120 Hz. The worker takes everything
//! that is waiting in one go, applies every command to the history (that is
//! microseconds), then draws each changed session **once**, in its latest
//! state, presents the frame, and only then answers the calls. So when
//! drawing is slower than the calls arrive, frames are skipped and the queue
//! stays empty; and a reply means "this change is on screen".
//!
//! # Saving
//!
//! The document is written to the bundle a moment after the last change
//! ([`AUTOSAVE_QUIET`]), and at the latest [`AUTOSAVE_MAX`] after the first
//! unsaved one. All writes go through one queue to one task, in order, so an
//! older save can never land on top of a newer one.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};
use showoff_annot::{Command, Document, History, ObjectId, Point, Rect};
use showoff_craft::{Gpu, StillPreview};
use showoff_types::{CoreError, EditState, ErrorCode, Event};
use tokio::sync::{broadcast, oneshot};

use crate::services::LibraryService;

/// Shows a frame: called with the texture id given to `edit.attach_texture`
/// and a borrowed (+0) `IOSurfaceRef` that is valid for the call. Runs on
/// the engine thread after every frame; retain the surface to keep it.
/// Three surfaces rotate, so a surface must not be held beyond the next two
/// presents.
pub type SurfacePresenter = Arc<dyn Fn(i64, *mut c_void) + Send + Sync>;

/// How long after the last change the document is written to the bundle.
pub const AUTOSAVE_QUIET: Duration = Duration::from_millis(400);
/// The longest a change stays unsaved while changes keep coming.
pub const AUTOSAVE_MAX: Duration = Duration::from_secs(2);
/// How long a session sits idle before the preview finishes the work a
/// frame leaves for later (`StillPreview::settle`).
const SETTLE_IDLE: Duration = Duration::from_millis(250);
/// The gesture number `edit.revert` uses to make its two commands one step.
const REVERT_GESTURE: u64 = u64::MAX;
/// How many latency samples are kept for [`EditLatency`].
const LATENCY_SAMPLES: usize = 1 << 16;

// ------------------------------------------------------------ measurement

/// Every object's bounds in base-image pixels, by id, as the engine lays
/// them out (text and callouts measured, not estimated).
///
/// The one place bounds come from.
pub(crate) fn object_bounds(document: &Document) -> BTreeMap<u64, Rect> {
    showoff_craft::measured_bounds(document)
        .into_iter()
        .map(|(id, rect)| (id.0, rect))
        .collect()
}

/// The objects under a point, topmost first. The one place hit testing
/// comes from, like [`object_bounds`].
pub(crate) fn objects_at(document: &Document, point: Point, tolerance: f64) -> Vec<u64> {
    showoff_craft::hit_test(document, point, tolerance)
        .into_iter()
        .map(|id| id.0)
        .collect()
}

/// Whether a document changes the picture at all. A capture whose document
/// has no objects and no crop counts as unedited.
pub(crate) fn has_edits(document: &Document) -> bool {
    !document.objects.is_empty() || document.crop.is_some()
}

pub(crate) fn engine_error(what: &str, error: impl std::fmt::Display) -> CoreError {
    CoreError::new(ErrorCode::Engine, format!("{what}: {error}"))
}

fn no_session(session: u64) -> CoreError {
    CoreError::new(ErrorCode::NotFound, format!("no edit session {session}"))
}

// ----------------------------------------------------------------- latency

/// How long changes took to reach the screen, since the last time this was
/// taken. Only frames that were presented count (a session with a texture
/// attached and a presenter set).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EditLatency {
    /// One entry per `edit.apply` (or undo, redo, revert) whose frame was
    /// presented: from the call arriving in the core to the presenter
    /// returning, in milliseconds.
    pub apply_to_present_ms: Vec<f64>,
    /// One entry per frame presented: what the preview spent on it, in
    /// milliseconds.
    pub frame_ms: Vec<f64>,
    /// Calls counted in `apply_to_present_ms`, including any that fell off
    /// the end of the log.
    pub calls: u64,
    /// Frames drawn for them. Fewer than `calls` when drawing was slower
    /// than the calls arrived and several shared a frame.
    pub frames: u64,
}

#[derive(Default)]
struct LatencyLog {
    apply_to_present_ms: VecDeque<f64>,
    frame_ms: VecDeque<f64>,
    calls: u64,
    frames: u64,
}

impl LatencyLog {
    fn push(queue: &mut VecDeque<f64>, value: f64) {
        if queue.len() == LATENCY_SAMPLES {
            queue.pop_front();
        }
        queue.push_back(value);
    }
}

// -------------------------------------------------------------------- jobs

type Reply<T> = oneshot::Sender<Result<T, CoreError>>;

/// Told when a queued save has been written.
pub(crate) type Saved = oneshot::Receiver<Result<(), CoreError>>;

/// What `edit.close` leaves for the core to store.
pub(crate) struct Closed {
    pub id: String,
    /// How many changes the session made.
    pub revision: u64,
    /// Whether the document changes the picture.
    pub edited: bool,
    /// Resolves once the document is in the bundle; `None` when it already
    /// was.
    pub saved: Option<Saved>,
    /// The edited picture, when `edited`.
    pub image: Option<Result<showoff_craft::Image, CoreError>>,
}

/// A step that changes the document without a command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    EndGesture,
    Undo,
    Redo,
    Revert,
}

enum Job {
    Open {
        id: String,
        base: PathBuf,
        scale: f64,
        stored: Option<String>,
        reply: Reply<EditState>,
    },
    Apply {
        session: u64,
        command: Box<Command>,
        gesture: Option<u64>,
        arrived: Instant,
        reply: Reply<EditState>,
    },
    Step {
        session: u64,
        step: Step,
        arrived: Instant,
        reply: Reply<EditState>,
    },
    AttachTexture {
        session: u64,
        texture: i64,
        reply: Reply<()>,
    },
    HitTest {
        session: u64,
        point: Point,
        tolerance: f64,
        reply: Reply<Vec<u64>>,
    },
    Close {
        session: u64,
        reply: Reply<Closed>,
    },
    /// The capture's document as it is now, if a session has it open; queues
    /// a save of it first.
    Flush {
        id: String,
        reply: Reply<Option<(Document, Option<Saved>)>>,
    },
    /// The capture is gone: end its session without saving.
    Discard {
        id: String,
        reply: Reply<Option<u64>>,
    },
    Render {
        document: Box<Document>,
        base: PathBuf,
        reply: Reply<showoff_craft::Image>,
    },
}

/// One write of a document to its bundle.
struct Save {
    id: String,
    json: String,
    edited: bool,
    done: Option<oneshot::Sender<Result<(), CoreError>>>,
}

/// Writes documents in the order they were queued.
async fn saver(
    library: Arc<dyn LibraryService>,
    mut saves: tokio::sync::mpsc::UnboundedReceiver<Save>,
) {
    while let Some(save) = saves.recv().await {
        let result = library
            .save_document(save.id.clone(), save.json, save.edited)
            .await
            .map(|_| ());
        if let Err(err) = &result {
            log::warn!("edit: saving the document of {} failed: {err}", save.id);
        }
        if let Some(done) = save.done {
            // The asker may have gone away; the save happened either way.
            let _ = done.send(result);
        }
    }
}

// ------------------------------------------------------------------ handle

/// The core's handle on the engine thread. Creating it starts nothing.
pub(crate) struct Engine {
    library: Arc<dyn LibraryService>,
    events: broadcast::Sender<Event>,
    presenter: Arc<RwLock<Option<SurfacePresenter>>>,
    latency: Arc<Mutex<LatencyLog>>,
    worker: Mutex<Option<mpsc::Sender<Job>>>,
}

impl Engine {
    pub fn new(library: Arc<dyn LibraryService>, events: broadcast::Sender<Event>) -> Self {
        Self {
            library,
            events,
            presenter: Arc::new(RwLock::new(None)),
            latency: Arc::new(Mutex::new(LatencyLog::default())),
            worker: Mutex::new(None),
        }
    }

    /// Whether the engine thread has been started.
    pub fn started(&self) -> bool {
        self.worker.lock().is_some()
    }

    /// The presenter slot, shared with the video sessions.
    pub fn presenter_slot(&self) -> Arc<RwLock<Option<SurfacePresenter>>> {
        self.presenter.clone()
    }

    pub fn set_presenter(&self, presenter: Option<SurfacePresenter>) {
        *self.presenter.write() = presenter;
    }

    pub fn take_latency(&self) -> EditLatency {
        let mut log = self.latency.lock();
        let taken = std::mem::take(&mut *log);
        EditLatency {
            apply_to_present_ms: taken.apply_to_present_ms.into(),
            frame_ms: taken.frame_ms.into(),
            calls: taken.calls,
            frames: taken.frames,
        }
    }

    /// The way to the engine thread, starting it if `start` and it is not
    /// running. Must be called on the core runtime: the save task is spawned
    /// there.
    fn sender(&self, start: bool) -> Result<Option<mpsc::Sender<Job>>, CoreError> {
        let mut slot = self.worker.lock();
        if let Some(sender) = &*slot {
            return Ok(Some(sender.clone()));
        }
        if !start {
            return Ok(None);
        }
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|e| engine_error("starting the engine", e))?;
        let (jobs, inbox) = mpsc::channel();
        let (saves, save_inbox) = tokio::sync::mpsc::unbounded_channel();
        let worker = Worker {
            sessions: HashMap::new(),
            next_session: 1,
            saves,
            events: self.events.clone(),
            presenter: self.presenter.clone(),
            latency: self.latency.clone(),
            gpu: None,
        };
        std::thread::Builder::new()
            .name("showoff-engine".to_owned())
            .spawn(move || worker.run(inbox))
            .map_err(|e| engine_error("starting the engine thread", e))?;
        runtime.spawn(saver(self.library.clone(), save_inbox));
        log::info!("edit: engine thread started");
        *slot = Some(jobs.clone());
        Ok(Some(jobs))
    }

    /// Send a job and wait for its answer. `None` when the engine is not
    /// running and `start` is false.
    async fn ask<T>(
        &self,
        start: bool,
        job: impl FnOnce(Reply<T>) -> Job,
    ) -> Result<Option<T>, CoreError> {
        let Some(sender) = self.sender(start)? else {
            return Ok(None);
        };
        let (reply, answer) = oneshot::channel();
        if sender.send(job(reply)).is_err() {
            // The thread is gone (it can only have died). The next call
            // starts a new one; the sessions it held are lost.
            *self.worker.lock() = None;
            return Err(engine_error("the engine", "its thread has stopped"));
        }
        match answer.await {
            Ok(result) => result.map(Some),
            Err(_) => Err(engine_error("the engine", "it dropped the call")),
        }
    }

    /// Send a job, starting the engine for it.
    async fn must<T>(&self, job: impl FnOnce(Reply<T>) -> Job) -> Result<T, CoreError> {
        match self.ask(true, job).await? {
            Some(value) => Ok(value),
            None => Err(engine_error("the engine", "it is not running")),
        }
    }

    /// Send a job about a session. Without an engine there are no sessions:
    /// say so rather than start one.
    async fn in_session<T>(
        &self,
        session: u64,
        job: impl FnOnce(Reply<T>) -> Job,
    ) -> Result<T, CoreError> {
        match self.ask(false, job).await? {
            Some(value) => Ok(value),
            None => Err(no_session(session)),
        }
    }

    pub async fn open(
        &self,
        id: String,
        base: PathBuf,
        scale: f64,
        stored: Option<String>,
    ) -> Result<EditState, CoreError> {
        self.must(|reply| Job::Open {
            id,
            base,
            scale,
            stored,
            reply,
        })
        .await
    }

    pub async fn apply(
        &self,
        session: u64,
        command: Command,
        gesture: Option<u64>,
    ) -> Result<EditState, CoreError> {
        let arrived = Instant::now();
        self.in_session(session, |reply| Job::Apply {
            session,
            command: Box::new(command),
            gesture,
            arrived,
            reply,
        })
        .await
    }

    pub async fn step(&self, session: u64, step: Step) -> Result<EditState, CoreError> {
        let arrived = Instant::now();
        self.in_session(session, |reply| Job::Step {
            session,
            step,
            arrived,
            reply,
        })
        .await
    }

    pub async fn attach_texture(&self, session: u64, texture: i64) -> Result<(), CoreError> {
        self.in_session(session, |reply| Job::AttachTexture {
            session,
            texture,
            reply,
        })
        .await
    }

    pub async fn hit_test(
        &self,
        session: u64,
        point: Point,
        tolerance: f64,
    ) -> Result<Vec<u64>, CoreError> {
        self.in_session(session, |reply| Job::HitTest {
            session,
            point,
            tolerance,
            reply,
        })
        .await
    }

    pub async fn close(&self, session: u64) -> Result<Closed, CoreError> {
        // Without an engine there are no sessions; do not start one to say so.
        match self
            .ask(false, |reply| Job::Close { session, reply })
            .await?
        {
            Some(closed) => Ok(closed),
            None => Err(no_session(session)),
        }
    }

    /// The document of `id` as an open session has it, saved to the bundle
    /// before this returns. `None` when no session has the capture open.
    pub async fn flush(&self, id: &str) -> Result<Option<Document>, CoreError> {
        let id = id.to_owned();
        let Some(Some((document, saved))) =
            self.ask(false, |reply| Job::Flush { id, reply }).await?
        else {
            return Ok(None);
        };
        if let Some(saved) = saved {
            match saved.await {
                Ok(result) => result?,
                Err(_) => return Err(engine_error("the engine", "the save was dropped")),
            }
        }
        Ok(Some(document))
    }

    /// End the session editing `id`, if there is one, without saving.
    /// Returns its session number.
    pub async fn discard(&self, id: &str) -> Option<u64> {
        let id = id.to_owned();
        self.ask(false, |reply| Job::Discard { id, reply })
            .await
            .ok()
            .flatten()
            .flatten()
    }

    /// Render a document over its base image at full size (the export
    /// path). Starts the engine if need be.
    pub async fn render(
        &self,
        document: Document,
        base: PathBuf,
    ) -> Result<showoff_craft::Image, CoreError> {
        self.must(|reply| Job::Render {
            document: Box::new(document),
            base,
            reply,
        })
        .await
    }
}

// ------------------------------------------------------------------ worker

/// An answer held back until its frame is on screen.
struct Deferred {
    send: Box<dyn FnOnce() + Send>,
    /// When the call arrived, for calls that changed the picture.
    arrived: Option<Instant>,
}

struct EditSession {
    session: u64,
    id: String,
    base: PathBuf,
    history: History,
    revision: u64,
    preview: Option<StillPreview>,
    texture: Option<i64>,
    /// The document changed since the preview last drew it.
    frame_due: bool,
    /// Finish the preview's deferred work with the next frame.
    settle_due: bool,
    /// Show the current surface again (a texture was just attached).
    present_due: bool,
    /// When the preview last drew a change it has not settled.
    unsettled_since: Option<Instant>,
    saved_revision: u64,
    first_unsaved: Option<Instant>,
    last_change: Option<Instant>,
    announced_revision: u64,
    deferred: Vec<Deferred>,
}

impl EditSession {
    fn state(&self, full: bool) -> EditState {
        let document = self.history.document();
        let (output_width_px, output_height_px) = document.output_size_px();
        EditState {
            session: self.session,
            id: self.id.clone(),
            revision: self.revision,
            document: full.then(|| document.clone()),
            bounds: full.then(|| object_bounds(document)),
            step_numbers: full.then(|| {
                document
                    .step_numbers()
                    .into_iter()
                    .map(|(id, number)| (id.0, number))
                    .collect()
            }),
            output_width_px,
            output_height_px,
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            touched: None,
            touched_bounds: None,
        }
    }

    /// The document is different from a moment ago.
    fn changed(&mut self, now: Instant) {
        self.revision += 1;
        self.frame_due = true;
        self.first_unsaved.get_or_insert(now);
        self.last_change = Some(now);
    }

    fn unsaved(&self) -> bool {
        self.revision != self.saved_revision
    }

    /// When the document should next be written, if it has unsaved changes.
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

    fn settle_at(&self) -> Option<Instant> {
        self.unsettled_since
            .filter(|_| self.preview.is_some())
            .map(|at| at + SETTLE_IDLE)
    }

    fn apply(&mut self, command: &Command, gesture: Option<u64>) -> Result<EditState, CoreError> {
        let before = self.history.document().clone();
        let touched: Option<ObjectId> = self
            .history
            .apply_in_gesture(command, gesture)
            .map_err(|e| CoreError::new(ErrorCode::InvalidArgument, format!("edit.apply: {e}")))?;
        if *self.history.document() != before {
            self.changed(Instant::now());
        }
        let mut state = self.state(gesture.is_none());
        state.touched = touched.map(|id| id.0);
        state.touched_bounds = touched.and_then(|id| match &state.bounds {
            Some(bounds) => bounds.get(&id.0).copied(),
            None => object_bounds(self.history.document()).remove(&id.0),
        });
        Ok(state)
    }

    fn step(&mut self, step: Step) -> EditState {
        let now = Instant::now();
        match step {
            Step::EndGesture => {
                self.history.end_gesture();
                if self.preview.is_some() {
                    self.settle_due = true;
                }
            }
            Step::Undo => {
                if self.history.undo() {
                    self.changed(now);
                }
            }
            Step::Redo => {
                if self.history.redo() {
                    self.changed(now);
                }
            }
            Step::Revert => {
                // Two commands, one undo step.
                self.history.end_gesture();
                let before = self.history.document().clone();
                for command in [Command::Clear, Command::SetCrop { crop: None }] {
                    // Neither can be refused: they name no object.
                    let _ = self
                        .history
                        .apply_in_gesture(&command, Some(REVERT_GESTURE));
                }
                self.history.end_gesture();
                if *self.history.document() != before {
                    self.changed(now);
                }
            }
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
            json: document.to_json(),
            edited: has_edits(document),
            done,
        };
        if saves.send(save).is_err() {
            log::warn!("edit: the save task is gone; {} was not saved", self.id);
        }
        self.saved_revision = self.revision;
        self.first_unsaved = None;
        saved
    }
}

/// The document a session starts from: the stored one when it is usable,
/// otherwise an empty one over the base image.
fn starting_document(
    id: &str,
    base: &Path,
    scale: f64,
    stored: Option<&str>,
) -> Result<Document, CoreError> {
    let header = {
        use std::io::Read;
        let mut header = [0u8; 32];
        std::fs::File::open(base)
            .and_then(|mut file| file.read_exact(&mut header))
            .map_err(|e| CoreError::new(ErrorCode::Io, format!("{}: {e}", base.display())))?;
        header
    };
    let (width_px, height_px) = showoff_library::png_size(&header)
        .ok_or_else(|| CoreError::new(ErrorCode::Io, format!("{}: not a PNG", base.display())))?;
    if let Some(stored) = stored {
        match Document::from_json(stored) {
            Ok(document)
                if (document.base.width_px, document.base.height_px) == (width_px, height_px) =>
            {
                return Ok(document);
            }
            Ok(document) => log::warn!(
                "edit: the document of {id} is for a {}x{} image, the capture is {width_px}x{height_px}; starting afresh",
                document.base.width_px,
                document.base.height_px
            ),
            Err(e) => log::warn!("edit: the document of {id} is unusable ({e}); starting afresh"),
        }
    }
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    Ok(Document::new(width_px, height_px, scale))
}

struct Worker {
    sessions: HashMap<u64, EditSession>,
    next_session: u64,
    saves: tokio::sync::mpsc::UnboundedSender<Save>,
    events: broadcast::Sender<Event>,
    presenter: Arc<RwLock<Option<SurfacePresenter>>>,
    latency: Arc<Mutex<LatencyLog>>,
    /// The device, kept once made so a second editor opens fast.
    gpu: Option<Arc<Gpu>>,
}

impl Worker {
    fn run(mut self, inbox: mpsc::Receiver<Job>) {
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
            // Everything that is waiting: a drag's calls are drawn once.
            batch.extend(inbox.try_iter());
            // The engine is large and not ours; a panic inside it must not
            // take the thread (and every session) with it.
            let round = catch_unwind(AssertUnwindSafe(|| self.round(batch)));
            if round.is_err() {
                log::error!("edit: the engine panicked; previews are reopened on the next frame");
                for session in self.sessions.values_mut() {
                    session.preview = None;
                    session.frame_due = false;
                    session.settle_due = false;
                    session.unsettled_since = None;
                    session.present_due = session.texture.is_some();
                    // Their callers get "the engine dropped the call".
                    session.deferred.clear();
                }
            }
        }
        // The core is going away: leave nothing unsaved.
        for session in self.sessions.values_mut() {
            if session.unsaved() {
                session.queue_save(&self.saves, false);
            }
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        self.sessions
            .values()
            .flat_map(|s| [s.save_at(), s.settle_at()])
            .flatten()
            .min()
    }

    /// One turn of the loop: take in the calls, draw, answer, tidy.
    fn round(&mut self, batch: Vec<Job>) {
        let mut later = Vec::new();
        for job in batch {
            match job {
                // Work that touches no open session waits until the frames
                // are out, so an export does not hold up a drag.
                job @ (Job::Open { .. } | Job::Render { .. }) => later.push(job),
                job => self.take(job),
            }
        }
        self.frames();
        for job in later {
            self.take(job);
        }
        self.frames();
        self.housekeeping();
    }

    fn session(&mut self, session: u64) -> Result<&mut EditSession, CoreError> {
        self.sessions
            .get_mut(&session)
            .ok_or_else(|| no_session(session))
    }

    fn take(&mut self, job: Job) {
        match job {
            Job::Open {
                id,
                base,
                scale,
                stored,
                reply,
            } => {
                let result = self.open(id, base, scale, stored.as_deref());
                let opened = result.as_ref().ok().map(|state| state.session);
                // The asker may have gone away.
                let _ = reply.send(result);
                // In the app (a presenter is set) the editor attaches a
                // texture next: have the preview ready by then.
                if let Some(session) = opened
                    && self.presenter.read().is_some()
                    && let Err(err) = self.ensure_preview(session)
                {
                    log::warn!("edit: {err}");
                }
            }
            Job::Apply {
                session,
                command,
                gesture,
                arrived,
                reply,
            } => match self.session(session) {
                Ok(s) => {
                    let before = s.revision;
                    let result = s.apply(&command, gesture);
                    let changed = s.revision != before;
                    s.deferred.push(Deferred {
                        send: Box::new(move || {
                            let _ = reply.send(result);
                        }),
                        arrived: changed.then_some(arrived),
                    });
                }
                Err(err) => {
                    let _ = reply.send(Err(err));
                }
            },
            Job::Step {
                session,
                step,
                arrived,
                reply,
            } => match self.session(session) {
                Ok(s) => {
                    let before = s.revision;
                    let state = s.step(step);
                    let changed = s.revision != before;
                    s.deferred.push(Deferred {
                        send: Box::new(move || {
                            let _ = reply.send(Ok(state));
                        }),
                        arrived: changed.then_some(arrived),
                    });
                }
                Err(err) => {
                    let _ = reply.send(Err(err));
                }
            },
            Job::AttachTexture {
                session,
                texture,
                reply,
            } => {
                let attached = self.ensure_preview(session).and_then(|()| {
                    self.session(session).map(|s| {
                        s.texture = Some(texture);
                        s.present_due = true;
                    })
                });
                match (attached, self.sessions.get_mut(&session)) {
                    (Ok(()), Some(s)) => s.deferred.push(Deferred {
                        send: Box::new(move || {
                            let _ = reply.send(Ok(()));
                        }),
                        arrived: None,
                    }),
                    (Ok(()), None) => {
                        let _ = reply.send(Err(no_session(session)));
                    }
                    (Err(err), _) => {
                        let _ = reply.send(Err(err));
                    }
                }
            }
            Job::HitTest {
                session,
                point,
                tolerance,
                reply,
            } => {
                let result = self
                    .session(session)
                    .map(|s| objects_at(s.history.document(), point, tolerance));
                let _ = reply.send(result);
            }
            Job::Close { session, reply } => {
                let _ = reply.send(self.close(session));
            }
            Job::Flush { id, reply } => {
                let saves = self.saves.clone();
                let found = self.sessions.values_mut().find(|s| s.id == id).map(|s| {
                    let saved = s.unsaved().then(|| s.queue_save(&saves, true)).flatten();
                    (s.history.document().clone(), saved)
                });
                let _ = reply.send(Ok(found));
            }
            Job::Discard { id, reply } => {
                let session = self
                    .sessions
                    .values()
                    .find(|s| s.id == id)
                    .map(|s| s.session);
                if let Some(mut gone) = session.and_then(|session| self.sessions.remove(&session)) {
                    for deferred in gone.deferred.drain(..) {
                        (deferred.send)();
                    }
                }
                let _ = reply.send(Ok(session));
            }
            Job::Render {
                document,
                base,
                reply,
            } => {
                let started = Instant::now();
                let result = showoff_craft::render_still(&document, &base)
                    .map_err(|e| engine_error("rendering the edited image", e));
                log::debug!(
                    "edit: rendered {} in {:.1} ms",
                    base.display(),
                    started.elapsed().as_secs_f64() * 1000.0
                );
                let _ = reply.send(result);
            }
        }
    }

    fn open(
        &mut self,
        id: String,
        base: PathBuf,
        scale: f64,
        stored: Option<&str>,
    ) -> Result<EditState, CoreError> {
        if let Some(open) = self.sessions.values().find(|s| s.id == id) {
            return Ok(open.state(true));
        }
        let document = starting_document(&id, &base, scale, stored)?;
        let session = self.next_session;
        self.next_session += 1;
        let opened = EditSession {
            session,
            id,
            base,
            history: History::new(document),
            revision: 0,
            preview: None,
            texture: None,
            frame_due: false,
            settle_due: false,
            present_due: false,
            unsettled_since: None,
            saved_revision: 0,
            first_unsaved: None,
            last_change: None,
            announced_revision: 0,
            deferred: Vec::new(),
        };
        let state = opened.state(true);
        log::info!("edit: session {session} opened on {}", opened.id);
        self.sessions.insert(session, opened);
        Ok(state)
    }

    /// Open the session's preview if it has none. Blocks for the tens of
    /// milliseconds that takes (a couple of hundred the first time in a
    /// process).
    fn ensure_preview(&mut self, session: u64) -> Result<(), CoreError> {
        if self.session(session)?.preview.is_some() {
            return Ok(());
        }
        let gpu = match &self.gpu {
            Some(gpu) => gpu.clone(),
            None => {
                let gpu = Gpu::shared().map_err(|e| engine_error("opening the GPU", e))?;
                log::info!("edit: compositing on {}", gpu.name());
                self.gpu = Some(gpu.clone());
                gpu
            }
        };
        let s = self.session(session)?;
        let started = Instant::now();
        let preview = StillPreview::open_on(gpu, s.history.document(), &s.base)
            .map_err(|e| engine_error("opening the preview", e))?;
        log::debug!(
            "edit: preview of session {session} opened in {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        s.preview = Some(preview);
        s.frame_due = false;
        Ok(())
    }

    fn close(&mut self, session: u64) -> Result<Closed, CoreError> {
        let mut s = self
            .sessions
            .remove(&session)
            .ok_or_else(|| no_session(session))?;
        // Answer what was waiting for a frame; there will not be one.
        for deferred in s.deferred.drain(..) {
            (deferred.send)();
        }
        // Give the preview's memory back before the export render takes its
        // own.
        s.preview = None;
        let saved = s
            .unsaved()
            .then(|| s.queue_save(&self.saves, true))
            .flatten();
        let document = s.history.document();
        let edited = has_edits(document);
        let image = edited.then(|| {
            let started = Instant::now();
            let image = showoff_craft::render_still(document, &s.base)
                .map_err(|e| engine_error("rendering the edited image", e));
            log::debug!(
                "edit: session {session} rendered in {:.1} ms",
                started.elapsed().as_secs_f64() * 1000.0
            );
            image
        });
        log::info!("edit: session {session} closed at revision {}", s.revision);
        Ok(Closed {
            id: s.id,
            revision: s.revision,
            edited,
            saved,
            image,
        })
    }

    /// Draw every session that needs it, once, show the frame, and send the
    /// answers that were waiting for it.
    fn frames(&mut self) {
        let presenter = self.presenter.read().clone();
        for s in self.sessions.values_mut() {
            let mut frame_ms = None;
            let mut surface = None;
            if let Some(preview) = s.preview.as_mut() {
                let document = s.history.document();
                if s.frame_due {
                    match preview.update(document) {
                        Ok(drawn) => {
                            surface = Some(drawn);
                            frame_ms = Some(preview.last_update().total_ms);
                            s.unsettled_since = Some(Instant::now());
                        }
                        Err(e) => log::warn!("edit: session {}: frame failed: {e}", s.session),
                    }
                }
                if s.settle_due {
                    match preview.settle() {
                        Ok(drawn) => {
                            surface = Some(drawn);
                            frame_ms =
                                Some(frame_ms.unwrap_or(0.0) + preview.last_update().total_ms);
                            s.unsettled_since = None;
                        }
                        Err(e) => log::warn!("edit: session {}: settle failed: {e}", s.session),
                    }
                }
                if surface.is_none() && s.present_due {
                    surface = Some(preview.surface());
                }
            }
            // Without a preview (nothing attached) there is nothing to draw.
            s.frame_due = false;
            s.settle_due = false;
            s.present_due = false;
            let mut presented = None;
            if let (Some(surface), Some(texture), Some(present)) = (&surface, s.texture, &presenter)
            {
                present(texture, surface.as_ptr());
                presented = Some(Instant::now());
            }
            let waiting = std::mem::take(&mut s.deferred);
            if let Some(presented) = presented
                && frame_ms.is_some()
            {
                let mut log = self.latency.lock();
                let mut calls = 0u64;
                for arrived in waiting.iter().filter_map(|d| d.arrived) {
                    calls += 1;
                    let ms = presented.saturating_duration_since(arrived).as_secs_f64() * 1000.0;
                    LatencyLog::push(&mut log.apply_to_present_ms, ms);
                }
                if calls > 0 {
                    log.calls += calls;
                    log.frames += 1;
                    LatencyLog::push(&mut log.frame_ms, frame_ms.unwrap_or(0.0));
                }
            }
            for deferred in waiting {
                (deferred.send)();
            }
        }
    }

    /// Announce changes, save what is due, settle what has gone idle.
    fn housekeeping(&mut self) {
        let now = Instant::now();
        for s in self.sessions.values_mut() {
            if s.revision != s.announced_revision {
                s.announced_revision = s.revision;
                // No listeners is fine.
                let _ = self.events.send(Event::EditChanged {
                    session: s.session,
                    revision: s.revision,
                    can_undo: s.history.can_undo(),
                    can_redo: s.history.can_redo(),
                });
            }
            if s.save_at().is_some_and(|at| at <= now) {
                s.queue_save(&self.saves, false);
            }
            if s.settle_at().is_some_and(|at| at <= now) {
                s.settle_due = true;
            }
        }
        if self.sessions.values().any(|s| s.settle_due) {
            self.frames();
        }
    }
}
