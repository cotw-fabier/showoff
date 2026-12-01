//! The annotation objects: one struct per kind, geometry in base-image
//! pixels, style with defaults.
//!
//! On a still every object is static. On video an object also has an in
//! point, an out point and keyframed props (spec 2.4), optional fields on
//! [`Object`] that stills ignore.

use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::geom::{Point, Rect};
use crate::measure::{EstimatedText, TextMeasure};
use crate::timing::{Key, Transform, evaluate};
use std::collections::BTreeMap;

/// Identifies an object inside one [`Document`](crate::Document). Allocated
/// by the document, never reused within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectId(pub u64);

/// Outline colour and width.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stroke {
    /// Line colour.
    pub color: Color,
    /// Line width in base-image pixels.
    pub width: f64,
}

impl Default for Stroke {
    fn default() -> Self {
        Self {
            color: Color::RED,
            width: 6.0,
        }
    }
}

/// The head drawn at an end of an arrow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowHead {
    /// No head: the arrow is a line.
    None,
    /// A filled triangle.
    #[default]
    Triangle,
    /// Two strokes forming a V.
    Open,
}

/// The outline of a spotlight region.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionShape {
    /// A rectangle, with the object's corner radius.
    #[default]
    Rectangle,
    /// The ellipse inscribed in the rectangle.
    Ellipse,
}

impl ArrowHead {
    fn no_head() -> Self {
        ArrowHead::None
    }

    fn is_none(&self) -> bool {
        *self == ArrowHead::None
    }
}

fn one() -> f64 {
    1.0
}

/// A straight arrow from `from` to `to`, with a head at `to` and, for a
/// double-headed arrow, another at `from`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Arrow {
    /// Tail end.
    pub from: Point,
    /// Head end (the tip).
    pub to: Point,
    /// Colour and shaft width.
    #[serde(default)]
    pub stroke: Stroke,
    /// Head style at `to`.
    #[serde(default)]
    pub head: ArrowHead,
    /// Head style at `from`. Left out of the JSON when there is none, which
    /// is the default; set it for a double-headed arrow.
    #[serde(
        default = "ArrowHead::no_head",
        skip_serializing_if = "ArrowHead::is_none"
    )]
    pub tail: ArrowHead,
    /// Opacity, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

/// A straight line with round ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// One end.
    pub from: Point,
    /// The other end.
    pub to: Point,
    /// Colour and width.
    #[serde(default)]
    pub stroke: Stroke,
    /// Opacity, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

/// A rectangle outline, optionally filled and rounded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rectangle {
    /// The rectangle; the stroke is centred on its edge.
    pub rect: Rect,
    /// Outline. A width of zero draws no outline.
    #[serde(default)]
    pub stroke: Stroke,
    /// Fill colour, or none.
    #[serde(default)]
    pub fill: Option<Color>,
    /// Corner radius in pixels.
    #[serde(default)]
    pub corner_radius: f64,
    /// Opacity, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

/// The ellipse inscribed in `rect`, outlined and optionally filled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ellipse {
    /// Bounding rectangle of the ellipse; the stroke is centred on its edge.
    pub rect: Rect,
    /// Outline. A width of zero draws no outline.
    #[serde(default)]
    pub stroke: Stroke,
    /// Fill colour, or none.
    #[serde(default)]
    pub fill: Option<Color>,
    /// Opacity, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

/// A freehand stroke through `points`, with round joins and ends.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Freehand {
    /// The pen positions, in drawing order.
    pub points: Vec<Point>,
    /// Colour and width.
    #[serde(default)]
    pub stroke: Stroke,
    /// Opacity, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

fn default_font_size() -> f64 {
    32.0
}

/// A block of text. `origin` is the top-left corner of the first line's box.
/// Lines break at `\n` and, when `width` is set, between words so that the
/// block is no wider than it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Text {
    /// Top-left corner of the text block.
    pub origin: Point,
    /// The text; `\n` starts a new line.
    pub text: String,
    /// Width of the box the text wraps in, in base-image pixels, or `None`
    /// (left out of the JSON) for lines that break at `\n` only. A word
    /// wider than the box is not broken.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Font size in base-image pixels.
    #[serde(default = "default_font_size")]
    pub font_size: f64,
    /// Text colour.
    #[serde(default = "Text::default_color")]
    pub color: Color,
    /// A plate drawn behind the text, or none.
    #[serde(default)]
    pub background: Option<Color>,
    /// Opacity, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

impl Text {
    fn default_color() -> Color {
        Color::RED
    }

    /// The width the text wraps at: `width` when it is set and positive.
    pub fn wrap_width(&self) -> Option<f64> {
        self.width.filter(|w| *w > 0.0)
    }
}

fn default_callout_radius() -> f64 {
    10.0
}

/// A speech bubble: a rounded box holding wrapped text, with a tail that
/// points at `tip`. Text that needs more room than `rect` gives makes the
/// bubble *drawn* larger (downwards, and to the right for a word wider than
/// the box); `rect` itself is never changed. See [`Callout::layout`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Callout {
    /// The bubble's box. Text wraps inside it.
    pub rect: Rect,
    /// Where the tail points. No tail is drawn when it lies inside `rect`.
    pub tip: Point,
    /// The text; wraps at the box width, `\n` starts a new line.
    pub text: String,
    /// Font size in base-image pixels.
    #[serde(default = "Callout::default_font_size")]
    pub font_size: f64,
    /// Text colour.
    #[serde(default = "Callout::default_color")]
    pub color: Color,
    /// Bubble fill.
    #[serde(default = "Callout::default_fill")]
    pub fill: Color,
    /// Bubble outline. A width of zero draws no outline.
    #[serde(default = "Callout::default_stroke")]
    pub stroke: Stroke,
    /// Corner radius of the bubble.
    #[serde(default = "default_callout_radius")]
    pub corner_radius: f64,
    /// Opacity, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

/// Where a callout is drawn, once its text has been measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalloutLayout {
    /// The bubble's box as drawn: `rect`, grown to hold the text.
    pub bubble: Rect,
    /// The box the text wraps in (its top-left corner is where the text
    /// starts; its height is the text's), or `None` when there is no text.
    pub text: Option<Rect>,
}

impl Callout {
    /// The bubble and text boxes as drawn. The text wraps at the width of
    /// `rect` less the padding ([`CALLOUT_PADDING`]), but never narrower
    /// than one font size; the bubble is `rect` made tall enough for every
    /// line and wide enough for the widest.
    pub fn layout(&self, measure: &dyn TextMeasure) -> CalloutLayout {
        let rect = self.rect.normalized();
        if rect.is_empty() || self.text.trim().is_empty() || self.font_size <= 0.0 {
            return CalloutLayout {
                bubble: rect,
                text: None,
            };
        }
        let pad = self.font_size * CALLOUT_PADDING;
        let wrap = (rect.w - 2.0 * pad).max(self.font_size);
        let mut extent = measure.measure(&self.text, self.font_size, false, Some(wrap));
        let mut wrap = wrap;
        if extent.width > wrap {
            // A word wider than the box widens the bubble; let the other
            // lines use the room that gives them.
            wrap = extent.width + 0.01;
            extent = measure.measure(&self.text, self.font_size, false, Some(wrap));
        }
        let bubble = Rect::new(
            rect.x,
            rect.y,
            rect.w.max(extent.width.max(wrap) + 2.0 * pad),
            rect.h.max(extent.height + 2.0 * pad),
        );
        CalloutLayout {
            bubble,
            text: Some(Rect::new(rect.x + pad, rect.y + pad, wrap, extent.height)),
        }
    }

    fn default_font_size() -> f64 {
        24.0
    }
    fn default_color() -> Color {
        Color::WHITE
    }
    fn default_fill() -> Color {
        Color::RED
    }
    fn default_stroke() -> Stroke {
        Stroke {
            color: Color::WHITE,
            width: 0.0,
        }
    }
}

fn default_step_radius() -> f64 {
    22.0
}

/// A numbered badge. The number is not stored: it is the badge's position
/// among the document's step badges, see
/// [`Document::step_number`](crate::Document::step_number).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// Centre of the badge.
    pub center: Point,
    /// Radius of the disc.
    #[serde(default = "default_step_radius")]
    pub radius: f64,
    /// Disc colour.
    #[serde(default = "Step::default_fill")]
    pub fill: Color,
    /// Colour of the number and of the ring around the disc.
    #[serde(default = "Step::default_color")]
    pub color: Color,
    /// Opacity, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

impl Step {
    fn default_fill() -> Color {
        Color::RED
    }
    fn default_color() -> Color {
        Color::WHITE
    }
}

/// A highlighter mark: a colour multiplied over a rectangle, so dark text
/// under it stays dark.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Highlight {
    /// The marked area.
    pub rect: Rect,
    /// Marker colour.
    #[serde(default = "Highlight::default_color")]
    pub color: Color,
    /// Strength, 0 to 1.
    #[serde(default = "one")]
    pub opacity: f64,
}

impl Highlight {
    fn default_color() -> Color {
        Color::YELLOW
    }
}

fn default_dim() -> f64 {
    0.6
}

/// A spotlight: the base image outside every spotlight region is dimmed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spotlight {
    /// The area that stays lit.
    pub rect: Rect,
    /// Rectangle or ellipse.
    #[serde(default)]
    pub shape: RegionShape,
    /// Corner radius, for the rectangle shape.
    #[serde(default)]
    pub corner_radius: f64,
    /// How dark the rest becomes, 0 (unchanged) to 1 (black). When a
    /// document has several spotlights the strongest value is used.
    #[serde(default = "default_dim")]
    pub dim: f64,
}

fn default_blur_radius() -> f64 {
    12.0
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// Blurs the base image inside a rectangle (redaction).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Blur {
    /// The blurred area.
    pub rect: Rect,
    /// Blur radius in base-image pixels.
    #[serde(default = "default_blur_radius")]
    pub radius: f64,
    /// Width of the soft edge in base-image pixels, measured inwards from
    /// the rectangle's edge: the blur is at full strength this far inside
    /// and fades to nothing at the edge. 0 (the default, left out of the
    /// JSON) is a hard edge. What lies in the soft edge is only partly
    /// hidden, so a redaction should be drawn that much larger.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub feather: f64,
}

fn default_cell_size() -> f64 {
    12.0
}

/// Pixelates the base image inside a rectangle (redaction).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pixelate {
    /// The pixelated area.
    pub rect: Rect,
    /// Side of one mosaic cell in base-image pixels.
    #[serde(default = "default_cell_size")]
    pub cell_size: f64,
}

fn default_laser_width() -> f64 {
    12.0
}

fn default_trail_ms() -> u32 {
    400
}

/// One pointer sample of a [`Laser`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LaserPoint {
    /// Horizontal position.
    pub x: f64,
    /// Vertical position.
    pub y: f64,
    /// When the pointer was here, in the object's own time: microseconds
    /// after its `in_us` (after 0 when it has none). The sample shows at
    /// source time `in_us + t_us`.
    pub t_us: i64,
}

impl LaserPoint {
    /// A sample at (`x`, `y`) at own time `t_us`.
    pub const fn new(x: f64, y: f64, t_us: i64) -> Self {
        Self { x, y, t_us }
    }

    /// The position.
    pub const fn point(&self) -> Point {
        Point::new(self.x, self.y)
    }
}

/// A laser pointer: a glowing dot at the pointer and a short trail behind
/// it that tapers and fades. What it shows depends on the time: at own time
/// `t` the dot is where the pointer was at `t` (between samples it moves in
/// a straight line; after the last sample it stays there) and the trail is
/// the path of the last `trail_ms`. Before the first sample nothing shows.
/// See [`Laser::frame`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Laser {
    /// Pointer samples, in time order (equal times allowed).
    pub points: Vec<LaserPoint>,
    /// Colour of the dot and the trail.
    #[serde(default = "Laser::default_color")]
    pub color: Color,
    /// Diameter of the dot; the trail starts at
    /// [`LASER_TRAIL_WIDTH`] of it and tapers to nothing.
    #[serde(default = "default_laser_width")]
    pub width: f64,
    /// Length of the trail in milliseconds.
    #[serde(default = "default_trail_ms")]
    pub trail_ms: u32,
}

/// Width of a laser trail at the dot, as a fraction of the dot's diameter.
pub const LASER_TRAIL_WIDTH: f64 = 0.7;
/// Radius of a laser dot's glow, as a multiple of the dot's radius.
pub const LASER_GLOW_RADIUS: f64 = 2.0;
/// Alpha of a laser dot's glow, as a fraction of the colour's.
pub const LASER_GLOW_ALPHA: f64 = 0.3;
/// How many opacity steps a laser trail fades in: the trail is drawn as
/// this many bands at most, each one polygon of one alpha.
pub const LASER_BANDS: usize = 6;

impl Laser {
    fn default_color() -> Color {
        Color::RED
    }

    /// A laser with the default style.
    pub fn new(points: Vec<LaserPoint>) -> Self {
        Self {
            points,
            color: Self::default_color(),
            width: default_laser_width(),
            trail_ms: default_trail_ms(),
        }
    }

    /// Own time of the last sample (0 with none): from then on the
    /// laser only shrinks its trail, and from `end + trail` it is the dot
    /// alone.
    pub fn last_t_us(&self) -> i64 {
        self.points.last().map_or(0, |p| p.t_us)
    }

    /// Own time of the first sample (0 with none).
    pub fn first_t_us(&self) -> i64 {
        self.points.first().map_or(0, |p| p.t_us)
    }

    /// Where the pointer is at own time `t_us`: interpolated between the
    /// samples around it, the last sample after the end, `None` before the
    /// first.
    pub fn position_at(&self, t_us: i64) -> Option<Point> {
        let pts = &self.points;
        let first = pts.first()?;
        if t_us < first.t_us {
            return None;
        }
        // The last sample at or before t.
        let i = pts.partition_point(|p| p.t_us <= t_us).saturating_sub(1);
        let a = pts[i];
        match pts.get(i + 1) {
            Some(b) if b.t_us > a.t_us => {
                let f = (t_us - a.t_us) as f64 / (b.t_us - a.t_us) as f64;
                Some(Point::new(a.x + (b.x - a.x) * f, a.y + (b.y - a.y) * f))
            }
            _ => Some(a.point()),
        }
    }

    /// The picture at own time `t_us`: the trail as bands (polygons in
    /// back-to-front order, each with the fraction of the colour's alpha it
    /// is filled with) and the dot's centre. See [`LaserFrame`].
    pub fn frame(&self, t_us: i64) -> LaserFrame {
        crate::outline::laser_frame(self, t_us)
    }
}

/// What a [`Laser`] shows at one moment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LaserFrame {
    /// The trail, oldest band first: each a closed polygon (non-zero fill)
    /// and the fraction (0 to 1) of the laser colour's alpha it is filled
    /// with. Bands meet edge to edge and never overlap.
    pub bands: Vec<(Vec<Point>, f64)>,
    /// The dot's centre, `None` before the first sample.
    pub head: Option<Point>,
}

/// The window or display a live drawing belongs to. JSON:
/// `{"window": 4711}` or `{"display": 1}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Owner {
    /// A window (CoreGraphics window number): the drawing moves with it.
    Window {
        /// The window number.
        window: u32,
    },
    /// A display (CoreGraphics display id): the drawing stays put.
    Display {
        /// The display id.
        display: u32,
    },
}

/// Marks an object drawn live over the screen (M6). The editor shows it as
/// "drawn live". JSON: `{"owner": {"window": 4711}}`, or `{}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Live {
    /// What it was drawn over, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<Owner>,
}

/// What an object is. Tagged on `kind` in JSON, with the kind's fields beside
/// the tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    /// See [`Arrow`].
    Arrow(Arrow),
    /// See [`Line`].
    Line(Line),
    /// See [`Rectangle`].
    Rectangle(Rectangle),
    /// See [`Ellipse`].
    Ellipse(Ellipse),
    /// See [`Freehand`].
    Freehand(Freehand),
    /// See [`Text`].
    Text(Text),
    /// See [`Callout`].
    Callout(Callout),
    /// See [`Step`].
    Step(Step),
    /// See [`Highlight`].
    Highlight(Highlight),
    /// See [`Spotlight`].
    Spotlight(Spotlight),
    /// See [`Blur`].
    Blur(Blur),
    /// See [`Pixelate`].
    Pixelate(Pixelate),
    /// See [`Laser`].
    Laser(Laser),
}

/// An object in a document: an id, a shape and, on video, its timing.
/// JSON: `{"id": 3, "kind": "arrow", "from": {...}, ...}`, plus
/// `"in_us"`, `"out_us"` and `"keys"` on video when set.
///
/// Stills ignore the timing fields; they are left out of the JSON when
/// absent or empty, so a still's document reads and writes as before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Object {
    /// Unique within the document.
    pub id: ObjectId,
    /// Video: the media the object sits on (its timing is that media's
    /// source time, its geometry that media's pixels), or `None` for the
    /// primary recording. Stills never set it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<String>,
    /// Video: first source microsecond the object shows, or `None` for the
    /// start of the recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_us: Option<i64>,
    /// Video: source microsecond the object stops showing (exclusive), or
    /// `None` for the end of the recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_us: Option<i64>,
    /// Video: keyframes per animated prop (see
    /// [`ANIMATED_PROPS`](crate::ANIMATED_PROPS)), each list sorted by time.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, Vec<Key>>,
    /// Set on objects drawn live over the screen (M6), with the window or
    /// display they belong to. Left out of the JSON when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<Live>,
    /// Kind, geometry and style.
    #[serde(flatten)]
    pub shape: Shape,
}

impl Object {
    /// An object with no timing (always visible, static).
    pub fn new(id: ObjectId, shape: Shape) -> Self {
        Self {
            id,
            media: None,
            in_us: None,
            out_us: None,
            keys: BTreeMap::new(),
            live: None,
            shape,
        }
    }

    /// Whether the object shows at this source time: `in_us <= t < out_us`,
    /// an absent bound being open.
    pub fn visible_at(&self, source_us: i64) -> bool {
        self.in_us.is_none_or(|i| source_us >= i) && self.out_us.is_none_or(|o| source_us < o)
    }

    /// The object's animated state at this source time. Props without keys
    /// keep their rest value.
    pub fn transform_at(&self, source_us: i64) -> Transform {
        let get = |name: &str, rest: f64| {
            self.keys
                .get(name)
                .and_then(|k| evaluate(k, source_us))
                .unwrap_or(rest)
        };
        Transform {
            dx: get("x", 0.0),
            dy: get("y", 0.0),
            scale: get("scale", 1.0),
            rotation: get("rotation", 0.0),
            opacity: get("opacity", 1.0).clamp(0.0, 1.0),
        }
    }

    /// Set the in point, keeping a laser's samples where they are in source
    /// time (its sample times are relative to the in point, so they move
    /// the other way). Every other kind just takes the new in point.
    pub fn set_in_keeping_time(&mut self, in_us: Option<i64>) {
        let old = self.in_us.unwrap_or(0);
        let new = in_us.unwrap_or(0);
        if let Shape::Laser(l) = &mut self.shape {
            let d = old - new;
            if d != 0 {
                l.points.iter_mut().for_each(|p| p.t_us += d);
            }
        }
        self.in_us = in_us;
    }

    /// Whether the object has any timing (in, out or keys).
    pub fn is_timed(&self) -> bool {
        self.in_us.is_some() || self.out_us.is_some() || !self.keys.is_empty()
    }
}

/// Width of one character of the bundled UI font, as a fraction of the font
/// size, averaged over English text. Used only to *estimate* text bounds;
/// the engine measures the real thing when it renders.
pub const TEXT_AVG_ADVANCE: f64 = 0.56;
/// Distance from the top of a line to its baseline, as a fraction of the
/// font size (Inter, the engine's default family).
pub const TEXT_ASCENT: f64 = 0.968_75;
/// Height of one line as a fraction of the font size (Inter).
pub const TEXT_LINE_HEIGHT: f64 = 1.21;
/// Height of capital letters and digits as a fraction of the font size
/// (Inter).
pub const TEXT_CAP_HEIGHT: f64 = 0.727;
/// Padding between a text's background plate and its glyphs, as a fraction
/// of the font size.
pub const TEXT_PLATE_PADDING: f64 = 0.3;
/// Padding between a callout's box and its text, as a fraction of the font
/// size.
pub const CALLOUT_PADDING: f64 = 0.5;

/// Estimated size of `text` at `font_size`: widest line by average advance,
/// line count by line height. Good to within a few percent for Latin text;
/// not a measurement.
pub fn estimate_text_size(text: &str, font_size: f64) -> (f64, f64) {
    let lines = text.split('\n').count().max(1);
    let widest = text
        .split('\n')
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(0);
    (
        widest as f64 * font_size * TEXT_AVG_ADVANCE,
        lines as f64 * font_size * TEXT_LINE_HEIGHT,
    )
}

impl Shape {
    /// The JSON tag of this kind (`"arrow"`, `"step"`, ...).
    pub fn kind(&self) -> &'static str {
        match self {
            Shape::Arrow(_) => "arrow",
            Shape::Line(_) => "line",
            Shape::Rectangle(_) => "rectangle",
            Shape::Ellipse(_) => "ellipse",
            Shape::Freehand(_) => "freehand",
            Shape::Text(_) => "text",
            Shape::Callout(_) => "callout",
            Shape::Step(_) => "step",
            Shape::Highlight(_) => "highlight",
            Shape::Spotlight(_) => "spotlight",
            Shape::Blur(_) => "blur",
            Shape::Pixelate(_) => "pixelate",
            Shape::Laser(_) => "laser",
        }
    }

    /// The area the object can paint, stroke included, with text sizes
    /// estimated ([`EstimatedText`]). For measured bounds use
    /// [`Shape::bounds_with`] with the engine's measurer, or
    /// `showoff_craft::measured_bounds`.
    pub fn bounds(&self) -> Rect {
        self.bounds_with(&EstimatedText)
    }

    /// The area the object can paint, stroke included, with text measured
    /// by `measure`. A text object with no text is one line tall and has no
    /// width.
    pub fn bounds_with(&self, measure: &dyn TextMeasure) -> Rect {
        match self {
            Shape::Arrow(a) => {
                // The head is wider than the shaft.
                let pad = crate::outline::arrow_head_size(a.stroke.width)
                    .1
                    .max(a.stroke.width / 2.0);
                Rect::from_points(a.from, a.to).inflate(pad)
            }
            Shape::Line(l) => Rect::from_points(l.from, l.to).inflate(l.stroke.width / 2.0),
            Shape::Rectangle(r) => r.rect.normalized().inflate(r.stroke.width / 2.0),
            Shape::Ellipse(e) => e.rect.normalized().inflate(e.stroke.width / 2.0),
            Shape::Freehand(f) => Rect::bounding(&f.points)
                .unwrap_or_default()
                .inflate(f.stroke.width / 2.0),
            Shape::Text(t) => {
                let wrap = t.wrap_width();
                let extent = measure.measure(&t.text, t.font_size, false, wrap);
                // Wrapped text owns its whole box, as its plate shows.
                let w = wrap.map_or(extent.width, |w| w.max(extent.width));
                let r = Rect::new(t.origin.x, t.origin.y, w, extent.height);
                if t.background.is_some() {
                    r.inflate(t.font_size * TEXT_PLATE_PADDING)
                } else {
                    r
                }
            }
            Shape::Callout(c) => {
                let r = c.layout(measure).bubble;
                r.union(Rect::new(c.tip.x, c.tip.y, 0.0, 0.0))
                    .inflate(c.stroke.width / 2.0)
            }
            Shape::Step(s) => Rect::new(
                s.center.x - s.radius,
                s.center.y - s.radius,
                2.0 * s.radius,
                2.0 * s.radius,
            )
            .inflate(crate::outline::step_ring_width(s.radius)),
            Shape::Highlight(h) => h.rect.normalized(),
            Shape::Spotlight(s) => s.rect.normalized(),
            Shape::Blur(b) => b.rect.normalized(),
            Shape::Pixelate(p) => p.rect.normalized(),
            Shape::Laser(l) => {
                let pts: Vec<Point> = l.points.iter().map(LaserPoint::point).collect();
                Rect::bounding(&pts)
                    .unwrap_or_default()
                    .inflate(l.width / 2.0 * LASER_GLOW_RADIUS)
            }
        }
    }

    /// Whether a click at `p` selects the object, with `tolerance` pixels of
    /// slack and text sizes estimated. See [`Shape::hit_with`].
    pub fn hit(&self, p: Point, tolerance: f64) -> bool {
        self.hit_with(p, tolerance, &EstimatedText)
    }

    /// Whether a click at `p` selects the object, with `tolerance` pixels of
    /// slack. Lines hit along their stroke, outlines along their edge (and
    /// inside when filled), everything else inside its box; text and
    /// callouts are sized by `measure`.
    pub fn hit_with(&self, p: Point, tolerance: f64, measure: &dyn TextMeasure) -> bool {
        let tol = tolerance.max(0.0);
        match self {
            Shape::Arrow(a) => {
                let (len, half) = crate::outline::arrow_head_size(a.stroke.width);
                let shaft = p.distance_to_segment(a.from, a.to) <= a.stroke.width / 2.0 + tol;
                let near_line = p.distance_to_segment(a.from, a.to) <= half + tol;
                let head = a.head != ArrowHead::None
                    && p.distance(a.to) <= len.max(half) + tol
                    && near_line;
                let tail = a.tail != ArrowHead::None
                    && p.distance(a.from) <= len.max(half) + tol
                    && near_line;
                shaft || head || tail
            }
            Shape::Line(l) => p.distance_to_segment(l.from, l.to) <= l.stroke.width / 2.0 + tol,
            Shape::Rectangle(r) => {
                let rect = r.rect.normalized();
                let half = r.stroke.width / 2.0 + tol;
                let in_outer = rect.inflate(half).contains(p);
                if r.fill.is_some() {
                    return in_outer;
                }
                let inner = rect.inflate(-half);
                in_outer
                    && (inner.is_empty()
                        || !(p.x > inner.x
                            && p.x < inner.right()
                            && p.y > inner.y
                            && p.y < inner.bottom()))
            }
            Shape::Ellipse(e) => {
                let rect = e.rect.normalized();
                let half = e.stroke.width / 2.0 + tol;
                let c = rect.center();
                let level = |rx: f64, ry: f64| -> f64 {
                    if rx <= 0.0 || ry <= 0.0 {
                        return f64::INFINITY;
                    }
                    ((p.x - c.x) / rx).powi(2) + ((p.y - c.y) / ry).powi(2)
                };
                let in_outer = level(rect.w / 2.0 + half, rect.h / 2.0 + half) <= 1.0;
                if e.fill.is_some() {
                    return in_outer;
                }
                in_outer && level(rect.w / 2.0 - half, rect.h / 2.0 - half) >= 1.0
            }
            Shape::Freehand(f) => {
                let reach = f.stroke.width / 2.0 + tol;
                match f.points.as_slice() {
                    [] => false,
                    [only] => p.distance(*only) <= reach,
                    pts => pts
                        .windows(2)
                        .any(|w| p.distance_to_segment(w[0], w[1]) <= reach),
                }
            }
            Shape::Laser(l) => {
                let reach = l.width / 2.0 + tol;
                match l.points.as_slice() {
                    [] => false,
                    [only] => p.distance(only.point()) <= reach,
                    pts => pts
                        .windows(2)
                        .any(|w| p.distance_to_segment(w[0].point(), w[1].point()) <= reach),
                }
            }
            Shape::Callout(c) => {
                let rect = c.layout(measure).bubble;
                rect.inflate(c.stroke.width / 2.0 + tol).contains(p)
                    || (!rect.contains(c.tip)
                        && p.distance_to_segment(rect.center(), c.tip)
                            <= crate::outline::callout_tail_half_width(rect, c.font_size) + tol)
            }
            Shape::Step(s) => {
                p.distance(s.center) <= s.radius + crate::outline::step_ring_width(s.radius) + tol
            }
            Shape::Text(_)
            | Shape::Highlight(_)
            | Shape::Spotlight(_)
            | Shape::Blur(_)
            | Shape::Pixelate(_) => self.bounds_with(measure).inflate(tol).contains(p),
        }
    }

    /// Move the object by (`dx`, `dy`).
    pub fn translate(&mut self, dx: f64, dy: f64) {
        match self {
            Shape::Arrow(a) => {
                a.from = a.from.offset(dx, dy);
                a.to = a.to.offset(dx, dy);
            }
            Shape::Line(l) => {
                l.from = l.from.offset(dx, dy);
                l.to = l.to.offset(dx, dy);
            }
            Shape::Rectangle(r) => r.rect = r.rect.translate(dx, dy),
            Shape::Ellipse(e) => e.rect = e.rect.translate(dx, dy),
            Shape::Freehand(f) => f.points.iter_mut().for_each(|p| *p = p.offset(dx, dy)),
            Shape::Text(t) => t.origin = t.origin.offset(dx, dy),
            Shape::Callout(c) => {
                c.rect = c.rect.translate(dx, dy);
                c.tip = c.tip.offset(dx, dy);
            }
            Shape::Step(s) => s.center = s.center.offset(dx, dy),
            Shape::Highlight(h) => h.rect = h.rect.translate(dx, dy),
            Shape::Spotlight(s) => s.rect = s.rect.translate(dx, dy),
            Shape::Blur(b) => b.rect = b.rect.translate(dx, dy),
            Shape::Pixelate(p) => p.rect = p.rect.translate(dx, dy),
            Shape::Laser(l) => l.points.iter_mut().for_each(|p| {
                p.x += dx;
                p.y += dy;
            }),
        }
    }

    /// Map the object through `p -> p * scale + (dx, dy)`: every position
    /// moves, every size (stroke widths, radii, font sizes, wrap widths,
    /// blur radius, mosaic cells, laser width) scales. `scale` must be
    /// positive. Used to bring a drawing from screen points into a
    /// recording's pixels.
    pub fn transform(&mut self, scale: f64, dx: f64, dy: f64) {
        let pt = |p: Point| Point::new(p.x * scale + dx, p.y * scale + dy);
        let rc = |r: Rect| Rect::new(r.x * scale + dx, r.y * scale + dy, r.w * scale, r.h * scale);
        let st = |s: &mut Stroke| s.width *= scale;
        match self {
            Shape::Arrow(a) => {
                a.from = pt(a.from);
                a.to = pt(a.to);
                st(&mut a.stroke);
            }
            Shape::Line(l) => {
                l.from = pt(l.from);
                l.to = pt(l.to);
                st(&mut l.stroke);
            }
            Shape::Rectangle(r) => {
                r.rect = rc(r.rect);
                st(&mut r.stroke);
                r.corner_radius *= scale;
            }
            Shape::Ellipse(e) => {
                e.rect = rc(e.rect);
                st(&mut e.stroke);
            }
            Shape::Freehand(f) => {
                f.points.iter_mut().for_each(|p| *p = pt(*p));
                st(&mut f.stroke);
            }
            Shape::Text(t) => {
                t.origin = pt(t.origin);
                t.width = t.width.map(|w| w * scale);
                t.font_size *= scale;
            }
            Shape::Callout(c) => {
                c.rect = rc(c.rect);
                c.tip = pt(c.tip);
                c.font_size *= scale;
                st(&mut c.stroke);
                c.corner_radius *= scale;
            }
            Shape::Step(s) => {
                s.center = pt(s.center);
                s.radius *= scale;
            }
            Shape::Highlight(h) => h.rect = rc(h.rect),
            Shape::Spotlight(s) => {
                s.rect = rc(s.rect);
                s.corner_radius *= scale;
            }
            Shape::Blur(b) => {
                b.rect = rc(b.rect);
                b.radius *= scale;
                b.feather *= scale;
            }
            Shape::Pixelate(p) => {
                p.rect = rc(p.rect);
                p.cell_size *= scale;
            }
            Shape::Laser(l) => {
                l.points.iter_mut().for_each(|p| {
                    let q = pt(p.point());
                    p.x = q.x;
                    p.y = q.y;
                });
                l.width *= scale;
            }
        }
    }

    /// Points that trace the object, for testing where it lies: its
    /// bounds' corners and centre, and for strokes their points.
    pub fn sample_points(&self) -> Vec<Point> {
        let b = self.bounds();
        let mut out = vec![
            b.center(),
            Point::new(b.x, b.y),
            Point::new(b.right(), b.y),
            Point::new(b.right(), b.bottom()),
            Point::new(b.x, b.bottom()),
        ];
        match self {
            Shape::Arrow(a) => out.extend([a.from, a.to]),
            Shape::Line(l) => out.extend([l.from, l.to]),
            Shape::Freehand(f) => out.extend(f.points.iter().copied()),
            Shape::Laser(l) => out.extend(l.points.iter().map(LaserPoint::point)),
            Shape::Callout(c) => out.push(c.tip),
            _ => {}
        }
        out
    }

    /// Why the shape cannot be stored, if it cannot: a number that is not
    /// finite, a negative size, an opacity outside 0 to 1.
    pub fn validate(&self) -> Result<(), &'static str> {
        fn unit(v: f64) -> Result<(), &'static str> {
            if v.is_finite() && (0.0..=1.0).contains(&v) {
                Ok(())
            } else {
                Err("opacity must be between 0 and 1")
            }
        }
        fn size(v: f64, what: &'static str) -> Result<(), &'static str> {
            if v.is_finite() && v >= 0.0 {
                Ok(())
            } else {
                Err(what)
            }
        }
        fn point(p: Point) -> Result<(), &'static str> {
            if p.is_finite() {
                Ok(())
            } else {
                Err("coordinates must be finite")
            }
        }
        fn rect(r: Rect) -> Result<(), &'static str> {
            if r.is_finite() {
                Ok(())
            } else {
                Err("coordinates must be finite")
            }
        }
        const WIDTH: &str = "stroke width must be finite and not negative";
        match self {
            Shape::Arrow(a) => point(a.from)
                .and(point(a.to))
                .and(size(a.stroke.width, WIDTH))
                .and(unit(a.opacity)),
            Shape::Line(l) => point(l.from)
                .and(point(l.to))
                .and(size(l.stroke.width, WIDTH))
                .and(unit(l.opacity)),
            Shape::Rectangle(r) => rect(r.rect)
                .and(size(r.stroke.width, WIDTH))
                .and(size(
                    r.corner_radius,
                    "corner radius must be finite and not negative",
                ))
                .and(unit(r.opacity)),
            Shape::Ellipse(e) => rect(e.rect)
                .and(size(e.stroke.width, WIDTH))
                .and(unit(e.opacity)),
            Shape::Freehand(f) => {
                if f.points.iter().any(|p| !p.is_finite()) {
                    return Err("coordinates must be finite");
                }
                size(f.stroke.width, WIDTH).and(unit(f.opacity))
            }
            Shape::Text(t) => point(t.origin)
                .and(size(
                    t.width.unwrap_or(0.0),
                    "text width must be finite and not negative",
                ))
                .and(size(
                    t.font_size,
                    "font size must be finite and not negative",
                ))
                .and(unit(t.opacity)),
            Shape::Callout(c) => rect(c.rect)
                .and(point(c.tip))
                .and(size(
                    c.font_size,
                    "font size must be finite and not negative",
                ))
                .and(size(c.stroke.width, WIDTH))
                .and(size(
                    c.corner_radius,
                    "corner radius must be finite and not negative",
                ))
                .and(unit(c.opacity)),
            Shape::Step(s) => point(s.center)
                .and(size(s.radius, "radius must be finite and not negative"))
                .and(unit(s.opacity)),
            Shape::Highlight(h) => rect(h.rect).and(unit(h.opacity)),
            Shape::Spotlight(s) => rect(s.rect)
                .and(size(
                    s.corner_radius,
                    "corner radius must be finite and not negative",
                ))
                .and(unit(s.dim)),
            Shape::Blur(b) => rect(b.rect)
                .and(size(
                    b.radius,
                    "blur radius must be finite and not negative",
                ))
                .and(size(
                    b.feather,
                    "blur feather must be finite and not negative",
                )),
            Shape::Pixelate(p) => rect(p.rect).and(size(
                p.cell_size,
                "cell size must be finite and not negative",
            )),
            Shape::Laser(l) => {
                if l.points.iter().any(|p| !p.point().is_finite()) {
                    return Err("coordinates must be finite");
                }
                if !l.points.windows(2).all(|w| w[0].t_us <= w[1].t_us) {
                    return Err("laser samples must be in time order");
                }
                size(l.width, WIDTH)
            }
        }
    }
}

macro_rules! shape_from {
    ($($ty:ident),*) => {$(
        impl From<$ty> for Shape {
            fn from(v: $ty) -> Self {
                Shape::$ty(v)
            }
        }
    )*};
}
shape_from!(
    Arrow, Line, Rectangle, Ellipse, Freehand, Text, Callout, Step, Highlight, Spotlight, Blur,
    Pixelate, Laser
);

impl Arrow {
    /// An arrow with the default style.
    pub fn new(from: Point, to: Point) -> Self {
        Self {
            from,
            to,
            stroke: Stroke::default(),
            head: ArrowHead::default(),
            tail: ArrowHead::None,
            opacity: 1.0,
        }
    }
}

impl Line {
    /// A line with the default style.
    pub fn new(from: Point, to: Point) -> Self {
        Self {
            from,
            to,
            stroke: Stroke::default(),
            opacity: 1.0,
        }
    }
}

impl Rectangle {
    /// An unfilled rectangle with the default stroke.
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            stroke: Stroke::default(),
            fill: None,
            corner_radius: 0.0,
            opacity: 1.0,
        }
    }
}

impl Ellipse {
    /// An unfilled ellipse with the default stroke.
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            stroke: Stroke::default(),
            fill: None,
            opacity: 1.0,
        }
    }
}

impl Freehand {
    /// A freehand stroke with the default style.
    pub fn new(points: Vec<Point>) -> Self {
        Self {
            points,
            stroke: Stroke::default(),
            opacity: 1.0,
        }
    }
}

impl Text {
    /// Text with the default style.
    pub fn new(origin: Point, text: impl Into<String>) -> Self {
        Self {
            origin,
            text: text.into(),
            width: None,
            font_size: default_font_size(),
            color: Self::default_color(),
            background: None,
            opacity: 1.0,
        }
    }
}

impl Callout {
    /// A callout with the default style.
    pub fn new(rect: Rect, tip: Point, text: impl Into<String>) -> Self {
        Self {
            rect,
            tip,
            text: text.into(),
            font_size: Self::default_font_size(),
            color: Self::default_color(),
            fill: Self::default_fill(),
            stroke: Self::default_stroke(),
            corner_radius: default_callout_radius(),
            opacity: 1.0,
        }
    }
}

impl Step {
    /// A step badge with the default style.
    pub fn new(center: Point) -> Self {
        Self {
            center,
            radius: default_step_radius(),
            fill: Self::default_fill(),
            color: Self::default_color(),
            opacity: 1.0,
        }
    }
}

impl Highlight {
    /// A highlight with the default colour.
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            color: Self::default_color(),
            opacity: 1.0,
        }
    }
}

impl Spotlight {
    /// A rectangular spotlight with the default dimming.
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            shape: RegionShape::Rectangle,
            corner_radius: 0.0,
            dim: default_dim(),
        }
    }
}

impl Blur {
    /// A blur with the default radius.
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            radius: default_blur_radius(),
            feather: 0.0,
        }
    }
}

impl Pixelate {
    /// A pixelation with the default cell size.
    pub fn new(rect: Rect) -> Self {
        Self {
            rect,
            cell_size: default_cell_size(),
        }
    }
}
