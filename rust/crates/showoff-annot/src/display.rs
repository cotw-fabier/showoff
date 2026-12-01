//! Display lists: an object as the few primitives a painter that knows
//! nothing about annotation kinds can draw (M6: Core Animation paints the
//! live overlay). Built from the same geometry as [`lower`](crate::lower())
//! (arrow and freehand outlines, callout bubble, step badge, laser trail),
//! so the overlay and the recording show the same shapes.
//!
//! JSON, tagged on `kind`; points of a polygon are `[x, y]` pairs, every
//! other position is `{"x","y"}` and rectangles are `{"x","y","w","h"}`,
//! colours `"#rrggbbaa"`:
//!
//! ```json
//! {"kind":"polygon","points":[[0,0],[10,0],[10,10]],"fill":"#ff3b30ff"}
//! {"kind":"polygon","points":[...],"fill":"#ffe60066","blend":"translucent"}
//! {"kind":"rect","rect":{...},"corner_radius":4,"fill":"#ffffffff","stroke":{"color":"#ff3b30ff","width":6}}
//! {"kind":"ellipse","rect":{...},"fill":"#ff3b30ff","stroke":{"color":"#ffffffff","width":2.6}}
//! {"kind":"text","rect":{...},"text":"Hi","font":"regular","size":32,"color":"#ff3b30ff","align":"left"}
//! {"kind":"matte","dim":0.6,"holes":[{"rect":{...},"shape":"ellipse","corner_radius":0}]}
//! {"kind":"dot","center":{"x":5,"y":5},"radius":6,"color":"#ff3b30ff","glow":true}
//! ```
//!
//! Paint each object's primitives in order, back to front, with non-zero
//! winding for polygons. Strokes are centred on the outline. Colours carry
//! the object's opacity already (its alpha is multiplied in).

use serde::{Deserialize, Serialize};

use crate::color::Color;
use crate::document::Document;
use crate::geom::{Point, Rect};
use crate::lower::{self, BlendMode, Layer, Scene, TextPlacement, scale_alpha};
use crate::measure::{EstimatedText, TextMeasure};
use crate::object::{LASER_GLOW_RADIUS, Object, RegionShape, Shape, Stroke, TEXT_ASCENT};
use crate::timing::Transform;

/// Alpha of a highlight drawn live, as a fraction of its opacity: window
/// compositing has no multiply across windows, so the live overlay shows a
/// highlight as a translucent fill (the recorded object is the real one).
pub const LIVE_HIGHLIGHT_ALPHA: f64 = 0.4;

/// One thing to paint. See the module docs for the JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Prim {
    /// A closed polygon, filled with the non-zero winding rule.
    Polygon {
        /// Vertices as `[x, y]`; the last joins the first.
        points: Vec<[f64; 2]>,
        /// Fill colour.
        fill: Color,
        /// Outline centred on the edge (a callout's), if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<Stroke>,
        /// How it combines with what is under it (left out when normal).
        #[serde(default, skip_serializing_if = "PrimBlend::is_normal")]
        blend: PrimBlend,
    },
    /// A rectangle, optionally rounded.
    Rect {
        /// The rectangle.
        rect: Rect,
        /// Corner radius (left out when 0).
        #[serde(default, skip_serializing_if = "is_zero")]
        corner_radius: f64,
        /// Fill, if filled.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<Color>,
        /// Outline centred on the edge, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<Stroke>,
    },
    /// The ellipse inscribed in a rectangle.
    Ellipse {
        /// Bounding rectangle.
        rect: Rect,
        /// Fill, if filled.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fill: Option<Color>,
        /// Outline centred on the edge, if any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stroke: Option<Stroke>,
    },
    /// Text. `rect`'s top is the top of the first line (its baseline is
    /// [`TEXT_ASCENT`] x `size` below); lines are
    /// [`TEXT_LINE_HEIGHT`](crate::TEXT_LINE_HEIGHT) x `size` apart. With
    /// `align` left lines start at `rect.x`, centred they are centred on
    /// `rect`'s middle. With `wrap` the text wraps between words at
    /// `rect.w`; without, lines break at `\n` only and `rect.w` is an
    /// estimate. `rect.h` is an estimate either way.
    Text {
        /// Box of the text, see above.
        rect: Rect,
        /// The text; `\n` starts a new line.
        text: String,
        /// Weight.
        font: Font,
        /// Font size.
        size: f64,
        /// Glyph colour.
        color: Color,
        /// Line alignment.
        align: Align,
        /// Wrap at `rect.w` (left out when false).
        #[serde(default, skip_serializing_if = "is_false")]
        wrap: bool,
    },
    /// A spotlight: everything (the whole screen) dimmed by `dim` (0 to 1,
    /// black at `dim` alpha) except inside the holes.
    Matte {
        /// Strength of the dimming, 0 to 1.
        dim: f64,
        /// The lit areas.
        holes: Vec<MatteHole>,
    },
    /// A laser's dot: a filled circle, with a glow around it when `glow` is
    /// set: a disc of [`LASER_GLOW_RADIUS`] times the radius in the colour
    /// at [`LASER_GLOW_ALPHA`](crate::LASER_GLOW_ALPHA) of its alpha (the
    /// recording draws exactly that; a painter may soften its edge).
    Dot {
        /// Centre.
        center: Point,
        /// Radius.
        radius: f64,
        /// Colour.
        color: Color,
        /// Draw the glow.
        glow: bool,
    },
}

/// How a polygon combines with what is under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrimBlend {
    /// Painted over.
    #[default]
    Normal,
    /// A translucent fill standing in for a multiply (a highlight).
    Translucent,
}

impl PrimBlend {
    fn is_normal(&self) -> bool {
        *self == PrimBlend::Normal
    }
}

/// Font weight of a text primitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Font {
    /// The UI font, regular.
    #[default]
    Regular,
    /// The UI font, bold (step numbers).
    Bold,
}

/// Line alignment of a text primitive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    /// Lines start at the box's left edge.
    #[default]
    Left,
    /// Lines are centred on the box's middle.
    Center,
}

/// One lit area of a [`Prim::Matte`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatteHole {
    /// Bounding rectangle.
    pub rect: Rect,
    /// Rectangle or inscribed ellipse.
    pub shape: HoleShape,
    /// Corner radius of a rectangle.
    #[serde(default)]
    pub corner_radius: f64,
}

/// The outline of a [`MatteHole`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleShape {
    /// A rectangle (rounded by `corner_radius`).
    Rect,
    /// The ellipse inscribed in the rectangle.
    Ellipse,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The display list of `obj` (an object of `doc`) at time `t_us` (`doc`'s
/// time: the base of `in_us`, `out_us`, keys and laser samples), with text
/// sizes estimated. See [`outline_with`].
pub fn outline(obj: &Object, doc: &Document, t_us: i64) -> Vec<Prim> {
    outline_with(obj, doc, t_us, &EstimatedText)
}

/// The display list of `obj` at `t_us`: empty when the object is not
/// visible then (outside `in_us..out_us`), and for blur and pixelate (they
/// act on captured pixels). Step badges take their number from `doc`.
/// Keys apply: `x` / `y` move everything, `scale` scales about the
/// object's centre, `opacity` multiplies every alpha; `rotation` turns
/// polygons and dots only (rectangles, ellipses and text stay upright).
pub fn outline_with(
    obj: &Object,
    doc: &Document,
    t_us: i64,
    measure: &dyn TextMeasure,
) -> Vec<Prim> {
    if !obj.visible_at(t_us) {
        return Vec::new();
    }
    let mut step = match obj.shape {
        Shape::Step(_) => doc.step_number(obj.id).unwrap_or(1).saturating_sub(1),
        _ => 0,
    };
    let mut scene = Scene::default();
    lower::lower_object(
        obj,
        &mut step,
        doc.base.rect(),
        measure,
        Some(t_us),
        &mut scene,
    );
    let tr = obj.transform_at(t_us);
    let moved = Affine::new(tr, obj.shape.bounds_with(measure).center());
    let mut out = Vec::new();
    if let Some(s) = &scene.spotlight {
        out.push(Prim::Matte {
            dim: s.dim * tr.opacity,
            holes: s
                .holes
                .iter()
                .map(|h| MatteHole {
                    rect: moved.rect(h.rect),
                    shape: match h.shape {
                        RegionShape::Rectangle => HoleShape::Rect,
                        RegionShape::Ellipse => HoleShape::Ellipse,
                    },
                    corner_radius: h.corner_radius * tr.scale,
                })
                .collect(),
        });
    }
    let laser = matches!(obj.shape, Shape::Laser(_));
    for d in &scene.drawings {
        let k = d.opacity * tr.opacity;
        let translucent = d.blend == BlendMode::Multiply;
        let mut layers: &[Layer] = &d.layers;
        // A laser's last two layers are its glow and its dot.
        let mut dot = None;
        if laser && let [rest @ .., _glow, Layer::Ellipse { rect, fill, .. }] = layers {
            dot = Some((rect.center(), rect.w / 2.0, fill.unwrap_or(Color::RED)));
            layers = rest;
        }
        for l in layers {
            layer_prims(l, k, translucent, &moved, measure, &mut out);
        }
        if let Some((c, r, color)) = dot {
            out.push(Prim::Dot {
                center: moved.point(c),
                radius: r * tr.scale,
                color: scale_alpha(color, k),
                glow: true,
            });
        }
    }
    out
}

/// The keys' move: about `pivot`, scale and rotate, then translate.
struct Affine {
    tr: Transform,
    pivot: Point,
}

impl Affine {
    fn new(tr: Transform, pivot: Point) -> Self {
        Self { tr, pivot }
    }

    fn identity(&self) -> bool {
        self.tr.dx == 0.0 && self.tr.dy == 0.0 && self.tr.scale == 1.0 && self.tr.rotation == 0.0
    }

    fn point(&self, p: Point) -> Point {
        if self.identity() {
            return p;
        }
        let (s, r) = (self.tr.scale, self.tr.rotation.to_radians());
        let (x, y) = ((p.x - self.pivot.x) * s, (p.y - self.pivot.y) * s);
        let (sin, cos) = r.sin_cos();
        Point::new(
            self.pivot.x + x * cos - y * sin + self.tr.dx,
            self.pivot.y + x * sin + y * cos + self.tr.dy,
        )
    }

    /// A rectangle scaled about the pivot and moved, not turned.
    fn rect(&self, r: Rect) -> Rect {
        if self.identity() {
            return r;
        }
        let s = self.tr.scale;
        Rect::new(
            self.pivot.x + (r.x - self.pivot.x) * s + self.tr.dx,
            self.pivot.y + (r.y - self.pivot.y) * s + self.tr.dy,
            r.w * s,
            r.h * s,
        )
    }

    fn stroke(&self, st: Option<Stroke>, k: f64) -> Option<Stroke> {
        st.map(|st| Stroke {
            color: scale_alpha(st.color, k),
            width: st.width * self.tr.scale,
        })
    }
}

fn layer_prims(
    l: &Layer,
    k: f64,
    translucent: bool,
    m: &Affine,
    measure: &dyn TextMeasure,
    out: &mut Vec<Prim>,
) {
    let poly = |pts: &[Point]| -> Vec<[f64; 2]> {
        pts.iter()
            .map(|p| {
                let q = m.point(*p);
                [q.x, q.y]
            })
            .collect()
    };
    match l {
        Layer::Polygon {
            points,
            fill,
            stroke,
        } => out.push(Prim::Polygon {
            points: poly(points),
            fill: scale_alpha(*fill, k),
            stroke: m.stroke(*stroke, k),
            blend: PrimBlend::Normal,
        }),
        Layer::Rect {
            rect,
            corner_radius,
            fill,
            stroke,
        } => {
            if translucent {
                // A highlight: a translucent quad.
                let r = *rect;
                let corners = [
                    Point::new(r.x, r.y),
                    Point::new(r.right(), r.y),
                    Point::new(r.right(), r.bottom()),
                    Point::new(r.x, r.bottom()),
                ];
                out.push(Prim::Polygon {
                    points: poly(&corners),
                    fill: scale_alpha(fill.unwrap_or(Color::YELLOW), k * LIVE_HIGHLIGHT_ALPHA),
                    stroke: None,
                    blend: PrimBlend::Translucent,
                });
            } else {
                out.push(Prim::Rect {
                    rect: m.rect(*rect),
                    corner_radius: corner_radius * m.tr.scale,
                    fill: fill.map(|c| scale_alpha(c, k)),
                    stroke: m.stroke(*stroke, k),
                });
            }
        }
        Layer::Ellipse { rect, fill, stroke } => out.push(Prim::Ellipse {
            rect: m.rect(*rect),
            fill: fill.map(|c| scale_alpha(c, k)),
            stroke: m.stroke(*stroke, k),
        }),
        Layer::Text(t) => {
            let size = t.font_size;
            let (rect, align, wrap) = match t.placement {
                TextPlacement::Left(p) => {
                    let e = measure.measure(&t.text, size, t.bold, None);
                    (
                        Rect::new(p.x, p.y - size * TEXT_ASCENT, e.width, e.height),
                        Align::Left,
                        false,
                    )
                }
                TextPlacement::Centered(p) => {
                    let e = measure.measure(&t.text, size, t.bold, None);
                    (
                        Rect::new(
                            p.x - e.width / 2.0,
                            p.y - size * TEXT_ASCENT,
                            e.width,
                            e.height,
                        ),
                        Align::Center,
                        false,
                    )
                }
                TextPlacement::Boxed(b) => {
                    let e = measure.measure(&t.text, size, t.bold, Some(b.w));
                    (Rect::new(b.x, b.y, b.w, e.height), Align::Left, true)
                }
            };
            if let Some(plate) = t.plate {
                out.push(Prim::Rect {
                    rect: m.rect(rect.inflate(plate.padding)),
                    corner_radius: plate.radius * m.tr.scale,
                    fill: Some(scale_alpha(plate.color, k)),
                    stroke: None,
                });
            }
            out.push(Prim::Text {
                rect: m.rect(rect),
                text: t.text.clone(),
                font: if t.bold { Font::Bold } else { Font::Regular },
                size: size * m.tr.scale,
                color: scale_alpha(t.color, k),
                align,
                wrap,
            });
        }
    }
}

impl Prim {
    /// The area the primitive paints, roughly (strokes, glow and text
    /// boxes included; a matte is unbounded and gives `None`).
    pub fn bounds(&self) -> Option<Rect> {
        match self {
            Prim::Polygon { points, stroke, .. } => {
                let pts: Vec<Point> = points.iter().map(|p| Point::new(p[0], p[1])).collect();
                Rect::bounding(&pts).map(|r| r.inflate(stroke.map_or(0.0, |s| s.width / 2.0)))
            }
            Prim::Rect { rect, stroke, .. } | Prim::Ellipse { rect, stroke, .. } => {
                Some(rect.inflate(stroke.map_or(0.0, |s| s.width / 2.0)))
            }
            Prim::Text { rect, .. } => Some(*rect),
            Prim::Matte { .. } => None,
            Prim::Dot {
                center,
                radius,
                glow,
                ..
            } => {
                let r = if *glow {
                    radius * LASER_GLOW_RADIUS
                } else {
                    *radius
                };
                Some(Rect::new(center.x - r, center.y - r, 2.0 * r, 2.0 * r))
            }
        }
    }
}
