//! The live show (ops 163 to 174, `WAVE_20261201054417.md` decisions 2 to
//! 9): every live source recorded at once on one host clock, scenes
//! switched by key, the switch log written as it happens, and on stop the
//! take built into the show's timeline (one undo step when an editor has it
//! open).
//!
//! # Show time
//!
//! Time 0 is the end of the countdown (the recorder's origin, or with no
//! live source the instant the microphone starts writing). The clock is
//! host time minus the pauses ([`crate::show_backend::show_time_us`]), so a
//! pause leaves no gap. A switch is stamped with the host time of the key
//! that caused it, converted to show time; a key during the countdown is
//! time 0.
//!
//! # Keys
//!
//! While a show runs, the core registers `show_hotkey_mods` plus `1`–`9`,
//! `→`, `←`, `P` and `S` as global shortcuts and handles them itself
//! (decision 9). A stop by shortcut sends `ui.requested editor.open {id}`
//! so the app opens the result.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::{Mutex, RwLock};
use showoff_annot::{Command, Document as AnnotDocument, ObjectId};
use showoff_timeline::{
    AudioRole, Marker, Media, SceneSource, ShowAnnotation, ShowPlan, ShowTake, StoryboardDefaults,
    StreamKind, Switch, TakeSource, VideoCommand, VideoDocument,
};
use showoff_types::{
    CaptureItem, ContentReply, CoreError, EditHitTestReply, ErrorCode, Event, LibraryChange,
    SceneKind, ShowAnnotReply, ShowPhase, ShowResult, ShowSourceStatus, ShowState, StageVisibility,
};
use tokio::sync::broadcast;

use crate::edit::SurfacePresenter;
use crate::mic::{MicService, MicTake};
use crate::recorder::{MicChoice, TakeEnd};
use crate::services::{CaptureService, LibraryService, StillTarget};
use crate::settings::SettingsStore;
use crate::show::{invalid, remove_unused_sources};
use crate::show_backend::{
    ShowRecorderService, ShowSourcePlan, ShowTake as RecordingTake, ShowTakeDone, ShowTakeEvents,
    ShowTakeOptions, SourceFile, show_time_us,
};
use crate::show_log::{LogLine, LogSource, ShowLog, TakeHeader};
use crate::video_backend::LivePresenter;
use crate::video_session::VideoHub;
use crate::voice::{level_cell, read_level};

/// `show.state` while live: once a second.
const TICK: Duration = Duration::from_secs(1);
/// The longest countdown taken.
const MAX_COUNTDOWN_S: u32 = 10;
/// Prefix of the show's global shortcut ids.
pub(crate) const HOTKEY_PREFIX: &str = "show.";

/// Where the show's global shortcuts go: `(id, host_ns of the press)`.
pub(crate) type KeySink = tokio::sync::mpsc::UnboundedSender<(String, u64)>;

fn host_now() -> u64 {
    showoff_audio::host_time_ns()
}

/// How old a key's host time may be before it is taken as being on another
/// clock.
const KEY_TIME_SLACK_NS: u64 = 1_000_000_000;

/// A switch's key time: the one given when it is on our clock (mach
/// absolute time in ns: within 1 s before now, at most 50 ms ahead),
/// otherwise the time the call arrived.
pub(crate) fn key_time(host_ns: Option<u64>) -> u64 {
    let now = host_now();
    match host_ns {
        Some(t) if t <= now + 50_000_000 && now.saturating_sub(t) <= KEY_TIME_SLACK_NS => t,
        Some(t) => {
            log::info!("show: key time {t} is not near now ({now}); using now");
            now
        }
        None => now,
    }
}

fn no_show(op: &str, show: u64) -> CoreError {
    CoreError::new(
        ErrorCode::NotFound,
        format!("{op}: no show {show} is running"),
    )
}

fn unavailable(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::SourceUnavailable, message)
}

fn ms(us: i64) -> u64 {
    u64::try_from(us.max(0) / 1000).unwrap_or(0)
}

/// A live scene's target, resolved against what is on screen now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Resolved {
    pub target: StillTarget,
    /// The window's app, for a window scene.
    pub pid: Option<i32>,
}

/// Resolve a live scene (decision 2): a display or region needs its
/// display; a window its id, else that app's window with that title, else
/// that app's front window.
pub(crate) fn resolve(source: &SceneSource, content: &ContentReply) -> Result<Resolved, CoreError> {
    let has_display = |id: u32| content.displays.iter().any(|d| d.id == id);
    match source {
        SceneSource::Display { display } => {
            if has_display(*display) {
                Ok(Resolved {
                    target: StillTarget::Display { display: *display },
                    pid: None,
                })
            } else {
                Err(unavailable(format!("display {display} is not connected")))
            }
        }
        SceneSource::Region { display, rect } => {
            if has_display(*display) {
                Ok(Resolved {
                    target: StillTarget::Region {
                        display: *display,
                        rect: showoff_types::Rect {
                            x: rect.x,
                            y: rect.y,
                            w: rect.w,
                            h: rect.h,
                        },
                    },
                    pid: None,
                })
            } else {
                Err(unavailable(format!("display {display} is not connected")))
            }
        }
        SceneSource::Window {
            window,
            app_bundle_id,
            app_name,
            title,
        } => {
            let same_app = |w: &&showoff_types::Window| match (app_bundle_id, app_name) {
                (Some(id), _) if !id.is_empty() => w.bundle_id == *id,
                (_, Some(name)) if !name.is_empty() => w.app == *name,
                _ => false,
            };
            let found = content
                .windows
                .iter()
                .find(|w| w.id == *window)
                .or_else(|| {
                    content
                        .windows
                        .iter()
                        .filter(same_app)
                        .find(|w| title.as_deref().is_some_and(|t| w.title == t))
                })
                .or_else(|| content.windows.iter().filter(same_app).min_by_key(|w| w.z));
            match found {
                Some(w) => Ok(Resolved {
                    target: StillTarget::Window { window: w.id },
                    pid: Some(w.pid),
                }),
                None => Err(unavailable(format!(
                    "the window {} is not open",
                    title
                        .clone()
                        .or_else(|| app_name.clone())
                        .unwrap_or_else(|| window.to_string())
                ))),
            }
        }
        SceneSource::Slide { .. } | SceneSource::Clip { .. } => {
            Err(invalid("a slide or clip is not a live source"))
        }
    }
}

fn scene_kind(source: &SceneSource) -> SceneKind {
    match source {
        SceneSource::Slide { .. } => SceneKind::Slide,
        SceneSource::Clip { .. } => SceneKind::Clip,
        SceneSource::Display { .. } => SceneKind::Display,
        SceneSource::Window { .. } => SceneKind::Window,
        SceneSource::Region { .. } => SceneKind::Region,
    }
}

/// One scene as the running show uses it.
#[derive(Debug, Clone)]
struct SceneRt {
    id: String,
    label: String,
    kind: SceneKind,
    notes: Option<String>,
    /// Slide and clip scenes: their media id and size.
    media: Option<String>,
    size_px: (u32, u32),
    /// Clip scenes: the in point.
    in_us: i64,
    /// Live scenes: the source index and the app to bring forward.
    source: Option<usize>,
    pid: Option<i32>,
}

/// A running show.
pub(crate) struct Run {
    show: u64,
    id: String,
    bundle: PathBuf,
    plan: ShowPlan,
    scenes: Vec<SceneRt>,
    phase: ShowPhase,
    origin_host_ns: u64,
    /// Host `[from, to)`; an open pause runs to `u64::MAX`.
    pauses: Vec<(u64, u64)>,
    recording: Option<Arc<dyn RecordingTake>>,
    mic: Option<Box<dyn MicTake>>,
    header: TakeHeader,
    current: usize,
    scene_from_us: i64,
    switches: Vec<Switch>,
    /// Switches to each scene so far.
    visits: HashMap<String, u32>,
    live: AnnotDocument,
    drawn_at: HashMap<ObjectId, i64>,
    left: Vec<ShowAnnotation>,
    markers: Vec<Marker>,
    log: Option<ShowLog>,
    presenter: Option<Box<dyn LivePresenter>>,
    level: Arc<AtomicU32>,
    hotkeys: Vec<String>,
    hotkeys_failed: Vec<String>,
    pub(crate) ticker: Option<tokio::task::JoinHandle<()>>,
}

impl Run {
    fn now_us(&self, host_ns: u64) -> i64 {
        show_time_us(self.origin_host_ns, &self.pauses, host_ns)
    }

    fn log(&mut self, line: &LogLine) {
        if let Some(log) = self.log.as_mut() {
            log.append(line);
        }
    }

    /// Countdown over: live.
    fn refresh_phase(&mut self) -> bool {
        if self.phase == ShowPhase::Countdown && host_now() >= self.origin_host_ns {
            self.phase = ShowPhase::Live;
            return true;
        }
        false
    }

    fn state(&self) -> ShowState {
        let now = host_now();
        let elapsed = self.now_us(now);
        let scene = &self.scenes[self.current];
        let status = self.recording.as_ref().map(|r| r.status());
        let sources = self
            .header
            .sources
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let st = status.as_ref().and_then(|st| st.sources.get(i));
                ShowSourceStatus {
                    angle: s.angle.clone(),
                    label: self
                        .plan
                        .scene(s.scenes.first().map_or("", String::as_str))
                        .map(|sc| sc.label.clone())
                        .unwrap_or_default(),
                    fps: st.map_or(0.0, |s| s.fps),
                    dropped: st.map_or(0, |s| s.dropped),
                    ok: st.is_none_or(|s| s.ok),
                }
            })
            .collect();
        let live = scene.kind.is_live();
        ShowState {
            show: self.show,
            id: self.id.clone(),
            state: self.phase,
            scene: scene.id.clone(),
            scene_index: u32::try_from(self.current).unwrap_or(u32::MAX),
            scenes: u32::try_from(self.scenes.len()).unwrap_or(u32::MAX),
            scene_kind: scene.kind,
            stage: if live {
                StageVisibility::Hidden
            } else {
                StageVisibility::Shown
            },
            activate_pid: if live { scene.pid } else { None },
            elapsed_ms: ms(elapsed),
            scene_elapsed_ms: ms(elapsed - self.scene_from_us),
            countdown_ms: (self.phase == ShowPhase::Countdown)
                .then(|| self.origin_host_ns.saturating_sub(now) / 1_000_000),
            sources,
            annotations: u32::try_from(self.live.objects.len()).unwrap_or(u32::MAX),
            level_dbfs: (self.phase == ShowPhase::Live)
                .then(|| read_level(&self.level))
                .flatten(),
            notes: scene.notes.clone(),
            next_scene: self.scenes.get(self.current + 1).map(|s| s.label.clone()),
            hotkeys_failed: self.hotkeys_failed.clone(),
        }
    }

    fn blank_live(&self) -> AnnotDocument {
        let (w, h) = self.scenes[self.current].size_px;
        AnnotDocument::new(w.max(1), h.max(1), 1.0)
    }

    /// Every live annotation leaves at show time `at`.
    fn clear_live(&mut self, at: i64) {
        let scene = self.scenes[self.current].id.clone();
        let at_visit = self
            .visits
            .get(&scene)
            .copied()
            .unwrap_or(1)
            .saturating_sub(1);
        for object in std::mem::take(&mut self.live.objects) {
            let in_us = self.drawn_at.remove(&object.id).unwrap_or(at);
            if at > in_us {
                let annotation = ShowAnnotation {
                    scene: scene.clone(),
                    source: None,
                    at_visit,
                    object,
                    in_us,
                    out_us: at,
                };
                self.log(&LogLine::Annot(Box::new(annotation.clone())));
                self.left.push(annotation);
            }
        }
        self.drawn_at.clear();
        self.live = self.blank_live();
    }

    /// Put the current scene on the stage: a slide or clip shown, a live
    /// scene blank.
    fn render(&mut self) {
        let scene = self.scenes[self.current].clone();
        let live = self.live.clone();
        let Some(presenter) = self.presenter.as_mut() else {
            return;
        };
        let result = match (&scene.media, scene.kind.is_live()) {
            (Some(media), false) => presenter.show(media, scene.in_us, &live),
            _ => presenter.blank(),
        };
        if let Err(err) = result {
            log::warn!("show: stage: {err}");
        }
    }

    /// Switch to scene `index` at the key's host time. A switch to the
    /// scene on screen changes nothing (false).
    fn switch_to(&mut self, index: usize, host_ns: u64) -> bool {
        self.refresh_phase();
        if index == self.current && !self.switches.is_empty() {
            return false;
        }
        let last = self.switches.last().map_or(0, |s| s.at_us);
        let at = self.now_us(host_ns).max(last);
        if !self.switches.is_empty() {
            self.clear_live(at);
        }
        self.current = index;
        let scene = self.scenes[index].id.clone();
        *self.visits.entry(scene.clone()).or_insert(0) += 1;
        self.switches.push(Switch {
            at_us: at,
            scene: scene.clone(),
        });
        self.log(&LogLine::Switch {
            at_us: at,
            scene,
            host_ns,
        });
        self.scene_from_us = at;
        self.live = self.blank_live();
        self.render();
        true
    }

    fn pause(&mut self, host_ns: u64) -> Result<(), CoreError> {
        self.refresh_phase();
        if self.phase != ShowPhase::Live {
            return Ok(());
        }
        let at = match &self.recording {
            Some(r) => r.pause_at(host_ns)?,
            None => host_ns,
        };
        if let Some(mic) = &self.mic {
            mic.pause_at(at);
        }
        self.pauses.push((at, u64::MAX));
        self.log(&LogLine::Pause { host_ns: at });
        self.phase = ShowPhase::Paused;
        if let Some(presenter) = self.presenter.as_mut()
            && let Err(err) = presenter.pause()
        {
            log::warn!("show: {err}");
        }
        Ok(())
    }

    fn resume(&mut self, host_ns: u64) -> Result<(), CoreError> {
        if self.phase != ShowPhase::Paused {
            return Ok(());
        }
        let at = match &self.recording {
            Some(r) => r.resume_at(host_ns)?,
            None => host_ns,
        };
        if let Some(mic) = &self.mic {
            mic.resume_at(at);
        }
        if let Some(open) = self.pauses.last_mut()
            && open.1 == u64::MAX
        {
            open.1 = at;
        }
        self.log(&LogLine::Resume { host_ns: at });
        self.phase = ShowPhase::Live;
        if let Some(presenter) = self.presenter.as_mut()
            && let Err(err) = presenter.resume()
        {
            log::warn!("show: {err}");
        }
        Ok(())
    }
}

/// The audio roles of a recorded source's streams: `[system?, mic?]`.
fn source_media(id: &str, rel: &str, file: &SourceFile, offset_us: i64, angle: &str) -> Media {
    let mut channels = Vec::new();
    let mut roles = Vec::new();
    if file.system_audio {
        channels.push(2);
        roles.push(AudioRole::System);
    }
    if file.mic {
        channels.push(1);
        roles.push(AudioRole::Mic);
    }
    let mut media = Media::video(
        id,
        rel,
        file.duration_us,
        file.width_px,
        file.height_px,
        &channels,
    );
    // The mic track follows system audio in the file; without system
    // audio it is track 1.
    let mut audio = media
        .streams
        .iter_mut()
        .filter(|s| s.kind == StreamKind::Audio);
    for role in roles {
        if let Some(stream) = audio.next() {
            stream.role = Some(role);
        }
    }
    media.show_offset_us = Some(offset_us.max(0));
    media.angle = Some(angle.to_owned());
    media
}

/// What a take is built from, live or replayed from the log.
pub(crate) struct TakeParts {
    pub header: TakeHeader,
    pub duration_us: i64,
    /// Per source in header order: the file and its offset.
    pub files: Vec<Option<(SourceFile, i64)>>,
    pub voice: Option<Media>,
    pub switches: Vec<Switch>,
    pub annotations: Vec<ShowAnnotation>,
    pub markers: Vec<Marker>,
}

/// The `ShowTake` of a recorded show (decision 6). Switches to live scenes
/// whose source recorded nothing are dropped (the visit before runs on).
pub(crate) fn build_take(parts: TakeParts) -> Result<ShowTake, CoreError> {
    let mut sources = Vec::new();
    let mut recorded: Vec<String> = Vec::new();
    for (src, file) in parts.header.sources.iter().zip(&parts.files) {
        let Some((file, offset)) = file else {
            continue;
        };
        let rel = format!("{}/{}", src.dir, showoff_library::VIDEO_FILE);
        let media = source_media(&src.media, &rel, file, *offset, &src.angle);
        recorded.extend(src.scenes.iter().cloned());
        sources.push(TakeSource {
            angle: src.angle.clone(),
            scenes: src.scenes.clone(),
            media,
        });
    }
    let plan = &parts.header.plan;
    let switches: Vec<Switch> = parts
        .switches
        .into_iter()
        .filter(|s| match plan.scene(&s.scene) {
            Some(scene) if scene.source.is_live() => recorded.contains(&s.scene),
            Some(_) => true,
            None => false,
        })
        .collect();
    if switches.is_empty() {
        return Err(CoreError::new(
            ErrorCode::Cancelled,
            "the show has nothing to show (no scene was recorded)",
        ));
    }
    let audio_from = sources
        .first()
        .filter(|s| {
            s.media
                .streams
                .iter()
                .any(|st| st.kind == StreamKind::Audio)
        })
        .map(|s| s.media.id.clone());
    Ok(ShowTake {
        duration_us: parts.duration_us,
        plan: plan.clone(),
        sources,
        audio_from,
        voice: parts.voice,
        switches,
        pauses_removed: true,
        annotations: parts.annotations,
        markers: parts.markers,
    })
}

/// The show hub: one show at a time.
pub(crate) struct ShowHub {
    events: broadcast::Sender<Event>,
    settings: Arc<SettingsStore>,
    library: Arc<dyn LibraryService>,
    capture: Arc<dyn CaptureService>,
    recorder: Arc<dyn ShowRecorderService>,
    mic: Arc<dyn MicService>,
    video: Arc<VideoHub>,
    surface: Arc<RwLock<Option<SurfacePresenter>>>,
    /// Register global shortcuts while a show runs (off in unit tests).
    hotkeys: bool,
    keys: Arc<RwLock<Option<KeySink>>>,
    pub(crate) current: Mutex<Option<Arc<Mutex<Run>>>>,
    next_show: AtomicU64,
    /// Live annotation, which keeps its drawings while a show runs (M6).
    live: Mutex<Option<Arc<crate::live::LiveHub>>>,
}

/// What [`ShowHub::new`] needs.
pub(crate) struct ShowHubParts {
    pub events: broadcast::Sender<Event>,
    pub settings: Arc<SettingsStore>,
    pub library: Arc<dyn LibraryService>,
    pub capture: Arc<dyn CaptureService>,
    pub recorder: Arc<dyn ShowRecorderService>,
    pub mic: Arc<dyn MicService>,
    pub video: Arc<VideoHub>,
    pub surface: Arc<RwLock<Option<SurfacePresenter>>>,
    pub hotkeys: bool,
    pub keys: Arc<RwLock<Option<KeySink>>>,
}

struct Levels(Arc<AtomicU32>);

impl ShowTakeEvents for Levels {
    fn levels(&self, mic_dbfs: Option<f32>, _system_dbfs: Option<f32>) {
        if let Some(dbfs) = mic_dbfs {
            self.0.store(dbfs.to_bits(), Ordering::Relaxed);
        }
    }
    fn source_ended(&self, index: usize, end: TakeEnd) {
        log::warn!("show: source {index} ended: {end:?}");
    }
}

/// How a show starts.
pub(crate) struct StartArgs {
    pub item: CaptureItem,
    pub plan: ShowPlan,
    pub texture: i64,
    pub countdown_s: Option<u32>,
    pub scene: Option<String>,
}

impl ShowHub {
    pub fn new(parts: ShowHubParts) -> Arc<Self> {
        Arc::new(Self {
            events: parts.events,
            settings: parts.settings,
            library: parts.library,
            capture: parts.capture,
            recorder: parts.recorder,
            mic: parts.mic,
            video: parts.video,
            surface: parts.surface,
            hotkeys: parts.hotkeys,
            keys: parts.keys,
            live: Mutex::new(None),
            current: Mutex::new(None),
            next_show: AtomicU64::new(1),
        })
    }

    fn emit(&self, event: Event) {
        // No listeners is fine.
        let _ = self.events.send(event);
    }

    fn emit_state(&self, state: ShowState) {
        self.emit(Event::ShowState { state: Some(state) });
    }

    /// Whether a show runs (any show, or `id`'s).
    pub fn running(&self, id: Option<&str>) -> bool {
        match &*self.current.lock() {
            Some(run) => id.is_none_or(|id| run.lock().id == id),
            None => false,
        }
    }

    fn run(&self, op: &str, show: u64) -> Result<Arc<Mutex<Run>>, CoreError> {
        match &*self.current.lock() {
            Some(run) if run.lock().show == show => Ok(run.clone()),
            _ => Err(no_show(op, show)),
        }
    }

    /// Run `change` on the running show and announce the state.
    fn change(
        &self,
        op: &str,
        show: u64,
        change: impl FnOnce(&mut Run) -> Result<(), CoreError>,
    ) -> Result<ShowState, CoreError> {
        let run = self.run(op, show)?;
        let state = {
            let mut r = run.lock();
            if r.phase == ShowPhase::Stopping {
                return Err(no_show(op, show));
            }
            change(&mut r)?;
            r.state()
        };
        self.emit_state(state.clone());
        Ok(state)
    }

    /// Go live (`show.start`): resolve and dedupe the live sources, start
    /// them (or the microphone), the countdown, the log and the stage.
    pub async fn start(self: &Arc<Self>, args: StartArgs) -> Result<ShowState, CoreError> {
        let op = "show.start";
        let StartArgs {
            item,
            plan,
            texture,
            countdown_s,
            scene,
        } = args;
        let settings = self.settings.get();
        let countdown = countdown_s.unwrap_or(settings.show_countdown_s);
        if countdown > MAX_COUNTDOWN_S {
            return Err(invalid(format!("{op}: countdown_s must be 0 to 10")));
        }
        if plan.scenes.is_empty() {
            return Err(invalid(format!("{op}: the show has no scenes")));
        }
        let start_index = match &scene {
            Some(id) => plan
                .scenes
                .iter()
                .position(|s| s.id == *id)
                .ok_or_else(|| {
                    CoreError::new(ErrorCode::NotFound, format!("{op}: no scene {id}"))
                })?,
            None => 0,
        };
        let bundle = PathBuf::from(&item.bundle_path);

        // Live sources, deduplicated by target (decision 2), displays first
        // so the audio rides on the one least likely to vanish.
        let mut live = plan.live_sources();
        if live.len() > self.recorder.max_sources() {
            return Err(CoreError::new(
                ErrorCode::TooManySources,
                format!(
                    "{op}: {} live sources (at most {})",
                    live.len(),
                    self.recorder.max_sources()
                ),
            ));
        }
        live.sort_by_key(|s| match s.source {
            SceneSource::Display { .. } => 0,
            SceneSource::Region { .. } => 1,
            _ => 2,
        });
        let mut resolved = Vec::new();
        if !live.is_empty() {
            let content = self.capture.content().await?;
            for source in &live {
                let r = resolve(&source.source, &content).map_err(|e| {
                    let scene = source.scenes.first().cloned().unwrap_or_default();
                    let label = plan
                        .scene(&scene)
                        .map_or(scene.clone(), |s| s.label.clone());
                    CoreError::new(
                        e.code,
                        format!("{op}: scene {scene} ({label}): {}", e.message),
                    )
                })?;
                resolved.push(r);
            }
        }
        let first_dir = next_source_number(&bundle);
        let header_sources: Vec<LogSource> = live
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let n = first_dir + i as u32;
                LogSource {
                    angle: format!("a{}", i + 1),
                    scenes: s.scenes.clone(),
                    dir: format!("{}/{n}", showoff_library::SOURCES_DIR),
                    media: format!("src-{n}"),
                }
            })
            .collect();
        let mut scenes: Vec<SceneRt> = plan
            .scenes
            .iter()
            .map(|s| {
                let media = s.source.media();
                SceneRt {
                    id: s.id.clone(),
                    label: s.label.clone(),
                    kind: scene_kind(&s.source),
                    notes: s.notes.clone().filter(|n| !n.is_empty()),
                    media: media.map(|m| m.id.clone()),
                    size_px: media
                        .and_then(|m| Some((m.width_px?, m.height_px?)))
                        .unwrap_or((plan.output.width, plan.output.height)),
                    in_us: s.source.clip_range().map_or(0, |(i, _)| i),
                    source: None,
                    pid: None,
                }
            })
            .collect();
        for (i, src) in header_sources.iter().enumerate() {
            for scene in &src.scenes {
                if let Some(rt) = scenes.iter_mut().find(|s| s.id == *scene) {
                    rt.source = Some(i);
                    rt.pid = resolved[i].pid;
                }
            }
        }

        let countdown_d = Duration::from_secs(u64::from(countdown));
        let (level, sink) = level_cell();
        let mic_choice = if settings.record_mic {
            match settings.record_mic_device.clone() {
                Some(uid) => MicChoice::Device(uid),
                None => MicChoice::Default,
            }
        } else {
            MicChoice::Off
        };

        // The stage's presenter, over the slide and clip scenes' media.
        let presenter = self.open_presenter(&plan, &bundle, texture);

        let mut recording: Option<Arc<dyn RecordingTake>> = None;
        let mut mic: Option<Box<dyn MicTake>> = None;
        let mut voice: Option<(String, String)> = None;
        let origin_host_ns;
        if live.is_empty() {
            // No live source: the mic alone, through `MicRecorder`.
            let (id, rel) = next_voice(&bundle, self.mic.extension());
            let path = bundle.join(&rel);
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| {
                    CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display()))
                })?;
            }
            if mic_choice != MicChoice::Off {
                let service = self.mic.clone();
                let device = settings.record_mic_device.clone();
                let take = crate::real::blocking(move || {
                    service.start(device.as_deref(), &path, true, sink)
                })
                .await?;
                origin_host_ns = host_now() + countdown_d.as_nanos() as u64;
                take.resume_at(origin_host_ns);
                mic = Some(take);
                voice = Some((id, rel));
            } else {
                origin_host_ns = host_now() + countdown_d.as_nanos() as u64;
            }
        } else {
            let plans: Vec<ShowSourcePlan> = resolved
                .iter()
                .zip(&header_sources)
                .map(|(r, s)| ShowSourcePlan {
                    target: r.target,
                    dir: bundle.join(&s.dir),
                })
                .collect();
            let options = ShowTakeOptions {
                codec: settings.record_codec,
                fps: settings.show_source_fps,
                countdown: countdown_d,
                system_audio: settings.record_system_audio,
                mic: mic_choice.clone(),
                clicks: settings.record_clicks,
                keys: settings.record_keys,
            };
            let prepared = self.recorder.prepare(plans, options).await?;
            let events: Arc<dyn ShowTakeEvents> = Arc::new(Levels(level.clone()));
            let started = crate::real::blocking(move || Ok(prepared.start(events))).await?;
            let take = started.map_err(|(index, e)| {
                let scene = header_sources
                    .get(index)
                    .and_then(|s| s.scenes.first().cloned())
                    .unwrap_or_default();
                CoreError::new(
                    ErrorCode::SourceUnavailable,
                    format!("{op}: scene {scene}: {}", e.message),
                )
            })?;
            origin_host_ns = take.origin_host_ns();
            recording = Some(take);
        }
        let presenter = presenter.await.ok().flatten();

        let header = TakeHeader {
            origin_host_ns,
            plan: plan.clone(),
            sources: header_sources,
            system_audio: !live.is_empty() && settings.record_system_audio,
            mic: mic_choice != MicChoice::Off,
            voice: voice.clone(),
        };
        let log =
            match ShowLog::create(&bundle.join(showoff_library::SHOW_LOG_FILE), header.clone()) {
                Ok(log) => Some(log),
                Err(e) => {
                    log::warn!("show: no show.log: {e}");
                    None
                }
            };
        let show = self.next_show.fetch_add(1, Ordering::SeqCst);
        let mut run = Run {
            show,
            id: item.id.clone(),
            bundle,
            plan,
            scenes,
            phase: if countdown == 0 {
                ShowPhase::Live
            } else {
                ShowPhase::Countdown
            },
            origin_host_ns,
            pauses: Vec::new(),
            recording,
            mic,
            header,
            current: start_index,
            scene_from_us: 0,
            switches: Vec::new(),
            visits: HashMap::new(),
            live: AnnotDocument::new(1, 1, 1.0),
            drawn_at: HashMap::new(),
            left: Vec::new(),
            markers: Vec::new(),
            log,
            presenter,
            level,
            hotkeys: Vec::new(),
            hotkeys_failed: Vec::new(),
            ticker: None,
        };
        run.switch_to(start_index, origin_host_ns);
        let state = run.state();
        let run = Arc::new(Mutex::new(run));
        {
            let mut current = self.current.lock();
            if current.is_some() {
                // Another start won the race: undo this one.
                drop(current);
                let mut r = run.lock();
                if let Some(take) = r.recording.take() {
                    take.discard();
                }
                if let Some(mic) = r.mic.take() {
                    mic.cancel();
                }
                return Err(CoreError::new(
                    ErrorCode::Busy,
                    format!("{op}: a show runs"),
                ));
            }
            *current = Some(run.clone());
        }
        self.emit_state(state.clone());
        self.start_ticker(&run);
        if let Some(live) = self.live.lock().as_ref() {
            live.keep_begin();
        }
        if self.hotkeys {
            self.register_keys(&run, &settings.show_hotkey_mods);
        }
        Ok(state)
    }

    /// Open the stage's presenter in the background.
    fn open_presenter(
        &self,
        plan: &ShowPlan,
        bundle: &Path,
        texture: i64,
    ) -> tokio::task::JoinHandle<Option<Box<dyn LivePresenter>>> {
        let backend = self.video.backend();
        let surface = self.surface.read().clone();
        let mut slides: Vec<Media> = Vec::new();
        let mut fills: Vec<(String, bool)> = Vec::new();
        for scene in &plan.scenes {
            if let Some(media) = scene.source.media()
                && !slides.iter().any(|m| m.id == media.id)
            {
                slides.push(media.clone());
                fills.push((media.id.clone(), scene.fill));
            }
        }
        let output = (plan.output.width, plan.output.height);
        let background = plan.background;
        let bundle = bundle.to_path_buf();
        tokio::spawn(async move {
            let made = crate::real::blocking(move || {
                let mut document =
                    VideoDocument::new_storyboard(slides, output, StoryboardDefaults::default());
                document.background = background;
                for track in &mut document.tracks {
                    for clip in &mut track.clips {
                        if let Some((_, fill)) = fills.iter().find(|(id, _)| *id == clip.media) {
                            clip.fill = *fill;
                        }
                    }
                }
                let mut presenter = backend.presenter(&bundle, &document)?;
                if surface.is_some() {
                    presenter.attach(texture, surface)?;
                }
                Ok(presenter)
            })
            .await;
            match made {
                Ok(presenter) => Some(presenter),
                Err(err) => {
                    // The show is still recorded; the stage just shows nothing.
                    log::warn!("show: no stage: {err}");
                    None
                }
            }
        })
    }

    fn start_ticker(self: &Arc<Self>, run: &Arc<Mutex<Run>>) {
        let hub = Arc::downgrade(self);
        let ticking = run.clone();
        let handle = tokio::spawn(async move {
            loop {
                let wait = {
                    let r = ticking.lock();
                    if r.phase == ShowPhase::Countdown {
                        let left = r.origin_host_ns.saturating_sub(host_now());
                        Duration::from_nanos(left).min(TICK)
                    } else {
                        TICK
                    }
                };
                tokio::time::sleep(wait).await;
                let state = {
                    let mut r = ticking.lock();
                    if r.phase == ShowPhase::Stopping {
                        break;
                    }
                    r.refresh_phase();
                    r.state()
                };
                match hub.upgrade() {
                    Some(hub) => hub.emit_state(state),
                    None => break,
                }
            }
        });
        run.lock().ticker = Some(handle);
    }

    /// The show's global shortcuts (decision 9), registered in the
    /// background; failures go to `hotkeys_failed`.
    fn register_keys(self: &Arc<Self>, run: &Arc<Mutex<Run>>, mods: &str) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, u64)>();
        *self.keys.write() = Some(tx);
        let bindings = show_bindings(mods);
        let hub = Arc::downgrade(self);
        let registering = run.clone();
        let show = run.lock().show;
        tokio::spawn(async move {
            let mut handles = Vec::new();
            for (id, accelerator) in bindings {
                handles.push(tokio::spawn(async move {
                    let result = showoff_hotkey::register(showoff_types::HotkeyBinding {
                        id: id.clone(),
                        accelerator: accelerator.clone(),
                    })
                    .await;
                    (id, accelerator, result)
                }));
            }
            let mut failed = Vec::new();
            let mut ok = Vec::new();
            for handle in handles {
                if let Ok((id, accelerator, result)) = handle.await {
                    match result {
                        Ok(()) => ok.push(id),
                        Err(err) => {
                            log::info!("show: shortcut {accelerator}: {err}");
                            failed.push(accelerator);
                        }
                    }
                }
            }
            let state = {
                let mut r = registering.lock();
                r.hotkeys = ok.clone();
                r.hotkeys_failed = failed;
                (r.phase != ShowPhase::Stopping).then(|| r.state())
            };
            match (state, hub.upgrade()) {
                (Some(state), Some(hub)) => hub.emit_state(state),
                // The show ended while registering: let go now.
                _ => unregister_all(ok).await,
            }
        });
        let hub = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some((id, host_ns)) = rx.recv().await {
                let Some(hub) = hub.upgrade() else {
                    break;
                };
                if let Err(err) = hub.key(show, &id, host_ns).await {
                    log::info!("show: shortcut {id}: {err}");
                }
            }
        });
    }

    /// A show shortcut was pressed at `host_ns`.
    async fn key(self: &Arc<Self>, show: u64, id: &str, host_ns: u64) -> Result<(), CoreError> {
        let Some(action) = id.strip_prefix(HOTKEY_PREFIX) else {
            return Ok(());
        };
        match action {
            "next" => self.step(show, true, Some(host_ns)).map(|_| ()),
            "prev" => self.step(show, false, Some(host_ns)).map(|_| ()),
            "pause" => {
                let paused = self.run("show.pause", show)?.lock().phase == ShowPhase::Paused;
                if paused {
                    self.resume(show).map(|_| ())
                } else {
                    self.pause(show).map(|_| ())
                }
            }
            "stop" => {
                let result = self.stop(show, "show.stop").await?;
                self.emit(Event::UiRequested {
                    action: "editor.open".to_owned(),
                    args: serde_json::json!({"id": result.item.id}),
                });
                Ok(())
            }
            other => match other
                .strip_prefix("key.")
                .and_then(|k| k.parse::<u8>().ok())
            {
                Some(key) => {
                    let scene = {
                        let run = self.run("show.switch", show)?;
                        let r = run.lock();
                        r.plan.scene_for_key(key).map(|s| s.id.clone())
                    };
                    match scene {
                        Some(scene) => self.switch(show, &scene, Some(host_ns)).map(|_| ()),
                        None => Ok(()),
                    }
                }
                None => Ok(()),
            },
        }
    }

    /// Switch to a scene (`show.switch`).
    pub fn switch(
        &self,
        show: u64,
        scene: &str,
        host_ns: Option<u64>,
    ) -> Result<ShowState, CoreError> {
        let op = "show.switch";
        let host_ns = key_time(host_ns);
        self.change(op, show, |r| {
            let index = r.scenes.iter().position(|s| s.id == scene).ok_or_else(|| {
                CoreError::new(ErrorCode::NotFound, format!("{op}: no scene {scene}"))
            })?;
            r.switch_to(index, host_ns);
            Ok(())
        })
    }

    /// Next or previous scene (`show.next`, `show.prev`): clamped, no wrap.
    pub fn step(
        &self,
        show: u64,
        forward: bool,
        host_ns: Option<u64>,
    ) -> Result<ShowState, CoreError> {
        let op = if forward { "show.next" } else { "show.prev" };
        let host_ns = key_time(host_ns);
        self.change(op, show, |r| {
            let from = r.scenes[r.current].id.clone();
            let by = if forward { 1 } else { -1 };
            if let Some(to) = r.plan.step(&from, by).map(|s| s.id.clone())
                && let Some(index) = r.scenes.iter().position(|s| s.id == to)
            {
                r.switch_to(index, host_ns);
            }
            Ok(())
        })
    }

    /// Draw on the current slide or clip scene (`show.annot`).
    pub fn annot(&self, show: u64, command: &Command) -> Result<ShowAnnotReply, CoreError> {
        let op = "show.annot";
        if matches!(command, Command::SetCrop { .. }) {
            return Err(invalid(format!("{op}: no crop on a live scene")));
        }
        let mut touched = Vec::new();
        let state = self.change(op, show, |r| {
            if r.scenes[r.current].kind.is_live() {
                return Err(invalid(format!(
                    "{op}: annotate a live scene in the editor"
                )));
            }
            r.refresh_phase();
            let result = r
                .live
                .apply(command)
                .map_err(|e| invalid(format!("{op}: {e}")))?;
            let now = r.now_us(host_now());
            if let Some(id) = result {
                r.drawn_at.entry(id).or_insert(now);
                touched.push(id.0);
            }
            let objects: Vec<ObjectId> = r.live.objects.iter().map(|o| o.id).collect();
            r.drawn_at.retain(|id, _| objects.contains(id));
            let live = r.live.clone();
            if let Some(presenter) = r.presenter.as_mut() {
                presenter.set_live(&live);
            }
            Ok(())
        })?;
        Ok(ShowAnnotReply { state, touched })
    }

    /// Every live annotation leaves now (`show.clear`).
    pub fn clear(&self, show: u64) -> Result<ShowState, CoreError> {
        self.change("show.clear", show, |r| {
            let at = r.now_us(host_now());
            r.clear_live(at);
            let live = r.live.clone();
            if let Some(presenter) = r.presenter.as_mut() {
                presenter.set_live(&live);
            }
            Ok(())
        })
    }

    /// Pause every source and the clock (`show.pause`).
    pub fn pause(&self, show: u64) -> Result<ShowState, CoreError> {
        self.change("show.pause", show, |r| r.pause(host_now()))
    }

    /// Resume (`show.resume`).
    pub fn resume(&self, show: u64) -> Result<ShowState, CoreError> {
        self.change("show.resume", show, |r| r.resume(host_now()))
    }

    /// Drop a marker (`show.marker`).
    pub fn marker(&self, show: u64, label: Option<String>) -> Result<ShowState, CoreError> {
        self.change("show.marker", show, |r| {
            r.refresh_phase();
            let t_us = match &r.recording {
                Some(take) => take.marker(label.clone()),
                None => r.now_us(host_now()),
            };
            r.log(&LogLine::Marker {
                t_us,
                label: label.clone(),
            });
            r.markers.push(Marker { t_us, label });
            Ok(())
        })
    }

    /// The live annotations under a point (`show.hit_test`).
    pub fn hit_test(
        &self,
        show: u64,
        point: showoff_types::PixelPoint,
        tolerance: f64,
    ) -> Result<EditHitTestReply, CoreError> {
        let run = self.run("show.hit_test", show)?;
        let live = run.lock().live.clone();
        let ids = showoff_craft::hit_test(&live, point, tolerance.max(0.0))
            .into_iter()
            .map(|id| id.0)
            .collect();
        Ok(EditHitTestReply { ids })
    }

    /// Take the running show out of the hub for ending it.
    fn take_run(&self, op: &str, show: u64) -> Result<Arc<Mutex<Run>>, CoreError> {
        let mut current = self.current.lock();
        match &*current {
            Some(run) if run.lock().show == show => {}
            _ => return Err(no_show(op, show)),
        }
        current.take().ok_or_else(|| no_show(op, show))
    }

    /// The end of every show: the ticker, the stage, the shortcuts.
    fn wind_down(&self, run: &Arc<Mutex<Run>>) -> (ShowState, Vec<String>) {
        *self.keys.write() = None;
        let mut r = run.lock();
        r.phase = ShowPhase::Stopping;
        if let Some(ticker) = r.ticker.take() {
            ticker.abort();
        }
        // The presenter's threads and sound stop now.
        r.presenter = None;
        (r.state(), std::mem::take(&mut r.hotkeys))
    }

    /// Stop the show and build its timeline (`show.stop`).
    pub async fn stop(
        self: &Arc<Self>,
        show: u64,
        op: &'static str,
    ) -> Result<ShowResult, CoreError> {
        let run = self.take_run(op, show)?;
        let stop_host = host_now();
        let (state, keys) = self.wind_down(&run);
        self.emit_state(state);
        tokio::spawn(unregister_all(keys));
        let (recording, mic, end_us, origin, bundle, id) = {
            let mut r = run.lock();
            let end = r.now_us(stop_host);
            if r.phase != ShowPhase::Countdown {
                r.clear_live(end);
            }
            (
                r.recording.take(),
                r.mic.take(),
                end,
                r.origin_host_ns,
                r.bundle.clone(),
                r.id.clone(),
            )
        };
        if stop_host < origin {
            // Stopped in the countdown: nothing was recorded.
            self.discard(&run, recording, mic).await;
            self.emit(Event::ShowState { state: None });
            return Err(CoreError::new(
                ErrorCode::Cancelled,
                format!("{op}: stopped before the countdown ended"),
            ));
        }
        let done: Option<ShowTakeDone> = match recording {
            Some(take) => match crate::real::blocking(move || take.stop()).await {
                Ok(done) => Some(done),
                Err(err) => {
                    self.emit(Event::ShowState { state: None });
                    return Err(err);
                }
            },
            None => None,
        };
        let voice = match mic {
            Some(mic) => {
                let header_voice = run.lock().header.voice.clone();
                match crate::real::blocking(move || mic.stop()).await {
                    Ok(done) if done.duration_us > 0 => header_voice.map(|(id, rel)| {
                        let mut media = Media::voice(&id, &rel, done.duration_us);
                        media.show_offset_us = Some(0);
                        media
                    }),
                    Ok(done) => {
                        let _ = std::fs::remove_file(&done.path);
                        None
                    }
                    Err(err) => {
                        log::warn!("show: the microphone take is lost: {err}");
                        None
                    }
                }
            }
            None => None,
        };
        let kept = self.live_entries();
        let parts = {
            let mut r = run.lock();
            let header = r.header.clone();
            let (duration_us, files) = match &done {
                Some(done) => (
                    done.duration_us,
                    done.sources
                        .iter()
                        .map(|s| s.file.clone().map(|f| (f, s.offset_us.unwrap_or(0))))
                        .collect(),
                ),
                None => (end_us, Vec::new()),
            };
            let mut annotations = std::mem::take(&mut r.left);
            annotations.extend(live_source_annotations(
                &kept,
                &r,
                &files,
                stop_host,
                duration_us,
            ));
            TakeParts {
                header,
                duration_us,
                files,
                voice,
                switches: std::mem::take(&mut r.switches),
                annotations,
                markers: std::mem::take(&mut r.markers),
            }
        };
        let sources =
            u32::try_from(parts.files.iter().filter(|f| f.is_some()).count()).unwrap_or(u32::MAX);
        let duration_us = parts.duration_us;
        let result = self.place_take(&id, &bundle, parts).await;
        self.emit(Event::ShowState { state: None });
        let item = result?;
        crate::show_log::append_to(
            &bundle.join(showoff_library::SHOW_LOG_FILE),
            &LogLine::Stopped,
        );
        self.emit(Event::LibraryChanged {
            reason: LibraryChange::ShowRecorded,
            id: Some(id),
        });
        Ok(ShowResult {
            item,
            duration_us,
            sources,
        })
    }

    /// The take becomes the show's timeline: through the open editor's
    /// history (one undo step), else into `project.json` directly.
    pub(crate) async fn place_take(
        &self,
        id: &str,
        bundle: &Path,
        parts: TakeParts,
    ) -> Result<CaptureItem, CoreError> {
        let take = build_take(parts)?;
        let started = std::time::Instant::now();
        if let Some(session) = self.video.session_of(id).await {
            self.video
                .apply(
                    session,
                    VideoCommand::ShowTake {
                        take: Box::new(take),
                    },
                    None,
                )
                .await?;
            if let Some(snapshot) = self.video.snapshot(id).await?
                && let Some(saved) = snapshot.saved
                && let Ok(Err(err)) = saved.await
            {
                log::warn!("show: the project could not be saved: {err}");
            }
            log::info!(
                "show: the take is the timeline in {:.1} ms",
                started.elapsed().as_secs_f64() * 1000.0
            );
            return self.library.get(id.to_owned()).await;
        }
        let stored = self.library.project(id.to_owned()).await?;
        let cursor = crate::video::cursor_defaults(&self.settings.get());
        let document = match stored.as_deref().map(VideoDocument::from_json) {
            Some(Ok(mut document)) if document.is_show() => {
                document
                    .apply(&VideoCommand::ShowTake {
                        take: Box::new(take),
                    })
                    .map_err(|e| invalid(format!("show: {e}")))?;
                document
            }
            _ => {
                VideoDocument::new_show(&take, cursor).map_err(|e| invalid(format!("show: {e}")))?
            }
        };
        let item = self
            .library
            .set_show_recorded(
                id.to_owned(),
                document.to_json(),
                ms(document.duration_us()),
                (document.output.width_px, document.output.height_px),
                crate::now_unix_ms(),
            )
            .await?;
        log::info!(
            "show: the take is the timeline in {:.1} ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        let cleanup_bundle = bundle.to_path_buf();
        let cleanup_doc = document.clone();
        let _ = crate::real::blocking(move || {
            remove_unused_sources(&cleanup_bundle, &cleanup_doc);
            Ok(())
        })
        .await;
        self.poster_later(id.to_owned(), bundle.to_path_buf(), document);
        Ok(item)
    }

    /// Render the edited result's poster and thumbnail in the background.
    fn poster_later(&self, id: String, bundle: PathBuf, document: VideoDocument) {
        let backend = self.video.backend();
        let library = self.library.clone();
        let events = self.events.clone();
        tokio::spawn(async move {
            let at = (document.duration_us() / 2).min(500_000);
            let frame = crate::real::blocking(move || {
                backend.frame(&bundle, &document, &crate::FxLayers::default(), at)
            })
            .await;
            match frame {
                Ok(image) => {
                    let encoded =
                        crate::codec::encode(image, showoff_types::StillFormat::Png, 0).await;
                    if let Ok((image, png)) = encoded
                        && library
                            .set_video_poster(id.clone(), image, png)
                            .await
                            .is_ok()
                    {
                        let _ = events.send(Event::LibraryChanged {
                            reason: LibraryChange::Updated,
                            id: Some(id),
                        });
                    }
                }
                Err(err) => log::info!("show: no poster for {id}: {err}"),
            }
        });
    }

    async fn discard(
        &self,
        run: &Arc<Mutex<Run>>,
        recording: Option<Arc<dyn RecordingTake>>,
        mic: Option<Box<dyn MicTake>>,
    ) {
        // Nothing is kept: the drawings stay on screen only.
        drop(self.live_entries());
        let (bundle, dirs) = {
            let r = run.lock();
            (
                r.bundle.clone(),
                r.header
                    .sources
                    .iter()
                    .map(|s| r.bundle.join(&s.dir))
                    .collect::<Vec<_>>(),
            )
        };
        let _ = crate::real::blocking(move || {
            if let Some(take) = recording {
                take.discard();
            }
            if let Some(mic) = mic {
                mic.cancel();
            }
            for dir in dirs {
                let _ = std::fs::remove_dir_all(dir);
            }
            let _ = std::fs::remove_file(bundle.join(showoff_library::SHOW_LOG_FILE));
            Ok(())
        })
        .await;
    }

    /// Cancel the show of `id` if it runs (its item is being deleted).
    pub async fn cancel_item(&self, id: &str) {
        let show = match &*self.current.lock() {
            Some(run) => {
                let r = run.lock();
                (r.id == id).then_some(r.show)
            }
            None => None,
        };
        if let Some(show) = show
            && let Err(err) = self.cancel(show).await
        {
            log::warn!("show: {err}");
        }
    }

    /// Stop and keep nothing but the plan (`show.cancel`).
    pub async fn cancel(&self, show: u64) -> Result<(), CoreError> {
        let run = self.take_run("show.cancel", show)?;
        let (state, keys) = self.wind_down(&run);
        self.emit_state(state);
        tokio::spawn(unregister_all(keys));
        let (recording, mic) = {
            let mut r = run.lock();
            (r.recording.take(), r.mic.take())
        };
        self.discard(&run, recording, mic).await;
        self.emit(Event::ShowState { state: None });
        Ok(())
    }

    /// Rebuild the take of every show a crash cut off (decision 1): each
    /// source finished as M2 recovers one recording, the cut from
    /// `show.log`. Never fails; what cannot be read is logged.
    pub async fn recover(&self) {
        let list = self
            .library
            .list(showoff_types::LibraryListRequest {
                query: None,
                kind: Some(showoff_types::CaptureKind::Show),
                limit: 10_000,
                offset: 0,
            })
            .await;
        let items = match list {
            Ok(page) => page.items,
            Err(err) => {
                log::warn!("show: recovery: {err}");
                return;
            }
        };
        for item in items {
            let bundle = PathBuf::from(&item.bundle_path);
            let log_path = bundle.join(showoff_library::SHOW_LOG_FILE);
            let Ok(lines) = crate::show_log::read(&log_path) else {
                continue;
            };
            let Some(replay) = crate::show_log::replay(lines) else {
                continue;
            };
            if replay.ended {
                continue;
            }
            log::info!("show: recovering the take of {}", item.id);
            match self.recover_one(&item.id, &bundle, replay).await {
                Ok(_) => {
                    crate::show_log::append_to(&log_path, &LogLine::Stopped);
                    self.emit(Event::LibraryChanged {
                        reason: LibraryChange::ShowRecorded,
                        id: Some(item.id.clone()),
                    });
                }
                Err(err) => {
                    log::warn!("show: {} could not be recovered: {err}", item.id);
                    crate::show_log::append_to(&log_path, &LogLine::Cancelled);
                }
            }
        }
    }

    async fn recover_one(
        &self,
        id: &str,
        bundle: &Path,
        replay: crate::show_log::Replay,
    ) -> Result<CaptureItem, CoreError> {
        let header = replay.header;
        let origin = header.origin_host_ns;
        let pauses = replay.pauses;
        let mut files = Vec::new();
        let mut duration_us = 0i64;
        for (i, src) in header.sources.iter().enumerate() {
            let recovered = self.recorder.recover_source(bundle.join(&src.dir)).await;
            match recovered {
                Ok(r) => {
                    let offset = r
                        .first_frame_host_ns
                        .map_or(0, |host| self.recorder.show_time_us(origin, &pauses, host));
                    let file = r.file.map(|mut f| {
                        if i == 0 {
                            f.system_audio = header.system_audio && r.audio_tracks >= 1;
                            f.mic = header.mic && r.audio_tracks > u32::from(f.system_audio);
                        }
                        f
                    });
                    if let Some(f) = &file {
                        duration_us = duration_us.max(offset + f.duration_us);
                    }
                    files.push(file.map(|f| (f, offset)));
                }
                Err(err) => {
                    log::warn!("show: source {} of {id}: {err}", src.dir);
                    files.push(None);
                }
            }
        }
        if header.sources.is_empty() {
            // A mic-only show: the cut runs to its last logged event.
            let last = replay
                .switches
                .iter()
                .map(|s| s.0)
                .chain(replay.annotations.iter().map(|a| a.out_us))
                .chain(replay.markers.iter().map(|m| m.0))
                .max()
                .unwrap_or(0);
            duration_us = last + 1_000_000;
        }
        let parts = TakeParts {
            header,
            duration_us,
            files,
            voice: None,
            switches: replay
                .switches
                .into_iter()
                .filter(|(at, _)| *at < duration_us)
                .map(|(at_us, scene)| Switch { at_us, scene })
                .collect(),
            annotations: replay.annotations,
            markers: replay
                .markers
                .into_iter()
                .map(|(t_us, label)| Marker { t_us, label })
                .collect(),
        };
        self.place_take(id, bundle, parts).await
    }
}

/// The show's shortcuts: `(id, accelerator)`.
pub(crate) fn show_bindings(mods: &str) -> Vec<(String, String)> {
    let mods = mods.trim().trim_end_matches('+');
    let mut out: Vec<(String, String)> = (1..=9)
        .map(|k| (format!("{HOTKEY_PREFIX}key.{k}"), format!("{mods}+{k}")))
        .collect();
    out.push((format!("{HOTKEY_PREFIX}next"), format!("{mods}+ArrowRight")));
    out.push((format!("{HOTKEY_PREFIX}prev"), format!("{mods}+ArrowLeft")));
    out.push((format!("{HOTKEY_PREFIX}pause"), format!("{mods}+KeyP")));
    out.push((format!("{HOTKEY_PREFIX}stop"), format!("{mods}+KeyS")));
    out
}

async fn unregister_all(ids: Vec<String>) {
    for id in ids {
        if let Err(err) = showoff_hotkey::unregister(id.clone()).await {
            log::info!("show: releasing {id}: {err}");
        }
    }
}

/// The first free `sources/<n>` number of a bundle.
fn next_source_number(bundle: &Path) -> u32 {
    let dir = bundle.join(showoff_library::SOURCES_DIR);
    let used = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()))
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    used + 1
}

/// A free name for the microphone file of a show with no live source.
fn next_voice(bundle: &Path, extension: &str) -> (String, String) {
    for n in 1u32.. {
        let id = format!("voice-{n}");
        let rel = format!("{}/{id}.{extension}", showoff_library::MEDIA_DIR);
        if !bundle.join(&rel).exists() {
            return (id, rel);
        }
    }
    ("voice-x".to_owned(), format!("media/voice-x.{extension}"))
}

impl crate::Core {
    /// Whether a show runs (`id`'s, or any).
    pub(crate) fn show_running(&self, id: &str) -> bool {
        self.shows.running(Some(id))
    }

    /// Whether any show runs (recording and narration refuse to start).
    pub(crate) fn any_show_running(&self) -> bool {
        self.shows.running(None)
    }

    /// Go live (`show.start`). Refused with `busy` while a recording, a
    /// show or a narration pass runs; `source_unavailable` names the scene.
    pub async fn show_start(
        &self,
        request: showoff_types::ShowStartRequest,
    ) -> Result<ShowState, CoreError> {
        let op = "show.start";
        let item = self.show_item(op, request.id).await?;
        let busy = |what: &str| CoreError::new(ErrorCode::Busy, format!("{op}: {what} runs"));
        if self.any_show_running() {
            return Err(busy("a show"));
        }
        if self.hub.status().await.is_some() {
            return Err(busy("a recording"));
        }
        if !self.live.passes.lock().is_empty() {
            return Err(busy("a narration pass"));
        }
        let plan = self.show_plan_of(op, &item).await?;
        self.shows
            .start(StartArgs {
                item,
                plan,
                texture: request.texture,
                countdown_s: request.countdown_s,
                scene: request.scene,
            })
            .await
    }

    /// Switch to a scene (`show.switch`), stamped with the key's host time.
    pub async fn show_switch(
        &self,
        request: showoff_types::ShowSwitchRequest,
    ) -> Result<ShowState, CoreError> {
        self.shows
            .switch(request.show, &request.scene, request.host_ns)
    }

    /// Next (`show.next`, `forward`) or previous (`show.prev`) scene.
    pub async fn show_step(
        &self,
        request: showoff_types::ShowStepRequest,
        forward: bool,
    ) -> Result<ShowState, CoreError> {
        self.shows.step(request.show, forward, request.host_ns)
    }

    /// Draw on the current slide or clip scene (`show.annot`).
    pub async fn show_annot(
        &self,
        request: showoff_types::ShowAnnotRequest,
    ) -> Result<ShowAnnotReply, CoreError> {
        self.shows.annot(request.show, &request.command)
    }

    /// Every live annotation leaves now (`show.clear`).
    pub async fn show_clear(&self, show: u64) -> Result<ShowState, CoreError> {
        self.shows.clear(show)
    }

    /// Pause (`show.pause`).
    pub async fn show_pause(&self, show: u64) -> Result<ShowState, CoreError> {
        self.shows.pause(show)
    }

    /// Resume (`show.resume`).
    pub async fn show_resume(&self, show: u64) -> Result<ShowState, CoreError> {
        self.shows.resume(show)
    }

    /// Drop a marker (`show.marker`).
    pub async fn show_marker(
        &self,
        request: showoff_types::ShowMarkerRequest,
    ) -> Result<ShowState, CoreError> {
        self.shows.marker(request.show, request.label)
    }

    /// Stop and build the timeline (`show.stop`).
    pub async fn show_stop(&self, show: u64) -> Result<ShowResult, CoreError> {
        self.shows.stop(show, "show.stop").await
    }

    /// Stop and keep only the plan (`show.cancel`).
    pub async fn show_cancel(&self, show: u64) -> Result<(), CoreError> {
        self.shows.cancel(show).await
    }

    /// The live annotations under a point (`show.hit_test`).
    pub async fn show_hit_test(
        &self,
        request: showoff_types::ShowHitTestRequest,
    ) -> Result<EditHitTestReply, CoreError> {
        if !(request.point.is_finite() && request.tolerance.is_finite()) {
            return Err(invalid(
                "show.hit_test: the point and the tolerance must be finite",
            ));
        }
        self.shows
            .hit_test(request.show, request.point, request.tolerance)
    }
}

impl ShowHub {
    /// Let live annotation keep its drawings while shows run.
    pub(crate) fn set_live(&self, live: Arc<crate::live::LiveHub>) {
        *self.live.lock() = Some(live);
    }

    /// The show ended: live annotation's log of it.
    fn live_entries(&self) -> Vec<crate::live::LiveEntry> {
        self.live
            .lock()
            .as_ref()
            .map(|l| l.keep_end())
            .unwrap_or_default()
    }
}

/// The live scene on program at show time `t_us`, as its source index.
fn live_source_at(r: &Run, t_us: i64) -> Option<usize> {
    let scene = r
        .switches
        .iter()
        .take_while(|s| s.at_us <= t_us)
        .last()
        .map(|s| s.scene.clone())?;
    r.scenes.iter().find(|s| s.id == scene)?.source
}

/// Live drawings as annotations on the live source on program when each
/// began (decision 9); those drawn over a slide or clip scene are dropped
/// (the stage has its own tools).
fn live_source_annotations(
    kept: &[crate::live::LiveEntry],
    r: &Run,
    files: &[Option<(SourceFile, i64)>],
    stop_host: u64,
    duration_us: i64,
) -> Vec<ShowAnnotation> {
    if kept.is_empty() {
        return Vec::new();
    }
    let mut by_source: HashMap<usize, Vec<crate::live::LiveEntry>> = HashMap::new();
    for e in kept {
        let t = r.now_us(e.start_host_ns);
        if let Some(src) = live_source_at(r, t) {
            by_source.entry(src).or_default().push(e.clone());
        }
    }
    let mut out = Vec::new();
    for (src, entries) in by_source {
        let (Some(header), Some(Some((file, offset)))) =
            (r.header.sources.get(src), files.get(src))
        else {
            continue;
        };
        let dir = r.bundle.join(&header.dir);
        let Some(geometry) =
            crate::live_keep::source_geometry(&dir, (file.width_px, file.height_px))
        else {
            log::info!("show: source {src} has no capture geometry; its live drawings are dropped");
            continue;
        };
        let map = crate::live_keep::SourceMap {
            origin_host_ns: r.origin_host_ns,
            stop_host_ns: stop_host,
            pauses: &r.pauses,
            offset_us: *offset,
            geometry,
            duration_us,
        };
        out.extend(crate::live_keep::show_annotations(
            &entries,
            &map,
            &header.angle,
        ));
    }
    out
}
