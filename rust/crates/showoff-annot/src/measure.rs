//! Text measurement, as a trait.
//!
//! This crate has no font engine, so the size of a piece of text is asked of
//! a [`TextMeasure`]. Two exist: [`EstimatedText`] here (average advances,
//! good enough for tests and for callers without the engine) and
//! `showoff_craft::EngineText`, which runs the engine's real line layout.
//! Everything that depends on the size of text (bounds, hit tests, the size a
//! callout bubble is drawn at, the size of a step badge's number) takes the
//! measurer as an argument; the plain methods use the estimate.

use crate::object::{TEXT_ASCENT, TEXT_AVG_ADVANCE, TEXT_LINE_HEIGHT};

/// The size of a laid-out block of text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextExtent {
    /// Width of the widest line, in pixels (trailing spaces not counted).
    pub width: f64,
    /// Height of all the lines, in pixels: never less than one line.
    pub height: f64,
    /// Distance from the top of the block to the first line's baseline.
    pub ascent: f64,
    /// How many lines the text was laid out in.
    pub lines: u32,
}

/// Something that can lay text out in the bundled UI font and say how large
/// it came out.
pub trait TextMeasure {
    /// Measure `text` at `font_size` pixels. `\n` starts a new line; with a
    /// `wrap_width`, lines also break between words so that none is wider
    /// than it (a single word that is wider stays whole and sticks out).
    fn measure(
        &self,
        text: &str,
        font_size: f64,
        bold: bool,
        wrap_width: Option<f64>,
    ) -> TextExtent;
}

/// Measures by average character width ([`TEXT_AVG_ADVANCE`]). Within a few
/// percent for Latin text; not a measurement.
#[derive(Debug, Clone, Copy, Default)]
pub struct EstimatedText;

impl TextMeasure for EstimatedText {
    fn measure(
        &self,
        text: &str,
        font_size: f64,
        bold: bool,
        wrap_width: Option<f64>,
    ) -> TextExtent {
        // Bold digits and letters of the bundled font run about a tenth
        // wider than regular ones.
        let advance = font_size * TEXT_AVG_ADVANCE * if bold { 1.1 } else { 1.0 };
        let fit = wrap_width
            .filter(|w| *w > 0.0 && advance > 0.0)
            .map(|w| ((w / advance).floor() as usize).max(1));
        let (mut lines, mut widest) = (0u32, 0usize);
        for paragraph in text.split('\n') {
            let Some(fit) = fit else {
                lines += 1;
                widest = widest.max(paragraph.trim_end().chars().count());
                continue;
            };
            // Greedy word wrap, counting characters.
            let mut column = 0usize;
            lines += 1;
            for word in paragraph.split(' ') {
                let len = word.chars().count();
                if column > 0 && column + 1 + len > fit {
                    lines += 1;
                    column = len;
                } else {
                    column += len + usize::from(column > 0);
                }
                widest = widest.max(column);
            }
        }
        TextExtent {
            width: widest as f64 * advance,
            height: f64::from(lines.max(1)) * font_size * TEXT_LINE_HEIGHT,
            ascent: font_size * TEXT_ASCENT,
            lines: lines.max(1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_estimate_wraps_between_words() {
        let m = EstimatedText;
        let one = m.measure("aaaa bbbb cccc", 10.0, false, None);
        assert_eq!(one.lines, 1);
        assert!((one.width - 14.0 * 5.6).abs() < 1e-9);
        // Room for nine characters: "aaaa bbbb" then "cccc".
        let two = m.measure("aaaa bbbb cccc", 10.0, false, Some(9.0 * 5.6 + 0.1));
        assert_eq!(two.lines, 2);
        assert!((two.width - 9.0 * 5.6).abs() < 1e-9);
        assert!((two.height - 2.0 * 12.1).abs() < 1e-9);
        // A word wider than the box stays whole.
        let long = m.measure("abcdefghij", 10.0, false, Some(20.0));
        assert_eq!(long.lines, 1);
        assert!(long.width > 20.0);
        // Empty text is still one line tall.
        assert_eq!(m.measure("", 10.0, false, None).lines, 1);
    }
}
