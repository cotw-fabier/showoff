//! Live annotation over the screen (ops 180 to 192,
//! `WAVE_20261201065826.md` decisions 1 to 12).
//!
//! # The document
//!
//! One `showoff-annot` document in **global points** (top-left origin).
//! A drawing begun over a window belongs to it (`owner`); its geometry is
//! kept where it was drawn relative to the window's frame **when the
//! window's first drawing was made** (the window's anchor). `live.geometry`
//! carries each window's offset from that anchor, and Swift moves the
//! window's group by it, so a window move is one small event, not a new
//! scene. The prims of a window's objects, and commands about them
//! (`live.annot`), are in that anchored space.
//!
//! # Undo
//!
//! Whole-document snapshots, as `showoff-annot`'s `History`, but kept here
//! so that objects which fade or whose window closes leave every snapshot
//! too (an undo never brings them back).
//!
//! # Keeping
//!
//! While a recording or show runs (and `live_keep_in_recording`), every
//! object's lifetime is logged in host time ([`LiveEntry`]); laser and
//! spotlight pointer samples become objects of their own. The recording or
//! show places them into its media at stop.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use showoff_annot::{
    Arrow, Callout, Color, Command, Document, Ellipse, Freehand, Highlight, Laser, LaserPoint,
    Line, Object, ObjectId, Point, Rect, Rectangle, RegionShape, Shape, Spotlight, Step, Stroke,
    Text,
};
use showoff_types::{
    CoreError, EditHitTestReply, ErrorCode, Event, GesturePhase, LiveAnnotReply, LiveAnnotRequest,
    LiveCommand, LiveFade, LiveGeometry, LiveGestureReply, LiveGestureRequest, LiveHitTestRequest,
    LiveLensReply, LiveLensRequest, LiveMode, LiveOwner, LivePointer, LivePointerRequest, LiveRect,
    LiveScene, LiveSceneObject, LiveStartRequest, LiveState, LiveToolRequest, LiveWindowGeometry,
    Settings,
};
use tokio::sync::broadcast;

use crate::edit::SurfacePresenter;
use crate::live_screen::{LiveLensStream, LiveScreen, LiveWatch, LiveWindowState};
use crate::settings::SettingsStore;

/// Prefix of live annotation's global shortcut ids.
pub(crate) const HOTKEY_PREFIX: &str = "live.";
/// The id of the always-held drawing shortcut (`live_draw_shortcut`).
pub(crate) const DRAW_ID: &str = "live.draw";
/// At most this many `live.scene` events a second.
const SCENE_EVERY: Duration = Duration::from_millis(16);
/// A shape dragged less than this (points) is a click: it is dropped, or
/// for text and callouts given a default size.
const CLICK_PT: f64 = 3.0;
/// Laser objects are split this often (wave decision 8).
const LASER_SPLIT_NS: u64 = 60_000_000_000;
/// Spotlight pointer keys: at most 30 a second.
const SPOTLIGHT_KEY_NS: u64 = 33_333_333;
/// The lens stream stops this long after the lens is turned off.
const LENS_LINGER: Duration = Duration::from_secs(2);
/// How far a host time may be from now before it is taken as another
/// clock (as M5's key times).
const HOST_SLACK_NS: u64 = 1_000_000_000;
/// The base of the live document: any global point fits.
const BASE: u32 = 1 << 20;

/// Where the session's shortcuts go: `(id, host_ns of the press)`.
pub(crate) type KeySink = tokio::sync::mpsc::UnboundedSender<(String, u64)>;

fn host_now() -> u64 {
    showoff_audio::host_time_ns()
}

/// A pointer event's host time: the one given when it is on our clock,
/// else now.
fn host_time(given: u64) -> u64 {
    let now = host_now();
    if given != 0 && given <= now + 50_000_000 && now.saturating_sub(given) <= HOST_SLACK_NS {
        given
    } else {
        now
    }
}

fn not_running(op: &str) -> CoreError {
    CoreError::new(
        ErrorCode::NotFound,
        format!("{op}: live annotation is not running"),
    )
}

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::new(ErrorCode::InvalidArgument, message)
}

/// A drawing tool (wave decision 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Tool {
    Select,
    Arrow,
    Line,
    Rectangle,
    Ellipse,
    Pen,
    Text,
    Callout,
    Step,
    Highlight,
    Spotlight,
}

impl Tool {
    const ALL: [Tool; 11] = [
        Tool::Select,
        Tool::Arrow,
        Tool::Line,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Pen,
        Tool::Text,
        Tool::Callout,
        Tool::Step,
        Tool::Highlight,
        Tool::Spotlight,
    ];

    fn name(self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Arrow => "arrow",
            Tool::Line => "line",
            Tool::Rectangle => "rectangle",
            Tool::Ellipse => "ellipse",
            Tool::Pen => "pen",
            Tool::Text => "text",
            Tool::Callout => "callout",
            Tool::Step => "step",
            Tool::Highlight => "highlight",
            Tool::Spotlight => "spotlight",
        }
    }

    fn parse(name: &str) -> Option<Tool> {
        let name = name.trim().to_ascii_lowercase();
        let name = match name.as_str() {
            "freehand" => "pen",
            "rect" => "rectangle",
            "oval" => "ellipse",
            other => other,
        };
        Tool::ALL.into_iter().find(|t| t.name() == name)
    }

    /// Whether a click (no drag) makes nothing.
    fn needs_drag(self) -> bool {
        matches!(
            self,
            Tool::Arrow
                | Tool::Line
                | Tool::Rectangle
                | Tool::Ellipse
                | Tool::Highlight
                | Tool::Spotlight
        )
    }
}

/// One object's lifetime while a recording or show keeps strokes.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveEntry {
    /// The object as drawn, in global points (a window's objects in its
    /// anchored space: add `moves` for where the window took it).
    pub object: Object,
    /// Host time it appeared.
    pub start_host_ns: u64,
    /// Host time it ended (clear, fade, undo, delete, window closed), or
    /// `None` while it is still on screen.
    pub end_host_ns: Option<u64>,
    /// What it belongs to.
    pub owner: Option<LiveOwner>,
    /// `(host_ns, dx, dy)`: the owner window's offset from where the object
    /// is drawn, from that time on (a spotlight pointer's offset from its
    /// first position). Empty when it never moved.
    pub moves: Vec<(u64, f64, f64)>,
}

/// The log of a running recording or show.
#[derive(Default)]
struct LiveLog {
    entries: Vec<LiveEntry>,
    /// Live object id to its open entry.
    open: HashMap<u64, usize>,
    /// The laser object being written, and when it began.
    laser: Option<usize>,
    /// The spotlight object being written, and its last key's host time.
    spotlight: Option<(usize, u64)>,
}

impl LiveLog {
    fn begin(&mut self, object: &Object, owner: Option<LiveOwner>, offset: (f64, f64), at: u64) {
        let moves = if offset == (0.0, 0.0) {
            Vec::new()
        } else {
            vec![(at, offset.0, offset.1)]
        };
        self.entries.push(LiveEntry {
            object: plain(object),
            start_host_ns: at,
            end_host_ns: None,
            owner,
            moves,
        });
        self.open.insert(object.id.0, self.entries.len() - 1);
    }

    fn end(&mut self, id: u64, at: u64) {
        if let Some(i) = self.open.remove(&id)
            && let Some(e) = self.entries.get_mut(i)
        {
            e.end_host_ns = Some(at.max(e.start_host_ns));
        }
    }

    fn update(&mut self, object: &Object) {
        if let Some(&i) = self.open.get(&object.id.0)
            && let Some(e) = self.entries.get_mut(i)
        {
            // Keep the keys the log added (a fade's opacity).
            e.object.shape = object.shape.clone();
        }
    }

    /// The object starts fading at `at`: opacity keys in its own time
    /// (decision 7), and its end when it is gone.
    fn fade(&mut self, id: u64, at: u64, hold_ms: u32, out_ms: u32) {
        if let Some(&i) = self.open.get(&id)
            && let Some(e) = self.entries.get_mut(i)
        {
            let own = i64::try_from(at.saturating_sub(e.start_host_ns) / 1000).unwrap_or(0);
            let hold = own + i64::from(hold_ms) * 1000;
            let gone = hold + i64::from(out_ms) * 1000;
            e.object.keys.insert(
                "opacity".to_owned(),
                vec![
                    showoff_annot::Key {
                        t_us: hold,
                        value: 1.0,
                        ease: showoff_annot::Ease::Linear,
                    },
                    showoff_annot::Key {
                        t_us: gone.max(hold + 1),
                        value: 0.0,
                        ease: showoff_annot::Ease::Linear,
                    },
                ],
            );
        }
    }

    fn end_pointers(&mut self, at: u64) {
        for i in [self.laser.take(), self.spotlight.take().map(|(i, _)| i)]
            .into_iter()
            .flatten()
        {
            if let Some(e) = self.entries.get_mut(i)
                && e.end_host_ns.is_none()
            {
                e.end_host_ns = Some(at.max(e.start_host_ns));
            }
        }
    }

    fn end_all(&mut self, at: u64) {
        let open: Vec<u64> = self.open.keys().copied().collect();
        for id in open {
            self.end(id, at);
        }
        self.end_pointers(at);
    }
}

/// The object without the live session's bookkeeping, as kept.
fn plain(object: &Object) -> Object {
    object.clone()
}

/// Where the owner window of an object is now.
#[derive(Debug, Clone, PartialEq)]
struct Win {
    /// The frame when its first object was drawn.
    anchor: Rect,
    dx: f64,
    dy: f64,
    visible: bool,
    clip: Vec<Rect>,
}

/// A drawing gesture in progress.
#[derive(Debug, Clone)]
struct Gesture {
    tool: Tool,
    /// The object it draws (or, with select, drags).
    id: Option<ObjectId>,
    /// Where it began, in the object's space.
    start: Point,
    /// The last point, in the object's space.
    last: Point,
    /// Subtracted from screen points: the owner window's offset.
    offset: (f64, f64),
    /// The snapshot was pushed (the gesture changed something).
    pushed: bool,
}

/// One live annotation session.
struct Session {
    doc: Document,
    undo: Vec<Document>,
    redo: Vec<Document>,
    mode: LiveMode,
    tool: Tool,
    color: Color,
    width: f64,
    fade: bool,
    fade_hold: u32,
    fade_out: u32,
    pointer: LivePointer,
    owners: HashMap<u64, LiveOwner>,
    /// Fading objects: when they finished (ms on the hub's clock).
    fading: HashMap<u64, u64>,
    /// When each object appeared (ms on the hub's clock): its own time 0.
    born: HashMap<u64, u64>,
    windows: HashMap<u32, Win>,
    gesture: Option<Gesture>,
    selection: Vec<u64>,
    editing_text: Option<u64>,
    /// The `live.annot` gesture number of the last step.
    annot_gesture: Option<u64>,
    hotkeys: Vec<String>,
    hotkeys_failed: Vec<String>,
    displays: Vec<(u32, Rect)>,
    watch: Option<Box<dyn LiveWatch>>,
    watched: Vec<u32>,
    /// Display-list cache: the object as last outlined, and its prims.
    prims: HashMap<u64, (Object, Vec<Value>)>,
}

impl Session {
    fn offset_of(&self, id: u64) -> (f64, f64) {
        match self.owners.get(&id) {
            Some(LiveOwner::Window(w)) => self.windows.get(w).map_or((0.0, 0.0), |w| (w.dx, w.dy)),
            _ => (0.0, 0.0),
        }
    }

    fn visible(&self, id: u64) -> bool {
        match self.owners.get(&id) {
            Some(LiveOwner::Window(w)) => self.windows.get(w).is_none_or(|w| w.visible),
            _ => true,
        }
    }

    fn display_at(&self, p: Point) -> Option<u32> {
        self.displays
            .iter()
            .find(|(_, r)| r.contains(p))
            .or_else(|| self.displays.first())
            .map(|(id, _)| *id)
    }

    /// Push the undo snapshot of the document as it is now.
    fn push(&mut self) {
        self.undo.push(self.doc.clone());
        if self.undo.len() > showoff_annot::DEFAULT_UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// Remove `ids` from the document and every snapshot (fade, window
    /// closed): not an undoable step.
    fn forget(&mut self, ids: &HashSet<u64>) {
        let keep = |d: &mut Document| d.objects.retain(|o| !ids.contains(&o.id.0));
        keep(&mut self.doc);
        self.undo.iter_mut().for_each(keep);
        self.redo.iter_mut().for_each(keep);
        // Steps that now change nothing are no steps.
        self.undo.dedup();
        while self
            .undo
            .last()
            .is_some_and(|d| d.objects == self.doc.objects)
        {
            self.undo.pop();
        }
        self.redo.dedup();
        while self
            .redo
            .last()
            .is_some_and(|d| d.objects == self.doc.objects)
        {
            self.redo.pop();
        }
        self.selection.retain(|id| !ids.contains(id));
        if self.editing_text.is_some_and(|id| ids.contains(&id)) {
            self.editing_text = None;
        }
        for id in ids {
            self.fading.remove(id);
            self.prims.remove(id);
        }
    }

    /// End typing into a text or callout: an empty one goes.
    fn finish_text(&mut self) {
        let Some(id) = self.editing_text.take() else {
            return;
        };
        let empty = self
            .doc
            .object(ObjectId(id))
            .is_some_and(|o| match &o.shape {
                Shape::Text(t) => t.text.trim().is_empty(),
                Shape::Callout(c) => c.text.trim().is_empty(),
                _ => false,
            });
        if empty {
            self.doc.objects.retain(|o| o.id.0 != id);
            self.selection.retain(|s| *s != id);
        }
    }

    fn window_ids(&self) -> Vec<u32> {
        let mut ids: Vec<u32> = self
            .owners
            .iter()
            .filter(|(id, _)| self.doc.object(ObjectId(**id)).is_some())
            .filter_map(|(_, o)| match o {
                LiveOwner::Window(w) => Some(*w),
                LiveOwner::Display(_) => None,
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// Live annotation: at most one session, alongside everything else.
pub(crate) struct LiveHub {
    events: broadcast::Sender<Event>,
    settings: Arc<SettingsStore>,
    screen: Arc<dyn LiveScreen>,
    presenter: Arc<RwLock<Option<SurfacePresenter>>>,
    clock: Instant,
    session: Mutex<Option<Session>>,
    /// Counts sessions, so a task of an ended session does nothing.
    generation: AtomicU64,
    /// Register global shortcuts (off in unit tests).
    hotkeys: bool,
    keys: Arc<RwLock<Option<KeySink>>>,
    /// The drawing shortcut registered now.
    draw: Mutex<Option<String>>,
    scene_dirty: AtomicBool,
    scene_wake: tokio::sync::Notify,
    log: Mutex<Option<LiveLog>>,
    lens: Mutex<Option<LensRun>>,
    next_token: AtomicU64,
    weak: Mutex<std::sync::Weak<LiveHub>>,
}

struct LensRun {
    stream: Arc<dyn LiveLensStream>,
    token: i64,
    /// Bumped on every on/off, so a lingering close knows it is stale.
    serial: u64,
}

/// What [`LiveHub::new`] needs.
pub(crate) struct LiveHubParts {
    pub events: broadcast::Sender<Event>,
    pub settings: Arc<SettingsStore>,
    pub screen: Arc<dyn LiveScreen>,
    pub presenter: Arc<RwLock<Option<SurfacePresenter>>>,
    pub hotkeys: bool,
    pub keys: Arc<RwLock<Option<KeySink>>>,
}

/// What changed, to tell the front-ends after the lock is let go.
#[derive(Default)]
struct Out {
    state: Option<Option<LiveState>>,
    scene: bool,
    geometry: Option<LiveGeometry>,
}

impl LiveHub {
    pub(crate) fn new(parts: LiveHubParts) -> Arc<Self> {
        let hub = Arc::new(Self {
            events: parts.events,
            settings: parts.settings,
            screen: parts.screen,
            presenter: parts.presenter,
            clock: Instant::now(),
            session: Mutex::new(None),
            generation: AtomicU64::new(0),
            hotkeys: parts.hotkeys,
            keys: parts.keys,
            draw: Mutex::new(None),
            scene_dirty: AtomicBool::new(false),
            scene_wake: tokio::sync::Notify::new(),
            log: Mutex::new(None),
            lens: Mutex::new(None),
            next_token: AtomicU64::new(1 << 40),
            weak: Mutex::new(std::sync::Weak::new()),
        });
        *hub.weak.lock() = Arc::downgrade(&hub);
        hub
    }

    fn me(&self) -> Option<Arc<LiveHub>> {
        self.weak.lock().upgrade()
    }

    fn emit(&self, event: Event) {
        // No listeners is fine.
        let _ = self.events.send(event);
    }

    fn now_ms(&self) -> u64 {
        u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn keeping(&self) -> bool {
        self.log.lock().is_some()
    }

    fn state_of(&self, s: &Session) -> LiveState {
        LiveState {
            state: s.mode,
            tool: s.tool.name().to_owned(),
            color: s.color,
            width: s.width,
            fade: s.fade,
            pointer: s.pointer,
            objects: u32::try_from(s.doc.objects.len()).unwrap_or(u32::MAX),
            can_undo: !s.undo.is_empty(),
            can_redo: !s.redo.is_empty(),
            recording: self.keeping(),
            hotkeys_failed: s.hotkeys_failed.clone(),
            editing_text: s.editing_text,
        }
    }

    fn send(&self, out: Out) {
        if let Some(geometry) = out.geometry {
            self.emit(Event::LiveGeometry(geometry));
        }
        if out.scene {
            self.scene_dirty.store(true, Ordering::Release);
            self.scene_wake.notify_one();
        }
        if let Some(state) = out.state {
            self.emit(Event::LiveState { state });
        }
    }

    /// Log changes between `before` and the document now, at `at`.
    fn log_changes(&self, before: &Document, s: &Session, at: u64) {
        let mut guard = self.log.lock();
        let Some(log) = guard.as_mut() else {
            return;
        };
        let old: HashMap<u64, &Object> = before.objects.iter().map(|o| (o.id.0, o)).collect();
        let new: HashSet<u64> = s.doc.objects.iter().map(|o| o.id.0).collect();
        for id in old.keys() {
            if !new.contains(id) {
                log.end(*id, at);
            }
        }
        for o in &s.doc.objects {
            match old.get(&o.id.0) {
                None => log.begin(o, s.owners.get(&o.id.0).copied(), s.offset_of(o.id.0), at),
                Some(was) if *was != o => log.update(o),
                Some(_) => {}
            }
        }
    }

    /// Run `f` on the session, then log what it changed and say so.
    fn with<T>(
        &self,
        op: &str,
        f: impl FnOnce(&mut Session, &LiveHub) -> Result<(T, bool), CoreError>,
    ) -> Result<(T, LiveState), CoreError> {
        let (value, state, changed, ended) = {
            let mut guard = self.session.lock();
            let s = guard.as_mut().ok_or_else(|| not_running(op))?;
            let before = s.doc.clone();
            let (value, changed) = f(s, self)?;
            let at = host_now();
            if changed {
                let now = self.now_ms();
                for o in &s.doc.objects {
                    s.born.entry(o.id.0).or_insert(now);
                }
                self.log_changes(&before, s, at);
                self.sync_watch(s);
            }
            let ended = Self::would_end(s);
            (value, self.state_of(s), changed, ended)
        };
        if ended {
            self.end("auto");
            return Ok((value, state));
        }
        self.send(Out {
            state: Some(Some(state.clone())),
            scene: changed,
            geometry: None,
        });
        Ok((value, state))
    }

    /// Wave goal 3: an empty, click-through screen with no pointer tool
    /// ends live annotation.
    fn would_end(s: &Session) -> bool {
        s.mode == LiveMode::Pointing
            && s.doc.objects.is_empty()
            && s.pointer == LivePointer::None
            && s.gesture.is_none()
            && s.editing_text.is_none()
    }

    /// Watch exactly the windows that own objects (decision 6); nothing
    /// when none does.
    fn sync_watch(&self, s: &mut Session) {
        let ids = s.window_ids();
        s.windows.retain(|id, _| ids.contains(id));
        if ids == s.watched {
            return;
        }
        s.watched = ids.clone();
        if ids.is_empty() {
            // Not dropped here: this may run inside the watcher's own
            // callback, and stopping a watcher joins its thread.
            if let Some(w) = s.watch.take() {
                std::thread::spawn(move || drop(w));
            }
            return;
        }
        match &s.watch {
            Some(w) => w.set_ids(&ids),
            None => {
                let hub = self.weak.lock().clone();
                let generation = self.generation.load(Ordering::Acquire);
                s.watch = Some(self.screen.watch(
                    &ids,
                    Box::new(move |states| {
                        if let Some(hub) = hub.upgrade() {
                            hub.windows_changed(generation, states);
                        }
                    }),
                ));
            }
        }
    }

    fn geometry_of(s: &Session) -> LiveGeometry {
        let mut windows: Vec<LiveWindowGeometry> = s
            .windows
            .iter()
            .map(|(id, w)| LiveWindowGeometry {
                window: *id,
                dx: w.dx,
                dy: w.dy,
                visible: w.visible,
                clip: w
                    .clip
                    .iter()
                    .map(|r| LiveRect {
                        x: r.x,
                        y: r.y,
                        width: r.w,
                        height: r.h,
                    })
                    .collect(),
            })
            .collect();
        windows.sort_by_key(|w| w.window);
        LiveGeometry { windows }
    }

    /// The window watcher saw changes.
    fn windows_changed(&self, generation: u64, states: Vec<LiveWindowState>) {
        if self.generation.load(Ordering::Acquire) != generation {
            return;
        }
        let at = host_now();
        let mut out = Out::default();
        let ended = {
            let mut guard = self.session.lock();
            let Some(s) = guard.as_mut() else { return };
            let mut gone = HashSet::new();
            let mut moved = Vec::new();
            let mut changed = false;
            for st in states {
                let Some(w) = s.windows.get_mut(&st.id) else {
                    continue;
                };
                if st.gone {
                    gone.insert(st.id);
                    continue;
                }
                let dx = st.frame.x - w.anchor.x;
                let dy = st.frame.y - w.anchor.y;
                let visible = st.on_screen;
                if (dx, dy) != (w.dx, w.dy) {
                    moved.push((st.id, dx, dy));
                }
                if (dx, dy, visible) != (w.dx, w.dy, w.visible) || st.clip != w.clip {
                    changed = true;
                }
                w.dx = dx;
                w.dy = dy;
                w.visible = visible;
                w.clip = st.clip;
            }
            if !moved.is_empty()
                && let Some(log) = self.log.lock().as_mut()
            {
                for (win, dx, dy) in &moved {
                    for (id, owner) in &s.owners {
                        if *owner == LiveOwner::Window(*win)
                            && let Some(&i) = log.open.get(id)
                            && let Some(e) = log.entries.get_mut(i)
                        {
                            e.moves.push((at, *dx, *dy));
                        }
                    }
                }
            }
            if !gone.is_empty() {
                // A closed window's drawings go (kept in a recording up to
                // now).
                let ids: HashSet<u64> = s
                    .owners
                    .iter()
                    .filter(|(_, o)| matches!(o, LiveOwner::Window(w) if gone.contains(w)))
                    .map(|(id, _)| *id)
                    .collect();
                let before = s.doc.clone();
                s.forget(&ids);
                for w in &gone {
                    s.windows.remove(w);
                }
                self.log_changes(&before, s, at);
                self.sync_watch(s);
                out.scene = true;
                out.state = Some(Some(self.state_of(s)));
                changed = true;
            }
            if changed {
                out.geometry = Some(Self::geometry_of(s));
            }
            Self::would_end(s)
        };
        if ended {
            self.end("windows closed");
            return;
        }
        self.send(out);
    }

    /// Build the scene from the session (prims cached per object).
    fn scene_of(s: &mut Session, now_ms: u64) -> LiveScene {
        let mut objects = Vec::with_capacity(s.doc.objects.len());
        let settings_fade = |id: u64, fading: &HashMap<u64, u64>, hold: u32, out: u32| {
            fading.get(&id).map(|start| LiveFade {
                start_ms: *start,
                hold_ms: hold,
                out_ms: out,
            })
        };
        let (hold, out) = (s.fade_hold, s.fade_out);
        for o in &s.doc.objects {
            let id = o.id.0;
            // The object's own clock: µs since it appeared (what a laser's
            // samples and any keys are relative to).
            let own_us = s.born.get(&id).map_or(0, |b| {
                i64::try_from(now_ms.saturating_sub(*b)).unwrap_or(i64::MAX / 1000) * 1000
            });
            let timed = matches!(o.shape, Shape::Laser(_)) || !o.keys.is_empty();
            let fresh = match s.prims.get(&id) {
                Some((was, prims)) if was == o && !timed => prims.clone(),
                _ => {
                    let prims: Vec<Value> = showoff_annot::outline(o, &s.doc, own_us)
                        .iter()
                        .filter_map(|p| serde_json::to_value(p).ok())
                        .collect();
                    s.prims.insert(id, (o.clone(), prims.clone()));
                    prims
                }
            };
            objects.push(LiveSceneObject {
                id,
                owner: s.owners.get(&id).copied(),
                prims: fresh,
                fade: settings_fade(id, &s.fading, hold, out),
            });
        }
        LiveScene {
            objects,
            selection: s.selection.clone(),
        }
    }

    /// Emit `live.scene` at most every 16 ms while a session runs.
    fn spawn_scene_task(self: &Arc<Self>, generation: u64) {
        let hub = self.clone();
        tokio::spawn(async move {
            let mut last = Instant::now() - SCENE_EVERY;
            loop {
                if hub.generation.load(Ordering::Acquire) != generation {
                    return;
                }
                if !hub.scene_dirty.load(Ordering::Acquire) {
                    hub.scene_wake.notified().await;
                    continue;
                }
                let wait = SCENE_EVERY.saturating_sub(last.elapsed());
                if !wait.is_zero() {
                    tokio::time::sleep(wait).await;
                }
                if hub.generation.load(Ordering::Acquire) != generation {
                    return;
                }
                hub.scene_dirty.store(false, Ordering::Release);
                let scene = {
                    let mut guard = hub.session.lock();
                    match guard.as_mut() {
                        Some(s) => Self::scene_of(s, hub.now_ms()),
                        None => return,
                    }
                };
                last = Instant::now();
                hub.emit(Event::LiveScene(scene));
            }
        });
    }

    // ---- ops ----

    /// `live.start`: start, or change mode and pointer (idempotent).
    pub(crate) async fn start(
        self: &Arc<Self>,
        request: LiveStartRequest,
        displays: Vec<(u32, Rect)>,
    ) -> Result<LiveState, CoreError> {
        let mode = request.mode.unwrap_or(LiveMode::Drawing);
        let started = {
            let mut guard = self.session.lock();
            match guard.as_mut() {
                Some(s) => {
                    s.mode = mode;
                    if let Some(p) = request.pointer {
                        s.pointer = p;
                    }
                    if !s.displays.is_empty() || displays.is_empty() {
                    } else {
                        s.displays = displays;
                    }
                    false
                }
                None => {
                    let settings = self.settings.get();
                    *guard = Some(new_session(&settings, mode, request.pointer, displays));
                    self.generation.fetch_add(1, Ordering::AcqRel);
                    true
                }
            }
        };
        if started {
            let generation = self.generation.load(Ordering::Acquire);
            self.spawn_scene_task(generation);
            if self.hotkeys {
                self.register_session_keys(generation);
            }
            log::info!("live: started ({mode:?})");
        }
        let state = {
            let guard = self.session.lock();
            let s = guard.as_ref().ok_or_else(|| not_running("live.start"))?;
            self.state_of(s)
        };
        if let Some(p) = request.pointer {
            self.pointer_changed(p);
        }
        self.send(Out {
            state: Some(Some(state.clone())),
            scene: started,
            geometry: None,
        });
        Ok(state)
    }

    /// `live.mode`.
    pub(crate) fn set_mode(&self, mode: LiveMode) -> Result<LiveState, CoreError> {
        self.with("live.mode", |s, _| {
            s.mode = mode;
            if mode == LiveMode::Pointing {
                s.finish_text();
                s.gesture = None;
            }
            Ok(((), true))
        })
        .map(|(_, state)| state)
    }

    /// `live.tool`.
    pub(crate) fn tool(&self, request: LiveToolRequest) -> Result<LiveState, CoreError> {
        let tool = match &request.tool {
            Some(name) => Some(Tool::parse(name).ok_or_else(|| {
                invalid(format!(
                    "live.tool: unknown tool {name:?}; the tools are {}",
                    Tool::ALL.map(Tool::name).join(", ")
                ))
            })?),
            None => None,
        };
        if let Some(w) = request.width
            && !(1.0..=64.0).contains(&w)
        {
            return Err(invalid("live.tool: width must be 1 to 64"));
        }
        let pointer = request.pointer;
        let result = self
            .with("live.tool", |s, _| {
                if let Some(tool) = tool {
                    if tool != s.tool {
                        s.finish_text();
                    }
                    s.tool = tool;
                }
                if let Some(fade) = request.fade {
                    s.fade = fade;
                }
                let mut styled = false;
                if request.color.is_some() || request.width.is_some() {
                    if let Some(c) = request.color {
                        s.color = c;
                    }
                    if let Some(w) = request.width {
                        s.width = w;
                    }
                    // The selection takes the new style, as one step.
                    let sel = s.selection.clone();
                    let mut pushed = false;
                    for id in sel {
                        let Some(o) = s.doc.object(ObjectId(id)) else {
                            continue;
                        };
                        let mut shape = o.shape.clone();
                        restyle(&mut shape, request.color, request.width);
                        if shape != o.shape {
                            if !pushed {
                                s.push();
                                pushed = true;
                            }
                            let _ = s.doc.apply(&Command::Update {
                                id: ObjectId(id),
                                shape,
                            });
                            styled = true;
                        }
                    }
                }
                if let Some(p) = pointer {
                    s.pointer = p;
                }
                Ok(((), styled || pointer.is_some()))
            })
            .map(|(_, state)| state);
        if result.is_ok()
            && let Some(p) = pointer
        {
            self.pointer_changed(p);
        }
        result
    }

    /// The pointer tool changed: end the pointer objects being kept, and
    /// stop the lens stream when the lens went off.
    fn pointer_changed(&self, pointer: LivePointer) {
        if let Some(log) = self.log.lock().as_mut() {
            log.end_pointers(host_now());
        }
        if pointer != LivePointer::Lens {
            self.lens_off();
        }
    }

    /// `live.gesture`.
    pub(crate) fn gesture(&self, g: LiveGestureRequest) -> Result<LiveGestureReply, CoreError> {
        if !g.point.is_finite() {
            return Err(invalid("live.gesture: the point must be finite"));
        }
        let at = host_time(g.host_ns);
        let mut fade_timer = None;
        let (changed, state) = self.with("live.gesture", |s, hub| {
            let changed = match g.phase {
                GesturePhase::Begin => hub.begin(s, g),
                GesturePhase::Move => step(s, g, false),
                GesturePhase::End => {
                    let changed = step(s, g, true);
                    let finished = finish(s);
                    if let Some(id) = finished
                        && s.fade
                    {
                        let start = hub.now_ms();
                        s.fading.insert(id, start);
                        fade_timer = Some(id);
                        // The object is in the log once `with` logs this
                        // change; mark the fade after (below).
                    }
                    changed || finished.is_some()
                }
                GesturePhase::Cancel => cancel(s),
            };
            Ok((changed, changed))
        })?;
        if let Some(id) = fade_timer {
            let settings = self.settings.get();
            if let Some(log) = self.log.lock().as_mut() {
                log.fade(
                    id,
                    host_now().max(at),
                    settings.live_fade_hold_ms,
                    settings.live_fade_out_ms,
                );
            }
            self.schedule_fade(id);
        }
        Ok(LiveGestureReply {
            state,
            scene_changed: changed,
        })
    }

    /// A gesture began: hit or make an object.
    fn begin(&self, s: &mut Session, g: LiveGestureRequest) -> bool {
        // A gesture left open (a lost `end`) is finished first.
        if s.gesture.is_some() {
            finish(s);
        }
        s.finish_text();
        let p = g.point;
        // With the text or callout tool, pressing on an existing text or
        // callout picks it up as select does: a click edits it, a drag
        // moves it (instead of starting a new one on top).
        let on_text = matches!(s.tool, Tool::Text | Tool::Callout)
            && hit_test(s, p, 4.0)
                .first()
                .is_some_and(|id| is_text(s, ObjectId(*id)));
        if s.tool == Tool::Select || on_text {
            let hit = hit_test(s, p, 4.0).first().copied();
            s.selection = hit.into_iter().collect();
            let offset = hit.map_or((0.0, 0.0), |id| s.offset_of(id));
            let q = Point::new(p.x - offset.0, p.y - offset.1);
            s.gesture = Some(Gesture {
                tool: Tool::Select,
                id: hit.map(ObjectId),
                start: q,
                last: q,
                offset,
                pushed: false,
            });
            return true;
        }
        // The owner (decision 6).
        let owner = match self.screen.window_at(p.x, p.y) {
            Some(w) => {
                let win = s.windows.entry(w.id).or_insert_with(|| Win {
                    anchor: w.frame,
                    dx: 0.0,
                    dy: 0.0,
                    visible: true,
                    clip: vec![w.frame],
                });
                // The window may have moved since the watcher last looked.
                win.dx = w.frame.x - win.anchor.x;
                win.dy = w.frame.y - win.anchor.y;
                Some(LiveOwner::Window(w.id))
            }
            None => s.display_at(p).map(LiveOwner::Display),
        };
        let offset = match owner {
            Some(LiveOwner::Window(w)) => s.windows.get(&w).map_or((0.0, 0.0), |w| (w.dx, w.dy)),
            _ => (0.0, 0.0),
        };
        let q = Point::new(p.x - offset.0, p.y - offset.1);
        let shape = new_shape(s, q);
        s.push();
        let id = match s.doc.apply(&Command::Add { shape, index: None }) {
            Ok(Some(id)) => id,
            _ => {
                s.undo.pop();
                return false;
            }
        };
        if let Some(owner) = owner {
            s.owners.insert(id.0, owner);
        }
        s.selection.clear();
        s.gesture = Some(Gesture {
            tool: s.tool,
            id: Some(id),
            start: q,
            last: q,
            offset,
            pushed: true,
        });
        true
    }

    /// Remove a fading object once it has faded (decision 7).
    fn schedule_fade(&self, id: u64) {
        let Some(hub) = self.me() else { return };
        let settings = self.settings.get();
        let total = Duration::from_millis(
            u64::from(settings.live_fade_hold_ms) + u64::from(settings.live_fade_out_ms),
        );
        let generation = self.generation.load(Ordering::Acquire);
        tokio::spawn(async move {
            tokio::time::sleep(total).await;
            if hub.generation.load(Ordering::Acquire) != generation {
                return;
            }
            let _ = hub.with("fade", |s, _| {
                if !s.fading.contains_key(&id) || s.doc.object(ObjectId(id)).is_none() {
                    return Ok(((), false));
                }
                s.forget(&HashSet::from([id]));
                Ok(((), true))
            });
        });
    }

    /// `live.annot`.
    pub(crate) fn annot(&self, request: LiveAnnotRequest) -> Result<LiveAnnotReply, CoreError> {
        let (touched, state) = self.with("live.annot", |s, hub| {
            let joins = request.gesture.is_some() && s.annot_gesture == request.gesture;
            let command = match &request.command {
                LiveCommand::EditText(e) => {
                    if !is_text(s, ObjectId(e.id)) {
                        return Err(invalid(format!(
                            "live.annot: edit_text takes a text or callout object, not {}",
                            e.id
                        )));
                    }
                    s.editing_text = Some(e.id);
                    s.selection = vec![e.id];
                    // Nothing in the document changed; the state did.
                    return Ok((vec![e.id], true));
                }
                LiveCommand::Annot(c) => c.clone(),
                LiveCommand::SetText(t) => {
                    let id = ObjectId(t.id);
                    let o = s.doc.object(id).ok_or_else(|| {
                        invalid(format!("live.annot: set_text: no object {}", t.id))
                    })?;
                    if s.editing_text == Some(t.id) {
                        s.editing_text = None;
                    }
                    let mut shape = o.shape.clone();
                    match &mut shape {
                        Shape::Text(x) => x.text.clone_from(&t.text),
                        Shape::Callout(x) => x.text.clone_from(&t.text),
                        _ => {
                            return Err(invalid(
                                "live.annot: set_text takes a text or callout object",
                            ));
                        }
                    }
                    if t.text.trim().is_empty() {
                        Command::Remove { id }
                    } else {
                        Command::Update { id, shape }
                    }
                }
            };
            let mut next = s.doc.clone();
            let touched = next
                .apply(&command)
                .map_err(|e| invalid(format!("live.annot: {e}")))?;
            if next == s.doc {
                return Ok((touched.map(|t| t.0).into_iter().collect::<Vec<_>>(), false));
            }
            if !joins || s.undo.is_empty() {
                s.push();
            }
            s.annot_gesture = request.gesture;
            let added = matches!(command, Command::Add { .. });
            s.doc = next;
            if added && let Some(id) = touched {
                let center = s
                    .doc
                    .object(id)
                    .map(|o| o.shape.bounds().center())
                    .unwrap_or(Point::new(0.0, 0.0));
                let owner = match hub.screen.window_at(center.x, center.y) {
                    Some(_) => None,
                    None => s.display_at(center).map(LiveOwner::Display),
                };
                if let Some(owner) = owner {
                    s.owners.insert(id.0, owner);
                }
            }
            if matches!(command, Command::Clear) {
                s.selection.clear();
            }
            let live: HashSet<u64> = s.doc.objects.iter().map(|o| o.id.0).collect();
            s.selection.retain(|id| live.contains(id));
            if let Some(t) = touched
                && matches!(
                    s.doc.object(t).map(|o| &o.shape),
                    Some(Shape::Text(_) | Shape::Callout(_))
                )
                && s.editing_text == Some(t.0)
            {
                // Still typing.
            }
            Ok((touched.map(|t| t.0).into_iter().collect(), true))
        })?;
        Ok(LiveAnnotReply { state, touched })
    }

    /// `live.clear`.
    pub(crate) fn clear(&self) -> Result<LiveState, CoreError> {
        self.with("live.clear", |s, _| {
            s.gesture = None;
            s.editing_text = None;
            if s.doc.objects.is_empty() {
                return Ok(((), false));
            }
            s.push();
            s.doc.objects.clear();
            s.selection.clear();
            Ok(((), true))
        })
        .map(|(_, state)| state)
    }

    /// `live.undo` / `live.redo`.
    pub(crate) fn undo(&self, redo: bool) -> Result<LiveState, CoreError> {
        self.with(if redo { "live.redo" } else { "live.undo" }, |s, _| {
            s.gesture = None;
            s.editing_text = None;
            let (from, to) = if redo {
                (&mut s.redo, &mut s.undo)
            } else {
                (&mut s.undo, &mut s.redo)
            };
            let Some(doc) = from.pop() else {
                return Ok(((), false));
            };
            let next_id = s.doc.next_id.max(doc.next_id);
            to.push(std::mem::replace(&mut s.doc, doc));
            s.doc.next_id = next_id;
            let live: HashSet<u64> = s.doc.objects.iter().map(|o| o.id.0).collect();
            s.selection.retain(|id| live.contains(id));
            Ok(((), true))
        })
        .map(|(_, state)| state)
    }

    /// `live.hit_test`: with no session, nothing is hit.
    pub(crate) fn hit_test(
        &self,
        request: LiveHitTestRequest,
    ) -> Result<EditHitTestReply, CoreError> {
        if !(request.point.is_finite() && request.tolerance.is_finite()) {
            return Err(invalid(
                "live.hit_test: the point and the tolerance must be finite",
            ));
        }
        let guard = self.session.lock();
        let ids = match guard.as_ref() {
            Some(s) => hit_test(s, request.point, request.tolerance.max(0.0)),
            None => Vec::new(),
        };
        Ok(EditHitTestReply { ids })
    }

    /// `live.scene`: with no session, an empty scene.
    pub(crate) fn scene(&self) -> LiveScene {
        let now = self.now_ms();
        let mut guard = self.session.lock();
        match guard.as_mut() {
            Some(s) => Self::scene_of(s, now),
            None => LiveScene::default(),
        }
    }

    /// The window geometry now (for a fresh panel; also in tests).
    pub(crate) fn geometry(&self) -> LiveGeometry {
        self.session
            .lock()
            .as_ref()
            .map(Self::geometry_of)
            .unwrap_or_default()
    }

    /// `live.pointer`: a laser or spotlight sample. Kept only while a
    /// recording or show keeps strokes; otherwise ignored.
    pub(crate) fn pointer(&self, request: LivePointerRequest) -> Result<(), CoreError> {
        if !request.point.is_finite() {
            return Err(invalid("live.pointer: the point must be finite"));
        }
        let at = host_time(request.host_ns);
        let (pointer, color, width, size, display) = {
            let guard = self.session.lock();
            let Some(s) = guard.as_ref() else {
                return Ok(());
            };
            let settings = self.settings.get();
            (
                s.pointer,
                s.color,
                s.width,
                f64::from(settings.live_spotlight_size),
                s.display_at(request.point),
            )
        };
        let mut guard = self.log.lock();
        let Some(log) = guard.as_mut() else {
            return Ok(());
        };
        let p = request.point;
        match pointer {
            LivePointer::Laser => {
                let open = log.laser.filter(|i| {
                    log.entries
                        .get(*i)
                        .is_some_and(|e| at.saturating_sub(e.start_host_ns) < LASER_SPLIT_NS)
                });
                let i = match open {
                    Some(i) => i,
                    None => {
                        if let Some(i) = log.laser.take()
                            && let Some(e) = log.entries.get_mut(i)
                        {
                            e.end_host_ns = Some(at);
                        }
                        let mut laser = Laser::new(Vec::new());
                        laser.color = color;
                        laser.width = (width * 2.0).max(8.0);
                        log.entries.push(LiveEntry {
                            object: Object::new(ObjectId(0), Shape::Laser(laser)),
                            start_host_ns: at,
                            end_host_ns: None,
                            owner: display.map(LiveOwner::Display),
                            moves: Vec::new(),
                        });
                        log.laser = Some(log.entries.len() - 1);
                        log.entries.len() - 1
                    }
                };
                if let Some(e) = log.entries.get_mut(i)
                    && let Shape::Laser(l) = &mut e.object.shape
                {
                    let t_us = i64::try_from(at.saturating_sub(e.start_host_ns) / 1000)
                        .unwrap_or(i64::MAX);
                    l.points.push(LaserPoint::new(p.x, p.y, t_us));
                }
            }
            LivePointer::Spotlight => match log.spotlight {
                Some((i, last)) => {
                    if at.saturating_sub(last) >= SPOTLIGHT_KEY_NS
                        && let Some(e) = log.entries.get_mut(i)
                    {
                        let c = e.object.shape.bounds().center();
                        e.moves.push((at, p.x - c.x, p.y - c.y));
                        log.spotlight = Some((i, at));
                    }
                }
                None => {
                    let mut spot =
                        Spotlight::new(Rect::new(p.x - size / 2.0, p.y - size / 2.0, size, size));
                    spot.shape = RegionShape::Ellipse;
                    log.entries.push(LiveEntry {
                        object: Object::new(ObjectId(0), Shape::Spotlight(spot)),
                        start_host_ns: at,
                        end_host_ns: None,
                        owner: display.map(LiveOwner::Display),
                        moves: Vec::new(),
                    });
                    log.spotlight = Some((log.entries.len() - 1, at));
                }
            },
            LivePointer::None | LivePointer::Lens => {}
        }
        Ok(())
    }

    /// `live.stop`: clears and releases the keys. Idempotent.
    pub(crate) fn stop(&self) {
        self.end("live.stop");
    }

    fn end(&self, why: &str) {
        let ended = {
            let mut guard = self.session.lock();
            guard.take().map(|s| {
                self.generation.fetch_add(1, Ordering::AcqRel);
                let at = host_now();
                if let Some(log) = self.log.lock().as_mut() {
                    for o in &s.doc.objects {
                        log.end(o.id.0, at);
                    }
                    log.end_pointers(at);
                }
                s.hotkeys
            })
        };
        let Some(keys) = ended else { return };
        // The scene task sees the new generation and ends.
        self.scene_wake.notify_one();
        log::info!("live: ended ({why})");
        self.lens_close_now();
        if !keys.is_empty() {
            tokio::spawn(unregister_all(keys));
        }
        self.emit(Event::LiveScene(LiveScene::default()));
        self.emit(Event::LiveState { state: None });
    }

    /// `live.lens`.
    pub(crate) fn lens(&self, request: LiveLensRequest) -> Result<LiveLensReply, CoreError> {
        if !request.on {
            let token = self.lens.lock().as_ref().map_or(0, |l| l.token);
            self.lens_off();
            return Ok(LiveLensReply {
                token: request.token.unwrap_or(token),
                width: 0,
                height: 0,
            });
        }
        if self.session.lock().is_none() {
            return Err(not_running("live.lens"));
        }
        let display = request.display.unwrap_or_else(|| {
            self.session
                .lock()
                .as_ref()
                .and_then(|s| s.displays.first().map(|d| d.0))
                .unwrap_or(0)
        });
        let mut lens = self.lens.lock();
        if let Some(run) = lens.as_mut() {
            run.serial += 1;
            if let Some(t) = request.token {
                run.token = t;
            }
            if run.stream.display() != display {
                run.stream.move_to(display)?;
            }
            let (width, height) = run.stream.size_px();
            return Ok(LiveLensReply {
                token: run.token,
                width,
                height,
            });
        }
        let token = request.token.unwrap_or_else(|| {
            i64::try_from(self.next_token.fetch_add(1, Ordering::AcqRel)).unwrap_or(i64::MAX)
        });
        let presenter = self.presenter.clone();
        let current = Arc::new(AtomicU64::new(u64::from_ne_bytes(token.to_ne_bytes())));
        let sink_token = current.clone();
        let stream = self.screen.lens(
            display,
            Arc::new(move |surface, _host_ns| {
                if let Some(p) = presenter.read().as_ref() {
                    let t = i64::from_ne_bytes(sink_token.load(Ordering::Relaxed).to_ne_bytes());
                    p(t, surface);
                }
            }),
        )?;
        let (width, height) = stream.size_px();
        *lens = Some(LensRun {
            stream: Arc::from(stream),
            token,
            serial: 0,
        });
        drop(current);
        Ok(LiveLensReply {
            token,
            width,
            height,
        })
    }

    /// Turn the lens off: the stream stops 2 s later unless it is turned
    /// on again (decision 10).
    fn lens_off(&self) {
        let serial = {
            let mut lens = self.lens.lock();
            let Some(run) = lens.as_mut() else { return };
            run.serial += 1;
            run.serial
        };
        let Some(hub) = self.me() else { return };
        if tokio::runtime::Handle::try_current().is_err() {
            self.lens_close_now();
            return;
        }
        tokio::spawn(async move {
            tokio::time::sleep(LENS_LINGER).await;
            let mut lens = hub.lens.lock();
            if lens.as_ref().is_some_and(|r| r.serial == serial) {
                *lens = None;
            }
        });
    }

    fn lens_close_now(&self) {
        self.lens.lock().take();
    }

    // ---- keeping (recordings and shows) ----

    /// A recording or show began: log every object from now. Objects on
    /// screen now begin now.
    pub(crate) fn keep_begin(&self) {
        if !self.settings.get().live_keep_in_recording {
            return;
        }
        let at = host_now();
        let mut log = LiveLog::default();
        let state = {
            let guard = self.session.lock();
            if let Some(s) = guard.as_ref() {
                for o in &s.doc.objects {
                    log.begin(o, s.owners.get(&o.id.0).copied(), s.offset_of(o.id.0), at);
                }
            }
            *self.log.lock() = Some(log);
            guard.as_ref().map(|s| self.state_of(s))
        };
        if let Some(state) = state {
            self.emit(Event::LiveState { state: Some(state) });
        }
    }

    /// The recording or show ended: every entry, open ones ended now.
    pub(crate) fn keep_end(&self) -> Vec<LiveEntry> {
        let log = self.log.lock().take();
        let entries = match log {
            Some(mut log) => {
                log.end_all(host_now());
                log.entries
            }
            None => Vec::new(),
        };
        let state = self.session.lock().as_ref().map(|s| self.state_of(s));
        if let Some(state) = state {
            self.emit(Event::LiveState { state: Some(state) });
        }
        entries
    }

    // ---- keys ----

    /// Register (or move) the always-held drawing shortcut.
    pub(crate) async fn register_draw(&self, accelerator: &str) -> Result<(), CoreError> {
        if !self.hotkeys {
            return Ok(());
        }
        let was = self.draw.lock().clone();
        if was.as_deref() == Some(accelerator) {
            return Ok(());
        }
        if was.is_some() {
            let _ = showoff_hotkey::unregister(DRAW_ID.to_owned()).await;
            *self.draw.lock() = None;
        }
        showoff_hotkey::register(showoff_types::HotkeyBinding {
            id: DRAW_ID.to_owned(),
            accelerator: accelerator.to_owned(),
        })
        .await?;
        *self.draw.lock() = Some(accelerator.to_owned());
        Ok(())
    }

    fn register_session_keys(self: &Arc<Self>, generation: u64) {
        let mods = self.settings.get().show_hotkey_mods;
        let bindings = session_bindings(&mods);
        let hub = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut ok = Vec::new();
            let mut failed = Vec::new();
            for (id, accelerator) in bindings {
                match showoff_hotkey::register(showoff_types::HotkeyBinding {
                    id: id.clone(),
                    accelerator: accelerator.clone(),
                })
                .await
                {
                    Ok(()) => ok.push(id),
                    Err(err) => {
                        log::info!("live: shortcut {accelerator}: {err}");
                        failed.push(accelerator);
                    }
                }
            }
            let Some(hub) = hub.upgrade() else {
                unregister_all(ok).await;
                return;
            };
            let state = {
                let mut guard = hub.session.lock();
                match guard.as_mut() {
                    Some(s) if hub.generation.load(Ordering::Acquire) == generation => {
                        s.hotkeys = ok.clone();
                        s.hotkeys_failed = failed;
                        Some(hub.state_of(s))
                    }
                    _ => None,
                }
            };
            match state {
                Some(state) => hub.emit(Event::LiveState { state: Some(state) }),
                // It ended while registering: let go now.
                None => unregister_all(ok).await,
            }
        });
    }

    /// Take the live shortcuts' presses (from the core's press handler)
    /// and register the drawing shortcut. Called once, at launch, in the
    /// runtime.
    pub(crate) async fn listen(self: &Arc<Self>) {
        if !self.hotkeys || self.keys.read().is_some() {
            return;
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(String, u64)>();
        *self.keys.write() = Some(tx);
        let hub = Arc::downgrade(self);
        tokio::spawn(async move {
            while let Some((id, _host_ns)) = rx.recv().await {
                let Some(hub) = hub.upgrade() else { break };
                hub.press(&id).await;
            }
        });
        let accelerator = self.settings.get().live_draw_shortcut;
        if let Err(err) = self.register_draw(&accelerator).await {
            log::warn!("live: the drawing shortcut {accelerator} is not available: {err}");
        }
    }

    /// A live shortcut was pressed.
    pub(crate) async fn press(self: &Arc<Self>, id: &str) {
        let running = self.session.lock().as_ref().map(|s| (s.mode, s.pointer));
        let result = match (id, running) {
            (DRAW_ID, None) => self
                .start(LiveStartRequest::default(), Vec::new())
                .await
                .map(|_| ()),
            (DRAW_ID, Some((LiveMode::Drawing, _))) => {
                self.set_mode(LiveMode::Pointing).map(|_| ())
            }
            (DRAW_ID, Some((LiveMode::Pointing, _))) => {
                self.set_mode(LiveMode::Drawing).map(|_| ())
            }
            ("live.clear", Some(_)) => self.clear().map(|_| ()),
            ("live.laser" | "live.spotlight" | "live.lens", Some((_, now))) => {
                let wanted = match id {
                    "live.laser" => LivePointer::Laser,
                    "live.spotlight" => LivePointer::Spotlight,
                    _ => LivePointer::Lens,
                };
                let pointer = if now == wanted {
                    LivePointer::None
                } else {
                    wanted
                };
                self.tool(LiveToolRequest {
                    pointer: Some(pointer),
                    ..LiveToolRequest::default()
                })
                .map(|_| ())
            }
            _ => Ok(()),
        };
        if let Err(err) = result {
            log::info!("live: shortcut {id}: {err}");
        }
    }

    /// The session's displays, once known (from `capture.content`).
    pub(crate) fn needs_displays(&self) -> bool {
        self.session
            .lock()
            .as_ref()
            .is_none_or(|s| s.displays.is_empty())
    }
}

fn new_session(
    settings: &Settings,
    mode: LiveMode,
    pointer: Option<LivePointer>,
    displays: Vec<(u32, Rect)>,
) -> Session {
    Session {
        doc: Document::new(BASE, BASE, 1.0),
        undo: Vec::new(),
        redo: Vec::new(),
        mode,
        tool: Tool::Pen,
        color: settings.live_color,
        width: settings.live_width,
        fade: settings.live_fade,
        fade_hold: settings.live_fade_hold_ms,
        fade_out: settings.live_fade_out_ms,
        pointer: pointer.unwrap_or_default(),
        owners: HashMap::new(),
        fading: HashMap::new(),
        born: HashMap::new(),
        windows: HashMap::new(),
        gesture: None,
        selection: Vec::new(),
        editing_text: None,
        annot_gesture: None,
        hotkeys: Vec::new(),
        hotkeys_failed: Vec::new(),
        displays,
        watch: None,
        watched: Vec::new(),
        prims: HashMap::new(),
    }
}

/// The session's shortcuts: `(id, accelerator)` (decision 4).
pub(crate) fn session_bindings(mods: &str) -> Vec<(String, String)> {
    let mods = mods.trim().trim_end_matches('+');
    [
        ("live.clear", "KeyC"),
        ("live.laser", "KeyQ"),
        ("live.spotlight", "KeyG"),
        ("live.lens", "KeyZ"),
    ]
    .into_iter()
    .map(|(id, key)| (id.to_owned(), format!("{mods}+{key}")))
    .collect()
}

async fn unregister_all(ids: Vec<String>) {
    for id in ids {
        if let Err(err) = showoff_hotkey::unregister(id.clone()).await {
            log::info!("live: releasing {id}: {err}");
        }
    }
}

/// The objects under `p` (screen points), topmost first, hidden windows'
/// left out.
fn hit_test(s: &Session, p: Point, tolerance: f64) -> Vec<u64> {
    s.doc
        .objects
        .iter()
        .rev()
        .filter(|o| s.visible(o.id.0))
        .filter(|o| {
            let (dx, dy) = s.offset_of(o.id.0);
            o.shape.hit(Point::new(p.x - dx, p.y - dy), tolerance)
        })
        .map(|o| o.id.0)
        .collect()
}

fn stroke(s: &Session) -> Stroke {
    Stroke {
        color: s.color,
        width: s.width,
    }
}

/// A new object of the current tool at `p`.
fn new_shape(s: &Session, p: Point) -> Shape {
    let r = Rect::new(p.x, p.y, 0.0, 0.0);
    match s.tool {
        Tool::Select | Tool::Pen => {
            let mut f = Freehand::new(vec![p]);
            f.stroke = stroke(s);
            Shape::Freehand(f)
        }
        Tool::Arrow => {
            let mut a = Arrow::new(p, p);
            a.stroke = stroke(s);
            Shape::Arrow(a)
        }
        Tool::Line => {
            let mut l = Line::new(p, p);
            l.stroke = stroke(s);
            Shape::Line(l)
        }
        Tool::Rectangle => {
            let mut x = Rectangle::new(r);
            x.stroke = stroke(s);
            Shape::Rectangle(x)
        }
        Tool::Ellipse => {
            let mut x = Ellipse::new(r);
            x.stroke = stroke(s);
            Shape::Ellipse(x)
        }
        Tool::Highlight => {
            let mut h = Highlight::new(r);
            h.color = s.color;
            Shape::Highlight(h)
        }
        Tool::Spotlight => Shape::Spotlight(Spotlight::new(r)),
        Tool::Step => {
            let mut st = Step::new(p);
            st.fill = s.color;
            st.radius = (s.width * 3.0).clamp(14.0, 64.0);
            Shape::Step(st)
        }
        Tool::Text => {
            let mut t = Text::new(p, "");
            t.color = s.color;
            t.font_size = (s.width * 4.0).clamp(14.0, 128.0);
            Shape::Text(t)
        }
        Tool::Callout => {
            let mut c = Callout::new(r, Point::new(p.x - 24.0, p.y + 48.0), "");
            c.fill = s.color;
            Shape::Callout(c)
        }
    }
}

/// The rectangle a drag from `a` to `b` makes: `shift` a square, `alt` from
/// the centre.
fn drag_rect(a: Point, b: Point, shift: bool, alt: bool) -> Rect {
    let (mut dx, mut dy) = (b.x - a.x, b.y - a.y);
    if shift {
        let m = dx.abs().max(dy.abs());
        dx = m.copysign(dx);
        dy = m.copysign(dy);
    }
    if alt {
        Rect::new(
            a.x - dx.abs(),
            a.y - dy.abs(),
            dx.abs() * 2.0,
            dy.abs() * 2.0,
        )
    } else {
        Rect::from_points(a, Point::new(a.x + dx, a.y + dy))
    }
}

/// `b`, with `shift`, turned onto the nearest 45° from `a`.
fn snap45(a: Point, b: Point, shift: bool) -> Point {
    if !shift {
        return b;
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy);
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    Point::new(a.x + len * angle.cos(), a.y + len * angle.sin())
}

/// A gesture moved (or ended at `g.point`).
fn step(s: &mut Session, g: LiveGestureRequest, _end: bool) -> bool {
    let Some(mut ges) = s.gesture.clone() else {
        return false;
    };
    let p = Point::new(g.point.x - ges.offset.0, g.point.y - ges.offset.1);
    let Some(id) = ges.id else {
        return false;
    };
    let changed = if ges.tool == Tool::Select {
        let (dx, dy) = (p.x - ges.last.x, p.y - ges.last.y);
        if dx == 0.0 && dy == 0.0 {
            false
        } else {
            if !ges.pushed {
                s.push();
                ges.pushed = true;
            }
            s.doc.apply(&Command::Move { id, dx, dy }).is_ok()
        }
    } else {
        let Some(o) = s.doc.object(id) else {
            return false;
        };
        let mut shape = o.shape.clone();
        let a = ges.start;
        match &mut shape {
            Shape::Freehand(f) => {
                if f.points.last().is_none_or(|q| q.distance(p) >= 0.5) {
                    f.points.push(p);
                }
            }
            Shape::Line(l) => l.to = snap45(a, p, g.shift),
            Shape::Arrow(x) => x.to = snap45(a, p, g.shift),
            Shape::Rectangle(x) => x.rect = drag_rect(a, p, g.shift, g.alt),
            Shape::Ellipse(x) => x.rect = drag_rect(a, p, g.shift, g.alt),
            Shape::Highlight(x) => x.rect = drag_rect(a, p, g.shift, g.alt),
            Shape::Spotlight(x) => x.rect = drag_rect(a, p, g.shift, g.alt),
            Shape::Callout(c) => {
                c.rect = drag_rect(a, p, g.shift, g.alt);
                c.tip = Point::new(c.rect.x - 24.0, c.rect.bottom() + 48.0);
            }
            Shape::Step(st) => st.center = p,
            Shape::Text(t) => t.origin = p,
            _ => {}
        }
        if shape == o.shape {
            false
        } else {
            s.doc.apply(&Command::Update { id, shape }).is_ok()
        }
    };
    ges.last = p;
    s.gesture = Some(ges);
    changed
}

/// The gesture ended: a click makes nothing (or a default-sized text box);
/// text and callouts go into typing. Returns the object drawn, if any.
fn finish(s: &mut Session) -> Option<u64> {
    let ges = s.gesture.take()?;
    let id = ges.id?;
    let dragged = ges.start.distance(ges.last) >= CLICK_PT;
    if ges.tool == Tool::Select {
        // A click (no drag) on a text or callout opens it for typing.
        if !dragged && is_text(s, id) {
            s.editing_text = Some(id.0);
            s.selection = vec![id.0];
        }
        return None;
    }
    if ges.tool.needs_drag() && !dragged {
        // A click with a shape tool: nothing was drawn.
        s.doc.objects.retain(|o| o.id != id);
        if ges.pushed {
            s.undo.pop();
        }
        s.owners.remove(&id.0);
        return None;
    }
    if ges.tool == Tool::Callout
        && !dragged
        && let Some(o) = s.doc.object(id)
        && let Shape::Callout(c) = &o.shape
    {
        let mut c = c.clone();
        c.rect = Rect::new(ges.start.x, ges.start.y, 220.0, 64.0);
        c.tip = Point::new(ges.start.x - 24.0, ges.start.y + 112.0);
        let _ = s.doc.apply(&Command::Update {
            id,
            shape: Shape::Callout(c),
        });
    }
    if matches!(ges.tool, Tool::Text | Tool::Callout) {
        s.editing_text = Some(id.0);
        s.selection = vec![id.0];
        return None;
    }
    Some(id.0)
}

/// Abandon the gesture: the document goes back to before it.
/// Whether `id` is a text or a callout (objects that are typed into).
fn is_text(s: &Session, id: ObjectId) -> bool {
    s.doc
        .object(id)
        .is_some_and(|o| matches!(o.shape, Shape::Text(_) | Shape::Callout(_)))
}

fn cancel(s: &mut Session) -> bool {
    let Some(ges) = s.gesture.take() else {
        return false;
    };
    if ges.pushed
        && let Some(doc) = s.undo.pop()
    {
        let next_id = s.doc.next_id;
        s.doc = doc;
        s.doc.next_id = next_id;
        if let Some(id) = ges.id
            && ges.tool != Tool::Select
        {
            s.owners.remove(&id.0);
        }
        return true;
    }
    false
}

/// Give `shape` a new colour and width, where it has them.
fn restyle(shape: &mut Shape, color: Option<Color>, width: Option<f64>) {
    let set = |st: &mut Stroke| {
        if let Some(c) = color {
            st.color = c;
        }
        if let Some(w) = width {
            st.width = w;
        }
    };
    match shape {
        Shape::Arrow(x) => set(&mut x.stroke),
        Shape::Line(x) => set(&mut x.stroke),
        Shape::Rectangle(x) => set(&mut x.stroke),
        Shape::Ellipse(x) => set(&mut x.stroke),
        Shape::Freehand(x) => set(&mut x.stroke),
        Shape::Text(x) => {
            if let Some(c) = color {
                x.color = c;
            }
        }
        Shape::Callout(x) => {
            if let Some(c) = color {
                x.fill = c;
            }
        }
        Shape::Step(x) => {
            if let Some(c) = color {
                x.fill = c;
            }
        }
        Shape::Highlight(x) => {
            if let Some(c) = color {
                x.color = c;
            }
        }
        Shape::Laser(x) => {
            if let Some(c) = color {
                x.color = c;
            }
        }
        _ => {}
    }
}

impl crate::Core {
    /// `live.start`: start live annotation, or change its mode (idempotent).
    pub async fn live_start(&self, request: LiveStartRequest) -> Result<LiveState, CoreError> {
        let displays = if self.overlay.needs_displays() {
            match self.services.capture.content().await {
                Ok(content) => content
                    .displays
                    .iter()
                    .map(|d| (d.id, Rect::new(d.frame.x, d.frame.y, d.frame.w, d.frame.h)))
                    .collect(),
                Err(err) => {
                    log::info!("live: no display list: {err}");
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };
        self.overlay.start(request, displays).await
    }

    /// `live.mode`.
    pub async fn live_mode(&self, mode: LiveMode) -> Result<LiveState, CoreError> {
        self.overlay.set_mode(mode)
    }

    /// `live.tool`.
    pub async fn live_tool(&self, request: LiveToolRequest) -> Result<LiveState, CoreError> {
        self.overlay.tool(request)
    }

    /// `live.gesture`.
    pub async fn live_gesture(
        &self,
        request: LiveGestureRequest,
    ) -> Result<LiveGestureReply, CoreError> {
        self.overlay.gesture(request)
    }

    /// `live.annot`.
    pub async fn live_annot(&self, request: LiveAnnotRequest) -> Result<LiveAnnotReply, CoreError> {
        self.overlay.annot(request)
    }

    /// `live.clear`.
    pub async fn live_clear(&self) -> Result<LiveState, CoreError> {
        self.overlay.clear()
    }

    /// `live.undo` (or with `redo`, `live.redo`).
    pub async fn live_undo(&self, redo: bool) -> Result<LiveState, CoreError> {
        self.overlay.undo(redo)
    }

    /// `live.hit_test`.
    pub async fn live_hit_test(
        &self,
        request: LiveHitTestRequest,
    ) -> Result<EditHitTestReply, CoreError> {
        self.overlay.hit_test(request)
    }

    /// `live.pointer`.
    pub async fn live_pointer(&self, request: LivePointerRequest) -> Result<(), CoreError> {
        self.overlay.pointer(request)
    }

    /// `live.stop`.
    pub async fn live_stop(&self) -> Result<(), CoreError> {
        self.overlay.stop();
        Ok(())
    }

    /// `live.scene`.
    pub async fn live_scene(&self) -> Result<LiveScene, CoreError> {
        Ok(self.overlay.scene())
    }

    /// The windows' geometry now (what `live.geometry` last said).
    pub fn live_geometry(&self) -> LiveGeometry {
        self.overlay.geometry()
    }

    /// `live.lens`.
    pub async fn live_lens(&self, request: LiveLensRequest) -> Result<LiveLensReply, CoreError> {
        self.overlay.lens(request)
    }

    /// A live shortcut press, as the hotkey handler would deliver it (the
    /// CLI and tests, where no shortcut is registered).
    pub async fn live_press(&self, id: &str) {
        self.overlay.press(id).await;
    }
}
