//! Recording (ops 90 to 100, `docs/notes/WAVE_20261130195709.md`): the
//! session state machine, the prepare cache, the disk guard, automatic
//! stops, levels and state events, what happens after a recording, crash
//! recovery, and the audio device list.
//!
//! The recording crates sit behind [`RecorderService`]; this module owns the
//! order of things. One recording at a time; the ops on it are serialised
//! by one async lock, which an automatic stop takes too.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use parking_lot::Mutex;
use showoff_types::{
    AudioDevice, CaptureItem, CoreError, DisplayRegion, ErrorCode, Event, LibraryChange, MicState,
    Permission, RecordEndReason, RecordMarkerRequest, RecordPrepareRequest, RecordSetMicRequest,
    RecordStartRequest, RecordingPhase, RecordingState, Settings, Target,
};
use tokio::runtime::Handle;
use tokio::sync::broadcast;

use crate::mic::{MicService, MicTake};
use crate::recorder::{
    InputPlan, MicChoice, PreparedTake, RecorderService, Take, TakeEnd, TakeEvents, TakeFinished,
    TakeGeometry, TakeOptions, WatchGuard,
};
use crate::services::{ExportService, LibraryService, NewVideo, StillTarget, VideoMeta};
use crate::settings::SettingsStore;
use showoff_timeline::VideoDocument;

/// `record.start` is refused with less free space than this.
pub const START_MIN_FREE: u64 = 2_000_000_000;
/// A recording stops (`disk_low`) when free space falls under this.
pub const STOP_MIN_FREE: u64 = 1_000_000_000;
/// A prepared writer nobody started is dropped after this.
pub const PREPARED_TTL: Duration = Duration::from_secs(30);
/// How often `record.state` is sent and the disk checked while recording.
pub const TICK: Duration = Duration::from_secs(1);
/// A `record.meter` not asked for again within this long turns itself off.
pub const METER_TTL: Duration = Duration::from_secs(60);
/// The longest countdown `record.start` accepts.
const MAX_COUNTDOWN_S: u32 = 10;

fn error(code: ErrorCode, message: impl Into<String>) -> CoreError {
    CoreError::new(code, message)
}

fn not_recording(op: &str) -> CoreError {
    error(
        ErrorCode::NotRecording,
        format!("{op}: there is no recording"),
    )
}

/// Run blocking work off the runtime's worker threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, CoreError> + Send + 'static,
) -> Result<T, CoreError> {
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(e) => Err(error(
            ErrorCode::Internal,
            format!("a blocking task failed: {e}"),
        )),
    }
}

/// Drop a prepared writer (which cancels it and deletes its file) off the
/// runtime.
fn drop_prepared(prepared: Box<dyn PreparedTake>) {
    tokio::task::spawn_blocking(move || drop(prepared));
}

/// The error code `record.failed` carries for an automatic stop: the
/// reason itself.
pub fn end_code(reason: RecordEndReason) -> ErrorCode {
    match reason {
        RecordEndReason::Stopped => ErrorCode::Cancelled,
        RecordEndReason::WindowClosed => ErrorCode::WindowClosed,
        RecordEndReason::DisplayRemoved => ErrorCode::DisplayRemoved,
        RecordEndReason::DiskLow => ErrorCode::DiskLow,
        RecordEndReason::StreamFailed => ErrorCode::StreamFailed,
    }
}

fn end_reason(end: &TakeEnd) -> RecordEndReason {
    match end {
        TakeEnd::WindowClosed => RecordEndReason::WindowClosed,
        TakeEnd::DisplayRemoved => RecordEndReason::DisplayRemoved,
        TakeEnd::StreamFailed(_) => RecordEndReason::StreamFailed,
    }
}

fn end_message(reason: RecordEndReason, detail: Option<&str>) -> String {
    let what = match reason {
        RecordEndReason::Stopped => "the recording was stopped",
        RecordEndReason::WindowClosed => "the recorded window closed",
        RecordEndReason::DisplayRemoved => "the recorded display went away",
        RecordEndReason::DiskLow => "free disk space fell under 1 GB",
        RecordEndReason::StreamFailed => "the screen stream failed",
    };
    match detail {
        Some(detail) => format!("{what}: {detail}"),
        None => what.to_owned(),
    }
}

/// `last_region` resolved, a region checked.
fn resolve_target(target: Target, settings: &Settings) -> Result<StillTarget, CoreError> {
    match target {
        Target::Display { display } => Ok(StillTarget::Display { display }),
        Target::Window { window } => Ok(StillTarget::Window { window }),
        Target::Region { display, rect } => {
            if !(rect.w > 0.0 && rect.h > 0.0 && rect.x.is_finite() && rect.y.is_finite()) {
                return Err(error(ErrorCode::InvalidArgument, "the region is empty"));
            }
            Ok(StillTarget::Region { display, rect })
        }
        Target::LastRegion => match settings.last_region {
            Some(DisplayRegion { display, rect }) => Ok(StillTarget::Region { display, rect }),
            None => Err(error(ErrorCode::NotFound, "there is no last region yet")),
        },
    }
}

fn codec_options(
    settings: &Settings,
    system_audio: bool,
    mic: MicChoice,
    countdown_s: u32,
) -> TakeOptions {
    TakeOptions {
        codec: settings.record_codec,
        fps: settings.record_fps,
        system_audio,
        mic,
        countdown: Duration::from_secs(u64::from(countdown_s)),
    }
}

/// A writer created by `record.prepare`, waiting for `record.start`.
struct Staged {
    target: StillTarget,
    options: TakeOptions,
    prepared: Box<dyn PreparedTake>,
    generation: u64,
}

/// The recording in progress.
struct Active {
    id: String,
    bundle: PathBuf,
    created_unix_ms: u64,
    /// As `record.start` gave it; also what `record.restart` uses.
    request: RecordStartRequest,
    take: Arc<dyn Take>,
    geometry: TakeGeometry,
    mic_enabled: bool,
    /// The chosen device; `None` follows the system default.
    mic_device: Option<String>,
    system_audio: bool,
    clicks: bool,
    keys: bool,
    markers: Vec<u64>,
    /// Host time the take started (live drawings, without an input track).
    started_host_ns: u64,
    /// Whether the recording's first edit draws the pointer
    /// (`RecordStartRequest::cursor`, else `Settings::record_cursor`).
    cursor: bool,
    /// Whether the editor opens when it finishes
    /// (`RecordStartRequest::edit`, else
    /// `Settings::open_editor_after_recording`).
    open_editor: bool,
}

/// What the recording crates report, routed back into the session.
struct SessionEvents {
    hub: Weak<Hub>,
    id: String,
    handle: Handle,
    ended: AtomicBool,
}

impl TakeEvents for SessionEvents {
    fn levels(&self, mic_dbfs: Option<f32>, system_dbfs: Option<f32>) {
        if let Some(hub) = self.hub.upgrade() {
            hub.emit(Event::RecordLevels {
                mic_dbfs,
                system_dbfs,
            });
        }
    }

    fn ended(&self, end: TakeEnd) {
        if self.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        let (hub, id) = (self.hub.clone(), self.id.clone());
        self.handle.spawn(async move {
            if let Some(hub) = hub.upgrade() {
                let detail = match &end {
                    TakeEnd::StreamFailed(m) => Some(m.clone()),
                    _ => None,
                };
                hub.auto_stop(&id, end_reason(&end), detail).await;
            }
        });
    }
}

/// The recording session and everything around it.
pub(crate) struct Hub {
    events: broadcast::Sender<Event>,
    settings: Arc<SettingsStore>,
    library: Arc<dyn LibraryService>,
    export: Arc<dyn ExportService>,
    recorder: Arc<dyn RecorderService>,
    /// Shared with the core: the file each capture was last saved as.
    saved: Arc<Mutex<HashMap<String, PathBuf>>>,
    session: tokio::sync::Mutex<Option<Active>>,
    staged: Mutex<Option<Staged>>,
    generation: AtomicU64,
    prewarmed: AtomicBool,
    devices: Mutex<Option<Vec<AudioDevice>>>,
    watch: Mutex<Option<WatchGuard>>,
    /// Live annotation, which keeps its drawings while a take runs (M6).
    live: Mutex<Option<Arc<crate::live::LiveHub>>>,
    /// Opens the microphone for `record.meter`.
    mic: Arc<dyn MicService>,
    /// The microphone open for `record.meter`, paused (nothing is kept).
    meter: tokio::sync::Mutex<Option<Box<dyn MicTake>>>,
    /// Counts `record.meter {on: true}` calls; a meter turns itself off
    /// [`METER_TTL`] after the last one.
    meter_asks: AtomicU64,
    /// [`METER_TTL`], in ms; shorter in tests.
    meter_ttl_ms: AtomicU64,
}

impl Hub {
    pub(crate) fn new(
        events: broadcast::Sender<Event>,
        settings: Arc<SettingsStore>,
        library: Arc<dyn LibraryService>,
        export: Arc<dyn ExportService>,
        recorder: Arc<dyn RecorderService>,
        saved: Arc<Mutex<HashMap<String, PathBuf>>>,
        mic: Arc<dyn MicService>,
    ) -> Arc<Self> {
        Arc::new(Self {
            events,
            settings,
            library,
            export,
            recorder,
            saved,
            session: tokio::sync::Mutex::new(None),
            staged: Mutex::new(None),
            generation: AtomicU64::new(0),
            prewarmed: AtomicBool::new(false),
            devices: Mutex::new(None),
            watch: Mutex::new(None),
            live: Mutex::new(None),
            mic,
            meter: tokio::sync::Mutex::new(None),
            meter_asks: AtomicU64::new(0),
            meter_ttl_ms: AtomicU64::new(u64::try_from(METER_TTL.as_millis()).unwrap_or(u64::MAX)),
        })
    }

    fn emit(&self, event: Event) {
        // No listeners is fine.
        let _ = self.events.send(event);
    }

    pub(crate) fn recorder(&self) -> &Arc<dyn RecorderService> {
        &self.recorder
    }

    fn library_dir(&self) -> PathBuf {
        PathBuf::from(self.settings.get().library_dir)
    }

    fn staging_path(&self) -> PathBuf {
        let n = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.library_dir()
            .join(format!(".showoff-staging-{}-{n}.mp4", std::process::id()))
    }

    // ------------------------------------------------------------ state

    fn mic_state(&self, active: &Active) -> MicState {
        let devices = self.devices.lock().clone().unwrap_or_default();
        let device_name = if active.mic_enabled {
            match &active.mic_device {
                Some(uid) => devices.iter().find(|d| &d.id == uid),
                None => devices.iter().find(|d| d.default),
            }
            .map(|d| d.name.clone())
        } else {
            None
        };
        MicState {
            enabled: active.mic_enabled,
            device: active.mic_device.clone(),
            device_name,
        }
    }

    fn state_of(&self, active: &Active, stopping: bool) -> RecordingState {
        let status = active.take.status();
        let state = if stopping {
            RecordingPhase::Stopping
        } else if status.countdown {
            RecordingPhase::Countdown
        } else if status.paused {
            RecordingPhase::Paused
        } else {
            RecordingPhase::Recording
        };
        RecordingState {
            id: active.id.clone(),
            state,
            target: active.request.target,
            width_px: active.geometry.width_px,
            height_px: active.geometry.height_px,
            started_unix_ms: active.created_unix_ms,
            elapsed_ms: u64::try_from(status.elapsed.as_millis()).unwrap_or(u64::MAX),
            countdown_ms: status
                .countdown
                .then(|| u64::try_from(status.countdown_left.as_millis()).unwrap_or(0)),
            mic: self.mic_state(active),
            system_audio: active.system_audio,
            clicks: active.clicks,
            keys: active.keys,
            markers: active.markers.clone(),
            bytes: status.bytes,
        }
    }

    pub(crate) async fn status(&self) -> Option<RecordingState> {
        let session = self.session.lock().await;
        session.as_ref().map(|a| self.state_of(a, false))
    }

    // ---------------------------------------------------------- prepare

    pub(crate) async fn prepare(
        self: &Arc<Self>,
        request: RecordPrepareRequest,
    ) -> Result<(), CoreError> {
        if self.session.lock().await.is_some() {
            // A recording is running; the next one is prepared at its start.
            return Ok(());
        }
        let settings = self.settings.get();
        let Some(target) = request.target else {
            if self.prewarmed.swap(true, Ordering::SeqCst) {
                return Ok(());
            }
            let result = self
                .recorder
                .prewarm(settings.record_codec, self.library_dir())
                .await;
            if result.is_err() {
                self.prewarmed.store(false, Ordering::SeqCst);
            }
            return result;
        };
        let target = resolve_target(target, &settings)?;
        let library_dir = self.library_dir();
        std::fs::create_dir_all(&library_dir).map_err(|e| {
            error(
                ErrorCode::Io,
                format!("record.prepare: {}: {e}", library_dir.display()),
            )
        })?;
        let mic = if settings.record_mic
            && self.recorder.mic_permission().await? == Permission::Granted
        {
            self.mic_choice(true, settings.record_mic_device.clone())
                .await
        } else {
            MicChoice::Off
        };
        let options = codec_options(
            &settings,
            settings.record_system_audio,
            mic,
            settings.record_countdown_s,
        );
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let reused = {
            let mut staged = self.staged.lock();
            match staged.as_mut() {
                Some(s) if s.target == target && s.options == options => {
                    s.generation = generation;
                    true
                }
                _ => false,
            }
        };
        if !reused {
            let prepared = self
                .recorder
                .prepare(target, options.clone(), self.staging_path())
                .await?;
            let old = self.staged.lock().replace(Staged {
                target,
                options,
                prepared,
                generation,
            });
            if let Some(old) = old {
                drop_prepared(old.prepared);
            }
        }
        // Dropped after the TTL unless started or prepared again.
        let hub = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(PREPARED_TTL).await;
            let Some(hub) = hub.upgrade() else { return };
            let expired = {
                let mut staged = hub.staged.lock();
                match staged.as_ref() {
                    Some(s) if s.generation == generation => staged.take(),
                    _ => None,
                }
            };
            if let Some(expired) = expired {
                log::debug!("record.prepare: unused writer dropped");
                drop_prepared(expired.prepared);
            }
        });
        Ok(())
    }

    /// The prepared writer, if it fits.
    fn take_staged(
        &self,
        target: StillTarget,
        options: &TakeOptions,
    ) -> Option<Box<dyn PreparedTake>> {
        let mut staged = self.staged.lock();
        let fits = staged
            .as_ref()
            .is_some_and(|s| s.target == target && &s.options == options);
        if fits {
            return staged.take().map(|s| s.prepared);
        }
        if let Some(old) = staged.take() {
            drop_prepared(old.prepared);
        }
        None
    }

    // ------------------------------------------------------------ start

    /// `record.start`. A refusal is also a `record.failed`.
    pub(crate) async fn start(
        self: &Arc<Self>,
        request: RecordStartRequest,
    ) -> Result<RecordingState, CoreError> {
        // The meter's microphone closes before the recording opens its own.
        self.meter_off().await;
        let mut session = self.session.lock().await;
        let result = self.start_locked(&mut session, request).await;
        drop(session);
        match &result {
            // A meter turned on in the moment before the start closes too.
            Ok(_) => self.meter_off().await,
            Err(err) => self.emit(Event::RecordFailed {
                code: err.code,
                message: err.message.clone(),
                id: None,
            }),
        }
        result
    }

    /// A mic choice from the switch and the device. A device that is not
    /// connected falls back to the default.
    async fn mic_choice(self: &Arc<Self>, enabled: bool, device: Option<String>) -> MicChoice {
        if !enabled {
            return MicChoice::Off;
        }
        match device {
            None => MicChoice::Default,
            Some(uid) => match self.devices().await {
                Ok(devices) if !devices.iter().any(|d| d.id == uid) => {
                    log::info!("record: mic device {uid} is not connected; using the default");
                    MicChoice::Default
                }
                _ => MicChoice::Device(uid),
            },
        }
    }

    async fn start_locked(
        self: &Arc<Self>,
        session: &mut Option<Active>,
        request: RecordStartRequest,
    ) -> Result<RecordingState, CoreError> {
        if session.is_some() {
            return Err(error(
                ErrorCode::Busy,
                "record.start: a recording is running",
            ));
        }
        let settings = self.settings.get();
        let target = resolve_target(request.target, &settings)
            .map_err(|e| error(e.code, format!("record.start: {}", e.message)))?;
        let cursor = request.cursor.unwrap_or(settings.record_cursor);
        let open_editor = request.edit.unwrap_or(settings.open_editor_after_recording);
        let countdown_s = request.countdown_s.unwrap_or(settings.record_countdown_s);
        if countdown_s > MAX_COUNTDOWN_S {
            return Err(error(
                ErrorCode::InvalidArgument,
                format!("record.start: countdown_s must be at most {MAX_COUNTDOWN_S}"),
            ));
        }
        let library_dir = PathBuf::from(&settings.library_dir);
        if let Err(e) = std::fs::create_dir_all(&library_dir) {
            return Err(error(
                ErrorCode::Io,
                format!("record.start: {}: {e}", library_dir.display()),
            ));
        }
        let free = self.recorder.free_disk_bytes(library_dir.clone())?;
        if free < START_MIN_FREE {
            return Err(error(
                ErrorCode::DiskFull,
                format!(
                    "record.start: {:.1} GB free, 2 GB needed",
                    free as f64 / 1e9
                ),
            ));
        }

        let wants_mic = request.mic.unwrap_or(settings.record_mic);
        // Without the grant the recording goes on with the mic off; the
        // front-end asks for it (never the start).
        let mic_enabled = wants_mic && self.recorder.mic_permission().await? == Permission::Granted;
        let mic_device = settings.record_mic_device.clone();
        if mic_enabled {
            // For the device's name in the state, and to follow the default.
            if let Err(e) = self.devices().await {
                log::debug!("record: no device list: {e}");
            }
        }
        let mic = self.mic_choice(mic_enabled, mic_device.clone()).await;
        let system_audio = request.system_audio.unwrap_or(settings.record_system_audio);
        let monitoring = (settings.record_clicks || settings.record_keys)
            && self.recorder.input_permission().await? == Permission::Granted;
        let clicks = settings.record_clicks && monitoring;
        let keys = settings.record_keys && monitoring;
        let options = codec_options(&settings, system_audio, mic.clone(), countdown_s);

        let prepared = match self.take_staged(target, &options) {
            Some(prepared) => prepared,
            None => {
                self.recorder
                    .prepare(target, options.clone(), self.staging_path())
                    .await?
            }
        };
        let geometry = prepared.geometry();
        let created_unix_ms = crate::now_unix_ms();
        let begun = self
            .library
            .begin_video(NewVideo {
                width_px: geometry.width_px,
                height_px: geometry.height_px,
                scale: geometry.scale,
                source: geometry.source.clone(),
                created_unix_ms,
            })
            .await;
        let (item, bundle) = match begun {
            Ok(begun) => begun,
            Err(e) => {
                drop_prepared(prepared);
                return Err(e);
            }
        };
        let events = Arc::new(SessionEvents {
            hub: Arc::downgrade(self),
            id: item.id.clone(),
            handle: Handle::current(),
            ended: AtomicBool::new(false),
        });
        let plan = InputPlan {
            path: bundle.join("input.soit"),
            clicks,
            keys,
        };
        let media = bundle.join("recording.mp4");
        let started = blocking(move || {
            let mut prepared = prepared;
            prepared.relocate(media)?;
            prepared.start(plan, events)
        })
        .await;
        let take = match started {
            Ok(take) => take,
            Err(e) => {
                if let Err(d) = self.library.discard(item.id.clone()).await {
                    log::warn!("record: could not remove the bundle of a failed start: {d}");
                }
                return Err(e);
            }
        };
        let clicks = clicks && take.clicks_recorded();
        let active = Active {
            id: item.id.clone(),
            bundle,
            created_unix_ms,
            request,
            take,
            geometry,
            mic_enabled,
            mic_device,
            system_audio,
            clicks,
            keys,
            markers: Vec::new(),
            started_host_ns: showoff_audio::host_time_ns(),
            cursor,
            open_editor,
        };
        if let Some(live) = self.live.lock().as_ref() {
            live.keep_begin();
        }
        let state = self.state_of(&active, false);
        *session = Some(active);
        self.emit(Event::RecordState {
            state: Some(state.clone()),
        });
        if mic == MicChoice::Default {
            self.ensure_watch();
        }
        self.spawn_ticker(item.id);
        log::info!("record: started {}", state.id);
        Ok(state)
    }

    /// `record.state` once a second, and the disk guard.
    fn spawn_ticker(self: &Arc<Self>, id: String) {
        let hub = Arc::downgrade(self);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(TICK).await;
                let Some(hub) = hub.upgrade() else { return };
                let session = hub.session.lock().await;
                let Some(active) = session.as_ref().filter(|a| a.id == id) else {
                    return;
                };
                let free = hub.recorder.free_disk_bytes(active.bundle.clone());
                if matches!(free, Ok(free) if free < STOP_MIN_FREE) {
                    drop(session);
                    hub.auto_stop(&id, RecordEndReason::DiskLow, None).await;
                    return;
                }
                let state = hub.state_of(active, false);
                drop(session);
                hub.emit(Event::RecordState { state: Some(state) });
            }
        });
    }

    // ------------------------------------------------- controls

    pub(crate) async fn pause(&self) -> Result<RecordingState, CoreError> {
        self.pause_or_resume(true).await
    }

    pub(crate) async fn resume(&self) -> Result<RecordingState, CoreError> {
        self.pause_or_resume(false).await
    }

    async fn pause_or_resume(&self, pause: bool) -> Result<RecordingState, CoreError> {
        let op = if pause {
            "record.pause"
        } else {
            "record.resume"
        };
        let session = self.session.lock().await;
        let active = session.as_ref().ok_or_else(|| not_recording(op))?;
        // Pausing while counting down or paused, or resuming while not
        // paused, changes nothing and answers the state.
        let changed = if pause {
            active.take.pause()?
        } else {
            active.take.resume()?
        };
        let state = self.state_of(active, false);
        if changed {
            self.emit(Event::RecordState {
                state: Some(state.clone()),
            });
        }
        Ok(state)
    }

    pub(crate) async fn marker(&self, request: RecordMarkerRequest) -> Result<u64, CoreError> {
        let mut session = self.session.lock().await;
        let active = session
            .as_mut()
            .ok_or_else(|| not_recording("record.marker"))?;
        if active.take.status().countdown {
            return Err(error(
                ErrorCode::InvalidArgument,
                "record.marker: the countdown is still running",
            ));
        }
        let at = active.take.marker(request.label);
        active.markers.push(at);
        let state = self.state_of(active, false);
        self.emit(Event::RecordState { state: Some(state) });
        Ok(at)
    }

    pub(crate) async fn set_mic(
        self: &Arc<Self>,
        request: RecordSetMicRequest,
    ) -> Result<RecordingState, CoreError> {
        let mut session = self.session.lock().await;
        let active = session
            .as_mut()
            .ok_or_else(|| not_recording("record.set_mic"))?;
        let enabled = request.enabled.unwrap_or(active.mic_enabled);
        let device = match request.device.clone() {
            None => active.mic_device.clone(),
            Some(device) => device,
        };
        if let Some(Some(uid)) = &request.device {
            let devices = self.devices().await?;
            if !devices.iter().any(|d| &d.id == uid) {
                return Err(error(
                    ErrorCode::NotFound,
                    format!("record.set_mic: no input device {uid:?}"),
                ));
            }
        }
        if enabled
            && !active.mic_enabled
            && self.recorder.mic_permission().await? != Permission::Granted
        {
            return Err(error(ErrorCode::PermissionDenied, "microphone"));
        }
        let choice = match (enabled, &device) {
            (false, _) => MicChoice::Off,
            (true, None) => MicChoice::Default,
            (true, Some(uid)) => MicChoice::Device(uid.clone()),
        };
        let take = active.take.clone();
        let applied = choice.clone();
        blocking(move || take.set_mic(applied)).await?;
        active.mic_enabled = enabled;
        active.mic_device = device;
        let state = self.state_of(active, false);
        drop(session);
        if choice == MicChoice::Default {
            self.ensure_watch();
        }
        self.emit(Event::RecordState {
            state: Some(state.clone()),
        });
        Ok(state)
    }

    // ---------------------------------------------------------- ending

    pub(crate) async fn stop(&self) -> Result<CaptureItem, CoreError> {
        let mut session = self.session.lock().await;
        let active = session.take().ok_or_else(|| not_recording("record.stop"))?;
        self.finish(active, RecordEndReason::Stopped, None).await
    }

    /// An automatic stop: the recording `id` ended for `reason`.
    async fn auto_stop(&self, id: &str, reason: RecordEndReason, detail: Option<String>) {
        let mut session = self.session.lock().await;
        if session.as_ref().is_none_or(|a| a.id != id) {
            return;
        }
        let Some(active) = session.take() else { return };
        log::info!("record: {id} stops on its own: {reason:?}");
        if let Err(e) = self.finish(active, reason, detail).await {
            log::warn!("record: {id}: {e}");
        }
    }

    /// Stop the take and store what it made, with every event in order:
    /// `record.state {stopping}`, `library.changed {added}`, the clipboard
    /// and the file, `record.finished`, `record.failed` for an automatic
    /// stop, `record.state {null}`.
    async fn finish(
        &self,
        active: Active,
        reason: RecordEndReason,
        detail: Option<String>,
    ) -> Result<CaptureItem, CoreError> {
        self.emit(Event::RecordState {
            state: Some(self.state_of(&active, true)),
        });
        let take = active.take.clone();
        let stop_host = showoff_audio::host_time_ns();
        let stopped = blocking(move || take.stop()).await;
        let kept = self.live_entries();
        let result = match stopped {
            Ok(Some(finished)) => {
                self.store(&active, finished, reason, detail, kept, stop_host)
                    .await
            }
            Ok(None) => {
                // Stopped during the countdown: there is nothing to keep.
                if let Err(e) = self.library.discard(active.id.clone()).await {
                    log::warn!("record: could not remove an empty bundle: {e}");
                }
                let err = error(
                    ErrorCode::Cancelled,
                    "nothing was recorded: stopped during the countdown",
                );
                if reason != RecordEndReason::Stopped {
                    self.emit(Event::RecordFailed {
                        code: end_code(reason),
                        message: end_message(reason, detail.as_deref()),
                        id: None,
                    });
                }
                Err(err)
            }
            Err(err) => {
                // The writer failed: keep what the file holds, as after a
                // crash.
                let id = self
                    .recover_one(active.id.clone(), active.bundle.clone())
                    .await;
                self.emit(Event::RecordFailed {
                    code: err.code,
                    message: format!("the recording could not be finished: {}", err.message),
                    id,
                });
                Err(err)
            }
        };
        self.emit(Event::RecordState { state: None });
        result
    }

    async fn store(
        &self,
        active: &Active,
        finished: TakeFinished,
        reason: RecordEndReason,
        detail: Option<String>,
        kept: Vec<crate::live::LiveEntry>,
        stop_host: u64,
    ) -> Result<CaptureItem, CoreError> {
        let settings = self.settings.get();
        let meta = VideoMeta {
            duration_ms: finished.duration_ms,
            tracks: finished.tracks,
            markers: if finished.markers.is_empty() {
                active.markers.clone()
            } else {
                finished.markers
            },
            poster: finished.poster,
            size_px: Some((finished.width_px, finished.height_px)),
        };
        let item = match self.library.finish_video(active.id.clone(), meta).await {
            Ok(item) => item,
            Err(err) => {
                // The file is in the bundle; recovery finishes it at the next
                // launch.
                self.emit(Event::RecordFailed {
                    code: err.code,
                    message: format!("the recording could not be stored: {}", err.message),
                    id: Some(active.id.clone()),
                });
                return Err(err);
            }
        };
        // Live drawings, and a hidden pointer, go into the project before
        // anyone opens it.
        let item = match self.keep_live(active, &item, kept, stop_host).await {
            Some(item) => item,
            None if !active.cursor => self.hide_pointer(&item).await.unwrap_or(item),
            None => item,
        };
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Added,
            id: Some(item.id.clone()),
        });
        let media = PathBuf::from(&item.media_path);
        let mut copied = false;
        if settings.copy_after_capture {
            match self.export.copy_file(media.clone()).await {
                Ok(()) => copied = true,
                Err(e) => log::warn!("record: copy failed: {e}"),
            }
        }
        let mut saved_path = None;
        if settings.save_after_capture {
            let dir = PathBuf::from(&settings.export_dir);
            match self
                .export
                .save_file_copy(dir, media, item.created_unix_ms)
                .await
            {
                Ok(path) => {
                    self.saved.lock().insert(item.id.clone(), path.clone());
                    saved_path = Some(path.to_string_lossy().into_owned());
                }
                Err(e) => log::warn!("record: save failed: {e}"),
            }
        }
        self.emit(Event::RecordFinished {
            item: item.clone(),
            copied,
            opened_editor: active.open_editor,
            saved_path,
            reason,
        });
        if active.open_editor {
            self.emit(crate::editor_open(&item.id));
        }
        if reason != RecordEndReason::Stopped {
            self.emit(Event::RecordFailed {
                code: end_code(reason),
                message: end_message(reason, detail.as_deref()),
                id: Some(item.id.clone()),
            });
        }
        log::info!(
            "record: {} finished, {} ms ({reason:?})",
            item.id,
            item.duration_ms.unwrap_or(0)
        );
        Ok(item)
    }

    pub(crate) async fn discard(&self) -> Result<(), CoreError> {
        let mut session = self.session.lock().await;
        let active = session
            .take()
            .ok_or_else(|| not_recording("record.discard"))?;
        self.drop_active(active).await;
        self.emit(Event::RecordState { state: None });
        Ok(())
    }

    async fn drop_active(&self, active: Active) {
        // Nothing is kept: the drawings stay on screen only.
        drop(self.live_entries());
        let take = active.take.clone();
        if let Err(e) = blocking(move || {
            take.discard();
            Ok(())
        })
        .await
        {
            log::warn!("record: discard: {e}");
        }
        if let Err(e) = self.library.discard(active.id.clone()).await {
            log::warn!("record: could not remove the bundle of {}: {e}", active.id);
        }
    }

    pub(crate) async fn restart(self: &Arc<Self>) -> Result<RecordingState, CoreError> {
        let mut session = self.session.lock().await;
        let active = session
            .take()
            .ok_or_else(|| not_recording("record.restart"))?;
        let request = active.request;
        self.drop_active(active).await;
        let result = self.start_locked(&mut session, request).await;
        if let Err(err) = &result {
            self.emit(Event::RecordState { state: None });
            self.emit(Event::RecordFailed {
                code: err.code,
                message: err.message.clone(),
                id: None,
            });
        }
        result
    }

    // --------------------------------------------------------- devices

    /// The input devices: cached, refreshed by the watch.
    pub(crate) async fn devices(self: &Arc<Self>) -> Result<Vec<AudioDevice>, CoreError> {
        if let Some(devices) = self.devices.lock().clone() {
            return Ok(devices);
        }
        let devices = self.recorder.input_devices().await?;
        *self.devices.lock() = Some(devices.clone());
        self.ensure_watch();
        Ok(devices)
    }

    /// Start watching the devices, once. Changes update the cache, go out as
    /// `audio.devices`, and re-target a mic that follows the default.
    fn ensure_watch(self: &Arc<Self>) {
        let mut watch = self.watch.lock();
        if watch.is_some() {
            return;
        }
        let Ok(handle) = Handle::try_current() else {
            return;
        };
        let hub = Arc::downgrade(self);
        let callback = Box::new(move |inputs: Vec<AudioDevice>, default_changed: bool| {
            let Some(hub) = hub.upgrade() else { return };
            *hub.devices.lock() = Some(inputs.clone());
            hub.emit(Event::AudioDevices { inputs });
            if default_changed {
                let hub = Arc::downgrade(&hub);
                handle.spawn(async move {
                    if let Some(hub) = hub.upgrade() {
                        hub.follow_default().await;
                    }
                });
            }
        });
        match self.recorder.watch_devices(callback) {
            Ok(guard) => *watch = Some(guard),
            Err(e) => log::debug!("audio: no device watch: {e}"),
        }
    }

    /// The default input changed: a mic following it is pointed at the new
    /// one.
    async fn follow_default(&self) {
        let session = self.session.lock().await;
        let Some(active) = session
            .as_ref()
            .filter(|a| a.mic_enabled && a.mic_device.is_none())
        else {
            return;
        };
        let take = active.take.clone();
        if let Err(e) = blocking(move || take.set_mic(MicChoice::Default)).await {
            log::warn!("record: could not follow the new default input: {e}");
        }
        let state = self.state_of(active, false);
        drop(session);
        self.emit(Event::RecordState { state: Some(state) });
    }

    // -------------------------------------------------------- recovery

    /// Find the bundles a crash left in state `recording` and finish them in
    /// the background. Returns once they are listed, so a recording started
    /// afterwards is never taken for one of them.
    pub(crate) async fn recover_unfinished(self: &Arc<Self>) {
        let unfinished = match self.library.unfinished().await {
            Ok(list) => list,
            Err(e) => {
                log::debug!("record: no recovery: {e}");
                return;
            }
        };
        if unfinished.is_empty() {
            return;
        }
        log::info!(
            "record: {} unfinished recording(s) to recover",
            unfinished.len()
        );
        let hub = self.clone();
        tokio::spawn(async move {
            for (id, bundle) in unfinished {
                hub.recover_one(id, bundle).await;
            }
        });
    }

    /// Recover one bundle and announce it; the id when it is stored.
    async fn recover_one(&self, id: String, bundle: PathBuf) -> Option<String> {
        let recovered = match self.recorder.recover(bundle.clone()).await {
            Ok(r) => r,
            Err(e) => {
                log::warn!("record: recovering {id}: {e}");
                return None;
            }
        };
        let meta = VideoMeta {
            duration_ms: recovered.duration_ms,
            tracks: recovered.tracks,
            markers: recovered.markers,
            poster: recovered.poster,
            size_px: (recovered.width_px > 0 && recovered.height_px > 0)
                .then_some((recovered.width_px, recovered.height_px)),
        };
        match self.library.mark_recovered(id.clone(), meta).await {
            Ok(item) => {
                log::info!(
                    "record: recovered {id}, {} ms",
                    item.duration_ms.unwrap_or(0)
                );
                self.emit(Event::LibraryChanged {
                    reason: LibraryChange::Recovered,
                    id: Some(id.clone()),
                });
                Some(id)
            }
            Err(e) => {
                log::warn!("record: storing recovered {id}: {e}");
                None
            }
        }
    }
}

impl Hub {
    /// Let live annotation keep its drawings while takes run.
    pub(crate) fn set_live(&self, live: Arc<crate::live::LiveHub>) {
        *self.live.lock() = Some(live);
    }

    /// The take ended: live annotation's log of it.
    fn live_entries(&self) -> Vec<crate::live::LiveEntry> {
        self.live
            .lock()
            .as_ref()
            .map(|l| l.keep_end())
            .unwrap_or_default()
    }

    /// Write the take's live drawings into its `project.json` (a fresh
    /// document plus the objects, wave decision 9). `None` when there is
    /// nothing to keep or it could not be written (logged).
    /// The document a new recording starts with: the fresh one, with the
    /// pointer as the recording asked.
    fn first_document(&self, active: &Active, item: &CaptureItem) -> VideoDocument {
        let mut document = crate::video::fresh_document(item, &self.settings.get());
        document.cursor.show = active.cursor;
        document
    }

    /// Store a first document that does not draw the pointer (the
    /// recording was made with the pointer off). The capture stays
    /// unedited. `None` when it could not be stored; the pointer then shows.
    async fn hide_pointer(&self, item: &CaptureItem) -> Option<CaptureItem> {
        let mut document = crate::video::fresh_document(item, &self.settings.get());
        document.cursor.show = false;
        let now = crate::now_unix_ms();
        match self
            .library
            .save_project(item.id.clone(), document.to_json(), false, now)
            .await
        {
            Ok(item) => Some(item),
            Err(e) => {
                log::warn!("record: could not store the pointer setting: {e}");
                None
            }
        }
    }

    async fn keep_live(
        &self,
        active: &Active,
        item: &CaptureItem,
        kept: Vec<crate::live::LiveEntry>,
        stop_host: u64,
    ) -> Option<CaptureItem> {
        if kept.is_empty() {
            return None;
        }
        let window = match active.request.target {
            Target::Window { window } => Some(window),
            _ => None,
        };
        let entries = crate::live_keep::for_window(kept, window);
        let bundle = active.bundle.clone();
        let px = (item.width_px, item.height_px);
        let duration_us = i64::try_from(item.duration_ms.unwrap_or(0))
            .unwrap_or(0)
            .saturating_mul(1000);
        let started = active.started_host_ns;
        let placed = blocking(move || {
            let map = crate::live_keep::RecordingMap::load(
                &bundle,
                px,
                None,
                started,
                stop_host,
                duration_us,
            );
            Ok(match map {
                Some(map) => {
                    showoff_timeline::place_live(&crate::live_keep::live_objects(&entries), &map)
                }
                None => {
                    log::info!("record: no capture geometry; live drawings are not kept");
                    Vec::new()
                }
            })
        })
        .await
        .unwrap_or_default();
        if placed.is_empty() {
            return None;
        }
        let mut document = self.first_document(active, item);
        let objects = placed.into_iter().map(|(o, _, _)| o).collect();
        if let Err(e) = document.apply(&showoff_timeline::VideoCommand::LiveTake { objects }) {
            log::warn!("record: live drawings: {e}");
            return None;
        }
        let now = crate::now_unix_ms();
        match self
            .library
            .save_project(item.id.clone(), document.to_json(), true, now)
            .await
        {
            Ok(item) => Some(item),
            Err(e) => {
                log::warn!("record: live drawings: {e}");
                None
            }
        }
    }
}

// ------------------------------------------------------------ meter

impl Hub {
    /// `record.meter`: open the chosen microphone, paused, and send its
    /// level as `record.levels {mic_dbfs}`; or close it.
    ///
    /// On while it is on keeps it open for another [`METER_TTL`]. While a
    /// recording runs, `{on: true}` opens nothing (the recording sends its
    /// own levels). Without the microphone permission it is refused with
    /// `permission_denied` and nothing is opened.
    pub(crate) async fn meter(self: &Arc<Self>, on: bool) -> Result<(), CoreError> {
        if !on {
            self.meter_off().await;
            return Ok(());
        }
        let ask = self.meter_asks.fetch_add(1, Ordering::SeqCst) + 1;
        let mut meter = self.meter.lock().await;
        if meter.is_none() {
            if self.session.lock().await.is_some() {
                return Ok(());
            }
            if self.recorder.mic_permission().await? != Permission::Granted {
                return Err(error(
                    ErrorCode::PermissionDenied,
                    "record.meter: microphone",
                ));
            }
            let device = match self
                .mic_choice(true, self.settings.get().record_mic_device)
                .await
            {
                MicChoice::Device(uid) => Some(uid),
                _ => None,
            };
            let events = self.events.clone();
            let levels: crate::mic::LevelSink = Arc::new(move |dbfs: f32| {
                let _ = events.send(Event::RecordLevels {
                    mic_dbfs: Some(dbfs),
                    system_dbfs: None,
                });
            });
            let path = std::env::temp_dir().join(format!(
                "showoff-meter-{}.{}",
                std::process::id(),
                self.mic.extension()
            ));
            let mic = self.mic.clone();
            let take = blocking(move || mic.start(device.as_deref(), &path, true, levels))
                .await
                .map_err(|e| error(e.code, format!("record.meter: {}", e.message)))?;
            *meter = Some(take);
            log::info!("record: meter on");
        }
        drop(meter);
        let hub = Arc::downgrade(self);
        let ttl = Duration::from_millis(self.meter_ttl_ms.load(Ordering::SeqCst));
        tokio::spawn(async move {
            tokio::time::sleep(ttl).await;
            if let Some(hub) = hub.upgrade()
                && hub.meter_asks.load(Ordering::SeqCst) == ask
            {
                hub.meter_off().await;
            }
        });
        Ok(())
    }

    /// Close the meter's microphone, if it is open.
    pub(crate) async fn meter_off(&self) {
        let Some(take) = self.meter.lock().await.take() else {
            return;
        };
        if let Err(e) = blocking(move || {
            take.cancel();
            Ok(())
        })
        .await
        {
            log::warn!("record: meter: {e}");
        }
        log::info!("record: meter off");
    }

    /// Shorten the meter's time to live (tests).
    #[cfg(test)]
    pub(crate) fn set_meter_ttl(&self, ttl: Duration) {
        let ms = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
        self.meter_ttl_ms.store(ms, Ordering::SeqCst);
    }

    /// Whether the meter's microphone is open (tests).
    #[cfg(test)]
    pub(crate) async fn meter_open(&self) -> bool {
        self.meter.lock().await.is_some()
    }
}
