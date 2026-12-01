//! What live annotation needs from the screen (M6, decisions 6 and 10):
//! which window is under a point ([`window_at`]), where watched windows are
//! and which parts of them show ([`WindowWatch`]), and a live stream of a
//! display for the zoom lens ([`LiveStream`]).
//!
//! Geometry comes from the WindowServer's window list (no permission
//! needed); the stream needs Screen Recording.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::{Condvar, Mutex};
use screencapturekit::cm::{CMSampleBuffer, CMSampleBufferExt, CMSampleBufferSCExt, SCFrameStatus};
use screencapturekit::dispatch_queue::{DispatchQoS, DispatchQueue};
use screencapturekit::stream::SCStream;
use screencapturekit::stream::configuration::pixel_format::PixelFormat;
use screencapturekit::stream::configuration::{SCCaptureResolutionType, SCStreamConfiguration};
use screencapturekit::stream::content_filter::SCContentFilter;
use screencapturekit::stream::delegate_trait::StreamCallbacks;
use screencapturekit::stream::output_type::SCStreamOutputType;

use crate::geometry::{Point, points_to_pixels, visible_parts};
use crate::mac::display_of;
use crate::sys::{self, CgWindow, DisplayInfo};
use crate::{CaptureError, Rect, Surface};

// ---------------------------------------------------------------------------
// window_at

/// A window found under a point by [`window_at`].
#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    /// `CGWindowID`.
    pub id: u32,
    /// Process id of the owning application.
    pub pid: i32,
    /// Frame in global points (top-left origin), without the shadow.
    pub frame: Rect,
    /// Window layer: 0 for normal windows, 3 for floating panels, up to
    /// [`MAX_APP_LAYER`].
    pub layer: i32,
    /// The display holding the largest part of the window.
    pub display: u32,
}

/// Highest window layer [`window_at`] returns. Layers 0 to 19 are
/// applications' own windows (normal 0, floating and torn-off 3, modal 8,
/// utility 19); 20 and up are the system's (Dock 20, menu bar 24, status
/// items 25, pop-up menus 101, …).
pub const MAX_APP_LAYER: i32 = 19;

/// A window above [`MAX_APP_LAYER`] covering at least this share of its
/// display is taken for another app's transparent overlay and looked
/// through rather than treated as system chrome.
const OVERLAY_SHARE: f64 = 0.9;

/// The topmost window under `point` (global points, top-left origin), from
/// the WindowServer's on-screen list, front to back, desktop elements left
/// out.
///
/// Windows of `exclude_pid` (ShowOff's own: pass the app's pid) and fully
/// transparent ones are looked through. `None` when the point is over the
/// desktop, an empty area or system chrome (the menu bar, the Dock, status
/// items): an object drawn there belongs to the display. A full-display
/// window of a system layer (another app's click-through overlay) is
/// looked through. Frames are rectangles: a point in a window's rounded
/// corner or shadow counts as the window or not by its frame alone.
///
/// Needs no permission; one window-list read (about 0.2 to 0.5 ms).
#[must_use]
pub fn window_at(point: Point, exclude_pid: i32) -> Option<WindowInfo> {
    let displays: Vec<DisplayInfo> = sys::displays()
        .into_iter()
        .filter_map(sys::display_info)
        .collect();
    pick_window(&sys::on_screen_windows(), &displays, point, exclude_pid)
}

/// Whether `w` is a system-layer window covering most of a display: another
/// app's click-through overlay or the lock screen's shield, looked through
/// by [`window_at`] and left out of a watched window's clip.
fn is_overlay(w: &CgWindow, displays: &[Rect]) -> bool {
    w.layer > MAX_APP_LAYER
        && displays
            .iter()
            .any(|d| d.w * d.h > 0.0 && w.bounds.intersection_area(d) >= OVERLAY_SHARE * d.w * d.h)
}

fn pick_window(
    windows: &[CgWindow],
    displays: &[DisplayInfo],
    point: Point,
    exclude_pid: i32,
) -> Option<WindowInfo> {
    for w in windows {
        if w.pid == exclude_pid || w.alpha <= 0.0 || w.layer < 0 || !w.bounds.contains(point) {
            continue;
        }
        if w.layer > MAX_APP_LAYER {
            let frames: Vec<Rect> = displays.iter().map(|d| d.frame).collect();
            if is_overlay(w, &frames) {
                continue;
            }
            return None;
        }
        return Some(WindowInfo {
            id: w.id,
            pid: w.pid,
            frame: w.bounds,
            layer: w.layer,
            display: display_of(&w.bounds, displays),
        });
    }
    None
}

// ---------------------------------------------------------------------------
// WindowWatch

/// Where a watched window is and which parts of it show, as reported by
/// [`WindowWatch`].
#[derive(Debug, Clone, PartialEq)]
pub struct WindowGeom {
    /// `CGWindowID`.
    pub id: u32,
    /// Frame in global points (top-left origin), without the shadow. For a
    /// gone window, the last frame seen (zero if it was never seen).
    pub frame: Rect,
    /// On screen in the current Space: false while minimised, hidden or on
    /// another Space.
    pub on_screen: bool,
    /// The window was closed (or its app quit). Reported once; the id is
    /// then dropped from the watch.
    pub gone: bool,
    /// The visible parts of `frame` once every window in front of it is
    /// taken away (this process's windows and fully transparent ones do not
    /// count), as non-overlapping rectangles in global points. Empty when
    /// the window is not on screen or fully covered. Parts beyond the edges
    /// of the displays are not removed.
    pub clip: Vec<Rect>,
}

/// How often [`WindowWatch`] polls while something is changing (and for
/// [`WATCH_ACTIVE_FOR`] after the last change).
pub const WATCH_HZ: u32 = 60;

/// How often [`WindowWatch`] polls while nothing has changed for
/// [`WATCH_ACTIVE_FOR`]: the first move after a quiet spell is seen within
/// one idle period (33 ms), every later one within one active period.
pub const WATCH_IDLE_HZ: u32 = 30;

/// How long after a change [`WindowWatch`] keeps polling at [`WATCH_HZ`].
pub const WATCH_ACTIVE_FOR: Duration = Duration::from_millis(500);

struct WatchState {
    ids: Vec<u32>,
    stop: bool,
}

struct WatchShared {
    state: Mutex<WatchState>,
    wake: Condvar,
}

/// Polls the geometry of a few windows on its own thread and reports when
/// it changes: at [`WATCH_HZ`] while anything changes (and for
/// [`WATCH_ACTIVE_FOR`] after), at [`WATCH_IDLE_HZ`] when all is still.
///
/// Each tick reads the ids of the on-screen windows (front to back) and the
/// descriptions of the watched windows and of the applications' windows in
/// front of them (`CGWindowListCreateDescriptionFromArray`): two
/// WindowServer calls. System windows in front (menu bar items, the Dock)
/// are cached and read again once a second or when they first appear in
/// front. With no ids the thread sleeps and nothing is polled.
///
/// `on_change` runs on the watcher's thread, after the first tick for new
/// ids and whenever anything changes, with the geometry of **every**
/// watched window (gone ones included once). Keep it short: it delays the
/// next tick.
pub struct WindowWatch {
    shared: Arc<WatchShared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for WindowWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WindowWatch")
            .field("ids", &self.ids())
            .finish_non_exhaustive()
    }
}

impl WindowWatch {
    /// Starts watching `ids` (may be empty).
    ///
    /// If the thread cannot be spawned (the system is out of threads) the
    /// watch exists but never reports.
    #[must_use]
    pub fn start(ids: &[u32], on_change: impl Fn(Vec<WindowGeom>) + Send + 'static) -> Self {
        let shared = Arc::new(WatchShared {
            state: Mutex::new(WatchState {
                ids: dedup(ids),
                stop: false,
            }),
            wake: Condvar::new(),
        });
        let thread_shared = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("showoff-window-watch".into())
            .spawn(move || watch_loop(&thread_shared, &on_change))
            .ok();
        Self {
            shared,
            thread: Mutex::new(thread),
        }
    }

    /// Replaces the watched ids. New ids are reported on the next tick
    /// (at once); ids no longer watched are simply not reported again.
    pub fn set_ids(&self, ids: &[u32]) {
        self.shared.state.lock().ids = dedup(ids);
        self.shared.wake.notify_all();
    }

    /// The ids being polled (gone windows drop out by themselves).
    #[must_use]
    pub fn ids(&self) -> Vec<u32> {
        self.shared.state.lock().ids.clone()
    }

    /// Stops the thread and waits for it (at most one tick and one
    /// callback).
    pub fn stop(self) {
        self.halt();
    }

    fn halt(&self) {
        self.shared.state.lock().stop = true;
        self.shared.wake.notify_all();
        if let Some(t) = self.thread.lock().take() {
            // Never join from the watcher's own thread (a callback that
            // drops the watch): it ends by itself once `stop` is seen.
            if t.thread().id() != std::thread::current().id() {
                let _ = t.join();
            }
        }
    }
}

impl Drop for WindowWatch {
    fn drop(&mut self) {
        self.halt();
    }
}

fn dedup(ids: &[u32]) -> Vec<u32> {
    let mut seen = HashSet::new();
    ids.iter().copied().filter(|id| seen.insert(*id)).collect()
}

/// Every this many ticks the descriptions of system windows in front
/// (menu bar items, the Dock: layers above [`MAX_APP_LAYER`]) are read
/// again; in between they are taken from the cache, as they almost never
/// move. Applications' windows in front are read every tick.
const SYSTEM_REFRESH_TICKS: u64 = 60;

fn watch_loop(shared: &WatchShared, on_change: &dyn Fn(Vec<WindowGeom>)) {
    let own_pid = std::process::id().cast_signed();
    let active_period = Duration::from_nanos(1_000_000_000 / u64::from(WATCH_HZ));
    let idle_period = Duration::from_nanos(1_000_000_000 / u64::from(WATCH_IDLE_HZ));
    let mut last: HashMap<u32, WindowGeom> = HashMap::new();
    let mut fronts: HashMap<u32, CgWindow> = HashMap::new();
    let mut order: Vec<u32> = Vec::new();
    let mut displays: Vec<Rect> = Vec::new();
    let mut tick: u64 = 0;
    let mut last_change = Instant::now();
    let mut next = Instant::now();
    loop {
        let ids = {
            let mut st = shared.state.lock();
            loop {
                if st.stop {
                    return;
                }
                if !st.ids.is_empty() {
                    break;
                }
                last.clear();
                fronts.clear();
                order.clear();
                shared.wake.wait(&mut st);
                next = Instant::now();
                last_change = next;
            }
            st.ids.clone()
        };
        last.retain(|id, _| ids.contains(id));

        // The z-order (one call) every other tick (30 Hz active, 15 Hz
        // idle: a window raised over a watched one is seen within 67 ms),
        // and at once for ids not seen yet. Frames are read every tick.
        let new_ids = ids.iter().any(|id| !last.contains_key(id));
        if new_ids || order.is_empty() || tick.is_multiple_of(2) {
            order = sys::on_screen_ids();
        }
        let full = tick.is_multiple_of(SYSTEM_REFRESH_TICKS);
        if full || displays.is_empty() {
            displays = sys::displays()
                .into_iter()
                .filter_map(sys::display_info)
                .map(|d| d.frame)
                .collect();
        }
        tick = tick.wrapping_add(1);
        let wanted = wanted_ids(&ids, &order, &fronts, full);
        let descs = sys::describe(&wanted);
        let watched = update_fronts(&ids, &order, descs, &mut fronts);
        let geoms = geoms_from(&ids, &order, &watched, &fronts, &displays, own_pid, &last);

        let changed = geoms.len() != last.len() || geoms.iter().any(|g| last.get(&g.id) != Some(g));
        let gone: Vec<u32> = geoms.iter().filter(|g| g.gone).map(|g| g.id).collect();
        if changed {
            last_change = Instant::now();
            on_change(geoms.clone());
        }
        for g in geoms {
            last.insert(g.id, g);
        }

        let mut st = shared.state.lock();
        if !gone.is_empty() {
            st.ids.retain(|id| !gone.contains(id));
            for id in &gone {
                last.remove(id);
            }
        }
        let period = if last_change.elapsed() < WATCH_ACTIVE_FOR {
            active_period
        } else {
            idle_period
        };
        next += period;
        let now = Instant::now();
        if next <= now || next > now + period {
            // Fell behind (a slow callback, a stalled WindowServer) or the
            // rate went up: keep the cadence from now.
            next = now + period;
        }
        if !st.stop {
            let _ = shared.wake.wait_until(&mut st, next);
        }
    }
}

/// Index just past the windows in front of the deepest watched one in
/// `order` (0 when none is on screen).
fn front_len(ids: &[u32], order: &[u32]) -> usize {
    order.iter().rposition(|id| ids.contains(id)).unwrap_or(0)
}

/// The windows a tick must describe: the watched ones, the applications'
/// windows in front of the deepest watched one, and windows in front that
/// the cache does not know (all of them on a `full` tick).
fn wanted_ids(ids: &[u32], order: &[u32], fronts: &HashMap<u32, CgWindow>, full: bool) -> Vec<u32> {
    let mut out = Vec::with_capacity(ids.len() + 8);
    let mut have = HashSet::new();
    for id in ids {
        if have.insert(*id) {
            out.push(*id);
        }
    }
    for id in &order[..front_len(ids, order)] {
        let stale = full || fronts.get(id).is_none_or(|w| w.layer <= MAX_APP_LAYER);
        if stale && have.insert(*id) {
            out.push(*id);
        }
    }
    out
}

/// Files a tick's descriptions: the watched windows' are returned, the
/// others go into the cache of windows in front, which keeps only what is
/// still in front.
fn update_fronts(
    ids: &[u32],
    order: &[u32],
    descs: Vec<CgWindow>,
    fronts: &mut HashMap<u32, CgWindow>,
) -> HashMap<u32, CgWindow> {
    let mut watched = HashMap::with_capacity(ids.len());
    for d in descs {
        if ids.contains(&d.id) {
            watched.insert(d.id, d);
        } else {
            fronts.insert(d.id, d);
        }
    }
    let prefix: HashSet<u32> = order[..front_len(ids, order)].iter().copied().collect();
    fronts.retain(|id, _| prefix.contains(id) && !watched.contains_key(id));
    watched
}

/// The geometry of each watched window from one tick's reads: `order` the
/// on-screen ids front to back, `watched` the descriptions of the watched
/// windows (a closed one has none), `fronts` those of the other windows in
/// front of them.
fn geoms_from(
    ids: &[u32],
    order: &[u32],
    watched: &HashMap<u32, CgWindow>,
    fronts: &HashMap<u32, CgWindow>,
    displays: &[Rect],
    own_pid: i32,
    last: &HashMap<u32, WindowGeom>,
) -> Vec<WindowGeom> {
    let pos: HashMap<u32, usize> = order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    ids.iter()
        .map(|&id| {
            let Some(w) = watched.get(&id) else {
                return WindowGeom {
                    id,
                    frame: last.get(&id).map(|g| g.frame).unwrap_or_default(),
                    on_screen: false,
                    gone: true,
                    clip: Vec::new(),
                };
            };
            let at = pos.get(&id).copied().filter(|_| w.on_screen);
            let clip = at.map_or_else(Vec::new, |at| {
                let in_front = order[..at]
                    .iter()
                    .filter_map(|f| watched.get(f).or_else(|| fronts.get(f)))
                    .filter(|f| f.pid != own_pid && f.alpha > 0.0 && !is_overlay(f, displays))
                    .map(|f| f.bounds);
                visible_parts(w.bounds, in_front)
            });
            WindowGeom {
                id,
                frame: w.bounds,
                on_screen: at.is_some(),
                gone: false,
                clip,
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// LiveStream

/// One frame of a [`LiveStream`].
#[derive(Debug)]
pub struct LiveFrame {
    /// The display's pixels at native size: BGRA, 8 bits, sRGB, opaque
    /// (ignore alpha), no cursor, none of this process's windows (with
    /// `exclude_own`). Retained for as long as this value lives; ScreenCaptureKit
    /// reuses the buffer once it is released, so do not hold more than two.
    pub surface: Surface,
    /// Presentation time: host time (`mach_absolute_time`) in nanoseconds,
    /// the clock of `showoff_record::host_time_ns`.
    pub host_ns: u64,
    /// When the WindowServer put this content on screen (host ns), if the
    /// frame says.
    pub display_time_ns: Option<u64>,
    /// The display this frame shows.
    pub display: u32,
}

/// Counters of a [`LiveStream`] since it was opened or last moved.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LiveStats {
    /// Complete frames delivered to `on_frame`.
    pub frames: u64,
    /// Idle callbacks (nothing changed on screen; nothing delivered).
    pub idle: u64,
    /// Delivered frames per second over the period.
    pub fps: f64,
    /// Mean delay from the frame's on-screen time to `on_frame`, in ms.
    pub latency_ms_mean: f64,
    /// Largest such delay, in ms.
    pub latency_ms_max: f64,
}

/// Frames per second a [`LiveStream`] delivers at least, while the screen
/// changes every refresh.
pub const LIVE_FPS: u32 = 60;

/// The rate asked of ScreenCaptureKit. It sends a frame on the first
/// display refresh at least `1 / fps` after the previous one, so asking for
/// exactly 60 gives 48 fps on a 144 Hz display (every third refresh,
/// measured); 75 gives 72 there, 60 at 120 Hz and 60 at 60 Hz.
const LIVE_FPS_ASKED: u32 = 75;

/// Bound on `startCapture`; one retry on a new stream after it.
const LIVE_START_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Counters {
    since: Option<Instant>,
    frames: u64,
    idle: u64,
    latency_sum_ns: u64,
    latency_n: u64,
    latency_max_ns: u64,
}

struct LiveShared {
    on_frame: Box<dyn Fn(&LiveFrame) + Send + Sync>,
    display: AtomicU32,
    live: AtomicBool,
    counters: Mutex<Counters>,
    error: Mutex<Option<String>>,
}

struct LiveInner {
    stream: SCStream,
    // Kept alive with the stream that delivers on it.
    _queue: DispatchQueue,
    display: u32,
    frame: Rect,
    width_px: u32,
    height_px: u32,
}

/// A live stream of one display for the zoom lens: one `SCStream`,
/// [`LIVE_FPS`], BGRA IOSurfaces at the display's native pixel size,
/// delivered to a callback with their host time.
///
/// ScreenCaptureKit sends a frame only when the screen changes, so a still
/// screen delivers nothing (the last frame stays valid). `on_frame` runs on
/// the stream's serial dispatch queue; keep it short (hand the surface on).
/// Calls block (`open` about 50 to 250 ms, `move_to` a little less,
/// `close` up to about 100 ms): call them from a blocking thread.
pub struct LiveStream {
    inner: Mutex<Option<LiveInner>>,
    shared: Arc<LiveShared>,
    exclude_own: bool,
}

impl std::fmt::Debug for LiveStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveStream")
            .field("display", &self.display())
            .field("size_px", &self.size_px())
            .finish_non_exhaustive()
    }
}

fn live_config(width_px: u32, height_px: u32) -> Result<SCStreamConfiguration, CaptureError> {
    let bad = |e: &dyn std::fmt::Display| CaptureError::Backend(e.to_string());
    let mut cfg = SCStreamConfiguration::new()
        .with_width(width_px)
        .with_height(height_px)
        .with_pixel_format(PixelFormat::BGRA)
        .with_shows_cursor(false)
        .with_scales_to_fit(false)
        .with_fps(LIVE_FPS_ASKED)
        .with_queue_depth(5);
    cfg.set_color_space_name("kCGColorSpaceSRGB")
        .map_err(|e| bad(&e))?;
    cfg.set_capture_resolution_type(SCCaptureResolutionType::Best)
        .map_err(|e| bad(&e))?;
    Ok(cfg)
}

fn native_size(info: &DisplayInfo) -> (u32, u32) {
    (
        points_to_pixels(info.frame.w, info.scale),
        points_to_pixels(info.frame.h, info.scale),
    )
}

fn on_sample(shared: &LiveShared, sb: &CMSampleBuffer) {
    if !shared.live.load(Ordering::Acquire) {
        return;
    }
    let now = sys::host_ns();
    match sb.frame_status() {
        Some(SCFrameStatus::Complete) => {}
        Some(SCFrameStatus::Idle) => {
            shared.counters.lock().idle += 1;
            return;
        }
        _ => return,
    }
    let pts = sb.presentation_timestamp();
    let host_ns = if pts.timescale > 0 && pts.value >= 0 {
        let ns = i128::from(pts.value) * 1_000_000_000 / i128::from(pts.timescale);
        u64::try_from(ns).unwrap_or(0)
    } else {
        now
    };
    let Some(surface) = sb
        .pixel_buffer()
        .and_then(|pb| pb.io_surface())
        .and_then(|s| Surface::new(s, true).ok())
    else {
        return;
    };
    let display_time_ns = sb.display_time().map(sys::ticks_to_ns);
    {
        let mut c = shared.counters.lock();
        c.since.get_or_insert_with(Instant::now);
        c.frames += 1;
        if let Some(shown) = display_time_ns {
            let lat = now.saturating_sub(shown);
            c.latency_sum_ns = c.latency_sum_ns.saturating_add(lat);
            c.latency_n += 1;
            c.latency_max_ns = c.latency_max_ns.max(lat);
        }
    }
    let frame = LiveFrame {
        surface,
        host_ns,
        display_time_ns,
        display: shared.display.load(Ordering::Acquire),
    };
    (shared.on_frame)(&frame);
}

fn start_live(
    filter: &SCContentFilter,
    config: &SCStreamConfiguration,
    shared: &Arc<LiveShared>,
) -> Result<(SCStream, DispatchQueue), CaptureError> {
    let mut last = CaptureError::Timeout("starting the live stream");
    for _attempt in 0..2 {
        let err_shared = Arc::clone(shared);
        let delegate = StreamCallbacks::new().on_error(move |e| {
            err_shared.error.lock().get_or_insert(e.to_string());
        });
        let mut stream = SCStream::new_with_delegate(filter, config, delegate)
            .map_err(|e| CaptureError::Backend(e.to_string()))?;
        let queue = DispatchQueue::new("app.fabier.showoff.lens", DispatchQoS::UserInteractive);
        let out_shared = Arc::clone(shared);
        stream
            .add_output_handler_with_queue(
                move |sb: CMSampleBuffer, _ty: SCStreamOutputType| on_sample(&out_shared, &sb),
                SCStreamOutputType::Screen,
                Some(&queue),
            )
            .map_err(|e| CaptureError::Backend(e.to_string()))?;
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("showoff-lens-start".into())
            .spawn(move || {
                let r = stream.start_capture();
                if let Err(mpsc::SendError((r, stream))) = tx.send((r, stream))
                    && r.is_ok()
                {
                    // Given up on: stop it if it started late.
                    let _ = stream.stop_capture();
                }
            })
            .map_err(|e| CaptureError::Backend(e.to_string()))?;
        match rx.recv_timeout(LIVE_START_TIMEOUT) {
            Ok((Ok(()), stream)) => return Ok((stream, queue)),
            Ok((Err(e), _)) => {
                return Err(if sys::preflight_screen_capture() {
                    CaptureError::Backend(e.to_string())
                } else {
                    CaptureError::PermissionDenied
                });
            }
            Err(_) => {
                if let Ok((Ok(()), stream)) = rx.try_recv() {
                    let _ = stream.stop_capture();
                }
                last = CaptureError::Timeout("starting the live stream");
            }
        }
    }
    Err(last)
}

impl LiveStream {
    /// Opens a stream of `display` and starts it. With `exclude_own` none of
    /// this process's windows are in it (the overlay, the lens itself),
    /// including windows opened later.
    ///
    /// # Errors
    /// [`CaptureError::PermissionDenied`] without Screen Recording;
    /// [`CaptureError::DisplayNotFound`]; [`CaptureError::DisplaysAsleep`];
    /// [`CaptureError::Timeout`] if the stream never starts (twice);
    /// [`CaptureError::Backend`] for other ScreenCaptureKit failures.
    pub fn open(
        display: u32,
        exclude_own: bool,
        on_frame: impl Fn(&LiveFrame) + Send + Sync + 'static,
    ) -> Result<Self, CaptureError> {
        if !sys::preflight_screen_capture() {
            return Err(CaptureError::PermissionDenied);
        }
        let (filter, info) = crate::backend().live_display_filter(display, exclude_own)?;
        let (w, h) = native_size(&info);
        let config = live_config(w, h)?;
        let shared = Arc::new(LiveShared {
            on_frame: Box::new(on_frame),
            display: AtomicU32::new(display),
            live: AtomicBool::new(true),
            counters: Mutex::new(Counters::default()),
            error: Mutex::new(None),
        });
        let (stream, queue) = start_live(&filter, &config, &shared)?;
        Ok(Self {
            inner: Mutex::new(Some(LiveInner {
                stream,
                _queue: queue,
                display,
                frame: info.frame,
                width_px: w,
                height_px: h,
            })),
            shared,
            exclude_own,
        })
    }

    /// Streams another display instead, on the same stream (new filter and
    /// size). Frames of the old display may still arrive for a moment;
    /// [`LiveFrame::display`] says which. A no-op for the current display.
    ///
    /// # Errors
    /// As [`LiveStream::open`]; the stream keeps its old display on error.
    pub fn move_to(&self, display: u32) -> Result<(), CaptureError> {
        let mut guard = self.inner.lock();
        let Some(inner) = guard.as_mut() else {
            return Err(CaptureError::Backend("the live stream is closed".into()));
        };
        if inner.display == display {
            return Ok(());
        }
        let (filter, info) = crate::backend().live_display_filter(display, self.exclude_own)?;
        let (w, h) = native_size(&info);
        let config = live_config(w, h)?;
        let fail = |e: &dyn std::fmt::Display| CaptureError::Backend(e.to_string());
        if (w, h) != (inner.width_px, inner.height_px) {
            inner
                .stream
                .update_configuration(&config)
                .map_err(|e| fail(&e))?;
        }
        if let Err(e) = inner.stream.update_content_filter(&filter) {
            // Put the size back so frames match the display still streamed.
            if (w, h) != (inner.width_px, inner.height_px)
                && let Ok(old) = live_config(inner.width_px, inner.height_px)
            {
                let _ = inner.stream.update_configuration(&old);
            }
            return Err(fail(&e));
        }
        inner.display = display;
        inner.frame = info.frame;
        inner.width_px = w;
        inner.height_px = h;
        self.shared.display.store(display, Ordering::Release);
        *self.shared.counters.lock() = Counters::default();
        Ok(())
    }

    /// The display being streamed.
    #[must_use]
    pub fn display(&self) -> u32 {
        self.shared.display.load(Ordering::Acquire)
    }

    /// Size of the frames in pixels (the display's native size).
    #[must_use]
    pub fn size_px(&self) -> (u32, u32) {
        self.inner
            .lock()
            .as_ref()
            .map_or((0, 0), |i| (i.width_px, i.height_px))
    }

    /// The streamed display's frame in global points: a frame pixel `(px,
    /// py)` shows the global point `frame.x + px * frame.w / width_px`, …
    #[must_use]
    pub fn frame(&self) -> Rect {
        self.inner
            .lock()
            .as_ref()
            .map_or_else(Rect::default, |i| i.frame)
    }

    /// Counters since the stream was opened or last moved.
    #[must_use]
    pub fn stats(&self) -> LiveStats {
        let c = self.shared.counters.lock();
        let secs = c.since.map_or(0.0, |s| s.elapsed().as_secs_f64());
        #[allow(clippy::cast_precision_loss)]
        let (fps, mean, max) = (
            if secs > 0.0 {
                c.frames.saturating_sub(1) as f64 / secs
            } else {
                0.0
            },
            if c.latency_n > 0 {
                c.latency_sum_ns as f64 / c.latency_n as f64 / 1e6
            } else {
                0.0
            },
            c.latency_max_ns as f64 / 1e6,
        );
        LiveStats {
            frames: c.frames,
            idle: c.idle,
            fps,
            latency_ms_mean: mean,
            latency_ms_max: max,
        }
    }

    /// The error ScreenCaptureKit stopped the stream with, if it did (the
    /// display was removed, permission withdrawn, …).
    #[must_use]
    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().clone()
    }

    /// Stops the stream. No `on_frame` call starts after this returns.
    pub fn close(self) {
        self.shutdown();
    }

    fn shutdown(&self) {
        self.shared.live.store(false, Ordering::Release);
        if let Some(inner) = self.inner.lock().take() {
            let _ = inner.stream.stop_capture();
        }
    }
}

impl Drop for LiveStream {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(id: u32, pid: i32, layer: i32, bounds: Rect) -> CgWindow {
        CgWindow {
            id,
            layer,
            pid,
            alpha: 1.0,
            bounds,
            on_screen: true,
        }
    }

    fn display(id: u32, frame: Rect) -> DisplayInfo {
        DisplayInfo {
            id,
            frame,
            scale: 1.0,
            builtin: false,
        }
    }

    #[test]
    fn window_at_takes_the_frontmost_and_skips_our_own() {
        let d = [display(1, Rect::new(0.0, 0.0, 1000.0, 800.0))];
        let ws = [
            win(10, 99, 0, Rect::new(0.0, 0.0, 1000.0, 800.0)), // ours (overlay)
            win(11, 5, 0, Rect::new(100.0, 100.0, 300.0, 300.0)),
            win(12, 6, 0, Rect::new(200.0, 200.0, 300.0, 300.0)),
        ];
        let at = |x, y| pick_window(&ws, &d, Point::new(x, y), 99).map(|w| w.id);
        assert_eq!(at(250.0, 250.0), Some(11));
        assert_eq!(at(450.0, 450.0), Some(12));
        assert_eq!(at(900.0, 700.0), None, "the desktop");
        assert_eq!(
            pick_window(&ws, &d, Point::new(5.0, 5.0), 1).map(|w| w.id),
            Some(10)
        );
    }

    #[test]
    fn window_at_stops_at_system_chrome_and_looks_through_overlays() {
        let d = [display(1, Rect::new(0.0, 0.0, 1000.0, 800.0))];
        let mut transparent = win(13, 8, 0, Rect::new(0.0, 0.0, 1000.0, 800.0));
        transparent.alpha = 0.0;
        let ws = [
            win(20, 7, 2000, Rect::new(0.0, 0.0, 1000.0, 800.0)), // another app's overlay
            transparent,
            win(21, 1, 24, Rect::new(0.0, 0.0, 1000.0, 30.0)), // menu bar
            win(22, 2, 20, Rect::new(300.0, 740.0, 400.0, 60.0)), // Dock
            win(23, 5, 3, Rect::new(0.0, 0.0, 600.0, 790.0)),  // floating panel
        ];
        let at = |x, y| pick_window(&ws, &d, Point::new(x, y), 99).map(|w| w.id);
        assert_eq!(at(10.0, 10.0), None, "menu bar");
        assert_eq!(at(400.0, 760.0), None, "Dock");
        assert_eq!(at(100.0, 100.0), Some(23));
        assert_eq!(at(800.0, 100.0), None);
    }

    #[test]
    fn wanted_ids_are_the_watched_and_the_stale_ones_in_front() {
        let order = [1, 2, 3, 4, 5, 6];
        let mut fronts = HashMap::new();
        // 1 is a menu bar item (cached), 3 an application window (cached).
        fronts.insert(1, win(1, 7, 25, Rect::new(0.0, 0.0, 30.0, 30.0)));
        fronts.insert(3, win(3, 8, 0, Rect::new(0.0, 0.0, 300.0, 300.0)));
        // 1 is cached and static; 2 is unknown; 3 is an app window: read.
        assert_eq!(wanted_ids(&[4, 2], &order, &fronts, false), vec![4, 2, 3]);
        assert_eq!(wanted_ids(&[4, 2], &order, &fronts, true), vec![4, 2, 1, 3]);
        // Off-screen (minimised) watched ids are still described.
        assert_eq!(wanted_ids(&[9, 1], &order, &fronts, false), vec![9, 1]);
        assert_eq!(wanted_ids(&[9], &order, &fronts, true), vec![9]);
    }

    #[test]
    fn the_front_cache_keeps_only_what_is_in_front() {
        let mut fronts = HashMap::new();
        fronts.insert(9, win(9, 7, 25, Rect::default())); // no longer on screen
        fronts.insert(1, win(1, 7, 25, Rect::default()));
        let descs = vec![
            win(2, 8, 0, Rect::default()),
            win(4, 5, 0, Rect::default()),
            win(5, 5, 0, Rect::default()),
        ];
        let watched = update_fronts(&[4, 5], &[1, 2, 3, 4, 5], descs, &mut fronts);
        let mut w: Vec<u32> = watched.keys().copied().collect();
        w.sort_unstable();
        assert_eq!(w, vec![4, 5]);
        let mut f: Vec<u32> = fronts.keys().copied().collect();
        f.sort_unstable();
        assert_eq!(f, vec![1, 2]);
    }

    #[test]
    fn geoms_clip_by_windows_in_front_and_report_gone() {
        let own = 99;
        let a = Rect::new(100.0, 100.0, 400.0, 300.0);
        let mut minimised = win(7, 5, 0, Rect::new(0.0, 0.0, 50.0, 50.0));
        minimised.on_screen = false;
        let mut invisible = win(3, 4, 0, a);
        invisible.alpha = 0.0;
        let fronts: HashMap<u32, CgWindow> = [
            win(1, own, 0, Rect::new(0.0, 0.0, 2000.0, 2000.0)), // our overlay: ignored
            win(2, 4, 0, Rect::new(300.0, 100.0, 400.0, 300.0)), // covers A's right half
            invisible,
        ]
        .into_iter()
        .map(|w| (w.id, w))
        .collect();
        let watched: HashMap<u32, CgWindow> = [win(5, 5, 0, a), minimised]
            .into_iter()
            .map(|w| (w.id, w))
            .collect();
        let order = [1, 2, 3, 5];
        let mut last = HashMap::new();
        last.insert(
            8,
            WindowGeom {
                id: 8,
                frame: Rect::new(1.0, 2.0, 3.0, 4.0),
                on_screen: true,
                gone: false,
                clip: vec![],
            },
        );
        let g = geoms_from(&[5, 7, 8], &order, &watched, &fronts, &[], own, &last);
        assert_eq!(g[0].frame, a);
        assert!(g[0].on_screen && !g[0].gone);
        assert_eq!(g[0].clip, vec![Rect::new(100.0, 100.0, 200.0, 300.0)]);
        assert!(!g[1].on_screen && !g[1].gone && g[1].clip.is_empty());
        assert!(g[2].gone && !g[2].on_screen);
        assert_eq!(g[2].frame, Rect::new(1.0, 2.0, 3.0, 4.0));
    }

    /// Cost of one tick's WindowServer reads on this machine's real window
    /// list (`cargo test --release -p showoff-capture --lib tick_cost --
    /// --ignored --nocapture`).
    #[test]
    #[ignore = "measures the real window list"]
    fn tick_cost() {
        fn cpu() -> f64 {
            let t = std::time::Instant::now();
            let _ = t;
            // Thread CPU time.
            let mut ts = Timespec { sec: 0, nsec: 0 };
            // SAFETY: valid out pointer; CLOCK_THREAD_CPUTIME_ID = 16.
            unsafe { clock_gettime(16, &raw mut ts) };
            ts.sec as f64 + ts.nsec as f64 / 1e9
        }
        #[repr(C)]
        struct Timespec {
            sec: i64,
            nsec: i64,
        }
        unsafe extern "C" {
            fn clock_gettime(clock: u32, ts: *mut Timespec) -> i32;
        }
        let order = sys::on_screen_ids();
        let ids: Vec<u32> = order.iter().rev().take(4).copied().collect();
        let n: u32 = 600;
        let c = cpu();
        for _ in 0..n {
            let _ = sys::on_screen_ids();
        }
        println!(
            "on_screen_ids ({}): {:.1} us cpu",
            order.len(),
            (cpu() - c) / f64::from(n) * 1e6
        );
        for k in [4usize, 10, 40] {
            let some: Vec<u32> = order.iter().take(k).copied().collect();
            let c = cpu();
            for _ in 0..n {
                let _ = sys::describe(&some);
            }
            println!(
                "describe {k}: {:.1} us cpu",
                (cpu() - c) / f64::from(n) * 1e6
            );
        }
        let mut fronts = HashMap::new();
        let mut last = HashMap::new();
        let c = cpu();
        for t in 0..n {
            let order = sys::on_screen_ids();
            let wanted = wanted_ids(&ids, &order, &fronts, t.is_multiple_of(60));
            let descs = sys::describe(&wanted);
            let watched = update_fronts(&ids, &order, descs, &mut fronts);
            let g = geoms_from(&ids, &order, &watched, &fronts, &[], 0, &last);
            for x in g {
                last.insert(x.id, x);
            }
        }
        println!(
            "whole tick, 4 deepest windows watched ({} in front): {:.1} us cpu",
            front_len(&ids, &order),
            (cpu() - c) / f64::from(n) * 1e6
        );
        // The same, one tick every 33 ms (as the idle watcher runs).
        let (mut sum, mut wake) = (0.0, 0.0);
        let k: u32 = 60;
        for t in 0..k {
            let c0 = cpu();
            std::thread::sleep(Duration::from_millis(33));
            let c1 = cpu();
            let order = sys::on_screen_ids();
            let wanted = wanted_ids(&ids, &order, &fronts, t.is_multiple_of(60));
            let descs = sys::describe(&wanted);
            let watched = update_fronts(&ids, &order, descs, &mut fronts);
            let _ = geoms_from(&ids, &order, &watched, &fronts, &[], 0, &last);
            sum += cpu() - c1;
            wake += c1 - c0;
        }
        println!(
            "periodic tick: {:.1} us cpu, sleep + wake {:.1} us cpu",
            sum / f64::from(k) * 1e6,
            wake / f64::from(k) * 1e6
        );
    }

    #[test]
    fn an_uncovered_window_clips_to_its_whole_frame() {
        // In front: menu bar items, the menu bar, a full-display system
        // overlay (another app's, or the lock screen's shield) and our own
        // overlay panel. None covers the window, so its clip is its frame.
        let d = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let a = Rect::new(100.0, 100.0, 400.0, 300.0);
        let fronts: HashMap<u32, CgWindow> = [
            win(1, 7, 25, Rect::new(900.0, 0.0, 30.0, 24.0)),
            win(2, 7, 24, Rect::new(0.0, 0.0, 1000.0, 24.0)),
            win(3, 8, 2000, d),
            win(4, 99, 3, d),
        ]
        .into_iter()
        .map(|w| (w.id, w))
        .collect();
        let watched: HashMap<u32, CgWindow> = std::iter::once((5, win(5, 5, 0, a))).collect();
        let g = geoms_from(
            &[5],
            &[1, 2, 3, 4, 5],
            &watched,
            &fronts,
            &[d],
            99,
            &HashMap::new(),
        );
        assert!(g[0].on_screen);
        assert_eq!(g[0].clip, vec![a]);
        // A window under the menu bar loses only that strip.
        let b = Rect::new(100.0, 10.0, 400.0, 300.0);
        let watched: HashMap<u32, CgWindow> = std::iter::once((5, win(5, 5, 0, b))).collect();
        let g = geoms_from(
            &[5],
            &[1, 2, 3, 4, 5],
            &watched,
            &fronts,
            &[d],
            99,
            &HashMap::new(),
        );
        assert_eq!(g[0].clip, vec![Rect::new(100.0, 24.0, 400.0, 286.0)]);
    }

    #[test]
    fn covering_windows_of_our_own_process_leave_the_whole_frame() {
        // The live overlay panels: our pid, full display, at the screen
        // saver level and at the normal level. With no display list (so
        // the full-display rule cannot help) the pid alone keeps them out.
        let own = 4242;
        let d = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let a = Rect::new(100.0, 100.0, 400.0, 300.0);
        for layer in [1000, 3, 0] {
            let fronts: HashMap<u32, CgWindow> =
                std::iter::once((1, win(1, own, layer, d))).collect();
            let watched: HashMap<u32, CgWindow> = std::iter::once((5, win(5, 5, 0, a))).collect();
            let g = geoms_from(&[5], &[1, 5], &watched, &fronts, &[], own, &HashMap::new());
            assert!(g[0].on_screen);
            assert_eq!(g[0].clip, vec![a], "layer {layer}");
            // Another process's window there would cover it.
            let fronts: HashMap<u32, CgWindow> =
                std::iter::once((1, win(1, own + 1, layer.min(19), d))).collect();
            let g = geoms_from(&[5], &[1, 5], &watched, &fronts, &[], own, &HashMap::new());
            assert!(g[0].clip.is_empty(), "layer {layer}");
        }
        // And window_at looks through them.
        let ws = [win(1, own, 1000, d), win(2, own, 0, d), win(5, 5, 0, a)];
        let disp = [display(1, d)];
        let hit = pick_window(&ws, &disp, Point::new(200.0, 200.0), own).map(|w| w.id);
        assert_eq!(hit, Some(5));
    }

    #[test]
    fn handles_can_cross_threads() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<WindowWatch>();
        send_sync::<LiveStream>();
        send_sync::<LiveFrame>();
    }

    #[test]
    fn a_watch_with_no_ids_never_calls_back_and_stops() {
        let calls = Arc::new(AtomicU32::new(0));
        let c = Arc::clone(&calls);
        let w = WindowWatch::start(&[], move |_| {
            c.fetch_add(1, Ordering::Relaxed);
        });
        std::thread::sleep(Duration::from_millis(50));
        assert!(w.ids().is_empty());
        w.stop();
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_watched_id_that_does_not_exist_is_reported_gone_once() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = Arc::clone(&seen);
        // Window ids are small positive integers; this one is never handed
        // out in a test run.
        let w = WindowWatch::start(&[0x7fff_fff0], move |g| s.lock().push(g));
        std::thread::sleep(Duration::from_millis(120));
        assert!(w.ids().is_empty(), "gone ids drop out");
        w.stop();
        let seen = seen.lock();
        assert_eq!(seen.len(), 1);
        assert!(seen[0][0].gone);
    }
}
