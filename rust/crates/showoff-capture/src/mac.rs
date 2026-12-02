//! The macOS backend: ScreenCaptureKit for pixels, CoreGraphics for the rest.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use screencapturekit::async_api::{AsyncSCScreenshotManager, AsyncSCShareableContent};
use screencapturekit::cg::CGRect;
use screencapturekit::cm::CMSampleBufferExt;
use screencapturekit::shareable_content::{
    SCDisplay, SCRunningApplication, SCShareableContent, SCWindow,
};
use screencapturekit::stream::configuration::pixel_format::PixelFormat;
use screencapturekit::stream::configuration::{SCCaptureResolutionType, SCStreamConfiguration};
use screencapturekit::stream::content_filter::SCContentFilter;

use crate::geometry::{PixelRect, points_to_pixels, snap_to_pixels};
use crate::sys::{self, DisplayInfo};
use crate::{
    CaptureBackend, CaptureError, ColorSpace, Content, Display, Permission, Rect, Source,
    SourceKind, Still, StillOptions, StreamFilter, Surface, Target, Window,
};

/// Bound on one ScreenCaptureKit call. A still takes tens of milliseconds;
/// M0 saw a ScreenCaptureKit completion handler that never fired once in
/// about 60 stream starts, so nothing waits unbounded.
const CALL_TIMEOUT: Duration = Duration::from_secs(3);

/// Extra room, in points per axis, given to a window capture with its
/// shadow. The standard shadow adds 69 points across and 69 to 94 down.
const SHADOW_ALLOWANCE_PT: f64 = 256.0;

/// The capturable objects of one `SCShareableContent` fetch.
///
/// ScreenCaptureKit builds filters from its own objects, and fetching them
/// is the slow part of a capture, so they are kept between calls.
struct Cached {
    displays: Vec<(u32, SCDisplay)>,
    windows: Vec<(u32, SCWindow)>,
    /// The current process, present once it has any window.
    own_app: Option<SCRunningApplication>,
}

impl Cached {
    fn from_content(sc: &SCShareableContent) -> Self {
        let pid = own_pid();
        Self {
            displays: sc
                .displays()
                .into_iter()
                .map(|d| (d.display_id(), d))
                .collect(),
            windows: sc
                .windows()
                .into_iter()
                .map(|w| (w.window_id(), w))
                .collect(),
            own_app: sc
                .applications()
                .into_iter()
                .find(|a| a.process_id() == pid),
        }
    }

    fn display(&self, id: u32) -> Option<&SCDisplay> {
        self.displays.iter().find(|(i, _)| *i == id).map(|(_, d)| d)
    }

    fn window(&self, id: u32) -> Option<&SCWindow> {
        self.windows.iter().find(|(i, _)| *i == id).map(|(_, w)| w)
    }
}

/// The ScreenCaptureKit backend.
///
/// Holds a cache of ScreenCaptureKit's display and window objects, filled by
/// [`CaptureBackend::content`] or by the first capture, and refreshed when a
/// target is missing from it, when this process has gained windows the cache
/// does not know, or when a capture fails.
pub struct MacBackend {
    cache: Mutex<Option<Arc<Cached>>>,
    names: Mutex<HashMap<u32, String>>,
    refused: AtomicBool,
}

impl std::fmt::Debug for MacBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MacBackend").finish_non_exhaustive()
    }
}

impl Default for MacBackend {
    fn default() -> Self {
        Self::new()
    }
}

fn own_pid() -> i32 {
    std::process::id().cast_signed()
}

fn to_rect(r: &CGRect) -> Rect {
    Rect::new(r.origin.x, r.origin.y, r.size.width, r.size.height)
}

/// A ScreenCaptureKit failure is a permission failure when the preflight
/// says so; otherwise it is reported as it came.
fn sc_error(e: &impl std::fmt::Display) -> CaptureError {
    if sys::preflight_screen_capture() {
        CaptureError::Backend(e.to_string())
    } else {
        CaptureError::PermissionDenied
    }
}

/// The display holding the largest part of `frame`; the main display if none
/// does.
pub(crate) fn display_of(frame: &Rect, displays: &[DisplayInfo]) -> u32 {
    displays
        .iter()
        .map(|d| (d.id, frame.intersection_area(&d.frame)))
        .filter(|(_, area)| *area > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or_else(sys::main_display, |(id, _)| id)
}

/// Everything a capture needs besides the filter.
struct Shot {
    width_px: u32,
    height_px: u32,
    /// Part of the filter's content to capture, in its points; `None` for
    /// all of it.
    source_rect: Option<CGRect>,
    /// Window captures only.
    shadow: Option<bool>,
    color: ColorSpace,
    /// Draw the pointer.
    cursor: bool,
}

impl Shot {
    /// A display or region capture of `w` by `h` pixels.
    fn display(w: u32, h: u32, source_rect: Option<CGRect>, opts: &StillOptions) -> Self {
        Self {
            width_px: w,
            height_px: h,
            source_rect,
            shadow: None,
            color: opts.color,
            cursor: opts.cursor,
        }
    }

    /// A window capture of `w` by `h` pixels, with or without its shadow.
    fn window(w: u32, h: u32, shadow: bool, opts: &StillOptions) -> Self {
        Self {
            width_px: w,
            height_px: h,
            source_rect: None,
            shadow: Some(shadow),
            color: opts.color,
            cursor: opts.cursor,
        }
    }
}

impl MacBackend {
    /// A backend with an empty cache. Does not touch the system.
    #[must_use]
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(None),
            names: Mutex::new(HashMap::new()),
            refused: false.into(),
        }
    }

    /// Drops the cached ScreenCaptureKit objects. The next call fetches them
    /// again. Never needed for correctness; frees a few hundred objects.
    pub fn clear_cache(&self) {
        *self.cache.lock() = None;
    }

    /// Fetches shareable content and replaces the cache.
    async fn fetch(&self) -> Result<Arc<Cached>, CaptureError> {
        // ScreenCaptureKit aborts the process (`CGS_REQUIRE_INIT`) when it
        // builds window objects before CoreGraphics has connected to the
        // WindowServer. Any display query makes that connection. A process
        // running AppKit has it already; a command-line tool does not.
        let _ = sys::main_display();
        // Off-screen windows are included on purpose: our own panels are
        // listed before they are shown (M0 overlay finding), which is what
        // lets the exclusion be in place for the first capture.
        let fut = AsyncSCShareableContent::create()
            .with_on_screen_windows_only(false)
            .with_exclude_desktop_windows(false)
            .get();
        let sc = tokio::time::timeout(CALL_TIMEOUT, fut)
            .await
            .map_err(|_| CaptureError::Timeout("listing shareable content"))?
            .map_err(|e| sc_error(&e))?;
        let cached = Arc::new(Cached::from_content(&sc));
        *self.cache.lock() = Some(Arc::clone(&cached));
        Ok(cached)
    }

    /// The blocking twin of [`Self::fetch`], for threads outside a runtime.
    /// Bounded by the `screencapturekit` crate's own completion timeout.
    fn fetch_blocking(&self) -> Result<Arc<Cached>, CaptureError> {
        let _ = sys::main_display();
        let sc = SCShareableContent::create()
            .with_on_screen_windows_only(false)
            .with_exclude_desktop_windows(false)
            .get()
            .map_err(|e| sc_error(&e))?;
        let cached = Arc::new(Cached::from_content(&sc));
        *self.cache.lock() = Some(Arc::clone(&cached));
        Ok(cached)
    }

    /// The cache if it can serve `target`, a fresh fetch otherwise.
    async fn objects_for(&self, target: &Target, fresh: bool) -> Result<Arc<Cached>, CaptureError> {
        if !fresh {
            let cached = self.cache.lock().clone();
            if let Some(c) = cached {
                let usable = match *target {
                    Target::Window { window } => c.window(window).is_some(),
                    Target::Display { display } | Target::Region { display, .. } => {
                        // A display capture must exclude our own windows. If
                        // the cache predates our first window it has no
                        // handle on this process to exclude.
                        c.display(display).is_some()
                            && (c.own_app.is_some() || !Self::own_windows_on_screen())
                    }
                };
                if usable {
                    return Ok(c);
                }
            }
        }
        self.fetch().await
    }

    fn own_windows_on_screen() -> bool {
        let pid = own_pid();
        sys::on_screen_windows().iter().any(|w| w.pid == pid)
    }

    fn display_name(&self, info: &DisplayInfo) -> String {
        let mut names = self.names.lock();
        if !names.contains_key(&info.id) {
            names.extend(sys::screen_names());
        }
        names.get(&info.id).cloned().unwrap_or_else(|| {
            if info.builtin {
                "Built-in Display".to_owned()
            } else {
                format!("Display {}", info.id)
            }
        })
    }

    /// The screenshot configuration for `shot`. Builds an object only; does
    /// not touch the screen.
    fn configure(shot: &Shot) -> Result<SCStreamConfiguration, CaptureError> {
        let mut config = SCStreamConfiguration::new()
            .with_width(shot.width_px)
            .with_height(shot.height_px)
            .with_pixel_format(PixelFormat::BGRA)
            .with_shows_cursor(shot.cursor)
            .with_scales_to_fit(false);
        if let Some(rect) = shot.source_rect {
            config.set_source_rect(rect);
        }
        let name = match shot.color {
            ColorSpace::Srgb => "kCGColorSpaceSRGB",
            ColorSpace::DisplayP3 => "kCGColorSpaceDisplayP3",
        };
        config
            .set_color_space_name(name)
            .map_err(|e| CaptureError::Backend(e.to_string()))?;
        config
            .set_capture_resolution_type(SCCaptureResolutionType::Best)
            .map_err(|e| CaptureError::Backend(e.to_string()))?;
        if let Some(shadow) = shot.shadow {
            config
                .set_ignores_shadows_single_window(!shadow)
                .map_err(|e| CaptureError::Backend(e.to_string()))?;
            config
                .set_should_be_opaque(false)
                .map_err(|e| CaptureError::Backend(e.to_string()))?;
        }
        Ok(config)
    }

    /// Runs one ScreenCaptureKit screenshot and wraps the resulting surface.
    async fn shoot(filter: &SCContentFilter, shot: &Shot) -> Result<Surface, CaptureError> {
        let config = Self::configure(shot)?;
        let fut = AsyncSCScreenshotManager::capture_sample_buffer(filter, &config);
        let sample = tokio::time::timeout(CALL_TIMEOUT, fut)
            .await
            .map_err(|_| CaptureError::Timeout("screenshot"))?
            .map_err(|e| sc_error(&e))?;
        let surface = sample
            .pixel_buffer()
            .and_then(|pb| pb.io_surface())
            .ok_or_else(|| CaptureError::Backend("screenshot has no IOSurface".into()))?;
        // A display is opaque by definition, a window is not.
        Surface::new(surface, shot.shadow.is_none())
    }

    /// A filter for `display` that leaves this process's windows out.
    fn display_filter(cached: &Cached, display: u32) -> Result<SCContentFilter, CaptureError> {
        let sc_display = cached
            .display(display)
            .ok_or(CaptureError::DisplayNotFound(display))?;
        let builder = SCContentFilter::create().with_display(sc_display);
        let builder = match &cached.own_app {
            Some(app) => builder.with_excluding_applications(&[app], &[]),
            None => builder.with_excluding_windows(&[]),
        };
        builder
            .build()
            .map_err(|e| CaptureError::Backend(e.to_string()))
    }

    async fn display_shot(
        cached: &Cached,
        display: u32,
        region: Option<&Rect>,
        opts: &StillOptions,
    ) -> Result<(Surface, f64), CaptureError> {
        // Geometry is read live, not from the cache: a mode change between
        // the fetch and now must not produce a scaled image.
        let info = sys::display_info(display).ok_or(CaptureError::DisplayNotFound(display))?;
        let full = PixelRect {
            x: 0,
            y: 0,
            w: points_to_pixels(info.frame.w, info.scale),
            h: points_to_pixels(info.frame.h, info.scale),
        };
        let px = match region {
            None => full,
            Some(rect) => snap_to_pixels(rect, info.scale, full.w, full.h)
                .ok_or(CaptureError::InvalidRegion)?,
        };
        let source_rect = region.map(|_| {
            CGRect::new(
                f64::from(px.x) / info.scale,
                f64::from(px.y) / info.scale,
                f64::from(px.w) / info.scale,
                f64::from(px.h) / info.scale,
            )
        });
        let filter = Self::display_filter(cached, display)?;
        let shot = Shot::display(px.w, px.h, source_rect, opts);
        Ok((Self::shoot(&filter, &shot).await?, info.scale))
    }

    async fn window_shot(
        cached: &Cached,
        window: u32,
        opts: &StillOptions,
    ) -> Result<(Surface, f64, Source), CaptureError> {
        let sc_window = cached
            .window(window)
            .ok_or(CaptureError::WindowNotFound(window))?;
        let app = sc_window.owning_application();
        if app.as_ref().is_some_and(|a| a.process_id() == own_pid()) {
            return Err(CaptureError::OwnWindow(window));
        }
        let filter = SCContentFilter::create()
            .with_window(sc_window)
            .build()
            .map_err(|e| CaptureError::Backend(e.to_string()))?;
        // The filter reports the window's frame and the scale of the display
        // it is on, live.
        let rect = filter.content_rect();
        let scale = f64::from(filter.point_pixel_scale());
        if rect.size.width <= 0.0 || rect.size.height <= 0.0 || scale <= 0.0 {
            return Err(CaptureError::WindowNotFound(window));
        }
        let frame_w = points_to_pixels(rect.size.width, scale);
        let frame_h = points_to_pixels(rect.size.height, scale);
        let surface = if opts.shadow {
            // ScreenCaptureKit does not say how far a shadow reaches. Given
            // an output of the frame's size it shrinks window and shadow to
            // fit; given a larger one it draws the window at native size at
            // the top-left, shadow included, and leaves the rest transparent
            // (measured, see the package notes). So: capture with room to
            // spare, then cut the transparent remainder off.
            let margin = points_to_pixels(SHADOW_ALLOWANCE_PT, scale);
            let shot = Shot::window(
                frame_w.saturating_add(margin),
                frame_h.saturating_add(margin),
                true,
                opts,
            );
            let roomy = Self::shoot(&filter, &shot).await?;
            match roomy.alpha_bounds()? {
                Some(bounds) => roomy.crop(bounds)?,
                // A fully transparent window: nothing to trim to.
                None => roomy.crop(PixelRect {
                    x: 0,
                    y: 0,
                    w: frame_w,
                    h: frame_h,
                })?,
            }
        } else {
            let shot = Shot::window(frame_w, frame_h, false, opts);
            Self::shoot(&filter, &shot).await?
        };
        let displays: Vec<DisplayInfo> = sys::displays()
            .into_iter()
            .filter_map(sys::display_info)
            .collect();
        let source = Source {
            kind: SourceKind::Window,
            app: app.map(|a| a.application_name()).filter(|s| !s.is_empty()),
            window_title: sc_window.title().filter(|s| !s.is_empty()),
            display: Some(display_of(&to_rect(&sc_window.frame()), &displays)),
        };
        Ok((surface, scale, source))
    }

    async fn still_once(
        &self,
        target: &Target,
        opts: &StillOptions,
        fresh: bool,
    ) -> Result<Still, CaptureError> {
        if sys::displays_asleep() {
            return Err(CaptureError::DisplaysAsleep);
        }
        let cached = self.objects_for(target, fresh).await?;
        let (surface, scale, source) = match *target {
            Target::Display { display } => {
                let (s, scale) = Self::display_shot(&cached, display, None, opts).await?;
                let source = Source {
                    kind: SourceKind::Display,
                    app: None,
                    window_title: None,
                    display: Some(display),
                };
                (s, scale, source)
            }
            Target::Region { display, rect } => {
                let (s, scale) = Self::display_shot(&cached, display, Some(&rect), opts).await?;
                let source = Source {
                    kind: SourceKind::Region,
                    app: None,
                    window_title: None,
                    display: Some(display),
                };
                (s, scale, source)
            }
            Target::Window { window } => Self::window_shot(&cached, window, opts).await?,
        };
        Ok(Still {
            width_px: surface.width_px(),
            height_px: surface.height_px(),
            surface,
            scale,
            color_space: opts.color,
            source,
        })
    }
}

impl MacBackend {
    /// Whether `cached` can build a stream filter for `target`.
    ///
    /// Stricter than for stills: a stream lasts, so a display filter must
    /// exclude this process if it has *any* window, shown or not (a panel
    /// shown mid-recording must stay out of it).
    fn usable_for_stream(c: &Cached, target: &Target) -> bool {
        match *target {
            Target::Window { window } => c.window(window).is_some(),
            Target::Display { display } | Target::Region { display, .. } => {
                c.display(display).is_some() && (c.own_app.is_some() || !sys::own_windows_exist())
            }
        }
    }

    /// The content filter and geometry of a stream of `target`; see
    /// [`crate::stream_filter`].
    ///
    /// # Errors
    /// As [`crate::stream_filter`].
    pub async fn stream_filter(&self, target: &Target) -> Result<StreamFilter, CaptureError> {
        if sys::displays_asleep() {
            return Err(CaptureError::DisplaysAsleep);
        }
        let cached = self.cache.lock().clone();
        let cached = match cached {
            Some(c) if Self::usable_for_stream(&c, target) => c,
            _ => self.fetch().await?,
        };
        match Self::build_stream_filter(&cached, target) {
            Err(e) if worth_retrying(&e) => {
                let fresh = self.fetch().await?;
                Self::build_stream_filter(&fresh, target)
            }
            other => other,
        }
    }

    /// [`Self::stream_filter`] for a thread outside a runtime; always
    /// fetches shareable content (about 55 ms).
    ///
    /// # Errors
    /// As [`crate::stream_filter`].
    pub fn stream_filter_blocking(&self, target: &Target) -> Result<StreamFilter, CaptureError> {
        if sys::displays_asleep() {
            return Err(CaptureError::DisplaysAsleep);
        }
        let cached = self.fetch_blocking()?;
        Self::build_stream_filter(&cached, target)
    }

    /// A content filter for a whole `display`, for the live lens stream,
    /// without a runtime: from the cache when it can serve, else fetched
    /// (about 55 ms). With `exclude_own` this process's windows are left out
    /// (all of them, including ones opened later), as for a display still.
    pub(crate) fn live_display_filter(
        &self,
        display: u32,
        exclude_own: bool,
    ) -> Result<(SCContentFilter, DisplayInfo), CaptureError> {
        if sys::displays_asleep() {
            return Err(CaptureError::DisplaysAsleep);
        }
        let target = Target::Display { display };
        let cached = self.cache.lock().clone();
        let cached = match cached {
            Some(c) if Self::usable_for_stream(&c, &target) => c,
            _ => self.fetch_blocking()?,
        };
        let info = sys::display_info(display).ok_or(CaptureError::DisplayNotFound(display))?;
        let filter = if exclude_own {
            Self::display_filter(&cached, display)?
        } else {
            let sc_display = cached
                .display(display)
                .ok_or(CaptureError::DisplayNotFound(display))?;
            SCContentFilter::create()
                .with_display(sc_display)
                .with_excluding_windows(&[])
                .build()
                .map_err(|e| CaptureError::Backend(e.to_string()))?
        };
        Ok((filter, info))
    }

    fn build_stream_filter(cached: &Cached, target: &Target) -> Result<StreamFilter, CaptureError> {
        match *target {
            Target::Display { display } | Target::Region { display, .. } => {
                let info =
                    sys::display_info(display).ok_or(CaptureError::DisplayNotFound(display))?;
                let full = PixelRect {
                    x: 0,
                    y: 0,
                    w: points_to_pixels(info.frame.w, info.scale),
                    h: points_to_pixels(info.frame.h, info.scale),
                };
                let (px, source_rect, kind) = match target {
                    Target::Region { rect, .. } => {
                        let px = snap_to_pixels(rect, info.scale, full.w, full.h)
                            .ok_or(CaptureError::InvalidRegion)?;
                        let snapped = Rect::new(
                            f64::from(px.x) / info.scale,
                            f64::from(px.y) / info.scale,
                            f64::from(px.w) / info.scale,
                            f64::from(px.h) / info.scale,
                        );
                        (px, Some(snapped), SourceKind::Region)
                    }
                    _ => (full, None, SourceKind::Display),
                };
                let filter = Self::display_filter(cached, display)?;
                let screen_rect = source_rect.map_or(info.frame, |r| {
                    Rect::new(info.frame.x + r.x, info.frame.y + r.y, r.w, r.h)
                });
                Ok(StreamFilter {
                    filter,
                    target: *target,
                    source_rect,
                    width_px: px.w,
                    height_px: px.h,
                    scale: info.scale,
                    screen_rect,
                    display,
                    window: None,
                    excludes_own_app: cached.own_app.is_some(),
                    source: Source {
                        kind,
                        app: None,
                        window_title: None,
                        display: Some(display),
                    },
                })
            }
            Target::Window { window } => {
                let sc_window = cached
                    .window(window)
                    .ok_or(CaptureError::WindowNotFound(window))?;
                let app = sc_window.owning_application();
                if app.as_ref().is_some_and(|a| a.process_id() == own_pid()) {
                    return Err(CaptureError::OwnWindow(window));
                }
                let filter = SCContentFilter::create()
                    .with_window(sc_window)
                    .build()
                    .map_err(|e| CaptureError::Backend(e.to_string()))?;
                let rect = filter.content_rect();
                let scale = f64::from(filter.point_pixel_scale());
                if rect.size.width <= 0.0 || rect.size.height <= 0.0 || scale <= 0.0 {
                    return Err(CaptureError::WindowNotFound(window));
                }
                let displays: Vec<DisplayInfo> = sys::displays()
                    .into_iter()
                    .filter_map(sys::display_info)
                    .collect();
                let frame = to_rect(&sc_window.frame());
                let display = display_of(&frame, &displays);
                Ok(StreamFilter {
                    filter,
                    target: *target,
                    source_rect: None,
                    width_px: points_to_pixels(rect.size.width, scale),
                    height_px: points_to_pixels(rect.size.height, scale),
                    scale,
                    screen_rect: frame,
                    display,
                    window: Some(window),
                    // A single-window filter shows that window and nothing
                    // else, so nothing of ours can appear in it.
                    excludes_own_app: true,
                    source: Source {
                        kind: SourceKind::Window,
                        app: app.map(|a| a.application_name()).filter(|s| !s.is_empty()),
                        window_title: sc_window.title().filter(|s| !s.is_empty()),
                        display: Some(display),
                    },
                })
            }
        }
    }
}

/// Whether a second attempt with freshly fetched objects can help.
fn worth_retrying(e: &CaptureError) -> bool {
    matches!(e, CaptureError::Timeout(_) | CaptureError::Backend(_))
}

impl CaptureBackend for MacBackend {
    fn permission_status(&self) -> Permission {
        if sys::preflight_screen_capture() {
            Permission::Granted
        } else if self.refused.load(Ordering::Relaxed) {
            Permission::Denied
        } else {
            Permission::Unknown
        }
    }

    fn request_permission(&self) -> Permission {
        if sys::request_screen_capture() {
            Permission::Granted
        } else {
            self.refused.store(true, Ordering::Relaxed);
            Permission::Denied
        }
    }

    async fn content(&self) -> Result<Content, CaptureError> {
        let cached = self.fetch().await?;
        let main = sys::main_display();
        let infos: Vec<DisplayInfo> = sys::displays()
            .into_iter()
            .filter_map(sys::display_info)
            .collect();
        let mut displays: Vec<Display> = infos
            .iter()
            .map(|d| Display {
                id: d.id,
                name: self.display_name(d),
                frame: d.frame,
                scale: d.scale,
                main: d.id == main,
            })
            .collect();
        displays.sort_by_key(|d| !d.main);

        // The WindowServer's list gives the order (front to back) and says
        // what is really on screen in the current Space; ScreenCaptureKit
        // gives titles and applications.
        let pid = own_pid();
        let mut windows = Vec::new();
        for cg in sys::on_screen_windows() {
            if cg.layer != 0 || cg.pid == pid || cg.alpha <= 0.0 {
                continue;
            }
            let Some(sc) = cached.window(cg.id) else {
                continue;
            };
            let frame = to_rect(&sc.frame());
            let app = sc.owning_application();
            windows.push(Window {
                id: cg.id,
                title: sc.title().unwrap_or_default(),
                app: app
                    .as_ref()
                    .map(SCRunningApplication::application_name)
                    .unwrap_or_default(),
                bundle_id: app
                    .as_ref()
                    .map(SCRunningApplication::bundle_identifier)
                    .unwrap_or_default(),
                pid: cg.pid,
                frame,
                layer: cg.layer,
                z: u32::try_from(windows.len()).unwrap_or(u32::MAX),
                display: display_of(&frame, &infos),
            });
        }
        Ok(Content { displays, windows })
    }

    async fn still(&self, target: &Target, opts: &StillOptions) -> Result<Still, CaptureError> {
        match self.still_once(target, opts, false).await {
            Err(e) if worth_retrying(&e) => self.still_once(target, opts, true).await,
            other => other,
        }
    }

    async fn snapshot(&self, display: u32) -> Result<Surface, CaptureError> {
        let target = Target::Display { display };
        let still = self.still(&target, &StillOptions::default()).await?;
        Ok(still.surface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind of shot a still can take: whole display, region (also what
    /// the last region resolves to), window with and without its shadow.
    fn shots(opts: &StillOptions) -> Vec<(&'static str, Shot)> {
        vec![
            ("display", Shot::display(200, 100, None, opts)),
            (
                "region",
                Shot::display(40, 30, Some(CGRect::new(10.0, 10.0, 20.0, 15.0)), opts),
            ),
            ("window + shadow", Shot::window(240, 140, true, opts)),
            ("window", Shot::window(200, 100, false, opts)),
        ]
    }

    // Builds configurations only; nothing is captured.
    #[test]
    fn every_kind_of_still_takes_the_pointer_switch() {
        for cursor in [false, true] {
            let opts = StillOptions {
                cursor,
                ..StillOptions::default()
            };
            for (kind, shot) in shots(&opts) {
                let config = MacBackend::configure(&shot).unwrap();
                assert_eq!(config.shows_cursor(), cursor, "{kind}, cursor {cursor}");
            }
        }
    }

    #[test]
    fn stills_leave_the_pointer_out_by_default() {
        assert!(!StillOptions::default().cursor);
        for (kind, shot) in shots(&StillOptions::default()) {
            let config = MacBackend::configure(&shot).unwrap();
            assert!(!config.shows_cursor(), "{kind}");
        }
    }
}
