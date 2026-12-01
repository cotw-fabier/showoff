//! What live annotation needs from the screen: which window is under a
//! point, a watch on the windows that own drawings, and the zoom lens's
//! display stream. A seam, so the session is tested with a fake; the real
//! one is `showoff-capture`'s `window_at`, `WindowWatch` and `LiveStream`
//! (`WAVE_20261201065826.md`, Rust interfaces).

use std::ffi::c_void;
use std::sync::Arc;

use showoff_annot::Rect;
use showoff_types::{CoreError, ErrorCode};

/// The topmost window under a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveWindow {
    /// CG window id.
    pub id: u32,
    /// Its frame in global points.
    pub frame: Rect,
    /// The display it is on.
    pub display: u32,
}

/// A watched window now.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveWindowState {
    /// CG window id.
    pub id: u32,
    /// Its frame in global points.
    pub frame: Rect,
    /// On screen (not minimised, on this Space).
    pub on_screen: bool,
    /// Closed.
    pub gone: bool,
    /// Its visible parts, in global points.
    pub clip: Vec<Rect>,
}

/// Called (on a watcher thread) with the windows that changed.
pub type WatchSink = Box<dyn Fn(Vec<LiveWindowState>) + Send + 'static>;

/// Called (on a capture thread) with each lens frame: an `IOSurfaceRef`
/// valid for the call, and its host time.
pub type LensSink = Arc<dyn Fn(*mut c_void, u64) + Send + Sync + 'static>;

/// A running window watch; dropping it stops it.
pub trait LiveWatch: Send + Sync {
    /// Replace the watched ids.
    fn set_ids(&self, ids: &[u32]);
}

/// A running lens stream; dropping it stops it.
pub trait LiveLensStream: Send + Sync {
    /// Follow the pointer to another display.
    fn move_to(&self, display: u32) -> Result<(), CoreError>;
    /// The display streamed.
    fn display(&self) -> u32;
    /// Frame size in pixels.
    fn size_px(&self) -> (u32, u32);
}

/// The screen, for live annotation.
pub trait LiveScreen: Send + Sync + 'static {
    /// The topmost window under `point` (global points), ShowOff's own and
    /// the desktop left out.
    fn window_at(&self, x: f64, y: f64) -> Option<LiveWindow>;
    /// Start polling `ids` at 60 Hz; `sink` gets every change.
    fn watch(&self, ids: &[u32], sink: WatchSink) -> Box<dyn LiveWatch>;
    /// Stream `display` for the lens.
    fn lens(&self, display: u32, sink: LensSink) -> Result<Box<dyn LiveLensStream>, CoreError>;
}

/// No screen: no windows, no lens (tests, other platforms).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoScreen;

struct NoWatch;

impl LiveWatch for NoWatch {
    fn set_ids(&self, _ids: &[u32]) {}
}

impl LiveScreen for NoScreen {
    fn window_at(&self, _x: f64, _y: f64) -> Option<LiveWindow> {
        None
    }
    fn watch(&self, _ids: &[u32], _sink: WatchSink) -> Box<dyn LiveWatch> {
        Box::new(NoWatch)
    }
    fn lens(&self, _display: u32, _sink: LensSink) -> Result<Box<dyn LiveLensStream>, CoreError> {
        Err(CoreError::new(
            ErrorCode::Unsupported,
            "live.lens: there is no screen to stream",
        ))
    }
}

/// The real screen, over `showoff-capture`.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealScreen;

fn rect(r: showoff_capture::Rect) -> Rect {
    Rect::new(r.x, r.y, r.w, r.h)
}

struct RealWatch(showoff_capture::WindowWatch);

impl LiveWatch for RealWatch {
    fn set_ids(&self, ids: &[u32]) {
        self.0.set_ids(ids);
    }
}

struct RealLens(showoff_capture::LiveStream);

impl LiveLensStream for RealLens {
    fn move_to(&self, display: u32) -> Result<(), CoreError> {
        self.0
            .move_to(display)
            .map_err(|e| CoreError::new(ErrorCode::Platform, format!("live.lens: {e}")))
    }
    fn display(&self) -> u32 {
        self.0.display()
    }
    fn size_px(&self) -> (u32, u32) {
        self.0.size_px()
    }
}

impl LiveScreen for RealScreen {
    fn window_at(&self, x: f64, y: f64) -> Option<LiveWindow> {
        let pid = i32::try_from(std::process::id()).unwrap_or(-1);
        showoff_capture::window_at(showoff_capture::Point { x, y }, pid).map(|w| LiveWindow {
            id: w.id,
            frame: rect(w.frame),
            display: w.display,
        })
    }

    fn watch(&self, ids: &[u32], sink: WatchSink) -> Box<dyn LiveWatch> {
        Box::new(RealWatch(showoff_capture::WindowWatch::start(
            ids,
            move |geoms| {
                sink(
                    geoms
                        .into_iter()
                        .map(|g| LiveWindowState {
                            id: g.id,
                            frame: rect(g.frame),
                            on_screen: g.on_screen,
                            gone: g.gone,
                            clip: g.clip.into_iter().map(rect).collect(),
                        })
                        .collect(),
                );
            },
        )))
    }

    fn lens(&self, display: u32, sink: LensSink) -> Result<Box<dyn LiveLensStream>, CoreError> {
        let stream = showoff_capture::LiveStream::open(display, true, move |frame| {
            sink(frame.surface.as_ptr(), frame.host_ns);
        })
        .map_err(|e| CoreError::new(ErrorCode::Platform, format!("live.lens: {e}")))?;
        Ok(Box::new(RealLens(stream)))
    }
}
