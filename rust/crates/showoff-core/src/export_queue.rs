//! The render queue and the export presets (wave 20261130221546, decisions
//! 10 and 11).
//!
//! Jobs run one at a time, in the order they were queued, each on a
//! blocking thread of the runtime; the engine renders from a snapshot of the
//! document taken when the job starts, so editing on while an export runs
//! changes nothing in it. Progress goes out as `export.progress` on every
//! state change and at most four times a second while running. Jobs last
//! for the launch; presets the user saves are kept in
//! `<data dir>/export-presets.json`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use showoff_timeline::VideoDocument;
use showoff_types::{
    CaptureItem, CaptureKind, CoreError, ErrorCode, Event, ExportEnqueueRequest, ExportJob,
    ExportPreset, JobDestination, JobState, LibraryChange,
};
use tokio::sync::{Notify, broadcast, oneshot};

use crate::services::{CaptureService, ExportService, LibraryService};
use crate::settings::SettingsStore;
use crate::video_backend::VideoBackend;
use crate::video_fx::FxSource;
use crate::video_session::VideoHub;

/// How often a running job reports progress at most.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// The presets file under the data directory.
pub const PRESETS_FILE: &str = "export-presets.json";

#[derive(Debug, Default, Serialize, Deserialize)]
struct PresetFile {
    #[serde(default)]
    presets: Vec<ExportPreset>,
}

/// The user's presets, beside the built-in ones.
pub(crate) struct PresetStore {
    path: PathBuf,
    user: Mutex<Vec<ExportPreset>>,
}

impl PresetStore {
    /// Read the presets file; a missing or unreadable one is no presets.
    pub fn open(data_dir: &Path) -> Self {
        let path = data_dir.join(PRESETS_FILE);
        let user = match std::fs::read_to_string(&path) {
            Ok(text) => match serde_json::from_str::<PresetFile>(&text) {
                Ok(file) => file
                    .presets
                    .into_iter()
                    .filter(|p| !p.builtin && !p.id.is_empty() && p.validate().is_ok())
                    .collect(),
                Err(e) => {
                    log::warn!("export: {} is unusable ({e}); ignoring it", path.display());
                    Vec::new()
                }
            },
            Err(_) => Vec::new(),
        };
        Self {
            path,
            user: Mutex::new(user),
        }
    }

    /// Built-in presets first, then the user's, oldest first.
    pub fn all(&self) -> Vec<ExportPreset> {
        let mut all = ExportPreset::builtins();
        all.extend(self.user.lock().iter().cloned());
        all
    }

    pub fn get(&self, id: &str) -> Option<ExportPreset> {
        self.all().into_iter().find(|p| p.id == id)
    }

    fn write(&self, user: &[ExportPreset]) -> Result<(), CoreError> {
        let file = PresetFile {
            presets: user.to_vec(),
        };
        let json = serde_json::to_string_pretty(&file)
            .map_err(|e| CoreError::new(ErrorCode::Internal, e.to_string()))?;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display())))?;
        }
        let temp = self.path.with_extension("json.tmp");
        std::fs::write(&temp, json)
            .and_then(|()| std::fs::rename(&temp, &self.path))
            .map_err(|e| {
                let _ = std::fs::remove_file(&temp);
                CoreError::new(ErrorCode::Io, format!("{}: {e}", self.path.display()))
            })
    }

    /// Save a user preset: a new one when its id is empty, else the user
    /// preset with that id is replaced. Built-in ids are refused.
    pub fn save(&self, mut preset: ExportPreset) -> Result<ExportPreset, CoreError> {
        let invalid = |m: String| CoreError::new(ErrorCode::InvalidArgument, m);
        preset
            .validate()
            .map_err(|m| invalid(format!("export.preset_save: {m}")))?;
        if ExportPreset::builtins().iter().any(|p| p.id == preset.id) {
            return Err(invalid(format!(
                "export.preset_save: {:?} is built in",
                preset.id
            )));
        }
        preset.builtin = false;
        preset.name = preset.name.trim().to_owned();
        let mut user = self.user.lock();
        let mut next = user.clone();
        if preset.id.is_empty() {
            let mut n = crate::now_unix_ms();
            while next.iter().any(|p| p.id == format!("user-{n}")) {
                n += 1;
            }
            preset.id = format!("user-{n}");
            next.push(preset.clone());
        } else {
            match next.iter_mut().find(|p| p.id == preset.id) {
                Some(slot) => *slot = preset.clone(),
                None => {
                    return Err(CoreError::new(
                        ErrorCode::NotFound,
                        format!("export.preset_save: there is no preset {:?}", preset.id),
                    ));
                }
            }
        }
        self.write(&next)?;
        *user = next;
        Ok(preset)
    }

    pub fn delete(&self, id: &str) -> Result<(), CoreError> {
        if ExportPreset::builtins().iter().any(|p| p.id == id) {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("export.preset_delete: {id:?} is built in"),
            ));
        }
        let mut user = self.user.lock();
        let next: Vec<ExportPreset> = user.iter().filter(|p| p.id != id).cloned().collect();
        if next.len() == user.len() {
            return Err(CoreError::new(
                ErrorCode::NotFound,
                format!("export.preset_delete: there is no preset {id:?}"),
            ));
        }
        self.write(&next)?;
        *user = next;
        Ok(())
    }
}

struct Entry {
    job: ExportJob,
    preset: ExportPreset,
    request: ExportEnqueueRequest,
    cancel: Arc<AtomicBool>,
    /// Told the job once it has ended.
    waiters: Vec<oneshot::Sender<ExportJob>>,
}

#[derive(Default)]
struct State {
    entries: Vec<Entry>,
    next_id: u64,
}

fn no_job(op: &str, job: u64) -> CoreError {
    CoreError::new(
        ErrorCode::JobNotFound,
        format!("{op}: there is no export job {job}"),
    )
}

/// The render queue.
pub(crate) struct ExportQueue {
    state: Arc<Mutex<State>>,
    wake: Arc<Notify>,
    runner: std::sync::OnceLock<()>,
    events: broadcast::Sender<Event>,
    library: Arc<dyn LibraryService>,
    export: Arc<dyn ExportService>,
    capture: Arc<dyn CaptureService>,
    settings: Arc<SettingsStore>,
    hub: Arc<VideoHub>,
    pub presets: PresetStore,
}

impl ExportQueue {
    pub fn new(
        events: broadcast::Sender<Event>,
        library: Arc<dyn LibraryService>,
        export: Arc<dyn ExportService>,
        capture: Arc<dyn CaptureService>,
        settings: Arc<SettingsStore>,
        hub: Arc<VideoHub>,
        data_dir: &Path,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: Arc::new(Mutex::new(State {
                entries: Vec::new(),
                next_id: 1,
            })),
            wake: Arc::new(Notify::new()),
            runner: std::sync::OnceLock::new(),
            events,
            library,
            export,
            capture,
            settings,
            hub,
            presets: PresetStore::open(data_dir),
        })
    }

    fn emit(&self, job: ExportJob) {
        let _ = self.events.send(Event::ExportProgress { job });
    }

    /// This launch's jobs, oldest first.
    pub fn jobs(&self) -> Vec<ExportJob> {
        self.state
            .lock()
            .entries
            .iter()
            .map(|e| e.job.clone())
            .collect()
    }

    /// The preset a request names, or the default.
    fn preset_for(&self, request: &ExportEnqueueRequest) -> Result<ExportPreset, CoreError> {
        if let Some(preset) = &request.preset {
            preset.validate().map_err(|m| {
                CoreError::new(ErrorCode::InvalidArgument, format!("export.enqueue: {m}"))
            })?;
            return Ok(preset.clone());
        }
        match &request.preset_id {
            Some(id) => self.presets.get(id).ok_or_else(|| {
                CoreError::new(
                    ErrorCode::NotFound,
                    format!("export.enqueue: there is no preset {id:?}"),
                )
            }),
            None => {
                let id = self.settings.get().export_preset;
                Ok(self.presets.get(&id).unwrap_or_else(|| {
                    log::warn!("export: the default preset {id:?} is gone; using MP4 – source");
                    ExportPreset::builtins().remove(0)
                }))
            }
        }
    }

    /// Queue an export of `item`. The item must be a finished recording.
    pub fn enqueue(
        self: &Arc<Self>,
        item: &CaptureItem,
        request: ExportEnqueueRequest,
    ) -> Result<ExportJob, CoreError> {
        if item.kind == CaptureKind::Still {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "export.enqueue: only recordings are exported through the queue",
            ));
        }
        if let Some(path) = request.path.as_deref().filter(|p| !p.is_empty())
            && !Path::new(path).is_absolute()
        {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "export.enqueue: path must be absolute",
            ));
        }
        let preset = self.preset_for(&request)?;
        let job = {
            let mut state = self.state.lock();
            let id = state.next_id;
            state.next_id += 1;
            let job = ExportJob {
                id,
                item_id: item.id.clone(),
                preset_id: preset.id.clone(),
                label: format!("{} – {}", item.title, preset.name),
                path: request.path.clone().filter(|p| !p.is_empty()),
                destination: request.destination.unwrap_or_default(),
                state: JobState::Queued,
                progress: 0.0,
                eta_s: None,
                error: None,
                created_unix_ms: crate::now_unix_ms(),
                finished_unix_ms: None,
            };
            state.entries.push(Entry {
                job: job.clone(),
                preset,
                request,
                cancel: Arc::new(AtomicBool::new(false)),
                waiters: Vec::new(),
            });
            job
        };
        self.emit(job.clone());
        self.start_runner();
        self.wake.notify_one();
        Ok(job)
    }

    /// Wait for a job to end; returns it as it ended.
    pub async fn wait(&self, job: u64) -> Result<ExportJob, CoreError> {
        let receiver = {
            let mut state = self.state.lock();
            let entry = state
                .entries
                .iter_mut()
                .find(|e| e.job.id == job)
                .ok_or_else(|| no_job("export", job))?;
            if entry.job.state.is_finished() {
                return Ok(entry.job.clone());
            }
            let (tx, rx) = oneshot::channel();
            entry.waiters.push(tx);
            rx
        };
        receiver
            .await
            .map_err(|_| CoreError::new(ErrorCode::Internal, "export: the queue went away"))
    }

    /// Cancel a job: a queued one at once, a running one as soon as the
    /// engine notices (the reply waits for that, up to a few seconds).
    pub async fn cancel(&self, job: u64) -> Result<ExportJob, CoreError> {
        let running = {
            let mut state = self.state.lock();
            let entry = state
                .entries
                .iter_mut()
                .find(|e| e.job.id == job)
                .ok_or_else(|| no_job("export.cancel", job))?;
            match entry.job.state {
                JobState::Queued => {
                    entry.job.state = JobState::Cancelled;
                    entry.job.finished_unix_ms = Some(crate::now_unix_ms());
                    let ended = entry.job.clone();
                    for waiter in entry.waiters.drain(..) {
                        let _ = waiter.send(ended.clone());
                    }
                    drop(state);
                    self.emit(ended.clone());
                    return Ok(ended);
                }
                JobState::Running => {
                    entry.cancel.store(true, Ordering::SeqCst);
                    true
                }
                _ => return Ok(entry.job.clone()),
            }
        };
        debug_assert!(running);
        match tokio::time::timeout(Duration::from_secs(5), self.wait(job)).await {
            Ok(result) => result,
            Err(_) => Ok(self.get(job).ok_or_else(|| no_job("export.cancel", job))?),
        }
    }

    fn get(&self, job: u64) -> Option<ExportJob> {
        self.state
            .lock()
            .entries
            .iter()
            .find(|e| e.job.id == job)
            .map(|e| e.job.clone())
    }

    /// A new job like a failed or cancelled one.
    pub fn retry(self: &Arc<Self>, item: &CaptureItem, job: u64) -> Result<ExportJob, CoreError> {
        let request = {
            let state = self.state.lock();
            let entry = state
                .entries
                .iter()
                .find(|e| e.job.id == job)
                .ok_or_else(|| no_job("export.retry", job))?;
            if !matches!(entry.job.state, JobState::Failed | JobState::Cancelled) {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "export.retry: only a failed or cancelled job can be retried",
                ));
            }
            let mut request = entry.request.clone();
            // The same preset as resolved then, even if the default changed.
            request.preset = Some(entry.preset.clone());
            request
        };
        self.enqueue(item, request)
    }

    /// The item a job exports.
    pub fn item_of(&self, job: u64) -> Option<String> {
        self.get(job).map(|j| j.item_id)
    }

    /// Forget a queued or finished job.
    pub fn remove(&self, job: u64) -> Result<(), CoreError> {
        let mut state = self.state.lock();
        let index = state
            .entries
            .iter()
            .position(|e| e.job.id == job)
            .ok_or_else(|| no_job("export.remove", job))?;
        if state.entries[index].job.state == JobState::Running {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "export.remove: the job is running; cancel it first",
            ));
        }
        let mut entry = state.entries.remove(index);
        if entry.job.state == JobState::Queued {
            entry.job.state = JobState::Cancelled;
            for waiter in entry.waiters.drain(..) {
                let _ = waiter.send(entry.job.clone());
            }
        }
        Ok(())
    }

    fn start_runner(self: &Arc<Self>) {
        if self.runner.set(()).is_err() {
            return;
        }
        let queue = self.clone();
        tokio::spawn(async move {
            loop {
                let next = queue.claim_next();
                match next {
                    Some(id) => queue.run(id).await,
                    None => queue.wake.notified().await,
                }
            }
        });
    }

    /// The oldest queued job, now running.
    fn claim_next(&self) -> Option<u64> {
        let job = {
            let mut state = self.state.lock();
            let entry = state
                .entries
                .iter_mut()
                .find(|e| e.job.state == JobState::Queued)?;
            entry.job.state = JobState::Running;
            entry.job.progress = 0.0;
            entry.job.clone()
        };
        let id = job.id;
        self.emit(job);
        Some(id)
    }

    /// Change a job and announce it.
    fn update(&self, job: u64, change: impl FnOnce(&mut ExportJob)) -> Option<ExportJob> {
        let changed = {
            let mut state = self.state.lock();
            let entry = state.entries.iter_mut().find(|e| e.job.id == job)?;
            change(&mut entry.job);
            if entry.job.state.is_finished() {
                let ended = entry.job.clone();
                for waiter in entry.waiters.drain(..) {
                    let _ = waiter.send(ended.clone());
                }
            }
            entry.job.clone()
        };
        self.emit(changed.clone());
        Some(changed)
    }

    async fn run(self: &Arc<Self>, job: u64) {
        let started = Instant::now();
        let outcome = self.render(job).await;
        let finished_unix_ms = Some(crate::now_unix_ms());
        match outcome {
            Ok(path) => {
                log::info!(
                    "export: job {job} done in {:.1} s: {}",
                    started.elapsed().as_secs_f64(),
                    path.display()
                );
                self.update(job, |j| {
                    j.state = JobState::Done;
                    j.progress = 1.0;
                    j.eta_s = None;
                    j.path = Some(path.to_string_lossy().into_owned());
                    j.finished_unix_ms = finished_unix_ms;
                });
            }
            Err(err) if err.code == ErrorCode::Cancelled => {
                self.update(job, |j| {
                    j.state = JobState::Cancelled;
                    j.eta_s = None;
                    j.finished_unix_ms = finished_unix_ms;
                });
            }
            Err(err) => {
                log::warn!("export: job {job} failed: {err}");
                self.update(job, |j| {
                    j.state = JobState::Failed;
                    j.eta_s = None;
                    j.error = Some(format!("{}: {}", code_name(err.code), err.message));
                    j.finished_unix_ms = finished_unix_ms;
                });
            }
        }
    }

    /// Render one job: snapshot, engine, destination. The file's path.
    async fn render(self: &Arc<Self>, job: u64) -> Result<PathBuf, CoreError> {
        let (entry_job, preset, cancel) = {
            let state = self.state.lock();
            let entry = state
                .entries
                .iter()
                .find(|e| e.job.id == job)
                .ok_or_else(|| no_job("export", job))?;
            (
                entry.job.clone(),
                entry.preset.clone(),
                entry.cancel.clone(),
            )
        };
        let item = self.library.get(entry_job.item_id.clone()).await?;
        let bundle = PathBuf::from(&item.bundle_path);
        let settings = self.settings.get();
        // The document: an open session's, else the bundle's, else fresh.
        let (document, layers) = match self.hub.snapshot(&item.id).await? {
            Some(snapshot) => {
                if let Some(saved) = snapshot.saved
                    && let Ok(Err(err)) = saved.await
                {
                    log::warn!("export: the project could not be saved first: {err}");
                }
                (snapshot.document, Some(snapshot.layers))
            }
            None => {
                let stored = self.library.project(item.id.clone()).await?;
                let fresh = crate::video::fresh_document(&item, &settings);
                let storyboard = matches!(
                    item.kind,
                    showoff_types::CaptureKind::Storyboard | showoff_types::CaptureKind::Show
                );
                let document = stored
                    .and_then(|json| VideoDocument::from_json(&json).ok())
                    .filter(|d| storyboard || d.primary == fresh.primary)
                    .unwrap_or(fresh);
                (document, None)
            }
        };
        let path = match &entry_job.path {
            Some(path) => PathBuf::from(path),
            None => reserve_path(
                Path::new(&settings.export_dir),
                &item,
                preset.format.extension(),
            )?,
        };
        self.update(job, |j| j.path = Some(path.to_string_lossy().into_owned()));
        let video_px = (item.width_px, item.height_px);
        let fallback = match layers {
            Some(_) => None,
            None => crate::video::display_fallback(self.capture.as_ref(), &item).await,
        };
        let backend: Arc<dyn VideoBackend> = self.hub.backend();
        let queue = self.clone();
        let last = Mutex::new(Instant::now() - PROGRESS_EVERY);
        let target = path.clone();
        let work = move || {
            let layers = layers.unwrap_or_else(|| {
                FxSource::load(&bundle, video_px, fallback)
                    .layers(&document)
                    .layers
            });
            let progress = |fraction: f64, eta_s: Option<f64>| {
                let mut last = last.lock();
                if last.elapsed() < PROGRESS_EVERY {
                    return;
                }
                *last = Instant::now();
                queue.update(job, |j| {
                    j.progress = fraction.clamp(0.0, 1.0);
                    j.eta_s = eta_s.filter(|e| e.is_finite() && *e >= 0.0);
                });
            };
            backend.export(
                &bundle, &document, &layers, &preset, &target, &progress, &cancel,
            )
        };
        let written = match tokio::task::spawn_blocking(work).await {
            Ok(result) => result?,
            Err(e) => {
                return Err(CoreError::new(
                    ErrorCode::Internal,
                    format!("the export task failed: {e}"),
                ));
            }
        };
        match self
            .library
            .set_exported(item.id.clone(), written.clone(), crate::now_unix_ms())
            .await
        {
            Ok(_) => {
                let _ = self.events.send(Event::LibraryChanged {
                    reason: LibraryChange::Exported,
                    id: Some(item.id.clone()),
                });
            }
            Err(err) => log::warn!("export: could not record the export of {}: {err}", item.id),
        }
        if matches!(
            entry_job.destination,
            JobDestination::Clipboard | JobDestination::Both
        ) {
            self.export.copy_file(written.clone()).await?;
        }
        Ok(written)
    }
}

fn code_name(code: ErrorCode) -> String {
    serde_json::to_value(code)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("{code:?}"))
}

/// A new file name in `dir` for an export of `item`, never an existing one:
/// the capture's default name and the format's extension, ` (2)` and so on
/// when taken.
pub(crate) fn reserve_path(
    dir: &Path,
    item: &CaptureItem,
    extension: &str,
) -> Result<PathBuf, CoreError> {
    std::fs::create_dir_all(dir)
        .map_err(|e| CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display())))?;
    let created = i64::try_from(item.created_unix_ms).unwrap_or(i64::MAX);
    let stem = showoff_dest::FileDest::new(dir.to_path_buf()).file_stem(created);
    for n in 1..10_000u32 {
        let name = if n == 1 {
            format!("{stem}.{extension}")
        } else {
            format!("{stem} ({n}).{extension}")
        };
        let path = dir.join(name);
        if !path.exists() {
            return Ok(path);
        }
    }
    Err(CoreError::new(
        ErrorCode::Io,
        format!("{}: no free file name for {stem}", dir.display()),
    ))
}
