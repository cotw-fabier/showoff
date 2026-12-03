//! Text in a capture over `showoff-ocr`, and plain text on the pasteboard.
//!
//! The recognised text is the user's screen content: nothing here logs it.

use objc2::rc::autoreleasepool;
use objc2_app_kit::NSPasteboard;
use objc2_foundation::NSString;
use showoff_dest::{AlphaMode, PixelFormat};
use showoff_ocr::{Alpha, Image as OcrImage, OcrError, Pixels};
use showoff_types::{CoreError, ErrorCode, Rect, TextLine};

use crate::real::blocking;
use crate::services::{BoxFuture, TextImage, TextService};

/// The pasteboard type of plain text (`NSPasteboardTypeString`).
const PLAIN_TEXT: &str = "public.utf8-plain-text";

/// The platform's recognizer: Vision on macOS, `unsupported` elsewhere.
pub(crate) struct RealText;

impl TextService for RealText {
    fn available(&self) -> bool {
        cfg!(target_os = "macos")
    }

    fn recognize(&self, image: TextImage) -> BoxFuture<'_, Result<Vec<TextLine>, CoreError>> {
        Box::pin(blocking(move || {
            let recognizer = showoff_ocr::system();
            let lines = match &image {
                TextImage::Pixels(image) => {
                    let pixels = Pixels {
                        width: image.width_px,
                        height: image.height_px,
                        stride: image.stride,
                        format: match image.format {
                            PixelFormat::Bgra8 => showoff_ocr::PixelFormat::Bgra8,
                            PixelFormat::Rgba8 => showoff_ocr::PixelFormat::Rgba8,
                        },
                        alpha: match image.alpha {
                            AlphaMode::Opaque => Alpha::Opaque,
                            AlphaMode::Premultiplied => Alpha::Premultiplied,
                            AlphaMode::Straight => Alpha::Straight,
                        },
                        data: &image.data,
                    };
                    recognizer.recognize(OcrImage::Pixels(pixels))
                }
                TextImage::Encoded(bytes) => recognizer.recognize(OcrImage::Encoded(bytes)),
            }
            .map_err(ocr_error)?;
            Ok(lines
                .into_iter()
                .map(|line| TextLine {
                    text: line.text,
                    bounds: Rect {
                        x: line.bounds.x,
                        y: line.bounds.y,
                        w: line.bounds.w,
                        h: line.bounds.h,
                    },
                    confidence: line.confidence,
                })
                .collect())
        }))
    }
}

fn ocr_error(error: OcrError) -> CoreError {
    let code = match &error {
        OcrError::Unsupported(_) => ErrorCode::Unsupported,
        OcrError::InvalidImage(_) => ErrorCode::InvalidArgument,
        OcrError::Engine(_) => ErrorCode::Engine,
    };
    CoreError::new(code, error.to_string())
}

/// Replace the general pasteboard with plain text.
pub(crate) fn put_text(text: &str) -> Result<(), CoreError> {
    autoreleasepool(|_| {
        let pasteboard = NSPasteboard::generalPasteboard();
        pasteboard.clearContents();
        if pasteboard.setString_forType(&NSString::from_str(text), &NSString::from_str(PLAIN_TEXT))
        {
            Ok(())
        } else {
            Err(CoreError::new(
                ErrorCode::Platform,
                "the pasteboard refused the text",
            ))
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use showoff_dest::{Clipboard, ColorProfile, Image};

    use super::*;

    #[tokio::test]
    async fn a_blank_still_has_no_text() {
        // Generated pixels, never the screen: opaque white, BGRA.
        let image = Image::new(
            64,
            32,
            PixelFormat::Bgra8,
            AlphaMode::Opaque,
            vec![255; 64 * 32 * 4],
        )
        .unwrap()
        .with_color(ColorProfile::Srgb);
        let lines = RealText.recognize(TextImage::Pixels(image)).await.unwrap();
        assert!(lines.is_empty());
        let err = RealText
            .recognize(TextImage::Encoded(Arc::from(&b"not an image"[..])))
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }

    #[test]
    #[ignore = "replaces the clipboard (saved and restored); run with -- --ignored"]
    fn text_goes_on_the_clipboard_as_plain_text() {
        let clipboard = Clipboard::new();
        let saved = clipboard.snapshot();
        let result = put_text("Hello\nWorld");
        let read = clipboard.read(PLAIN_TEXT);
        clipboard.restore(&saved).unwrap();
        result.unwrap();
        assert_eq!(read.as_deref(), Some(&b"Hello\nWorld"[..]));
    }
}
