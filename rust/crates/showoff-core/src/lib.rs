//! Sessions, jobs and the event bus; wires the service crates together.
//!
//! The core owns settings, the data root, the surface-token table and the
//! order of things after a capture. The work itself (pixels, bundles,
//! clipboard) sits behind the traits in [`services`], implemented over the
//! real crates in [`real`].

mod codec;
pub mod edit;
mod export_queue;
mod import;
mod live;
mod live_keep;
pub mod live_screen;
pub mod mic;
mod narrate;
pub mod paths;
pub mod real;
mod real_record;
mod real_show;
mod real_text;
pub mod real_video;
mod record;
pub mod recorder;
pub mod services;
pub mod settings;
mod show;
pub mod show_backend;
mod show_log;
mod show_session;
mod storyboard;
pub mod surface;
mod video;
pub mod video_backend;
pub mod video_fx;
mod video_session;
mod voice;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use parking_lot::Mutex;
use serde_json::Value;
use showoff_types::{
    ABI_VERSION, AudioDevicesReply, CaptureItem, CaptureKind, CaptureSource, CaptureTextReply,
    CaptureTextRequest, ContentReply, CoreError, CoreInfo, DisplayRegion, EditApplyRequest,
    EditHitTestReply, EditHitTestRequest, EditState, ErrorCode, Event, ExportDestination,
    ExportReply, ExportRequest, HotkeyBinding, LibraryChange, LibraryListReply, LibraryListRequest,
    PermissionKind, PermissionReply, PingReply, RecordMarkerReply, RecordMarkerRequest,
    RecordMeterRequest, RecordPrepareRequest, RecordSetMicRequest, RecordStartRequest,
    RecordStatusReply, RecordingState, Settings, SnapshotReply, SourceKind, StillFormat,
    TakeRequest, Target, TextLine, UiRequest,
};
use tokio::sync::broadcast;

pub use edit::{EditLatency, SurfacePresenter};
pub use paths::{DATA_DIR_ENV, DataPaths};
pub use services::{BoxFuture, Services};
pub use settings::SettingsStore;
pub use surface::{RetainedSurface, SURFACE_TTL, SurfaceRegistry};
pub use video_backend::{PlayheadSink, UnsupportedVideo, VideoBackend, VideoPreview};
pub use video_fx::FxLayers;

use services::{LibraryService, Still, StillTarget, TextImage};

/// How many events a slow listener may fall behind before it starts missing
/// them. Events are small; this is generous.
const EVENT_BUFFER: usize = 1024;

/// How the host wants the core set up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoreConfig {
    /// Put everything under this directory. `SHOWOFF_DATA_DIR` overrides it;
    /// with neither, the default locations are used (see [`paths`]).
    pub data_dir: Option<PathBuf>,
    /// Whether deleting a capture moves it to the Trash (`true`) or removes
    /// it from disk (`false`). Absent: the Trash at the default locations,
    /// removal under a data root, so tests and development runs never fill
    /// the user's Trash.
    pub trash: Option<bool>,
    /// Play the video editor's preview without sound (benchmarks, tests:
    /// the clock is the host's, nothing reaches a speaker).
    pub silent: bool,
    /// Record a generated tone instead of the microphone (scripted tests of
    /// voiceover and narration; nothing is heard or recorded).
    pub tone_mic: bool,
}

/// Where the time of the last `capture.take` went, in milliseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TakeTimings {
    /// Call to pixels in hand (ScreenCaptureKit plus the copy out of the
    /// surface).
    pub capture_ms: f64,
    /// PNG encoding (with `copy_text`, text recognition runs alongside and
    /// this is the longer of the two).
    pub encode_ms: f64,
    /// Writing the saved file, re-encoding included; 0 when not saved.
    pub save_ms: f64,
    /// Writing the clipboard; 0 when not copied.
    pub copy_ms: f64,
    /// Call to image on the clipboard; 0 when not copied. The product budget
    /// (spec 6) is 300.
    pub to_clipboard_ms: f64,
    /// Adding the bundle to the library.
    pub library_ms: f64,
    /// Call to reply.
    pub total_ms: f64,
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// `ui.requested editor.open` for a capture: what the core sends after a
/// capture whose `edit` resolved true, and after a show stopped by shortcut.
fn editor_open(id: &str) -> Event {
    Event::UiRequested {
        action: "editor.open".to_owned(),
        args: serde_json::json!({ "id": id }),
    }
}

/// Recognised lines' texts, one line each.
fn joined(lines: &[TextLine]) -> String {
    lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// How often retention runs after the library opens.
const PRUNE_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// Apply `Settings::retention_days` once and announce what went.
async fn prune(
    settings: &SettingsStore,
    library: &dyn LibraryService,
    events: &broadcast::Sender<Event>,
) {
    let Some(days) = settings.get().retention_days.filter(|days| *days > 0) else {
        return;
    };
    match library.prune(days).await {
        Ok(removed) => {
            if !removed.is_empty() {
                log::info!(
                    "retention: removed {} captures older than {days} days",
                    removed.len()
                );
            }
            for id in removed {
                // No listeners is fine.
                let _ = events.send(Event::LibraryChanged {
                    reason: LibraryChange::Removed,
                    id: Some(id),
                });
            }
        }
        Err(err) => log::warn!("retention: {err}"),
    }
}

/// The core. One per process.
pub struct Core {
    events: broadcast::Sender<Event>,
    paths: DataPaths,
    settings: Arc<SettingsStore>,
    surfaces: SurfaceRegistry,
    services: Services,
    /// The file each capture was last saved as, for `library.reveal` and the
    /// clipboard's file reference.
    saved: Arc<Mutex<HashMap<String, PathBuf>>>,
    /// The recording session.
    hub: Arc<record::Hub>,
    /// Set once the library has been opened and retention has run.
    library_ready: tokio::sync::OnceCell<()>,
    last_take: Mutex<Option<TakeTimings>>,
    /// The edit sessions and the engine thread; nothing runs until the
    /// first edit op or the first export of an edited capture.
    engine: edit::Engine,
    /// The video edit sessions; nothing runs until the first `video.open`.
    video: Arc<video_session::VideoHub>,
    /// The render queue and the presets.
    queue: Arc<export_queue::ExportQueue>,
    /// Voiceover takes and narration passes running now.
    live: Arc<voice::Live>,
    /// The live show.
    shows: Arc<show_session::ShowHub>,
    /// Live annotation over the screen.
    overlay: Arc<live::LiveHub>,
}

impl std::fmt::Debug for Core {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Core")
            .field("paths", &self.paths)
            .finish_non_exhaustive()
    }
}

impl Core {
    /// Build the core over the real capture, library and destinations.
    ///
    /// Opening reads the settings file and writes nothing; the library is
    /// opened (and its directories created) by the first op that needs it.
    pub fn open(config: CoreConfig) -> Result<Self, CoreError> {
        let paths = DataPaths::resolve(config.data_dir.as_deref())?;
        let settings = SettingsStore::open(&paths);
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        let mut services = real::services(
            &paths,
            PathBuf::from(settings.get().library_dir),
            config.trash.unwrap_or(!paths.rooted),
            events.clone(),
        );
        if config.silent {
            services.video = Arc::new(real_video::RealVideo { silent: true });
        }
        if config.tone_mic {
            services.mic = Arc::new(mic::ToneMic);
        }
        Ok(Self::build(paths, settings, events, services, true))
    }

    /// Build the core over the given services, at locations already
    /// resolved, ignoring the environment. Tests use this, with fakes, so
    /// that a `SHOWOFF_DATA_DIR` set for the whole run does not make them
    /// share one directory.
    pub fn open_at(paths: DataPaths, services: Services) -> Self {
        let settings = SettingsStore::open(&paths);
        let (events, _) = broadcast::channel(EVENT_BUFFER);
        Self::build(paths, settings, events, services, false)
    }

    fn build(
        paths: DataPaths,
        settings: SettingsStore,
        events: broadcast::Sender<Event>,
        services: Services,
        show_hotkeys: bool,
    ) -> Self {
        let bus = events.clone();
        let show_keys: Arc<parking_lot::RwLock<Option<show_session::KeySink>>> = Arc::default();
        let keys = show_keys.clone();
        let live_keys: Arc<parking_lot::RwLock<Option<live::KeySink>>> = Arc::default();
        let live_sink = live_keys.clone();
        showoff_hotkey::set_press_handler(Box::new(move |id| {
            // A show's own shortcuts go to the show, with the press's host
            // time (decision 9); no round trip through a front-end.
            if id.starts_with(show_session::HOTKEY_PREFIX)
                && let Some(sink) = keys.read().as_ref()
            {
                let _ = sink.send((id.to_owned(), showoff_audio::host_time_ns()));
                return;
            }
            // So do live annotation's (wave decision 4).
            if id.starts_with(live::HOTKEY_PREFIX)
                && let Some(sink) = live_sink.read().as_ref()
            {
                let _ = sink.send((id.to_owned(), showoff_audio::host_time_ns()));
                return;
            }
            let at_unix_us = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| u64::try_from(d.as_micros()).unwrap_or(u64::MAX))
                .unwrap_or(0);
            log::debug!("hotkey pressed: {id}");
            // No listeners is fine.
            let _ = bus.send(Event::HotkeyPressed {
                id: id.to_owned(),
                at_unix_us,
            });
        }));
        log::info!("core: data dir {}", paths.data_dir.display());
        let saved = Arc::new(Mutex::new(HashMap::new()));
        let settings = Arc::new(settings);
        let hub = record::Hub::new(
            events.clone(),
            settings.clone(),
            services.library.clone(),
            services.export.clone(),
            services.recorder.clone(),
            saved.clone(),
            services.mic.clone(),
        );
        let engine = edit::Engine::new(services.library.clone(), events.clone());
        let video = Arc::new(video_session::VideoHub::new(
            services.library.clone(),
            services.video.clone(),
            events.clone(),
            engine.presenter_slot(),
            paths.data_dir.join("cache"),
        ));
        let queue = export_queue::ExportQueue::new(
            events.clone(),
            services.library.clone(),
            services.export.clone(),
            services.capture.clone(),
            settings.clone(),
            video.clone(),
            &paths.data_dir,
        );
        let shows = show_session::ShowHub::new(show_session::ShowHubParts {
            events: events.clone(),
            settings: settings.clone(),
            library: services.library.clone(),
            capture: services.capture.clone(),
            recorder: services.show.clone(),
            mic: services.mic.clone(),
            video: video.clone(),
            surface: engine.presenter_slot(),
            hotkeys: show_hotkeys,
            keys: show_keys,
        });
        let overlay = live::LiveHub::new(live::LiveHubParts {
            events: events.clone(),
            settings: settings.clone(),
            screen: services.live.clone(),
            presenter: engine.presenter_slot(),
            hotkeys: show_hotkeys,
            keys: live_keys,
        });
        hub.set_live(overlay.clone());
        shows.set_live(overlay.clone());
        Self {
            overlay,
            shows,
            hub,
            engine,
            video,
            queue,
            events,
            paths,
            settings,
            surfaces: SurfaceRegistry::default(),
            services,
            saved,
            library_ready: tokio::sync::OnceCell::new(),
            last_take: Mutex::new(None),
            live: Arc::default(),
        }
    }

    /// A new listener on the event bus. It sees events sent after this call.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    fn emit(&self, event: Event) {
        // No listeners is fine.
        let _ = self.events.send(event);
    }

    /// The data root in use.
    pub fn data_dir(&self) -> &Path {
        &self.paths.data_dir
    }

    /// The resolved locations.
    pub fn paths(&self) -> &DataPaths {
        &self.paths
    }

    /// The surface-token table.
    pub fn surfaces(&self) -> &SurfaceRegistry {
        &self.surfaces
    }

    /// Redeem a surface token (`so_surface_take`).
    pub fn take_surface(&self, token: u64) -> Option<Box<dyn RetainedSurface>> {
        self.surfaces.take(token)
    }

    /// Where the time of the last successful `capture.take` went.
    pub fn last_take_timings(&self) -> Option<TakeTimings> {
        *self.last_take.lock()
    }

    /// Liveness and version.
    pub fn ping(&self) -> PingReply {
        PingReply {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            abi: ABI_VERSION,
        }
    }

    /// Version and locations.
    pub fn info(&self) -> CoreInfo {
        CoreInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            abi: ABI_VERSION,
            data_dir: self.paths.data_dir.to_string_lossy().into_owned(),
            library_dir: self.settings.get().library_dir,
        }
    }

    /// Register a global shortcut; presses arrive as [`Event::HotkeyPressed`].
    pub async fn register_hotkey(&self, binding: HotkeyBinding) -> Result<(), CoreError> {
        showoff_hotkey::register(binding).await
    }

    /// Remove a global shortcut.
    pub async fn unregister_hotkey(&self, id: String) -> Result<(), CoreError> {
        showoff_hotkey::unregister(id).await
    }

    /// The settings now.
    pub fn settings(&self) -> Settings {
        self.settings.get()
    }

    /// Replace the settings keys given in `patch`, persist, and tell every
    /// front-end with [`Event::SettingsChanged`]. The event goes out after
    /// every successful call, changed or not.
    ///
    /// `primary_shortcut` must be an accelerator `hotkey.register` would
    /// accept. A new `library_dir` is opened (and created) before anything
    /// is stored, so a directory that cannot be used changes nothing; the
    /// captures in the old directory are not moved, and
    /// `library.changed {rebuilt}` tells front-ends to reload.
    pub async fn set_settings(&self, patch: &Value) -> Result<Settings, CoreError> {
        let before = self.settings.get();
        let wanted = before.patched(patch, true)?;
        let accelerator = |key: &str, accelerator: &str| {
            showoff_hotkey::validate_accelerator(accelerator).map_err(|e| {
                CoreError::new(
                    ErrorCode::InvalidArgument,
                    format!("settings: {key}: {}", e.message),
                )
            })
        };
        if wanted.primary_shortcut != before.primary_shortcut {
            accelerator("primary_shortcut", &wanted.primary_shortcut)?;
        }
        for ((key, now), (_, was)) in wanted
            .record_shortcuts()
            .into_iter()
            .zip(before.record_shortcuts())
        {
            if let Some(now) = now
                && Some(now) != was
            {
                accelerator(key, now)?;
            }
        }
        let draw_moved = wanted.live_draw_shortcut != before.live_draw_shortcut;
        if draw_moved {
            accelerator("live_draw_shortcut", &wanted.live_draw_shortcut)?;
        }
        let moved = wanted.library_dir != before.library_dir;
        if moved {
            self.services
                .library
                .relocate(PathBuf::from(&wanted.library_dir))
                .await?;
        }
        let settings = match self.settings.set(patch) {
            Ok(settings) => settings,
            Err(err) => {
                if moved {
                    let back = PathBuf::from(&before.library_dir);
                    if let Err(e) = self.services.library.relocate(back).await {
                        log::warn!("library: could not return to the old directory: {e}");
                    }
                }
                return Err(err);
            }
        };
        if draw_moved
            && let Err(err) = self
                .overlay
                .register_draw(&settings.live_draw_shortcut)
                .await
        {
            log::warn!("live: {}: {err}", settings.live_draw_shortcut);
        }
        self.emit(Event::SettingsChanged {
            settings: settings.clone(),
        });
        if moved {
            self.emit(Event::LibraryChanged {
                reason: LibraryChange::Rebuilt,
                id: None,
            });
        }
        Ok(settings)
    }

    /// Re-broadcast a UI request as [`Event::UiRequested`].
    pub fn ui_request(&self, request: UiRequest) -> Result<(), CoreError> {
        if request.action.is_empty() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "ui.request: action is empty",
            ));
        }
        let args = match request.args {
            None | Some(Value::Null) => Value::Object(serde_json::Map::new()),
            Some(args @ Value::Object(_)) => args,
            Some(_) => {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "ui.request: args must be an object",
                ));
            }
        };
        self.emit(Event::UiRequested {
            action: request.action,
            args,
        });
        Ok(())
    }

    /// The permissions, without prompting.
    pub async fn permission_status(&self) -> Result<PermissionReply, CoreError> {
        let recorder = self.hub.recorder();
        Ok(PermissionReply {
            screen_recording: self.services.capture.permission_status().await?,
            microphone: recorder.mic_permission().await?,
            input_monitoring: recorder.input_permission().await?,
        })
    }

    /// Ask for a permission. The reply has every permission's status.
    pub async fn request_permission(
        &self,
        kind: PermissionKind,
    ) -> Result<PermissionReply, CoreError> {
        match kind {
            PermissionKind::ScreenRecording => {
                let screen_recording = self.services.capture.request_permission().await?;
                Ok(PermissionReply {
                    screen_recording,
                    ..self.permission_status().await?
                })
            }
            PermissionKind::Microphone => {
                let microphone = self.hub.recorder().request_mic_permission().await?;
                Ok(PermissionReply {
                    microphone,
                    ..self.permission_status().await?
                })
            }
            PermissionKind::InputMonitoring => {
                let input_monitoring = self.hub.recorder().request_input_permission().await?;
                Ok(PermissionReply {
                    input_monitoring,
                    ..self.permission_status().await?
                })
            }
        }
    }

    /// Open the library if it is not open yet, apply retention, and start
    /// the daily retention run. A failure is logged and tried again by the
    /// next op; the op that needs the library reports its own error.
    async fn library_ready(&self) {
        let ready = self.library_ready.get_or_try_init(|| async {
            self.services.library.warm().await?;
            prune(&self.settings, self.services.library.as_ref(), &self.events).await;
            // Before any recording can start: crash recovery lists the
            // unfinished bundles now and finishes them in the background.
            self.hub.recover_unfinished().await;
            // And shows a crash cut off, rebuilt from their logs.
            let shows = self.shows.clone();
            tokio::spawn(async move { shows.recover().await });
            let settings = self.settings.clone();
            let library = self.services.library.clone();
            let events = self.events.clone();
            tokio::spawn(async move {
                loop {
                    tokio::time::sleep(PRUNE_EVERY).await;
                    prune(&settings, library.as_ref(), &events).await;
                }
            });
            Ok::<(), CoreError>(())
        });
        if let Err(err) = ready.await {
            log::debug!("library: not ready: {err}");
        }
    }

    /// Work the core does at launch without being asked: when the library
    /// directory exists, open it, apply retention and recover recordings a
    /// crash cut off (wave decision 9). Opening still writes nothing new.
    pub async fn start_background(&self) {
        // The drawing shortcut is held from launch (wave decision 4).
        self.overlay.listen().await;
        if Path::new(&self.settings.get().library_dir).is_dir() {
            self.library_ready().await;
        }
    }

    /// Displays and capturable windows. The overlay calls this when it
    /// opens, so it also warms what the capture that follows needs: the
    /// capture backend's object cache and the library.
    pub async fn content(&self) -> Result<ContentReply, CoreError> {
        let (content, ()) = tokio::join!(self.services.capture.content(), self.library_ready());
        content
    }

    /// A still of a display, parked as a surface token.
    pub async fn snapshot(&self, display: u32) -> Result<SnapshotReply, CoreError> {
        let snapshot = self.services.capture.snapshot(display).await?;
        Ok(SnapshotReply {
            surface_token: self.surfaces.insert(snapshot.surface),
            width_px: snapshot.width_px,
            height_px: snapshot.height_px,
        })
    }

    /// Take a screenshot (wave decisions 4 and 5).
    ///
    /// In this order: capture; encode the PNG once (and, when `copy_text`
    /// resolves true, read the text alongside); save it as a file if
    /// wanted; put it on the clipboard if wanted (the text when some was
    /// read; else the image, plus a reference to the saved file when there
    /// is one); add it to the
    /// library; `library.changed {added}`; `capture.finished`; when `edit`
    /// resolves true, `ui.requested editor.open`; reply. The
    /// clipboard comes before the library because it is what the user is
    /// waiting for.
    ///
    /// A clipboard or file failure is logged and shows in
    /// [`Event::CaptureFinished`] (`copied: false`, no `saved_path`). A
    /// capture or library failure is the error reply and also an
    /// [`Event::CaptureFailed`].
    pub async fn take(&self, request: TakeRequest) -> Result<CaptureItem, CoreError> {
        match self.take_inner(request).await {
            Ok(item) => Ok(item),
            Err(err) => {
                self.emit(Event::CaptureFailed {
                    code: err.code,
                    message: err.message.clone(),
                });
                Err(err)
            }
        }
    }

    /// A request's target with `last_region` resolved; `op` names the op in
    /// the error.
    fn still_target(
        target: Target,
        settings: &Settings,
        op: &str,
    ) -> Result<StillTarget, CoreError> {
        Ok(match target {
            Target::Display { display } => StillTarget::Display { display },
            Target::Region { display, rect } => {
                if !(rect.w > 0.0 && rect.h > 0.0 && rect.x.is_finite() && rect.y.is_finite()) {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        format!("{op}: the region is empty"),
                    ));
                }
                StillTarget::Region { display, rect }
            }
            Target::Window { window } => StillTarget::Window { window },
            Target::LastRegion => match settings.last_region {
                Some(DisplayRegion { display, rect }) => StillTarget::Region { display, rect },
                None => {
                    return Err(CoreError::new(
                        ErrorCode::NotFound,
                        format!("{op}: there is no last region yet"),
                    ));
                }
            },
        })
    }

    async fn take_inner(&self, request: TakeRequest) -> Result<CaptureItem, CoreError> {
        let started = Instant::now();
        let settings = self.settings.get();
        let target = Self::still_target(request.target, &settings, "capture.take")?;
        let mut timings = TakeTimings::default();

        let cursor = request.cursor.unwrap_or(settings.still_cursor);
        let mut still = self.services.capture.still(target, cursor).await?;
        let created_unix_ms = now_unix_ms();
        timings.capture_ms = ms(started.elapsed());

        let mark = Instant::now();
        let read_text = request.copy_text.unwrap_or(settings.still_copy_text);
        let text = &self.services.text;
        let (encoded, lines) = if read_text && text.available() {
            let pixels = TextImage::Pixels(still.image.clone());
            let (encoded, lines) = tokio::join!(
                codec::encode(still.image, StillFormat::Png, 0),
                text.recognize(pixels)
            );
            (encoded, Some(lines))
        } else {
            let encoded = codec::encode(still.image, StillFormat::Png, 0).await;
            (encoded, None)
        };
        let (image, png) = encoded?;
        timings.encode_ms = ms(mark.elapsed());
        if read_text && lines.is_none() {
            log::info!("capture: copy_text asked for, but this platform cannot read text");
        }
        // An engine failure leaves `text_lines` absent: the picture is
        // copied as usual. The message never holds recognised text.
        let lines = match lines {
            Some(Ok(lines)) => Some(lines),
            Some(Err(err)) => {
                log::warn!("capture: reading the text failed: {err}");
                None
            }
            None => None,
        };

        let mut saved: Option<PathBuf> = None;
        if request.save.unwrap_or(settings.save_after_capture) {
            let mark = Instant::now();
            let format = settings.still_format;
            let dir = PathBuf::from(&settings.export_dir);
            let bytes = match format {
                StillFormat::Png => Ok(png.clone()),
                other => codec::encode(image.clone(), other, settings.jpeg_quality)
                    .await
                    .map(|(_, bytes)| bytes),
            };
            let written = match bytes {
                Ok(bytes) => {
                    let export = &self.services.export;
                    export.save_new(dir, format, bytes, created_unix_ms).await
                }
                Err(err) => Err(err),
            };
            match written {
                Ok(path) => saved = Some(path),
                Err(err) => log::warn!("capture: save failed: {err}"),
            }
            timings.save_ms = ms(mark.elapsed());
        }

        let mut copied = false;
        let mut text_lines = None;
        if let Some(lines) = lines {
            if lines.is_empty() {
                text_lines = Some(0);
            } else {
                let mark = Instant::now();
                let count = u32::try_from(lines.len()).unwrap_or(u32::MAX);
                match self.services.export.copy_text(joined(&lines)).await {
                    Ok(()) => {
                        copied = true;
                        text_lines = Some(count);
                    }
                    Err(err) => log::warn!("capture: copying the text failed: {err}"),
                }
                timings.copy_ms = ms(mark.elapsed());
                timings.to_clipboard_ms = ms(started.elapsed());
            }
        }
        // No text went on: the clipboard setting applies as usual.
        if !copied && request.copy.unwrap_or(settings.copy_after_capture) {
            let mark = Instant::now();
            // The image alone, as the system's own screenshot does; a file
            // reference only when the capture was also saved.
            let export = &self.services.export;
            match export
                .copy_image(StillFormat::Png, png.clone(), saved.clone())
                .await
            {
                Ok(()) => copied = true,
                Err(err) => log::warn!("capture: copy failed: {err}"),
            }
            timings.copy_ms = ms(mark.elapsed());
            timings.to_clipboard_ms = ms(started.elapsed());
        }

        let mark = Instant::now();
        self.library_ready().await;
        still.image = image;
        let item = self
            .services
            .library
            .add_still(still, png, created_unix_ms)
            .await?;
        timings.library_ms = ms(mark.elapsed());

        if let Some(path) = &saved {
            self.saved.lock().insert(item.id.clone(), path.clone());
        }
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Added,
            id: Some(item.id.clone()),
        });
        if let Target::Region { display, rect } = request.target {
            self.remember_region(DisplayRegion { display, rect });
        }
        let open_editor = request.edit.unwrap_or(settings.open_editor_after_still);
        self.emit(Event::CaptureFinished {
            item: item.clone(),
            copied,
            opened_editor: open_editor,
            text_lines,
            saved_path: saved.map(|path| path.to_string_lossy().into_owned()),
        });
        if open_editor {
            self.emit(editor_open(&item.id));
        }
        timings.total_ms = ms(started.elapsed());
        log::debug!("capture {}: {timings:?}", item.id);
        *self.last_take.lock() = Some(timings);
        Ok(item)
    }

    /// Read the text in a fresh capture that is not kept, or in a library
    /// still (`capture.text`), and put it on the clipboard when asked and
    /// some was found.
    ///
    /// A fresh capture adds nothing to the library, saves no file and sends
    /// no capture event; a region is remembered as the last region, as
    /// `capture.take` does. With no text engine on this platform, nothing is
    /// captured and the reply is `unsupported`.
    pub async fn capture_text(
        &self,
        request: CaptureTextRequest,
    ) -> Result<CaptureTextReply, CoreError> {
        let text = &self.services.text;
        let lines = match (request.target, request.id) {
            (Some(target), None) => {
                let settings = self.settings.get();
                let still_target = Self::still_target(target, &settings, "capture.text")?;
                if !text.available() {
                    return Err(CoreError::new(
                        ErrorCode::Unsupported,
                        "capture.text: text recognition is not available on this platform",
                    ));
                }
                let still = self.services.capture.still(still_target, false).await?;
                let lines = text.recognize(TextImage::Pixels(still.image)).await?;
                if let Target::Region { display, rect } = target {
                    self.remember_region(DisplayRegion { display, rect });
                }
                lines
            }
            (None, Some(id)) => {
                self.library_ready().await;
                let item = self.services.library.get(id).await?;
                if item.kind != CaptureKind::Still {
                    return Err(CoreError::new(
                        ErrorCode::InvalidArgument,
                        format!("capture.text: {} is not a still", item.id),
                    ));
                }
                if !text.available() {
                    return Err(CoreError::new(
                        ErrorCode::Unsupported,
                        "capture.text: text recognition is not available on this platform",
                    ));
                }
                // The stored PNG as it is: the edited picture of an edited
                // still.
                let png = Self::media_as(&item, StillFormat::Png, 100).await?;
                text.recognize(TextImage::Encoded(png)).await?
            }
            _ => {
                return Err(CoreError::new(
                    ErrorCode::InvalidArgument,
                    "capture.text: give exactly one of target and id",
                ));
            }
        };
        let joined = joined(&lines);
        let mut copied = false;
        if request.copy && !joined.is_empty() {
            match self.services.export.copy_text(joined.clone()).await {
                Ok(()) => copied = true,
                Err(err) => log::warn!("capture.text: copying the text failed: {err}"),
            }
        }
        Ok(CaptureTextReply {
            text: joined,
            lines,
            copied,
        })
    }

    fn remember_region(&self, region: DisplayRegion) {
        if self.settings.get().last_region == Some(region) {
            return;
        }
        match self.settings.update(|s| s.last_region = Some(region)) {
            Ok(settings) => self.emit(Event::SettingsChanged { settings }),
            Err(err) => log::warn!("settings: could not remember the last region: {err}"),
        }
    }

    /// A page of the library, newest first.
    pub async fn library_list(
        &self,
        request: LibraryListRequest,
    ) -> Result<LibraryListReply, CoreError> {
        self.library_ready().await;
        self.services.library.list(request).await
    }

    /// One capture.
    pub async fn library_get(&self, id: String) -> Result<CaptureItem, CoreError> {
        self.library_ready().await;
        self.services.library.get(id).await
    }

    /// Delete a capture and tell every front-end.
    pub async fn library_delete(&self, id: String) -> Result<(), CoreError> {
        self.library_ready().await;
        self.shows.cancel_item(&id).await;
        self.services.library.delete(id.clone()).await?;
        self.saved.lock().remove(&id);
        // A session editing it has nothing left to edit.
        if let Some(session) = self.engine.discard(&id).await {
            self.emit(Event::EditClosed {
                session,
                id: id.clone(),
            });
        }
        if let Some(session) = self.video.discard(&id).await {
            self.emit(Event::VideoClosed {
                session,
                id: id.clone(),
            });
        }
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Removed,
            id: Some(id),
        });
        Ok(())
    }

    /// The file a capture was last saved or exported as in this run, if it
    /// is still there.
    fn saved_file(&self, id: &str) -> Option<PathBuf> {
        let saved = self.saved.lock().get(id).cloned();
        saved.filter(|path| path.exists())
    }

    /// Show a capture in Finder: the file it was last saved as in this run,
    /// if that still exists, otherwise its bundle.
    pub async fn library_reveal(&self, id: String) -> Result<(), CoreError> {
        self.library_ready().await;
        let item = self.services.library.get(id).await?;
        let path = self
            .saved_file(&item.id)
            .unwrap_or_else(|| PathBuf::from(&item.bundle_path));
        self.services.export.reveal(path).await
    }

    /// Open a capture's media in its default app (`library.open`): the
    /// edited picture of an edited still, the MP4 of a recording.
    pub async fn library_open(&self, id: String) -> Result<(), CoreError> {
        self.library_ready().await;
        let item = self.services.library.get(id).await?;
        self.services
            .export
            .open(PathBuf::from(&item.media_path))
            .await
    }

    /// The user has seen a recovered recording (`library.ack_recovered`):
    /// it stops being offered as recovered. A capture that is not marked
    /// recovered comes back as it is.
    pub async fn library_ack_recovered(&self, id: String) -> Result<CaptureItem, CoreError> {
        self.library_ready().await;
        let item = self.services.library.get(id).await?;
        if !item.recovered {
            return Ok(item);
        }
        let item = self.services.library.ack_recovered(item.id).await?;
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Updated,
            id: Some(item.id.clone()),
        });
        Ok(item)
    }

    /// Export a capture to the clipboard or a file.
    ///
    /// The format is the request's; else, for a file with a `path`, the one
    /// its extension names; else PNG for the clipboard and
    /// `Settings::still_format` for a file. An unedited capture exported as
    /// PNG is the stored file's bytes, untouched (M1a decision 5). An edited
    /// one is rendered by the engine from its document (M1b decision 3); if
    /// an edit session has it open, the session's document is saved first
    /// and is what gets rendered.
    pub async fn export(&self, request: ExportRequest) -> Result<ExportReply, CoreError> {
        let settings = self.settings.get();
        let quality = request.quality.unwrap_or(settings.jpeg_quality);
        if !(1..=100).contains(&quality) {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "export.run: quality must be 1 to 100",
            ));
        }
        let path = request.path.filter(|p| !p.is_empty()).map(PathBuf::from);
        if let Some(path) = &path
            && !path.is_absolute()
        {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "export.run: path must be absolute",
            ));
        }
        let format = request.format.unwrap_or_else(|| match request.destination {
            ExportDestination::Clipboard => StillFormat::Png,
            ExportDestination::File => path
                .as_deref()
                .and_then(format_of_path)
                .unwrap_or(settings.still_format),
        });
        self.library_ready().await;
        let item = self.services.library.get(request.id).await?;
        if item.kind != CaptureKind::Still {
            return self.export_video(item, request.destination, path).await;
        }
        let bytes = match self.edits_of(&item).await? {
            Some(document) => self.rendered_as(&item, document, format, quality).await?,
            None => Self::media_as(&item, format, quality).await?,
        };
        match request.destination {
            ExportDestination::Clipboard => {
                let file = self.saved_file(&item.id);
                let export = &self.services.export;
                export.copy_image(format, bytes, file).await?;
                Ok(ExportReply { path: None })
            }
            ExportDestination::File => {
                let written = match path {
                    Some(path) => {
                        let export = &self.services.export;
                        export.save_to(path.clone(), bytes).await?;
                        path
                    }
                    None => {
                        let dir = PathBuf::from(&settings.export_dir);
                        let export = &self.services.export;
                        export
                            .save_new(dir, format, bytes, item.created_unix_ms)
                            .await?
                    }
                };
                self.saved.lock().insert(item.id, written.clone());
                Ok(ExportReply {
                    path: Some(written.to_string_lossy().into_owned()),
                })
            }
        }
    }

    /// A recording's export. Unedited: the file itself on the clipboard,
    /// or the MP4 copied (never re-encoded). Edited: see
    /// [`Core::export_edited_video`].
    async fn export_video(
        &self,
        item: CaptureItem,
        destination: ExportDestination,
        path: Option<PathBuf>,
    ) -> Result<ExportReply, CoreError> {
        if self.video_is_edited(&item).await {
            let id = item.id.clone();
            let clipboard = destination == ExportDestination::Clipboard;
            let written = self.export_edited_video(item, clipboard, path).await?;
            if let Some(written) = &written {
                self.saved.lock().insert(id, written.clone());
            }
            return Ok(ExportReply {
                path: written.map(|p| p.to_string_lossy().into_owned()),
            });
        }
        let media = PathBuf::from(&item.media_path);
        let export = &self.services.export;
        match destination {
            ExportDestination::Clipboard => {
                export.copy_file(media).await?;
                Ok(ExportReply { path: None })
            }
            ExportDestination::File => {
                let written = match path {
                    Some(path) => {
                        export.copy_file_to(media, path.clone()).await?;
                        path
                    }
                    None => {
                        let dir = PathBuf::from(&self.settings.get().export_dir);
                        export
                            .save_file_copy(dir, media, item.created_unix_ms)
                            .await?
                    }
                };
                self.saved.lock().insert(item.id, written.clone());
                Ok(ExportReply {
                    path: Some(written.to_string_lossy().into_owned()),
                })
            }
        }
    }

    /// The capture's media in `format`: the stored PNG as it is, or decoded
    /// and encoded again.
    async fn media_as(
        item: &CaptureItem,
        format: StillFormat,
        quality: u8,
    ) -> Result<Arc<[u8]>, CoreError> {
        let media = PathBuf::from(&item.media_path);
        let work = move || {
            let stored = std::fs::read(&media).map_err(|e| {
                let code = match e.kind() {
                    std::io::ErrorKind::NotFound => ErrorCode::NotFound,
                    _ => ErrorCode::Io,
                };
                CoreError::new(code, format!("{}: {e}", media.display()))
            })?;
            if format == StillFormat::Png {
                return Ok(Arc::<[u8]>::from(stored));
            }
            let image = codec::decode_png(&stored)?;
            showoff_dest::encode(image.as_ref(), real::dest_format(format), quality)
                .map(Arc::<[u8]>::from)
                .map_err(real::dest_error)
        };
        match tokio::task::spawn_blocking(work).await {
            Ok(result) => result,
            Err(e) => Err(CoreError::new(
                ErrorCode::Internal,
                format!("the export task failed: {e}"),
            )),
        }
    }

    /// The document that turns `item`'s source into its edited picture, or
    /// `None` when the capture is unedited. An open session is asked first
    /// (and saved); otherwise the bundle's document is read.
    async fn edits_of(
        &self,
        item: &CaptureItem,
    ) -> Result<Option<showoff_annot::Document>, CoreError> {
        if let Some(document) = self.engine.flush(&item.id).await? {
            return Ok(edit::has_edits(&document).then_some(document));
        }
        if !item.edited {
            return Ok(None);
        }
        let Some(stored) = self.services.library.document(item.id.clone()).await? else {
            return Ok(None);
        };
        match showoff_annot::Document::from_json(&stored) {
            Ok(document) => Ok(edit::has_edits(&document).then_some(document)),
            Err(e) => {
                // Export what there is (the last edited picture) rather
                // than nothing.
                log::warn!("export: the document of {} is unusable: {e}", item.id);
                Ok(None)
            }
        }
    }

    /// `item` with `document` drawn over its source, encoded in `format`.
    async fn rendered_as(
        &self,
        item: &CaptureItem,
        document: showoff_annot::Document,
        format: StillFormat,
        quality: u8,
    ) -> Result<Arc<[u8]>, CoreError> {
        let rendered = self
            .engine
            .render(document, PathBuf::from(&item.source_path))
            .await?;
        let image = codec::from_engine(rendered)?;
        let (_, bytes) = codec::encode(image, format, quality).await?;
        Ok(bytes)
    }

    /// Give the editor's frames somewhere to go: `presenter` is called on
    /// the engine thread after every frame of a session with a texture
    /// attached. `None` removes it.
    pub fn set_surface_presenter(&self, presenter: Option<SurfacePresenter>) {
        self.engine.set_presenter(presenter);
    }

    /// Whether the editing engine has been started in this process. It
    /// starts at the first edit op or the first export of an edited capture.
    pub fn engine_started(&self) -> bool {
        self.engine.started() || self.video.started()
    }

    /// How long edits took to reach the screen since the last call.
    pub fn take_edit_latency(&self) -> EditLatency {
        self.engine.take_latency()
    }

    /// Open a capture for editing (`edit.open`). Opening a capture that is
    /// already open returns the session it has. The document saved in the
    /// bundle is restored; the undo history is not (it lasts for the
    /// session).
    pub async fn edit_open(&self, id: String) -> Result<EditState, CoreError> {
        self.library_ready().await;
        let item = self.services.library.get(id).await?;
        if item.kind != CaptureKind::Still {
            return Err(CoreError::new(
                ErrorCode::Unsupported,
                "edit.open: only stills can be edited",
            ));
        }
        let stored = self.services.library.document(item.id.clone()).await?;
        self.engine
            .open(item.id, PathBuf::from(item.source_path), item.scale, stored)
            .await
    }

    /// Apply one command (`edit.apply`). With a `gesture`, consecutive calls
    /// carrying the same number are one undo step and the reply leaves the
    /// document out. The reply is sent once the change is on screen.
    pub async fn edit_apply(&self, request: EditApplyRequest) -> Result<EditState, CoreError> {
        self.engine
            .apply(request.session, request.command, request.gesture)
            .await
    }

    /// End the current gesture (`edit.end_gesture`): the next command starts
    /// a new undo step, and the preview finishes what it put off during the
    /// drag.
    pub async fn edit_end_gesture(&self, session: u64) -> Result<EditState, CoreError> {
        self.engine.step(session, edit::Step::EndGesture).await
    }

    /// Undo one step (`edit.undo`). With nothing to undo the state comes
    /// back unchanged.
    pub async fn edit_undo(&self, session: u64) -> Result<EditState, CoreError> {
        self.engine.step(session, edit::Step::Undo).await
    }

    /// Redo one step (`edit.redo`).
    pub async fn edit_redo(&self, session: u64) -> Result<EditState, CoreError> {
        self.engine.step(session, edit::Step::Redo).await
    }

    /// Remove every object and the crop, as one undoable step
    /// (`edit.revert`).
    pub async fn edit_revert(&self, session: u64) -> Result<EditState, CoreError> {
        self.engine.step(session, edit::Step::Revert).await
    }

    /// Show the session's picture in a texture (`edit.attach_texture`): the
    /// current frame is presented before this returns, and every later
    /// change presents again. One texture per session; the last one wins.
    pub async fn edit_attach_texture(&self, session: u64, texture: i64) -> Result<(), CoreError> {
        self.engine.attach_texture(session, texture).await
    }

    /// The objects under a point, topmost first (`edit.hit_test`).
    pub async fn edit_hit_test(
        &self,
        request: EditHitTestRequest,
    ) -> Result<EditHitTestReply, CoreError> {
        if !(request.point.is_finite() && request.tolerance.is_finite()) {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "edit.hit_test: the point and the tolerance must be finite",
            ));
        }
        let ids = self
            .engine
            .hit_test(request.session, request.point, request.tolerance.max(0.0))
            .await?;
        Ok(EditHitTestReply { ids })
    }

    /// Close a session (`edit.close`).
    ///
    /// The document is saved. If it changes the picture, the edited image
    /// and a thumbnail of it are rendered into the bundle, the capture is
    /// marked edited and its `media_path` is the edited image. If the
    /// document is empty (again), the capture goes back to unedited:
    /// `media_path` is the source. Then `library.changed {updated}` (when
    /// anything in the bundle changed) and `edit.closed`.
    ///
    /// The session is gone whatever happens after the engine has let go of
    /// it: if storing the edited image fails, the error is returned, the
    /// document is still in the bundle and `edit.closed` is still sent.
    pub async fn edit_close(&self, session: u64) -> Result<CaptureItem, CoreError> {
        let closed = self.engine.close(session).await?;
        let id = closed.id.clone();
        let stored = self.store_closed(closed).await;
        self.emit(Event::EditClosed { session, id });
        stored
    }

    async fn store_closed(&self, closed: edit::Closed) -> Result<CaptureItem, CoreError> {
        let library = &self.services.library;
        if let Some(saved) = closed.saved {
            match saved.await {
                Ok(result) => result?,
                Err(_) => return Err(edit::engine_error("edit.close", "the save was dropped")),
            }
        }
        let before = library.get(closed.id.clone()).await?;
        let item = match closed.image {
            Some(image) => {
                let image = codec::from_engine(image?)?;
                let (image, png) = codec::encode(image, StillFormat::Png, 0).await?;
                library.set_edited(closed.id.clone(), image, png).await?
            }
            // Never edited and still not: nothing in the bundle to change.
            None if closed.revision == 0 && !before.edited => return Ok(before),
            None => library.clear_edits(closed.id.clone()).await?,
        };
        debug_assert_eq!(item.edited, closed.edited);
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Updated,
            id: Some(closed.id),
        });
        Ok(item)
    }

    /// Add a PNG file's picture to the library as a still, as if it had
    /// just been captured. Not an op: the CLI and tests use it where there
    /// is no screen to capture. Announces `library.changed {added}`.
    pub async fn import_still(&self, png: Vec<u8>, scale: f64) -> Result<CaptureItem, CoreError> {
        let png: Arc<[u8]> = Arc::from(png);
        let decode = png.clone();
        let image = match tokio::task::spawn_blocking(move || codec::decode_png(&decode)).await {
            Ok(image) => {
                image.map_err(|e| CoreError::new(ErrorCode::InvalidArgument, e.message))?
            }
            Err(e) => return Err(CoreError::new(ErrorCode::Internal, e.to_string())),
        };
        self.library_ready().await;
        let still = Still {
            image,
            scale,
            source: CaptureSource {
                kind: SourceKind::Region,
                app: None,
                window_title: None,
                display: None,
                original_name: None,
            },
        };
        let item = self
            .services
            .library
            .add_still(still, png, now_unix_ms())
            .await?;
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Added,
            id: Some(item.id.clone()),
        });
        Ok(item)
    }
}

impl Core {
    /// Add an MP4 file to the library as a finished recording, as if it had
    /// just been recorded: the first audio track counts as system audio,
    /// the second as the microphone; `input` is an input track to keep
    /// beside it. Not an op: the CLI and tests use it where there is no
    /// screen to record. Announces `library.changed {added}`.
    pub async fn import_video(
        &self,
        mp4: PathBuf,
        scale: f64,
        input: Option<PathBuf>,
    ) -> Result<CaptureItem, CoreError> {
        let probe = mp4.clone();
        let probed =
            match tokio::task::spawn_blocking(move || real_record::probe_video(&probe)).await {
                Ok(probed) => probed?,
                Err(e) => return Err(CoreError::new(ErrorCode::Internal, e.to_string())),
            };
        self.library_ready().await;
        let library = &self.services.library;
        let (item, bundle) = library
            .begin_video(services::NewVideo {
                width_px: probed.width_px,
                height_px: probed.height_px,
                scale,
                source: CaptureSource {
                    kind: SourceKind::Region,
                    app: None,
                    window_title: None,
                    display: None,
                    original_name: None,
                },
                created_unix_ms: now_unix_ms(),
            })
            .await?;
        let copied =
            std::fs::copy(&mp4, bundle.join(showoff_library::VIDEO_FILE)).and_then(
                |_| match &input {
                    Some(input) => {
                        std::fs::copy(input, bundle.join(showoff_library::INPUT_FILE)).map(|_| ())
                    }
                    None => Ok(()),
                },
            );
        if let Err(e) = copied {
            let _ = library.discard(item.id.clone()).await;
            return Err(CoreError::new(ErrorCode::Io, format!("import: {e}")));
        }
        let item = library
            .finish_video(
                item.id,
                services::VideoMeta {
                    duration_ms: probed.duration_ms,
                    tracks: showoff_types::RecordedTracks {
                        system_audio: probed.audio_tracks >= 1,
                        mic: probed.audio_tracks >= 2,
                        input: input.is_some(),
                    },
                    markers: Vec::new(),
                    poster: probed.poster,
                    size_px: Some((probed.width_px, probed.height_px)),
                },
            )
            .await?;
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::Added,
            id: Some(item.id.clone()),
        });
        Ok(item)
    }

    /// Warm what a recording needs before the user confirms
    /// (`record.prepare`). Idempotent; a writer nobody starts is dropped
    /// after 30 s.
    pub async fn record_prepare(&self, request: RecordPrepareRequest) -> Result<(), CoreError> {
        self.library_ready().await;
        self.hub.prepare(request).await
    }

    /// Start recording (`record.start`). A refusal is also a
    /// `record.failed`.
    pub async fn record_start(
        &self,
        request: RecordStartRequest,
    ) -> Result<RecordingState, CoreError> {
        // Recovery has listed the unfinished bundles once this returns.
        self.library_ready().await;
        if self.any_show_running() {
            return Err(CoreError::new(
                ErrorCode::Busy,
                "record.start: a show is live",
            ));
        }
        self.hub.start(request).await
    }

    /// Pause (`record.pause`); while counting down or paused, the state.
    pub async fn record_pause(&self) -> Result<RecordingState, CoreError> {
        self.hub.pause().await
    }

    /// Resume (`record.resume`); while not paused, the state.
    pub async fn record_resume(&self) -> Result<RecordingState, CoreError> {
        self.hub.resume().await
    }

    /// Stop, finish the file and index it (`record.stop`).
    pub async fn record_stop(&self) -> Result<CaptureItem, CoreError> {
        self.hub.stop().await
    }

    /// Stop and remove the recording's bundle (`record.discard`).
    pub async fn record_discard(&self) -> Result<(), CoreError> {
        self.hub.discard().await
    }

    /// Discard and start again on the same target (`record.restart`).
    pub async fn record_restart(&self) -> Result<RecordingState, CoreError> {
        self.hub.restart().await
    }

    /// Drop a marker (`record.marker`).
    pub async fn record_marker(
        &self,
        request: RecordMarkerRequest,
    ) -> Result<RecordMarkerReply, CoreError> {
        Ok(RecordMarkerReply {
            at_ms: self.hub.marker(request).await?,
        })
    }

    /// The recording in progress, if any (`record.status`).
    pub async fn record_status(&self) -> Result<RecordStatusReply, CoreError> {
        Ok(RecordStatusReply {
            state: self.hub.status().await,
        })
    }

    /// Change the microphone while recording (`record.set_mic`).
    pub async fn record_set_mic(
        &self,
        request: RecordSetMicRequest,
    ) -> Result<RecordingState, CoreError> {
        self.hub.set_mic(request).await
    }

    /// Show the microphone's level before a recording (`record.meter`).
    pub async fn record_meter(&self, request: RecordMeterRequest) -> Result<(), CoreError> {
        self.hub.meter(request.on).await
    }

    /// The audio input devices (`audio.devices`).
    pub async fn audio_devices(&self) -> Result<AudioDevicesReply, CoreError> {
        Ok(AudioDevicesReply {
            inputs: self.hub.devices().await?,
        })
    }
}

/// The format a file name's extension asks for.
fn format_of_path(path: &Path) -> Option<StillFormat> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some(StillFormat::Png),
        "jpg" | "jpeg" => Some(StillFormat::Jpeg),
        "webp" => Some(StillFormat::Webp),
        _ => None,
    }
}

#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod tests;
