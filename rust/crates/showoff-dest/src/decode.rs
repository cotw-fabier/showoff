//! Reading image files through ImageIO (M4 import).

use std::path::Path;

use crate::error::DestError;
use crate::image::Image;

/// The largest side, in pixels, an imported image may have (the M4
/// contract's `too_large`).
pub const MAX_IMAGE_SIDE_PX: u32 = 16384;

/// An image file, decoded.
#[derive(Clone, Debug)]
pub struct Decoded {
    /// The pixels: RGBA, premultiplied (or opaque), converted to sRGB, the
    /// file's orientation applied. The first frame of an animation.
    pub image: Image,
    /// ImageIO's type identifier for the file, for example `public.png`.
    pub uti: String,
}

/// Decode the image file at `path` (PNG, JPEG, HEIC, TIFF, WebP, GIF, …).
///
/// The file's colour profile is honoured: the pixels are converted to sRGB
/// and tagged so. EXIF orientation is applied. A file that is not an image
/// is [`DestError::UnsupportedFormat`]; one with a side over `max_side_px`
/// (after orientation) is [`DestError::TooLarge`], found before decoding.
pub fn decode_image(path: &Path, max_side_px: u32) -> Result<Decoded, DestError> {
    if !path.is_file() {
        let error = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
        return Err(DestError::io(path, error));
    }
    crate::sys::imageio_decode(path, max_side_px)
}
