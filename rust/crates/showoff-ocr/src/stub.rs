//! Every target without a text engine yet (Windows and Linux get theirs
//! with those ports).

use crate::{Image, OcrError, TextLine, TextRecognizer};

/// Answers [`OcrError::Unsupported`] to everything.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnsupportedRecognizer;

impl TextRecognizer for UnsupportedRecognizer {
    fn recognize(&self, _image: Image<'_>) -> Result<Vec<TextLine>, OcrError> {
        Err(OcrError::Unsupported(std::env::consts::OS.to_owned()))
    }
}
