//! Screen capture for ShowOff: what can be captured, and stills of it.
//!
//! The macOS backend ([`MacBackend`]) is ScreenCaptureKit for pixels and
//! CoreGraphics for geometry, z-order and the Screen Recording permission.
//! See spec section 5.1 and `docs/notes/20261130153507-2.md` for what was
//! measured.
//!
//! The free functions ([`content`], [`still`], [`snapshot`], …) use one
//! process-wide [`MacBackend`]. They are `async` and must be awaited inside a
//! tokio runtime with the time driver enabled (the core's one runtime): each
//! system call is bounded by a timeout.
//!
//! Guarantees of every capture made here:
//! - the system cursor is never in it;
//! - windows of the current process are never in it;
//! - a region is exact to the pixel at the display's scale.
//!
//! Live annotation (M6) adds [`window_at`], [`WindowWatch`] and
//! [`LiveStream`]; see `docs/notes/20261201065826-2.md`.
//!
//! Every final binary that links this crate needs the link argument
//! `-Wl,-rpath,/usr/lib/swift` (see `build.rs`).

mod geometry;
mod live;
mod mac;
mod surface;
mod sys;

use std::future::Future;
use std::sync::OnceLock;

pub use geometry::{PixelRect, Point, Rect, snap_to_pixels};
pub use live::{
    LIVE_FPS, LiveFrame, LiveStats, LiveStream, MAX_APP_LAYER, WATCH_ACTIVE_FOR, WATCH_HZ,
    WATCH_IDLE_HZ, WindowGeom, WindowInfo, WindowWatch, window_at,
};
pub use mac::MacBackend;
pub use surface::Surface;

/// State of a TCC permission, as the contract names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    /// The process may capture the screen.
    Granted,
    /// The process asked (in this run) and was refused.
    Denied,
    /// Not granted, and this run has not asked: either never asked or
    /// refused earlier. macOS does not tell the two apart without prompting.
    Unknown,
}

impl Permission {
    /// The contract's string: `"granted"`, `"denied"` or `"unknown"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Denied => "denied",
            Self::Unknown => "unknown",
        }
    }
}

/// A display that can be captured.
#[derive(Debug, Clone, PartialEq)]
pub struct Display {
    /// `CGDirectDisplayID`.
    pub id: u32,
    /// The name System Settings shows, e.g. "Built-in Retina Display".
    pub name: String,
    /// Frame in global points (origin top-left of the main display, y down).
    pub frame: Rect,
    /// Pixels per point of the current mode (2.0 on Retina, 1.0 otherwise).
    pub scale: f64,
    /// Whether this is the main display (the one at the global origin).
    pub main: bool,
}

/// A window that can be captured.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    /// `CGWindowID`.
    pub id: u32,
    /// Window title; empty when the window has none.
    pub title: String,
    /// Name of the owning application.
    pub app: String,
    /// Bundle identifier of the owning application; empty when it has none.
    pub bundle_id: String,
    /// Process id of the owning application.
    pub pid: i32,
    /// Frame in global points, without the shadow.
    pub frame: Rect,
    /// Window layer; always 0 in [`Content`].
    pub layer: i32,
    /// Position front to back among the listed windows; 0 is frontmost.
    pub z: u32,
    /// The display holding the largest part of the window.
    pub display: u32,
}

/// What is on screen right now.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Content {
    /// Online displays (mirrors left out), the main display first.
    pub displays: Vec<Display>,
    /// Windows, front to back: on screen, layer 0, visible, not ours.
    pub windows: Vec<Window>,
}

/// What to capture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Target {
    /// A whole display.
    Display {
        /// `CGDirectDisplayID`.
        display: u32,
    },
    /// Part of a display.
    Region {
        /// `CGDirectDisplayID`.
        display: u32,
        /// The part, in points, relative to the display's top-left corner.
        /// Snapped to the pixel grid with [`snap_to_pixels`] and clamped to
        /// the display.
        rect: Rect,
    },
    /// One window, whatever covers it.
    Window {
        /// `CGWindowID`.
        window: u32,
    },
}

/// Colour space of the captured pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    /// sRGB. Colours outside sRGB (a wide-gamut display showing Display P3
    /// content) are clipped. An untagged PNG of these pixels is correct.
    #[default]
    Srgb,
    /// Display P3 primaries, sRGB transfer curve, still 8 bits per channel.
    /// Keeps wide colour; the encoder **must** embed
    /// [`ColorSpace::icc_profile`] or the image looks washed out elsewhere.
    DisplayP3,
}

impl ColorSpace {
    /// The ICC profile to embed for this colour space (PNG `iCCP`), as
    /// CoreGraphics ships it. `None` only if CoreGraphics cannot provide it.
    #[must_use]
    pub fn icc_profile(self) -> Option<Vec<u8>> {
        sys::icc_profile(match self {
            Self::Srgb => sys::NamedSpace::Srgb,
            Self::DisplayP3 => sys::NamedSpace::DisplayP3,
        })
    }
}

/// Options for [`still`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StillOptions {
    /// Window targets only: include the window's shadow. The image grows by
    /// the shadow's margins and is transparent around the window. Without
    /// it the image is exactly the window's frame.
    pub shadow: bool,
    /// Colour space to convert the pixels to.
    pub color: ColorSpace,
    /// Draw the pointer into the image, for every target kind. Off by
    /// default.
    pub cursor: bool,
}

impl Default for StillOptions {
    fn default() -> Self {
        Self {
            shadow: true,
            color: ColorSpace::Srgb,
            cursor: false,
        }
    }
}

/// Kind of thing a still was taken of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    /// A whole display.
    Display,
    /// Part of a display.
    Region,
    /// One window.
    Window,
}

impl SourceKind {
    /// The contract's string: `"display"`, `"region"` or `"window"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Display => "display",
            Self::Region => "region",
            Self::Window => "window",
        }
    }
}

/// Where a still came from (the contract's `CaptureItem.source`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// Kind of target.
    pub kind: SourceKind,
    /// Owning application, for a window.
    pub app: Option<String>,
    /// Window title, for a window with one.
    pub window_title: Option<String>,
    /// The display captured, or the display the window was mostly on.
    pub display: Option<u32>,
}

/// A captured still.
#[derive(Debug)]
pub struct Still {
    /// The pixels: BGRA, 8 bits, premultiplied alpha, in an IOSurface.
    /// [`Surface::to_rgba8`] gives straight-alpha RGBA bytes for an encoder.
    pub surface: Surface,
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// Pixels per point of the source (the display's or the window's).
    pub scale: f64,
    /// Colour space the pixels are in.
    pub color_space: ColorSpace,
    /// What was captured.
    pub source: Source,
}

impl Still {
    /// Tightly packed straight-alpha RGBA, 8 bits per channel, top row first.
    ///
    /// # Errors
    /// [`CaptureError::Backend`] if the surface cannot be locked.
    pub fn to_rgba8(&self) -> Result<Vec<u8>, CaptureError> {
        self.surface.to_rgba8()
    }
}

/// What a screen stream of a [`Target`] needs: the ScreenCaptureKit content
/// filter and the geometry to configure the stream with.
///
/// Built by [`stream_filter`] with the same exclusions as a still: our own
/// windows are never in it (a display or region filter excludes this whole
/// application, so windows it opens later stay out too; a window filter
/// shows only that window). `showoff-record` configures its stream from it.
pub struct StreamFilter {
    filter: screencapturekit::stream::content_filter::SCContentFilter,
    /// The target this filter was built for.
    pub target: Target,
    /// Region targets: the part of the display to stream, in points
    /// relative to the display's top-left corner, already snapped to the
    /// pixel grid. `None` streams the whole filter content.
    pub source_rect: Option<Rect>,
    /// Width of the streamed frames in pixels (native, never scaled).
    pub width_px: u32,
    /// Height of the streamed frames in pixels.
    pub height_px: u32,
    /// Pixels per point of the source.
    pub scale: f64,
    /// What the stream shows when it starts, in global points (top-left
    /// origin, y down): the display's frame, the region on it, or the
    /// window's frame. A window can move afterwards; `showoff-record`
    /// follows it from the frames' own information.
    pub screen_rect: Rect,
    /// The display streamed, or the display the window is mostly on.
    pub display: u32,
    /// Window targets: the window id.
    pub window: Option<u32>,
    /// Whether the filter has a handle on this process to exclude it. False
    /// only for a display or region filter built while this process had no
    /// window at all; a stream should rebuild its filter (with
    /// [`stream_filter_blocking`]) once [`own_windows_exist`] turns true.
    pub excludes_own_app: bool,
    /// What is being captured, as for a still.
    pub source: Source,
}

impl StreamFilter {
    /// The ScreenCaptureKit content filter.
    #[must_use]
    pub const fn content_filter(
        &self,
    ) -> &screencapturekit::stream::content_filter::SCContentFilter {
        &self.filter
    }
}

impl std::fmt::Debug for StreamFilter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamFilter")
            .field("target", &self.target)
            .field("source_rect", &self.source_rect)
            .field("width_px", &self.width_px)
            .field("height_px", &self.height_px)
            .field("scale", &self.scale)
            .field("screen_rect", &self.screen_rect)
            .field("display", &self.display)
            .field("window", &self.window)
            .field("excludes_own_app", &self.excludes_own_app)
            .finish_non_exhaustive()
    }
}

/// Why a capture call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    /// Screen Recording is not granted to this process. Maps to the
    /// contract's `permission_denied`.
    #[error("Screen Recording permission is not granted")]
    PermissionDenied,
    /// No online display has this id.
    #[error("display {0} not found")]
    DisplayNotFound(u32),
    /// No capturable window has this id (closed, or never existed).
    #[error("window {0} not found")]
    WindowNotFound(u32),
    /// The window belongs to this process; our own windows are never
    /// captured.
    #[error("window {0} belongs to this process")]
    OwnWindow(u32),
    /// The region is empty, not finite, or entirely outside the display.
    #[error("region is empty or outside the display")]
    InvalidRegion,
    /// The displays are asleep. Nothing can be captured until they wake:
    /// ScreenCaptureKit lists no display and a window capture never
    /// completes.
    #[error("the displays are asleep")]
    DisplaysAsleep,
    /// The system did not answer in time, twice.
    #[error("{0} timed out")]
    Timeout(&'static str),
    /// ScreenCaptureKit or CoreVideo reported a failure.
    #[error("capture failed: {0}")]
    Backend(String),
}

/// A source of screen content and stills.
///
/// One implementation today: [`MacBackend`]. The trait is the seam for
/// tests and for M2, where a frame stream joins it as one more method taking
/// the same [`Target`] and returning a handle that yields [`Surface`]s with
/// timestamps, e.g. `fn open_stream(&self, target: &Target, opts:
/// &StreamOptions) -> impl Future<Output = Result<Self::Stream,
/// CaptureError>> + Send`. Nothing here assumes a capture is a single frame:
/// targets, exclusion and geometry are shared, and [`Surface`] is the frame
/// type for both.
pub trait CaptureBackend: Send + Sync {
    /// Screen Recording status. Never prompts.
    fn permission_status(&self) -> Permission;

    /// Asks for Screen Recording. Shows the system prompt the first time a
    /// TCC client asks; afterwards returns the stored answer at once. A grant
    /// usually takes effect only after the app is relaunched.
    fn request_permission(&self) -> Permission;

    /// Displays and windows on screen now. Also refreshes the backend's
    /// cache of capturable objects, which makes the next captures faster.
    fn content(&self) -> impl Future<Output = Result<Content, CaptureError>> + Send;

    /// Captures a still. No cursor, none of our own windows.
    fn still(
        &self,
        target: &Target,
        opts: &StillOptions,
    ) -> impl Future<Output = Result<Still, CaptureError>> + Send;

    /// Captures a whole display at native resolution into an IOSurface, for
    /// the overlay magnifier. Same exclusions as [`CaptureBackend::still`],
    /// sRGB.
    fn snapshot(&self, display: u32) -> impl Future<Output = Result<Surface, CaptureError>> + Send;
}

fn backend() -> &'static MacBackend {
    static BACKEND: OnceLock<MacBackend> = OnceLock::new();
    BACKEND.get_or_init(MacBackend::new)
}

/// Screen Recording status of this process. Never prompts.
#[must_use]
pub fn permission_status() -> Permission {
    backend().permission_status()
}

/// Asks for Screen Recording; see [`CaptureBackend::request_permission`].
#[must_use]
pub fn request_permission() -> Permission {
    backend().request_permission()
}

/// Displays and windows on screen now; see [`CaptureBackend::content`].
///
/// # Errors
/// [`CaptureError::PermissionDenied`] without Screen Recording;
/// [`CaptureError::Timeout`] or [`CaptureError::Backend`] if the system
/// fails.
pub async fn content() -> Result<Content, CaptureError> {
    backend().content().await
}

/// Captures a still; see [`CaptureBackend::still`].
///
/// # Errors
/// [`CaptureError::PermissionDenied`] without Screen Recording; a not-found
/// or invalid-target error for a bad [`Target`]; [`CaptureError::Timeout`]
/// or [`CaptureError::Backend`] if the system fails twice.
pub async fn still(target: &Target, opts: &StillOptions) -> Result<Still, CaptureError> {
    backend().still(target, opts).await
}

/// Captures a whole display into an IOSurface; see
/// [`CaptureBackend::snapshot`].
///
/// # Errors
/// As [`still`] for a display target.
pub async fn snapshot(display: u32) -> Result<Surface, CaptureError> {
    backend().snapshot(display).await
}

/// The content filter and geometry for a screen stream of `target`, with the
/// same exclusions as [`still`]. Uses the shareable-content cache that
/// [`content`] fills, so it costs nothing measurable when the cache is warm.
///
/// Geometry is read live. Region pixel sizes follow [`snap_to_pixels`];
/// window sizes are the window's frame at its display's scale (no shadow).
///
/// # Errors
/// [`CaptureError::PermissionDenied`] without Screen Recording;
/// [`CaptureError::DisplayNotFound`], [`CaptureError::WindowNotFound`],
/// [`CaptureError::OwnWindow`] or [`CaptureError::InvalidRegion`] for a bad
/// target; [`CaptureError::DisplaysAsleep`]; [`CaptureError::Timeout`] or
/// [`CaptureError::Backend`] if the system fails.
pub async fn stream_filter(target: &Target) -> Result<StreamFilter, CaptureError> {
    backend().stream_filter(target).await
}

/// [`stream_filter`] for a thread outside a tokio runtime. Always fetches
/// shareable content, so it costs about 55 ms more.
///
/// # Errors
/// As [`stream_filter`].
pub fn stream_filter_blocking(target: &Target) -> Result<StreamFilter, CaptureError> {
    backend().stream_filter_blocking(target)
}

/// Whether this process has any window, on screen or not. Needs no
/// permission.
#[must_use]
pub fn own_windows_exist() -> bool {
    sys::own_windows_exist()
}

/// Whether the window still exists: false once it is closed (minimised,
/// hidden or on another Space still counts as existing). Needs no
/// permission.
#[must_use]
pub fn window_exists(window: u32) -> bool {
    sys::window_exists(window)
}

/// Whether the display is online and not a mirror. False once it is
/// unplugged.
#[must_use]
pub fn display_online(display: u32) -> bool {
    sys::displays().contains(&display)
}

/// Host time (`mach_absolute_time`) in nanoseconds: the clock of
/// [`LiveFrame::host_ns`] and of `showoff_record::host_time_ns`.
#[must_use]
pub fn host_time_ns() -> u64 {
    sys::host_ns()
}
