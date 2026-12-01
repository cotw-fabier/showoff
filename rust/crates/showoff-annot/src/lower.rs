//! Lowering: a document turned into the short list of things a renderer has
//! to draw, with every derived value (step numbers, stroke outlines, text
//! baselines) worked out. Nothing here knows the engine; `showoff-craft`
//! maps a [`Scene`] onto FilmCraft.
//!
//! Paint order of a scene, back to front:
//!
//! 1. the base image,
//! 2. [`Scene::regions`]: blur and pixelate, each computed from the base
//!    image alone,
//! 3. [`Scene::spotlight`]: one dimming layer with a hole per spotlight,
//! 4. [`Scene::drawings`], in document order.
//!
//! So blur, pixelate and spotlight act on the image and never on other
//! annotations, wherever they sit in the object list.

use crate::color::Color;
use crate::document::Document;
use crate::geom::{Point, Rect};
use crate::measure::{EstimatedText, TextMeasure};
use crate::object::{self, ArrowHead, ObjectId, RegionShape, Shape, Stroke};
use crate::outline;

/// A document ready to draw. Coordinates are base-image pixels; the crop is
/// not applied (see [`Document::output_rect`]).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scene {
    /// Blur and pixelate areas, clipped to the image, in document order.
    pub regions: Vec<Region>,
    /// The spotlight layer, when the document has at least one spotlight.
    pub spotlight: Option<SpotlightLayer>,
    /// Everything that is drawn over the image, back to front.
    pub drawings: Vec<Drawing>,
}

/// An area of the base image replaced by a filtered copy of itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    /// The object this comes from.
    pub object: ObjectId,
    /// The area, inside the image.
    pub rect: Rect,
    /// What happens to it.
    pub effect: RegionEffect,
}

/// The filter of a [`Region`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RegionEffect {
    /// Gaussian blur of this radius in pixels.
    Blur {
        /// Blur radius.
        radius: f64,
        /// Width of the soft edge inside the area; 0 for a hard edge.
        feather: f64,
    },
    /// Mosaic with square cells of this side in pixels.
    Pixelate {
        /// Cell side.
        cell_size: f64,
    },
}

/// The image dimmed everywhere except inside the holes.
#[derive(Debug, Clone, PartialEq)]
pub struct SpotlightLayer {
    /// How dark the dimmed part is, 0 to 1: the strongest of the
    /// document's spotlights.
    pub dim: f64,
    /// The lit areas. They may overlap; the lit area is their union.
    pub holes: Vec<Hole>,
}

/// One lit area of a [`SpotlightLayer`].
#[derive(Debug, Clone, PartialEq)]
pub struct Hole {
    /// The object this comes from.
    pub object: ObjectId,
    /// Bounding rectangle.
    pub rect: Rect,
    /// Rectangle or inscribed ellipse.
    pub shape: RegionShape,
    /// Corner radius of a rectangle.
    pub corner_radius: f64,
}

/// How a drawing combines with what is under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendMode {
    /// Painted over.
    #[default]
    Normal,
    /// Multiplied (a highlighter).
    Multiply,
}

/// One object's picture: layers painted in order, then faded and blended as
/// a whole, so overlapping layers of one object never show through each
/// other.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The object this comes from.
    pub object: ObjectId,
    /// Opacity of the whole drawing, 0 to 1.
    pub opacity: f64,
    /// Blend mode of the whole drawing.
    pub blend: BlendMode,
    /// The layers, back to front.
    pub layers: Vec<Layer>,
}

/// One painted shape.
#[derive(Debug, Clone, PartialEq)]
pub enum Layer {
    /// A closed polygon, filled with the non-zero winding rule.
    Polygon {
        /// The vertices; the last joins the first.
        points: Vec<Point>,
        /// Fill colour.
        fill: Color,
        /// Outline centred on the edge, if any.
        stroke: Option<Stroke>,
    },
    /// A rectangle.
    Rect {
        /// The rectangle.
        rect: Rect,
        /// Corner radius.
        corner_radius: f64,
        /// Fill colour, if filled.
        fill: Option<Color>,
        /// Outline centred on the edge, if any.
        stroke: Option<Stroke>,
    },
    /// The ellipse inscribed in a rectangle.
    Ellipse {
        /// Bounding rectangle.
        rect: Rect,
        /// Fill colour, if filled.
        fill: Option<Color>,
        /// Outline centred on the edge, if any.
        stroke: Option<Stroke>,
    },
    /// Text.
    Text(TextLayer),
}

/// Where a text layer sits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextPlacement {
    /// Lines start at this point's x; the first baseline is at its y.
    Left(Point),
    /// Lines are centred on this point's x; the first baseline is at its y.
    Centered(Point),
    /// Text wraps at this box's width, starting at its top-left corner. The
    /// box's height is not used: every line is drawn.
    Boxed(Rect),
}

/// A piece of text in the bundled UI font.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLayer {
    /// The text; `\n` starts a new line.
    pub text: String,
    /// Font size in pixels.
    pub font_size: f64,
    /// Glyph colour.
    pub color: Color,
    /// Bold weight.
    pub bold: bool,
    /// Position and alignment.
    pub placement: TextPlacement,
    /// A plate behind the glyphs: colour, padding and corner radius.
    pub plate: Option<Plate>,
}

/// The background plate of a [`TextLayer`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plate {
    /// Plate colour.
    pub color: Color,
    /// Distance from the glyphs' box to the plate's edge.
    pub padding: f64,
    /// Corner radius.
    pub radius: f64,
}

fn visible_stroke(s: Stroke) -> Option<Stroke> {
    (s.width > 0.0 && s.color.a > 0).then_some(s)
}

fn polygon(points: Vec<Point>, fill: Color) -> Option<Layer> {
    (points.len() >= 3).then_some(Layer::Polygon {
        points,
        fill,
        stroke: None,
    })
}

/// Tolerance, in pixels, when thinning freehand points before stroking.
const FREEHAND_TOLERANCE: f64 = 0.35;

/// Font size of a step badge's number, as a fraction of the badge's radius,
/// for one digit and for two.
const STEP_FONT: [f64; 2] = [1.25, 1.05];
/// A longer number is sized so that its corners stay inside this fraction of
/// the radius: inside the ring, with a little air.
const STEP_TEXT_REACH: f64 = 0.80;

/// Font size for the number `text` in a badge of `radius`.
fn step_font_size(text: &str, radius: f64, measure: &dyn TextMeasure) -> f64 {
    let digits = text.chars().count();
    if let Some(k) = STEP_FONT.get(digits.saturating_sub(1)) {
        return radius * k;
    }
    // Measure at the two-digit size and scale: the box of the digits (their
    // width by the cap height) must fit in the disc.
    let trial = radius * STEP_FONT[1];
    let width = measure.measure(text, trial, true, None).width;
    let half_diagonal = (width / 2.0).hypot(trial * object::TEXT_CAP_HEIGHT / 2.0);
    if half_diagonal <= 0.0 {
        return trial;
    }
    trial * (radius * STEP_TEXT_REACH / half_diagonal).min(1.0)
}

/// Lower a document with text sizes estimated ([`EstimatedText`]). What is
/// rendered goes through [`lower_with`] and the engine's measurer instead;
/// the two differ only where the size of text decides geometry (a callout
/// bubble that grows, the number in a three-digit step badge).
pub fn lower(doc: &Document) -> Scene {
    lower_with(doc, &EstimatedText)
}

/// Lower a document. Objects that would paint nothing (zero size, no
/// points, empty text) are left out. `measure` sizes callout bubbles and
/// step numbers and places the first baseline of text. A laser is drawn as
/// it is at its last sample (the dot there, the whole trail behind it); see
/// [`lower_at`] for a laser at a given time.
pub fn lower_with(doc: &Document, measure: &dyn TextMeasure) -> Scene {
    lower_inner(doc, measure, None)
}

/// [`lower`] with every laser drawn as it is at source time `t_us` (its
/// samples are at `in_us + t_us`, see [`crate::LaserPoint`]). Nothing
/// else depends on the time here: in and out points and keys are the
/// renderer's to apply.
pub fn lower_at(doc: &Document, t_us: i64) -> Scene {
    lower_inner(doc, &EstimatedText, Some(t_us))
}

/// [`lower_with`] with every laser drawn as it is at source time `t_us`.
pub fn lower_with_at(doc: &Document, measure: &dyn TextMeasure, t_us: i64) -> Scene {
    lower_inner(doc, measure, Some(t_us))
}

/// The layers of a laser at its own time `own_t_us`: the trail's bands
/// (oldest first, each a polygon filled with the laser colour at the band's
/// alpha), then the dot's glow and the dot (ellipses). Empty before the
/// first sample.
pub fn laser_layers(l: &object::Laser, own_t_us: i64) -> Vec<Layer> {
    let frame = l.frame(own_t_us);
    let mut layers: Vec<Layer> = frame
        .bands
        .into_iter()
        .filter_map(|(points, alpha)| polygon(points, scale_alpha(l.color, alpha)))
        .collect();
    if let Some(head) = frame.head
        && l.width > 0.0
    {
        let r = l.width / 2.0;
        let g = r * object::LASER_GLOW_RADIUS;
        layers.push(Layer::Ellipse {
            rect: Rect::new(head.x - g, head.y - g, 2.0 * g, 2.0 * g),
            fill: Some(scale_alpha(l.color, object::LASER_GLOW_ALPHA)),
            stroke: None,
        });
        layers.push(Layer::Ellipse {
            rect: Rect::new(head.x - r, head.y - r, 2.0 * r, 2.0 * r),
            fill: Some(l.color),
            stroke: None,
        });
    }
    layers
}

/// One stretch of a laser's picture over time: from `start_us` up to
/// `end_us` (source time; `None`: on to the object's end) it shows `layers`.
#[derive(Debug, Clone, PartialEq)]
pub struct LaserSlice {
    /// First source microsecond.
    pub start_us: i64,
    /// Source microsecond it ends (exclusive), `None` for open.
    pub end_us: Option<i64>,
    /// What shows, as [`laser_layers`] gives it.
    pub layers: Vec<Layer>,
}

/// A laser object as pictures over time for a renderer without moving
/// shapes: its visible span (`in_us..out_us`, from its first sample) cut at
/// every multiple of `frame_us` (source time, rounded to the microsecond:
/// the frame grid) while the trail moves, each slice drawn as at its
/// start (so a frame on the grid shows exactly its own time), slices with
/// the same picture merged, and the dot alone from the moment the trail
/// has gone to the end. Empty for other kinds and for a laser with no
/// samples.
pub fn laser_slices(o: &object::Object, frame_us: f64) -> Vec<LaserSlice> {
    let Shape::Laser(l) = &o.shape else {
        return Vec::new();
    };
    if l.points.is_empty() {
        return Vec::new();
    }
    let step = if frame_us.is_finite() && frame_us >= 1.0 {
        frame_us
    } else {
        1e6 / 60.0
    };
    // The first grid line after `t`.
    let next_line = |t: i64| {
        let mut k = (t as f64 / step).floor() as i64;
        loop {
            let g = (k as f64 * step).round() as i64;
            if g > t {
                return g;
            }
            k += 1;
        }
    };
    let base = o.in_us.unwrap_or(0);
    let trail = i64::from(l.trail_ms) * 1000;
    let first = base + l.first_t_us();
    let still = base + l.last_t_us() + trail;
    let start = o.in_us.map_or(first, |i| i.max(first));
    let end = o.out_us;
    if end.is_some_and(|e| e <= start) {
        return Vec::new();
    }
    let mut out: Vec<LaserSlice> = Vec::new();
    let mut push = |s: i64, e: Option<i64>, layers: Vec<Layer>| match out.last_mut() {
        Some(last) if last.layers == layers && last.end_us == Some(s) => last.end_us = e,
        _ => out.push(LaserSlice {
            start_us: s,
            end_us: e,
            layers,
        }),
    };
    let mut t = start;
    let moving_end = end.map_or(still, |e| e.min(still));
    while t < moving_end {
        let next = next_line(t).min(moving_end);
        push(t, Some(next), laser_layers(l, t - base));
        t = next;
    }
    if end.is_none_or(|e| e > t) {
        push(t, end, laser_layers(l, t - base));
    }
    out
}

/// `c` with its alpha multiplied by `k` (0 to 1), rounded.
pub fn scale_alpha(c: Color, k: f64) -> Color {
    c.with_alpha((f64::from(c.a) * k.clamp(0.0, 1.0)).round() as u8)
}

fn lower_inner(doc: &Document, measure: &dyn TextMeasure, at: Option<i64>) -> Scene {
    let image = doc.base.rect();
    let mut scene = Scene::default();
    let mut step = 0u32;
    for o in &doc.objects {
        lower_object(o, &mut step, image, measure, at, &mut scene);
    }
    scene
}

/// Lower one object into `scene`. `step` counts the step badges before it
/// (it is incremented for a badge, whose number it then is); `image` clips
/// blur and pixelate areas; `at` as in [`lower_inner`].
pub(crate) fn lower_object(
    o: &object::Object,
    step: &mut u32,
    image: Rect,
    measure: &dyn TextMeasure,
    at: Option<i64>,
    scene: &mut Scene,
) {
    {
        let mut layers: Vec<Layer> = Vec::new();
        let mut opacity = 1.0;
        let mut blend = BlendMode::Normal;
        match &o.shape {
            Shape::Arrow(a) => {
                opacity = a.opacity;
                let width = a.stroke.width;
                match (a.tail, a.head) {
                    (ArrowHead::None, ArrowHead::None) => layers.extend(polygon(
                        outline::stroke_polyline(&[a.from, a.to], width),
                        a.stroke.color,
                    )),
                    (ArrowHead::None, ArrowHead::Triangle) => layers.extend(polygon(
                        outline::arrow_triangle(a.from, a.to, width),
                        a.stroke.color,
                    )),
                    (ArrowHead::None, ArrowHead::Open) => layers.extend(polygon(
                        outline::arrow_open(a.from, a.to, width),
                        a.stroke.color,
                    )),
                    (tail, head) => {
                        // A head at both ends: the shaft with its triangles,
                        // then the barbs of each open head. They are layers
                        // of one drawing, so a translucent arrow is still
                        // faded as a whole and shows no darker overlap.
                        layers.extend(polygon(
                            outline::arrow_shaft(
                                a.from,
                                a.to,
                                width,
                                tail == ArrowHead::Triangle,
                                head == ArrowHead::Triangle,
                            ),
                            a.stroke.color,
                        ));
                        let half = a.from.distance(a.to) / 2.0;
                        for (open, tip, other) in [
                            (tail == ArrowHead::Open, a.from, a.to),
                            (head == ArrowHead::Open, a.to, a.from),
                        ] {
                            if open
                                && let Some(barbs) = outline::arrow_barbs(tip, other, width, half)
                            {
                                layers.extend(polygon(
                                    outline::stroke_polyline(&barbs, width),
                                    a.stroke.color,
                                ));
                            }
                        }
                    }
                }
            }
            Shape::Line(l) => {
                opacity = l.opacity;
                layers.extend(polygon(
                    outline::stroke_polyline(&[l.from, l.to], l.stroke.width),
                    l.stroke.color,
                ));
            }
            Shape::Rectangle(r) => {
                opacity = r.opacity;
                let rect = r.rect.normalized();
                let stroke = visible_stroke(r.stroke);
                if !rect.is_empty() && (r.fill.is_some() || stroke.is_some()) {
                    layers.push(Layer::Rect {
                        rect,
                        corner_radius: r.corner_radius.min(rect.w.min(rect.h) / 2.0),
                        fill: r.fill,
                        stroke,
                    });
                }
            }
            Shape::Ellipse(e) => {
                opacity = e.opacity;
                let rect = e.rect.normalized();
                let stroke = visible_stroke(e.stroke);
                if !rect.is_empty() && (e.fill.is_some() || stroke.is_some()) {
                    layers.push(Layer::Ellipse {
                        rect,
                        fill: e.fill,
                        stroke,
                    });
                }
            }
            Shape::Freehand(f) => {
                opacity = f.opacity;
                let thin = outline::simplify(&f.points, FREEHAND_TOLERANCE);
                layers.extend(polygon(
                    outline::stroke_polyline(&thin, f.stroke.width),
                    f.stroke.color,
                ));
            }
            Shape::Text(t) => {
                opacity = t.opacity;
                if !t.text.trim().is_empty() && t.font_size > 0.0 {
                    let placement = match t.wrap_width() {
                        Some(w) => TextPlacement::Boxed(Rect::new(t.origin.x, t.origin.y, w, 0.0)),
                        None => TextPlacement::Left(Point::new(
                            t.origin.x,
                            t.origin.y + t.font_size * object::TEXT_ASCENT,
                        )),
                    };
                    layers.push(Layer::Text(TextLayer {
                        text: t.text.clone(),
                        font_size: t.font_size,
                        color: t.color,
                        bold: false,
                        placement,
                        plate: t.background.map(|color| Plate {
                            color,
                            padding: t.font_size * object::TEXT_PLATE_PADDING,
                            radius: t.font_size * object::TEXT_PLATE_PADDING,
                        }),
                    }));
                }
            }
            Shape::Callout(c) => {
                opacity = c.opacity;
                let placed = c.layout(measure);
                let rect = placed.bubble;
                if !rect.is_empty() {
                    let points = outline::callout_bubble(
                        rect,
                        c.tip,
                        c.corner_radius,
                        outline::callout_tail_half_width(rect, c.font_size),
                    );
                    if points.len() >= 3 {
                        layers.push(Layer::Polygon {
                            points,
                            fill: c.fill,
                            stroke: visible_stroke(c.stroke),
                        });
                    }
                    if let Some(inner) = placed.text {
                        layers.push(Layer::Text(TextLayer {
                            text: c.text.clone(),
                            font_size: c.font_size,
                            color: c.color,
                            bold: false,
                            placement: TextPlacement::Boxed(inner),
                            plate: None,
                        }));
                    }
                }
            }
            Shape::Step(s) => {
                opacity = s.opacity;
                *step += 1;
                if s.radius > 0.0 {
                    let rect = Rect::new(
                        s.center.x - s.radius,
                        s.center.y - s.radius,
                        2.0 * s.radius,
                        2.0 * s.radius,
                    );
                    layers.push(Layer::Ellipse {
                        rect,
                        fill: Some(s.fill),
                        stroke: Some(Stroke {
                            color: s.color,
                            width: outline::step_ring_width(s.radius),
                        }),
                    });
                    let number = step.to_string();
                    let font_size = step_font_size(&number, s.radius, measure);
                    layers.push(Layer::Text(TextLayer {
                        text: number,
                        font_size,
                        color: s.color,
                        bold: true,
                        placement: TextPlacement::Centered(Point::new(
                            s.center.x,
                            s.center.y + font_size * object::TEXT_CAP_HEIGHT / 2.0,
                        )),
                        plate: None,
                    }));
                }
            }
            Shape::Highlight(h) => {
                opacity = h.opacity;
                blend = BlendMode::Multiply;
                let rect = h.rect.normalized();
                if !rect.is_empty() {
                    layers.push(Layer::Rect {
                        rect,
                        corner_radius: 0.0,
                        fill: Some(h.color.with_alpha(255)),
                        stroke: None,
                    });
                }
            }
            Shape::Spotlight(s) => {
                let rect = s.rect.normalized();
                if !rect.is_empty() {
                    let layer = scene.spotlight.get_or_insert(SpotlightLayer {
                        dim: 0.0,
                        holes: Vec::new(),
                    });
                    layer.dim = layer.dim.max(s.dim);
                    layer.holes.push(Hole {
                        object: o.id,
                        rect,
                        shape: s.shape,
                        corner_radius: s.corner_radius.min(rect.w.min(rect.h) / 2.0),
                    });
                }
            }
            Shape::Blur(b) => {
                if let Some(rect) = b.rect.normalized().intersect(image)
                    && b.radius > 0.0
                {
                    scene.regions.push(Region {
                        object: o.id,
                        rect,
                        effect: RegionEffect::Blur {
                            radius: b.radius,
                            // Past half the smaller side there is nothing
                            // left at full strength.
                            feather: b.feather.clamp(0.0, rect.w.min(rect.h) / 2.0),
                        },
                    });
                }
            }
            Shape::Laser(l) => {
                let own = at.map_or(l.last_t_us(), |t| t - o.in_us.unwrap_or(0));
                layers = laser_layers(l, own);
            }
            Shape::Pixelate(p) => {
                if let Some(rect) = p.rect.normalized().intersect(image)
                    && p.cell_size > 1.0
                {
                    scene.regions.push(Region {
                        object: o.id,
                        rect,
                        effect: RegionEffect::Pixelate {
                            cell_size: p.cell_size,
                        },
                    });
                }
            }
        }
        if !layers.is_empty() && opacity > 0.0 {
            scene.drawings.push(Drawing {
                object: o.id,
                opacity,
                blend,
                layers,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::object::{Blur, Highlight, Spotlight, Step, Text};

    fn doc() -> Document {
        Document::new(400, 300, 2.0)
    }

    fn add(d: &mut Document, s: impl Into<Shape>) -> ObjectId {
        d.apply(&Command::Add {
            shape: s.into(),
            index: None,
        })
        .unwrap()
        .unwrap()
    }

    fn step_text(scene: &Scene, id: ObjectId) -> String {
        let d = scene.drawings.iter().find(|d| d.object == id).unwrap();
        match &d.layers[1] {
            Layer::Text(t) => t.text.clone(),
            other => panic!("not text: {other:?}"),
        }
    }

    #[test]
    fn steps_are_numbered_in_order_and_renumber_on_remove() {
        let mut d = doc();
        let a = add(&mut d, Step::new(Point::new(10.0, 10.0)));
        add(&mut d, Text::new(Point::new(0.0, 0.0), "between"));
        let b = add(&mut d, Step::new(Point::new(50.0, 10.0)));
        let c = add(&mut d, Step::new(Point::new(90.0, 10.0)));
        let s = lower(&d);
        assert_eq!(
            [step_text(&s, a), step_text(&s, b), step_text(&s, c)],
            ["1", "2", "3"]
        );
        d.apply(&Command::Remove { id: a }).unwrap();
        let s = lower(&d);
        assert_eq!([step_text(&s, b), step_text(&s, c)], ["1", "2"]);
    }

    #[test]
    fn image_effects_leave_the_drawing_list() {
        let mut d = doc();
        add(&mut d, Blur::new(Rect::new(-50.0, 10.0, 100.0, 50.0)));
        add(&mut d, Spotlight::new(Rect::new(10.0, 10.0, 50.0, 50.0)));
        add(
            &mut d,
            Spotlight {
                dim: 0.8,
                ..Spotlight::new(Rect::new(40.0, 40.0, 50.0, 50.0))
            },
        );
        add(&mut d, Highlight::new(Rect::new(0.0, 0.0, 40.0, 10.0)));
        add(&mut d, Blur::new(Rect::new(1000.0, 10.0, 100.0, 50.0)));
        let s = lower(&d);
        assert_eq!(s.regions.len(), 1, "the blur outside the image is dropped");
        assert_eq!(
            s.regions[0].rect,
            Rect::new(0.0, 10.0, 50.0, 50.0),
            "clipped to the image"
        );
        let spot = s.spotlight.unwrap();
        assert_eq!(spot.holes.len(), 2);
        assert_eq!(spot.dim, 0.8);
        assert_eq!(s.drawings.len(), 1);
        assert_eq!(s.drawings[0].blend, BlendMode::Multiply);
    }

    #[test]
    fn empty_objects_paint_nothing() {
        let mut d = doc();
        add(&mut d, Text::new(Point::new(0.0, 0.0), "  "));
        add(&mut d, crate::object::Freehand::new(vec![]));
        add(
            &mut d,
            crate::object::Rectangle::new(Rect::new(5.0, 5.0, 0.0, 10.0)),
        );
        assert_eq!(lower(&d), Scene::default());
    }
}
