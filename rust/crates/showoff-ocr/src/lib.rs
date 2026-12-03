//! Text in a picture, read on the device with the operating system's own
//! engine.
//!
//! One interface, [`TextRecognizer`]: an image in, lines out, each with its
//! text, its box (fractions of the picture, origin at the top left) and a
//! confidence. [`system`] returns the platform's recognizer: Vision
//! (`VNRecognizeTextRequest`) on macOS, and on every other target one that
//! answers [`OcrError::Unsupported`] (Windows and Linux backends come with
//! those ports). Nothing is sent anywhere and no model is shipped.
//!
//! Recognised text is the user's screen content: this crate never logs it.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(not(target_os = "macos"))]
mod stub;

#[cfg(target_os = "macos")]
pub use mac::VisionRecognizer;
#[cfg(not(target_os = "macos"))]
pub use stub::UnsupportedRecognizer;

/// A rectangle as fractions of the picture's width and height, origin at the
/// top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NormRect {
    /// Left edge, 0 to 1.
    pub x: f64,
    /// Top edge, 0 to 1.
    pub y: f64,
    /// Width, 0 to 1.
    pub w: f64,
    /// Height, 0 to 1.
    pub h: f64,
}

impl NormRect {
    fn center_y(&self) -> f64 {
        self.y + self.h / 2.0
    }

    fn right(&self) -> f64 {
        self.x + self.w
    }

    fn union(&self, other: &NormRect) -> NormRect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        NormRect {
            x,
            y,
            w: self.right().max(other.right()) - x,
            h: (self.y + self.h).max(other.y + other.h) - y,
        }
    }
}

/// One line of recognised text.
#[derive(Debug, Clone, PartialEq)]
pub struct TextLine {
    /// The text (the engine's best candidate).
    pub text: String,
    /// Where it is in the picture.
    pub bounds: NormRect,
    /// The engine's confidence, 0 to 1.
    pub confidence: f32,
}

/// How a pixel's four bytes are laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// Blue, green, red, alpha (what ScreenCaptureKit delivers).
    Bgra8,
    /// Red, green, blue, alpha.
    Rgba8,
}

/// What the alpha byte means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alpha {
    /// Ignored: every pixel is opaque.
    Opaque,
    /// Colour is multiplied by alpha.
    Premultiplied,
    /// Colour is not multiplied by alpha.
    Straight,
}

/// Borrowed pixels: 8 bits a channel, four channels, sRGB.
#[derive(Debug, Clone, Copy)]
pub struct Pixels<'a> {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Bytes from the start of one row to the start of the next.
    pub stride: usize,
    /// Channel order.
    pub format: PixelFormat,
    /// What alpha means.
    pub alpha: Alpha,
    /// At least `stride * (height - 1) + width * 4` bytes.
    pub data: &'a [u8],
}

impl Pixels<'_> {
    /// Check that the geometry and the buffer agree.
    pub fn validate(&self) -> Result<(), OcrError> {
        if self.width == 0 || self.height == 0 {
            return Err(OcrError::InvalidImage("the image is empty".to_owned()));
        }
        let row = self.width as usize * 4;
        if self.stride < row {
            return Err(OcrError::InvalidImage(format!(
                "stride {} is less than a row of {row} bytes",
                self.stride
            )));
        }
        let needed = self.stride * (self.height as usize - 1) + row;
        if self.data.len() < needed {
            return Err(OcrError::InvalidImage(format!(
                "{} bytes for a {}x{} image that needs {needed}",
                self.data.len(),
                self.width,
                self.height
            )));
        }
        Ok(())
    }
}

/// A picture to read.
#[derive(Debug, Clone, Copy)]
pub enum Image<'a> {
    /// Decoded pixels.
    Pixels(Pixels<'a>),
    /// An encoded image file (PNG, JPEG, HEIC, TIFF, …: whatever the
    /// platform decodes).
    Encoded(&'a [u8]),
}

/// Why recognition failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OcrError {
    /// This platform has no text recognition.
    #[error("text recognition is not available on this platform: {0}")]
    Unsupported(String),
    /// The image could not be read.
    #[error("the image cannot be read: {0}")]
    InvalidImage(String),
    /// The engine failed.
    #[error("text recognition failed: {0}")]
    Engine(String),
}

/// Reads the text in a picture.
pub trait TextRecognizer: Send + Sync {
    /// The lines of text in `image`, in reading order (see
    /// [`assemble_lines`]). An image with no text gives no lines, not an
    /// error. Blocks for as long as recognition takes (a few hundred ms for
    /// a full display): call it off any async runtime's worker threads.
    fn recognize(&self, image: Image<'_>) -> Result<Vec<TextLine>, OcrError>;
}

/// The platform's recognizer.
pub fn system() -> Box<dyn TextRecognizer> {
    #[cfg(target_os = "macos")]
    {
        Box::new(VisionRecognizer)
    }
    #[cfg(not(target_os = "macos"))]
    {
        Box::new(UnsupportedRecognizer)
    }
}

/// Pieces overlapping vertically by at least this fraction of the shorter
/// one (or of the row) are on one visual row.
const SAME_ROW: f64 = 0.5;
/// A horizontal gap wider than this many line heights splits a row into
/// separate lines: a table's columns, not words of one sentence.
const COLUMN_GAP: f64 = 4.0;
/// Pieces overlapping horizontally by more than this fraction of the
/// narrower one are two readings of the same words.
const SAME_WORDS: f64 = 0.5;
/// The fewest letters a piece's end must share with the next piece's start
/// to be taken as the same words read twice.
const MIN_SHARED: usize = 3;

/// Put the engine's pieces of text back together into lines, in reading
/// order.
///
/// An engine may return one visual line as several pieces (Vision does for
/// small or widely spaced text), some of them overlapping or repeating each
/// other. Here:
///
/// 1. pieces that overlap vertically by at least half the shorter height are
///    one visual row;
/// 2. in a row, a piece that repeats another it overlaps (contained in it,
///    or sharing its start with the other's end) is dropped or merged;
/// 3. the rest are joined left to right with single spaces, except across a
///    gap wider than 4 line heights, which separates columns (a table's):
///    each side is its own line;
/// 4. rows go top to bottom, the lines in a row left to right.
///
/// Each line gets the union of its pieces' boxes and their confidence
/// averaged by length. `aspect` is the picture's width over its height, so
/// a horizontal gap can be measured in line heights.
pub fn assemble_lines(pieces: Vec<TextLine>, aspect: f64) -> Vec<TextLine> {
    let aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect
    } else {
        1.0
    };
    let rows = rows_of(pieces);

    let mut lines = Vec::new();
    for row in rows {
        let height = row.height();
        let mut pieces = row.pieces;
        pieces.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
        let mut segment: Vec<TextLine> = Vec::new();
        for piece in without_repeats(pieces) {
            let split = segment.last().is_some_and(|last| {
                (piece.bounds.x - last.bounds.right()) * aspect > COLUMN_GAP * height
            });
            if split {
                lines.push(join(std::mem::take(&mut segment)));
            }
            segment.push(piece);
        }
        if !segment.is_empty() {
            lines.push(join(segment));
        }
    }
    lines
}

/// `pieces` (empty and degenerate ones left out) grouped into visual rows,
/// top to bottom: a piece joins the row it overlaps vertically the most, by
/// at least [`SAME_ROW`].
fn rows_of(pieces: Vec<TextLine>) -> Vec<Row> {
    let mut pieces: Vec<TextLine> = pieces
        .into_iter()
        .filter(|p| {
            let b = p.bounds;
            !p.text.trim().is_empty()
                && [b.x, b.y, b.w, b.h].iter().all(|v| v.is_finite())
                && b.w > 0.0
                && b.h > 0.0
        })
        .collect();
    pieces.sort_by(|a, b| a.bounds.center_y().total_cmp(&b.bounds.center_y()));
    let mut rows: Vec<Row> = Vec::new();
    for piece in pieces {
        let best = rows
            .iter()
            .enumerate()
            .map(|(i, row)| (i, row.overlap(&piece.bounds)))
            .filter(|&(_, overlap)| overlap >= SAME_ROW)
            .max_by(|a, b| a.1.total_cmp(&b.1));
        match best {
            Some((i, _)) => rows[i].push(piece),
            None => rows.push(Row::new(piece)),
        }
    }
    rows.sort_by(|a, b| a.center().total_cmp(&b.center()));
    rows
}

/// Of two readings of the same picture, each already assembled (see
/// [`assemble_lines`]), the better one row by row.
///
/// Vision does not read every row best at the same size: enlarging small
/// text recovers words the first reading lost or split, but can, now and
/// then, lose a word the first reading had. Rows of the two readings that
/// overlap vertically (directly or through another row) form a group; of a
/// group, the reading with more letters (weighted by confidence) is kept,
/// `second` on a tie. A row only one reading found is kept.
pub fn best_rows(first: Vec<TextLine>, second: Vec<TextLine>) -> Vec<TextLine> {
    let first = rows_of(first);
    let second = rows_of(second);
    // Group rows of the two readings that overlap, directly or through
    // another row, and keep the reading that found more in each group.
    let n = first.len();
    let mut group: Vec<usize> = (0..n + second.len()).collect();
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    for (i, a) in first.iter().enumerate() {
        for (j, b) in second.iter().enumerate() {
            if a.overlap_row(b) >= SAME_ROW {
                let (ra, rb) = (root(&mut group, i), root(&mut group, n + j));
                group[ra] = rb;
            }
        }
    }
    let mut score = vec![(0.0_f64, 0.0_f64); group.len()];
    for (i, row) in first.iter().enumerate() {
        score[root(&mut group, i)].0 += row.score();
    }
    for (j, row) in second.iter().enumerate() {
        score[root(&mut group, n + j)].1 += row.score();
    }
    let mut kept: Vec<Row> = Vec::new();
    for (i, row) in first.into_iter().enumerate() {
        let (a, b) = score[root(&mut group, i)];
        if a > b {
            kept.push(row);
        }
    }
    for (j, row) in second.into_iter().enumerate() {
        let (a, b) = score[root(&mut group, n + j)];
        if a <= b {
            kept.push(row);
        }
    }
    kept.sort_by(|a, b| a.center().total_cmp(&b.center()));
    kept.into_iter()
        .flat_map(|row| {
            let mut lines = row.pieces;
            lines.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
            lines
        })
        .collect()
}

/// One visual row being gathered: its pieces and their mean top and bottom.
struct Row {
    pieces: Vec<TextLine>,
    tops: f64,
    bottoms: f64,
}

impl Row {
    fn new(piece: TextLine) -> Self {
        let mut row = Row {
            pieces: Vec::new(),
            tops: 0.0,
            bottoms: 0.0,
        };
        row.push(piece);
        row
    }

    fn push(&mut self, piece: TextLine) {
        self.tops += piece.bounds.y;
        self.bottoms += piece.bounds.y + piece.bounds.h;
        self.pieces.push(piece);
    }

    fn top(&self) -> f64 {
        self.tops / self.pieces.len() as f64
    }

    fn bottom(&self) -> f64 {
        self.bottoms / self.pieces.len() as f64
    }

    fn height(&self) -> f64 {
        self.bottom() - self.top()
    }

    fn center(&self) -> f64 {
        (self.top() + self.bottom()) / 2.0
    }

    /// The vertical overlap with another row, as for [`Row::overlap`].
    fn overlap_row(&self, other: &Row) -> f64 {
        let band = NormRect {
            x: 0.0,
            y: other.top(),
            w: 1.0,
            h: other.height(),
        };
        self.overlap(&band)
    }

    /// Letters and digits found, each counted at its confidence.
    fn score(&self) -> f64 {
        self.pieces
            .iter()
            .map(|p| letters(&p.text).len() as f64 * f64::from(p.confidence))
            .sum()
    }

    /// The vertical overlap with `b` as a fraction of the shorter of the two.
    fn overlap(&self, b: &NormRect) -> f64 {
        let shared = self.bottom().min(b.y + b.h) - self.top().max(b.y);
        let shorter = self.height().min(b.h);
        if shorter <= 0.0 {
            0.0
        } else {
            shared / shorter
        }
    }
}

/// The pieces of one row, sorted by `x`, with repeats dropped or merged.
fn without_repeats(pieces: Vec<TextLine>) -> Vec<TextLine> {
    let mut kept: Vec<TextLine> = Vec::new();
    for piece in pieces {
        let Some(last) = kept.last_mut() else {
            kept.push(piece);
            continue;
        };
        let overlap =
            last.bounds.right().min(piece.bounds.right()) - last.bounds.x.max(piece.bounds.x);
        if overlap <= 0.0 {
            kept.push(piece);
            continue;
        }
        let same_place = overlap / last.bounds.w.min(piece.bounds.w) > SAME_WORDS;
        let (a, b) = (letters(&last.text), letters(&piece.text));
        if same_place && contains(&a, &b) {
            last.bounds = last.bounds.union(&piece.bounds);
            continue;
        }
        if let Some(rest) = after_shared(last, &piece, overlap) {
            let text = format!("{} {}", last.text.trim_end(), rest.trim_start());
            last.text = text.trim_end().to_owned();
            last.bounds = last.bounds.union(&piece.bounds);
            last.confidence = last.confidence.min(piece.confidence);
            continue;
        }
        if same_place && contains(&b, &a) {
            let bounds = last.bounds.union(&piece.bounds);
            *last = TextLine { bounds, ..piece };
            continue;
        }
        if same_place {
            // Two different readings of the same place: keep the surer one.
            let better = (piece.confidence, b.len()) > (last.confidence, a.len());
            let bounds = last.bounds.union(&piece.bounds);
            if better {
                *last = piece;
            }
            last.bounds = bounds;
            continue;
        }
        kept.push(piece);
    }
    kept
}

/// When the end of `a` and the start of `b` are the same letters (at least
/// [`MIN_SHARED`]) and their boxes overlap by about that much, the text of
/// `b` after them.
fn after_shared<'b>(a: &TextLine, b: &'b TextLine, overlap: f64) -> Option<&'b str> {
    let (la, lb) = (letters(&a.text), letters(&b.text));
    let per_letter = b.bounds.w / lb.len().max(1) as f64;
    let longest = la.len().min(lb.len().saturating_sub(1));
    let shared = (MIN_SHARED..=longest)
        .rev()
        .find(|&k| la[la.len() - k..] == lb[..k] && overlap >= 0.5 * k as f64 * per_letter)?;
    let mut seen = 0;
    for (i, c) in b.text.char_indices() {
        if c.is_alphanumeric() {
            seen += 1;
            if seen == shared {
                return Some(&b.text[i + c.len_utf8()..]);
            }
        }
    }
    None
}

/// The letters and digits of `text`, lower case: what two readings of the
/// same words agree on, whatever spaces and punctuation each saw.
fn letters(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn contains(haystack: &[char], needle: &[char]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// Pieces of one line, left to right, as one line.
fn join(pieces: Vec<TextLine>) -> TextLine {
    let mut text = String::new();
    let mut bounds: Option<NormRect> = None;
    let (mut weighted, mut weight) = (0.0_f64, 0.0_f64);
    for piece in &pieces {
        let part = piece.text.trim();
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(part);
        bounds = Some(bounds.map_or(piece.bounds, |b| b.union(&piece.bounds)));
        let n = part.chars().count().max(1) as f64;
        weighted += f64::from(piece.confidence) * n;
        weight += n;
    }
    TextLine {
        text,
        bounds: bounds.unwrap_or(NormRect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
        }),
        confidence: if weight > 0.0 {
            (weighted / weight) as f32
        } else {
            0.0
        },
    }
}

/// The lines' texts joined with newlines.
pub fn joined(lines: &[TextLine]) -> String {
    lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, y: f64, w: f64, h: f64) -> TextLine {
        TextLine {
            text: text.to_owned(),
            bounds: NormRect { x, y, w, h },
            confidence: 1.0,
        }
    }

    fn texts(lines: &[TextLine]) -> Vec<&str> {
        lines.iter().map(|l| l.text.as_str()).collect()
    }

    #[test]
    fn far_apart_pieces_are_rows_top_to_bottom_then_left_to_right() {
        let lines = vec![
            line("bottom", 0.1, 0.8, 0.3, 0.05),
            line("right", 0.6, 0.11, 0.2, 0.05),
            line("left", 0.1, 0.1, 0.2, 0.05),
            line("middle", 0.1, 0.4, 0.5, 0.05),
        ];
        let ordered = assemble_lines(lines, 1.0);
        assert_eq!(texts(&ordered), ["left", "right", "middle", "bottom"]);
        assert_eq!(joined(&ordered), "left\nright\nmiddle\nbottom");
    }

    #[test]
    fn lines_a_full_line_apart_are_separate_rows() {
        // Two columns whose rows are offset by a whole line stay in order
        // top to bottom rather than interleaving by x.
        let ordered = assemble_lines(
            vec![
                line("b", 0.5, 0.2, 0.2, 0.05),
                line("a", 0.1, 0.1, 0.2, 0.05),
            ],
            1.0,
        );
        assert_eq!(texts(&ordered), ["a", "b"]);
    }

    fn sure(text: &str, x: f64, y: f64, w: f64, h: f64, confidence: f32) -> TextLine {
        TextLine {
            confidence,
            ..line(text, x, y, w, h)
        }
    }

    #[test]
    fn pieces_of_one_visual_line_are_joined_with_spaces() {
        // What Vision gave for the bug report's first lines at 1x: words in
        // pieces, the boxes' tops and heights jittering by a few pixels.
        // A 686 x 172 picture.
        let aspect = 686.0 / 172.0;
        let lines = assemble_lines(
            vec![
                sure("Worth", 0.0174, 0.0575, 0.0613, 0.0710, 1.0),
                sure("knowing", 0.0787, 0.0581, 0.0933, 0.0814, 0.5),
                sure("- Bar lag", 0.0175, 0.1512, 0.1137, 0.0930, 1.0),
                line("in", 0.1283, 0.1512, 0.0321, 0.0814),
                line("scripted runs: the bar", 0.1633, 0.1628, 0.2711, 0.0698),
                line(
                    "sometimes redrew late after",
                    0.4315,
                    0.1512,
                    0.3265,
                    0.0814,
                ),
                line("an injected key,", 0.7609, 0.1512, 0.1924, 0.0930),
                line("once", 0.0408, 0.2674, 0.0496, 0.0581),
                line("not until the", 0.0933, 0.2558, 0.1603, 0.0698),
            ],
            aspect,
        );
        assert_eq!(
            texts(&lines),
            [
                "Worth knowing",
                "- Bar lag in scripted runs: the bar sometimes redrew late after an injected key,",
                "once not until the",
            ]
        );
        // The union of the pieces' boxes.
        let b = lines[0].bounds;
        assert!((b.x - 0.0174).abs() < 1e-9 && (b.y - 0.0575).abs() < 1e-9);
        assert!((b.x + b.w - 0.172).abs() < 1e-9);
        assert!((b.y + b.h - (0.0581 + 0.0814)).abs() < 1e-9);
        // Confidence averaged by length: 5 letters at 1.0, 7 at 0.5.
        assert!((lines[0].confidence - (5.0 + 3.5) / 12.0).abs() < 1e-6);
    }

    #[test]
    fn a_repeated_reading_is_dropped_or_merged() {
        let lines = assemble_lines(
            vec![
                // A piece contained in a longer one over the same place.
                line("bar ever seems a beat", 0.04, 0.36, 0.30, 0.07),
                line("seems", 0.14, 0.36, 0.065, 0.07),
                // A piece whose end is the next piece's start.
                line("- Bar lag in", 0.02, 0.15, 0.14, 0.09),
                line("Bar lag in scripted runs: the bar", 0.03, 0.15, 0.40, 0.09),
                // The same piece twice.
                line("tests,", 0.80, 0.50, 0.07, 0.08),
                line("Tests: I reran", 0.02, 0.50, 0.20, 0.08),
                line("tests,", 0.80, 0.505, 0.07, 0.08),
            ],
            4.0,
        );
        assert_eq!(
            texts(&lines),
            [
                "- Bar lag in scripted runs: the bar",
                "bar ever seems a beat",
                "Tests: I reran",
                "tests,",
            ]
        );
    }

    #[test]
    fn a_different_reading_of_the_same_place_keeps_the_surer_one() {
        let lines = assemble_lines(
            vec![
                sure("armed. 99", 0.70, 0.44, 0.12, 0.09, 0.5),
                sure("armed. go", 0.70, 0.44, 0.12, 0.09, 0.9),
            ],
            4.0,
        );
        assert_eq!(texts(&lines), ["armed. go"]);
    }

    #[test]
    fn words_that_merely_touch_are_both_kept() {
        // "the" then "then": the boxes touch, the letters "the" repeat, but
        // the overlap is far less than three letters wide.
        let lines = assemble_lines(
            vec![
                line("on the", 0.10, 0.2, 0.06, 0.05),
                line("then", 0.159, 0.2, 0.04, 0.05),
            ],
            4.0,
        );
        assert_eq!(texts(&lines), ["on the then"]);
    }

    #[test]
    fn a_wide_gap_separates_columns() {
        // Two pieces on one row 6 line heights apart are two lines; pieces a
        // word apart are one.
        let aspect = 2.0;
        let lines = assemble_lines(
            vec![
                line("Breakfast", 0.60, 0.20, 0.15, 0.05),
                line("Monday", 0.05, 0.21, 0.10, 0.05),
                line("morning", 0.16, 0.20, 0.12, 0.05),
            ],
            aspect,
        );
        assert_eq!(texts(&lines), ["Monday morning", "Breakfast"]);
    }

    #[test]
    fn rows_need_real_vertical_overlap() {
        // Lines of text 1.2 line heights apart never merge, even when a
        // piece is a little taller than the rest.
        let lines = assemble_lines(
            vec![
                line("first line", 0.05, 0.10, 0.4, 0.05),
                line("second", 0.05, 0.16, 0.2, 0.06),
                line("line", 0.26, 0.162, 0.1, 0.05),
            ],
            2.0,
        );
        assert_eq!(texts(&lines), ["first line", "second line"]);
    }

    #[test]
    fn nothing_in_nothing_out() {
        assert!(assemble_lines(Vec::new(), 1.0).is_empty());
        assert_eq!(joined(&[]), "");
    }

    #[test]
    fn pixels_are_checked() {
        let data = [0u8; 16];
        let good = Pixels {
            width: 2,
            height: 2,
            stride: 8,
            format: PixelFormat::Bgra8,
            alpha: Alpha::Opaque,
            data: &data,
        };
        assert!(good.validate().is_ok());
        assert!(Pixels { width: 0, ..good }.validate().is_err());
        assert!(Pixels { stride: 4, ..good }.validate().is_err());
        assert!(Pixels { height: 3, ..good }.validate().is_err());
    }
}
