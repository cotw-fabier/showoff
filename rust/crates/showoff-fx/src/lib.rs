//! Screencast effects: input track in, keyframes out (spec 2.4, 5.3; wave
//! 20261130221546 decisions 5 to 7).
//!
//! Pure Rust, no engine. Everything here is computed from a recording's
//! input track ([`showoff_input::Track`]) and its capture [`Geometry`]:
//!
//! - [`geometry`]: where the video sits on the screen over time, so global
//!   points map to video pixels (window recordings follow the window).
//! - [`cursor`]: the cursor as position keyframes (hotspot, video pixels),
//!   the cursor images, and which image shows when (image changes, idle
//!   hiding, leaving the frame). Smoothing never moves a click: at every
//!   button down and up the path passes exactly through the recorded point.
//! - [`clicks`]: button presses, for click rings and sounds.
//! - [`keystrokes`]: typed text and shortcuts, for keystroke display (only
//!   when keys were recorded; keycodes are never logged).
//! - [`auto_zoom`]: camera keyframes that zoom in on clicks, follow the
//!   cursor while zoomed, and zoom out again.
//!
//! **Times** are microseconds of the recording's source time (the video
//! file's own time), named `…_us`, as in the video document. Events are
//! moved [`FRAME_LATENCY_US`] later than they happened, because a frame
//! that shows a cursor move is stamped about 12 ms after the event (spec
//! 5.3): the drawn cursor then sits on the recorded pixels.
//!
//! **Positions** are video pixels of the primary recording, origin top-left.

mod arrow;
mod clicks;
mod cursor;
mod geometry;
mod keys;
mod smooth;
mod time;
mod zoom;

use serde::{Deserialize, Serialize};

pub use arrow::fallback_arrow;
pub use clicks::clicks;
pub use cursor::cursor;
pub use geometry::{Geometry, GeometryFrame, GeometrySource, geometry};
pub use keys::{key_label, keystrokes};
pub use showoff_input::Track;
pub use zoom::{auto_zoom, camera_at};

/// How far a frame trails the event it shows (spec 5.3, measured 6 to 22 ms,
/// median 11 to 12 ms in M0). Every event time is moved this much later.
pub const FRAME_LATENCY_US: i64 = 12_000;

/// A rectangle in global display points (top-left origin, y down).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RectPt {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// A rectangle in video pixels (top-left origin, y down); the document's
/// `Rect`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RectPx {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

impl RectPx {
    /// The whole frame of a video of this size.
    #[must_use]
    pub fn frame(video_px: (u32, u32)) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: f64::from(video_px.0),
            h: f64::from(video_px.1),
        }
    }

    /// Whether the point is inside (edges included).
    #[must_use]
    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }

    /// The centre.
    #[must_use]
    pub fn center(&self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }
}

/// How a value moves from a key to the **next** one (the document's
/// `ease`: the key's outgoing ease, `-3`'s rule).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// Straight line.
    Linear,
    /// Keeps this key's value until the next key, then jumps.
    Hold,
    /// Starts slowly.
    EaseIn,
    /// Ends slowly.
    EaseOut,
    /// Starts and ends slowly (the default).
    #[default]
    EaseInOut,
}

impl Ease {
    /// The eased fraction for a linear fraction `u` in 0..=1.
    #[must_use]
    pub fn apply(self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        match self {
            Self::Linear => u,
            Self::Hold => {
                if u >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Self::EaseIn => u * u * u,
            Self::EaseOut => 1.0 - (1.0 - u).powi(3),
            Self::EaseInOut => {
                if u < 0.5 {
                    4.0 * u * u * u
                } else {
                    1.0 - (-2.0 * u + 2.0).powi(3) / 2.0
                }
            }
        }
    }
}

/// A keyframe, linearly interpolated with its neighbours.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key<T> {
    /// Source time.
    pub t_us: i64,
    /// The value from this time.
    pub value: T,
}

/// The document's cursor settings (decision 6). Only `show`, `size`,
/// `smoothing` and `hide_idle_ms` change what [`cursor`] returns; the rest
/// are for the renderer.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CursorSettings {
    /// Draw the cursor at all.
    pub show: bool,
    /// Size relative to the recorded cursor, 0.5 to 3.
    pub size: f32,
    /// 0 (the recorded path) to 1 (heaviest).
    pub smoothing: f32,
    /// Hide the cursor after it has not moved for this long.
    pub hide_idle_ms: Option<u32>,
    /// Draw click rings.
    pub click_rings: bool,
    /// Play click sounds.
    pub click_sound: bool,
    /// Show keystrokes.
    pub keystrokes: bool,
}

impl Default for CursorSettings {
    fn default() -> Self {
        Self {
            show: true,
            size: 1.0,
            smoothing: 0.5,
            hide_idle_ms: None,
            click_rings: true,
            click_sound: false,
            keystrokes: false,
        }
    }
}

/// One cursor image, in the order of first use; [`CursorLayer::image`]
/// names it by `id` (its index in [`CursorLayer::images`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CursorImage {
    /// Index in [`CursorLayer::images`].
    pub id: u32,
    /// The image's fingerprint in the input track (0 for the stand-in
    /// arrow).
    pub source_id: u64,
    /// The image as PNG, as recorded (it may hold more pixels than points).
    #[serde(skip)]
    pub png: Vec<u8>,
    /// PNG width in pixels.
    pub width_px: u32,
    /// PNG height in pixels.
    pub height_px: u32,
    /// The hotspot in PNG pixels from the image's top-left corner: the
    /// point that sits on [`CursorLayer::position`] (the engine's anchor).
    pub hotspot_px: (f64, f64),
    /// Video pixels per PNG pixel, with the cursor size setting applied:
    /// the clip's scale.
    pub scale: f64,
}

/// The cursor, ready to lower to engine clips (decision 6): one clip per
/// image, all sharing `position`, with hold opacity switching between them
/// as `image` says.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CursorLayer {
    /// Distinct images, in order of first use.
    pub images: Vec<CursorImage>,
    /// Where the hotspot is, in video pixels; linear between keys, held
    /// before the first and after the last.
    pub position: Vec<Key<(f64, f64)>>,
    /// Which image shows from each time on (`None`: hidden). Sorted, no two
    /// neighbours equal, the first at time 0.
    pub image: Vec<(i64, Option<u32>)>,
    /// The size setting that is folded into each image's `scale`.
    pub size: f32,
}

impl CursorLayer {
    /// The hotspot at `t_us` (linear between keys, held outside them);
    /// `None` without any key.
    #[must_use]
    pub fn position_at(&self, t_us: i64) -> Option<(f64, f64)> {
        let keys = &self.position;
        let first = keys.first()?;
        if t_us <= first.t_us {
            return Some(first.value);
        }
        let i = keys.partition_point(|k| k.t_us <= t_us);
        let a = keys[i - 1];
        let Some(b) = keys.get(i) else {
            return Some(a.value);
        };
        let u = (t_us - a.t_us) as f64 / (b.t_us - a.t_us) as f64;
        Some((
            a.value.0 + (b.value.0 - a.value.0) * u,
            a.value.1 + (b.value.1 - a.value.1) * u,
        ))
    }

    /// The image showing at `t_us`.
    #[must_use]
    pub fn image_at(&self, t_us: i64) -> Option<u32> {
        let i = self.image.partition_point(|(t, _)| *t <= t_us);
        if i == 0 {
            return None;
        }
        self.image[i - 1].1
    }
}

/// A button press.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Click {
    /// When the button went down (source time, latency applied).
    pub t_us: i64,
    /// When it went up; `None` if the recording ended first.
    pub end_us: Option<i64>,
    /// Where, in video pixels: exactly where the cursor path is at `t_us`.
    pub x: f64,
    /// Vertical position.
    pub y: f64,
    /// 0 left, 1 right, 2 and up other buttons.
    pub button: u8,
    /// Click count (2 for the second click of a double click).
    pub clicks: u8,
}

/// Text shown for a run of keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keystroke {
    /// When the first key went down.
    pub t_us: i64,
    /// When the text should go away (held a moment after the last key,
    /// never past the next keystroke's start).
    pub end_us: i64,
    /// What to show: typed text (`"Hello⏎"`) or a shortcut (`"⇧⌘S"`,
    /// `"⌘Z ×3"`).
    pub text: String,
}

/// Auto zoom options (the `auto_zoom` command's `options`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZoomOptions {
    /// Never zoom in further than this (2 = half the base width).
    pub max_scale: f64,
    /// Stay zoomed this long after the last click of a group.
    pub hold_ms: u32,
    /// Two groups closer than this (from one zoom-out's end to the next
    /// zoom-in's start) become one: the camera pans instead of zooming out
    /// and in again.
    pub min_gap_ms: u32,
}

impl Default for ZoomOptions {
    fn default() -> Self {
        Self {
            max_scale: 2.0,
            hold_ms: 1500,
            min_gap_ms: 1000,
        }
    }
}

/// A camera keyframe (the document's `camera.keys` entry).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CameraKey {
    /// Source time.
    pub t_us: i64,
    /// The view, in source pixels, with the base's aspect.
    pub rect: RectPx,
    /// How the view moves from this key to the next.
    pub ease: Ease,
    /// Generated by auto zoom (regenerating replaces only these).
    pub auto: bool,
}

/// Everything the renderer draws from the input track.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layers {
    /// The cursor.
    pub cursor: CursorLayer,
    /// Button presses (click rings, click sounds, auto zoom).
    pub clicks: Vec<Click>,
    /// Keystroke display; empty unless keys were recorded.
    pub keystrokes: Vec<Keystroke>,
}

/// [`cursor`], [`clicks`] and [`keystrokes`] in one call.
#[must_use]
pub fn layers(track: &Track, geometry: &Geometry, settings: &CursorSettings) -> Layers {
    Layers {
        cursor: cursor(track, geometry, settings),
        clicks: clicks(track, geometry),
        keystrokes: keystrokes(track),
    }
}
