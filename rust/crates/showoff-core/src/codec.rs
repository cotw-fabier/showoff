//! Encoding and decoding stills, off the runtime's worker threads.

use std::sync::Arc;

use showoff_dest::{AlphaMode, ColorProfile, Image, PixelFormat};
use showoff_types::{CoreError, ErrorCode, StillFormat};

use crate::real::{dest_error, dest_format};

/// Encode `image` in a blocking task. Gives the image back with the bytes,
/// so the caller can go on using it without a copy.
pub(crate) async fn encode(
    image: Image,
    format: StillFormat,
    quality: u8,
) -> Result<(Image, Arc<[u8]>), CoreError> {
    let work = move || {
        let bytes = showoff_dest::encode(image.as_ref(), dest_format(format), quality)
            .map_err(dest_error)?;
        Ok((image, Arc::<[u8]>::from(bytes)))
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(e) => Err(CoreError::new(
            ErrorCode::Internal,
            format!("the encoder task failed: {e}"),
        )),
    }
}

/// Decode a PNG the library holds into straight-alpha RGBA (or opaque RGBX).
/// Blocks. Captures are stored as sRGB, so that is what the result is tagged.
pub(crate) fn decode_png(bytes: &[u8]) -> Result<Image, CoreError> {
    let bad = |e: String| CoreError::new(ErrorCode::Io, format!("the capture's PNG: {e}"));
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| bad(e.to_string()))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| bad("too large".to_owned()))?;
    let mut buffer = vec![0u8; size];
    let frame = reader
        .next_frame(&mut buffer)
        .map_err(|e| bad(e.to_string()))?;
    buffer.truncate(frame.buffer_size());
    let pixels = frame.width as usize * frame.height as usize;
    let (data, alpha) = match frame.color_type {
        png::ColorType::Rgba => (buffer, AlphaMode::Straight),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(pixels * 4);
            for [r, g, b] in buffer.as_chunks::<3>().0 {
                out.extend_from_slice(&[*r, *g, *b, 255]);
            }
            (out, AlphaMode::Opaque)
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(pixels * 4);
            for g in &buffer {
                out.extend_from_slice(&[*g, *g, *g, 255]);
            }
            (out, AlphaMode::Opaque)
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(pixels * 4);
            for [g, a] in buffer.as_chunks::<2>().0 {
                out.extend_from_slice(&[*g, *g, *g, *a]);
            }
            (out, AlphaMode::Straight)
        }
        png::ColorType::Indexed => return Err(bad("still indexed after expansion".to_owned())),
    };
    Ok(
        Image::new(frame.width, frame.height, PixelFormat::Rgba8, alpha, data)
            .map_err(dest_error)?
            .with_color(ColorProfile::Srgb),
    )
}

/// A picture the engine rendered (straight RGBA, sRGB) as an image the
/// encoders take. One with no transparency is marked opaque, so it encodes
/// without an alpha channel, like the capture it came from.
pub(crate) fn from_engine(image: showoff_craft::Image) -> Result<Image, CoreError> {
    let opaque = image.rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255);
    let alpha = if opaque {
        AlphaMode::Opaque
    } else {
        AlphaMode::Straight
    };
    Ok(Image::new(
        image.width_px,
        image.height_px,
        PixelFormat::Rgba8,
        alpha,
        image.rgba,
    )
    .map_err(dest_error)?
    .with_color(ColorProfile::Srgb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_png_round_trips_with_and_without_alpha() {
        for alpha in [AlphaMode::Opaque, AlphaMode::Straight] {
            let data = vec![10, 20, 30, 255, 40, 50, 60, 128];
            let image = Image::new(2, 1, PixelFormat::Rgba8, alpha, data.clone()).unwrap();
            let (_, png) = encode(image, StillFormat::Png, 90).await.unwrap();
            let back = decode_png(&png).unwrap();
            assert_eq!((back.width_px, back.height_px), (2, 1));
            assert_eq!(back.alpha, alpha);
            let expected = match alpha {
                AlphaMode::Opaque => vec![10, 20, 30, 255, 40, 50, 60, 255],
                _ => data,
            };
            assert_eq!(back.data, expected);
        }
        assert_eq!(decode_png(b"not a png").unwrap_err().code, ErrorCode::Io);
    }
}
