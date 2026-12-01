//! What the engine draws from the input track: the cursor, click rings and
//! keystrokes. The core fills these from `showoff-fx` (this crate does not
//! depend on it; the shapes follow its interface). All times are the
//! primary recording's source time in microseconds, all positions video
//! pixels of the primary recording.

use std::sync::Arc;

/// Everything drawn from the input track. `Default` is nothing: a recording
/// without an input track, or with cursor effects unavailable.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FxLayers {
    /// The cursor, when it is shown.
    pub cursor: Option<CursorTrack>,
    /// Clicks to draw a ring at (only when click rings are on).
    pub clicks: Vec<ClickMark>,
    /// Keystroke captions (only when keystrokes are on and were recorded).
    pub keystrokes: Vec<KeyCaption>,
}

/// The cursor as images and a path.
#[derive(Debug, Clone, PartialEq)]
pub struct CursorTrack {
    /// Every image the cursor takes.
    pub images: Vec<CursorImage>,
    /// Where the hotspot is: `(t_us, x, y)`, sorted by time, straight lines
    /// between points (smoothing is already in the points).
    pub position: Vec<(i64, f64, f64)>,
    /// Which image shows from a time on (held until the next entry); `None`
    /// hides the cursor. Sorted by time. Before the first entry the cursor
    /// is hidden.
    pub image: Vec<(i64, Option<u32>)>,
    /// Size factor (the cursor setting, 0.5 to 3).
    pub scale: f32,
}

/// One cursor image.
#[derive(Debug, Clone, PartialEq)]
pub struct CursorImage {
    /// Id used by [`CursorTrack::image`].
    pub id: u32,
    /// The image, PNG with alpha.
    pub png: Arc<Vec<u8>>,
    /// The hotspot in the PNG's own pixels.
    pub hotspot_px: (f64, f64),
    /// The size the image covers in video pixels at scale 1.
    pub size_px: (f64, f64),
}

/// A click to draw a ring at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClickMark {
    /// When the button went down.
    pub t_us: i64,
    /// Where, video pixels.
    pub x: f64,
    /// Where, video pixels.
    pub y: f64,
}

/// A keystroke caption, shown from `t_us` until `end_us`.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyCaption {
    /// First shown.
    pub t_us: i64,
    /// Last shown (exclusive).
    pub end_us: i64,
    /// What it says (for example `⌘S`).
    pub text: String,
}
