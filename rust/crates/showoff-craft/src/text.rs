//! Measured text: the engine's own line layout behind
//! [`showoff_annot::TextMeasure`], and the two calls the editor makes with
//! it, [`measured_bounds`] and [`hit_test`].
//!
//! The measurer builds the same text properties the adapter gives a text
//! layer (bundled family, Regular or Bold, the size, the wrap width) and
//! asks the engine for the layout it would draw. The engine caches layouts
//! by content, so measuring a document whose text has not changed is a few
//! hash lookups. Nothing here needs a session, a device or the base image.

use std::sync::OnceLock;

use filmcraft_geom::Vec2;
use filmcraft_project::graphic::{self, LayerContent, TextProps};
use filmcraft_time::Tick;
use showoff_annot::{
    Document, ObjectId, Point, Rect, TEXT_ASCENT, TEXT_LINE_HEIGHT, TextExtent, TextMeasure,
};

/// The engine's text layout as a [`TextMeasure`]: what
/// [`render_still`](crate::render_still) and
/// [`StillPreview`](crate::StillPreview) size callout bubbles and step
/// numbers with, and what [`measured_bounds`] reports.
#[derive(Debug, Clone, Copy, Default)]
pub struct EngineText;

/// The properties of a new engine text layer, with the engine's defaults
/// (family, kerning, ligatures). `None` if the engine no longer evaluates a
/// fresh text layer as text, which a revision bump would have to cause.
fn template() -> Option<&'static TextProps> {
    static TEMPLATE: OnceLock<Option<TextProps>> = OnceLock::new();
    TEMPLATE
        .get_or_init(|| {
            let layer = graphic::new_text_layer("", Vec2::new(0.0, 0.0), 32.0);
            match graphic::eval_layer(&layer, Tick(0), (1, 1))?.content {
                LayerContent::Text(t) => Some(t),
                LayerContent::Shape(_) => None,
            }
        })
        .as_ref()
}

/// The estimate, for the case that cannot happen (see [`template`]).
fn fallback(text: &str, font_size: f64, bold: bool, wrap_width: Option<f64>) -> TextExtent {
    showoff_annot::EstimatedText.measure(text, font_size, bold, wrap_width)
}

impl TextMeasure for EngineText {
    fn measure(
        &self,
        text: &str,
        font_size: f64,
        bold: bool,
        wrap_width: Option<f64>,
    ) -> TextExtent {
        if !(font_size.is_finite() && font_size > 0.0) {
            return TextExtent {
                width: 0.0,
                height: 0.0,
                ascent: 0.0,
                lines: 1,
            };
        }
        let Some(template) = template() else {
            return fallback(text, font_size, bold, wrap_width);
        };
        // The engine clamps a layer's size the same way.
        let size = (font_size as f32).max(0.1);
        let props = TextProps {
            // An empty text has no line to measure; a space has one, of no
            // width.
            text: if text.is_empty() {
                " ".into()
            } else {
                text.into()
            },
            style: if bold { "Bold".into() } else { String::new() },
            size,
            box_width: wrap_width
                .filter(|w| w.is_finite() && *w > 0.0)
                .map_or(0.0, |w| w as f32),
            box_height: 0.0,
            ..template.clone()
        };
        let layout = filmcraft_render::graphic_clip::text_layout(&props);
        let (Some(first), Some(last)) = (layout.lines.first(), layout.lines.last()) else {
            return TextExtent {
                width: 0.0,
                height: font_size * TEXT_LINE_HEIGHT,
                ascent: font_size * TEXT_ASCENT,
                lines: 1,
            };
        };
        let top = first.baseline - first.ascent;
        let width = layout.lines.iter().map(|l| l.width).fold(0.0f32, f32::max);
        TextExtent {
            width: f64::from(width),
            height: f64::from(last.baseline + last.descent - top),
            ascent: f64::from(first.ascent),
            lines: layout.lines.len().max(1) as u32,
        }
    }
}

/// Every object's bounds as rendered, in base-image pixels (the crop is not
/// applied), one entry per object in paint order, back to front.
///
/// Text and callouts are measured with the engine's line layout, so the
/// rectangle of a text object is the box its lines occupy (with its plate,
/// when it has one), and that of a callout is the bubble as drawn, grown to
/// hold its text, with its tail. Objects that paint nothing still get their
/// box: an empty text is one line tall and has no width.
///
/// Needs no device, no open preview and no base image, and cannot fail.
/// Cheap enough to call after every change: the engine caches text layouts,
/// so only text that changed since the last call is laid out again.
pub fn measured_bounds(doc: &Document) -> Vec<(ObjectId, Rect)> {
    doc.bounds_with(&EngineText)
}

/// The objects a click at `point` (base-image pixels) selects, topmost
/// first, with `tolerance` pixels of slack.
///
/// As [`Document::objects_at`], but text and callouts are hit where they are
/// actually drawn: see [`measured_bounds`].
pub fn hit_test(doc: &Document, point: Point, tolerance: f64) -> Vec<ObjectId> {
    doc.objects_at_with(point, tolerance, &EngineText)
}
