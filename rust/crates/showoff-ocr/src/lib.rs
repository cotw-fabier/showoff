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
    /// [`reading_order`]). An image with no text gives no lines, not an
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

/// Put lines in reading order: top to bottom, then left to right. Lines
/// whose vertical centres are within half a line height of each other are
/// one row, whatever small tilt or baseline difference they have.
pub fn reading_order(mut lines: Vec<TextLine>) -> Vec<TextLine> {
    lines.sort_by(|a, b| a.bounds.center_y().total_cmp(&b.bounds.center_y()));
    let mut rows: Vec<Vec<TextLine>> = Vec::new();
    for line in lines {
        let same_row = rows
            .last()
            .and_then(|row| row.first())
            .is_some_and(|first| {
                let gap = (first.bounds.center_y() - line.bounds.center_y()).abs();
                gap < first.bounds.h.min(line.bounds.h) / 2.0
            });
        match rows.last_mut() {
            Some(row) if same_row => row.push(line),
            _ => rows.push(vec![line]),
        }
    }
    rows.into_iter()
        .flat_map(|mut row| {
            row.sort_by(|a, b| a.bounds.x.total_cmp(&b.bounds.x));
            row
        })
        .collect()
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
    fn reading_order_is_rows_top_to_bottom_then_left_to_right() {
        let lines = vec![
            line("bottom", 0.1, 0.8, 0.3, 0.05),
            line("right", 0.6, 0.11, 0.2, 0.05),
            line("left", 0.1, 0.1, 0.2, 0.05),
            line("middle", 0.1, 0.4, 0.5, 0.05),
        ];
        let ordered = reading_order(lines);
        assert_eq!(texts(&ordered), ["left", "right", "middle", "bottom"]);
        assert_eq!(joined(&ordered), "left\nright\nmiddle\nbottom");
    }

    #[test]
    fn lines_a_full_line_apart_are_separate_rows() {
        // Two columns whose rows are offset by a whole line stay in order
        // top to bottom rather than interleaving by x.
        let ordered = reading_order(vec![
            line("b", 0.5, 0.2, 0.2, 0.05),
            line("a", 0.1, 0.1, 0.2, 0.05),
        ]);
        assert_eq!(texts(&ordered), ["a", "b"]);
    }

    #[test]
    fn nothing_in_nothing_out() {
        assert!(reading_order(Vec::new()).is_empty());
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
