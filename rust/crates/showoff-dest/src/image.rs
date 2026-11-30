//! Pixel buffers as the encoders take them.

use std::sync::Arc;

use crate::error::DestError;

/// Byte order of one 8-bit-per-channel pixel in memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// Blue, green, red, alpha. What ScreenCaptureKit and IOSurface deliver.
    Bgra8,
    /// Red, green, blue, alpha.
    Rgba8,
}

/// What the fourth byte of a pixel means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlphaMode {
    /// Every pixel is opaque; the fourth byte is ignored and not written.
    /// A display or region capture.
    Opaque,
    /// Colour is already multiplied by alpha. A window capture with its
    /// shadow and rounded corners.
    Premultiplied,
    /// Colour and alpha are independent, as PNG stores them.
    Straight,
}

/// The colour space the pixel values are in.
///
/// Encoders never convert pixels. They tag the output so a reader shows the
/// same colours the display did.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum ColorProfile {
    /// Unknown. Nothing is embedded; readers assume sRGB.
    #[default]
    Unspecified,
    /// sRGB. PNG gets an `sRGB` chunk; JPEG and WebP get nothing, since
    /// sRGB is what an untagged file means.
    Srgb,
    /// Display P3, the space of every built-in Apple display. The system's
    /// Display P3 ICC profile is embedded.
    DisplayP3,
    /// Any other space, as ICC profile bytes, embedded as given.
    Icc(Arc<[u8]>),
}

/// A borrowed pixel buffer. Rows run top to bottom, `stride` bytes apart.
#[derive(Clone, Copy, Debug)]
pub struct ImageRef<'a> {
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// Bytes from the start of one row to the start of the next; at least
    /// `width_px * 4`.
    pub stride: usize,
    /// Channel order.
    pub format: PixelFormat,
    /// Meaning of the alpha byte.
    pub alpha: AlphaMode,
    /// Colour space of the values.
    pub color: &'a ColorProfile,
    /// The pixels: at least `stride * (height_px - 1) + width_px * 4` bytes.
    pub data: &'a [u8],
}

impl<'a> ImageRef<'a> {
    /// Checks that the buffer is large enough for the declared geometry.
    pub fn validate(&self) -> Result<(), DestError> {
        let (w, h) = (self.width_px as usize, self.height_px as usize);
        if w == 0 || h == 0 {
            return Err(DestError::InvalidImage(format!("empty image {w}x{h}")));
        }
        let row = w
            .checked_mul(4)
            .ok_or_else(|| DestError::InvalidImage("width overflows".into()))?;
        if self.stride < row {
            return Err(DestError::InvalidImage(format!(
                "stride {} is less than {row} bytes for width {w}",
                self.stride
            )));
        }
        let need = self
            .stride
            .checked_mul(h - 1)
            .and_then(|n| n.checked_add(row))
            .ok_or_else(|| DestError::InvalidImage("size overflows".into()))?;
        if self.data.len() < need {
            return Err(DestError::InvalidImage(format!(
                "{} bytes given, {need} needed for {w}x{h} at stride {}",
                self.data.len(),
                self.stride
            )));
        }
        Ok(())
    }

    /// Row `y` as exactly `width_px * 4` bytes. Call [`ImageRef::validate`]
    /// first; `y` must be below `height_px`.
    pub fn row(&self, y: usize) -> &'a [u8] {
        let start = y * self.stride;
        &self.data[start..start + self.width_px as usize * 4]
    }
}

/// An owned pixel buffer.
#[derive(Clone, Debug)]
pub struct Image {
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// Bytes from one row to the next.
    pub stride: usize,
    /// Channel order.
    pub format: PixelFormat,
    /// Meaning of the alpha byte.
    pub alpha: AlphaMode,
    /// Colour space of the values.
    pub color: ColorProfile,
    /// The pixels.
    pub data: Vec<u8>,
}

impl Image {
    /// Wraps a tightly packed buffer (`stride == width_px * 4`), tagged
    /// [`ColorProfile::Unspecified`]. Fails if the length does not match.
    pub fn new(
        width_px: u32,
        height_px: u32,
        format: PixelFormat,
        alpha: AlphaMode,
        data: Vec<u8>,
    ) -> Result<Self, DestError> {
        let image = Self {
            width_px,
            height_px,
            stride: width_px as usize * 4,
            format,
            alpha,
            color: ColorProfile::Unspecified,
            data,
        };
        image.as_ref().validate()?;
        Ok(image)
    }

    /// Sets the colour profile.
    pub fn with_color(mut self, color: ColorProfile) -> Self {
        self.color = color;
        self
    }

    /// Borrows the buffer for an encoder.
    pub fn as_ref(&self) -> ImageRef<'_> {
        ImageRef {
            width_px: self.width_px,
            height_px: self.height_px,
            stride: self.stride,
            format: self.format,
            alpha: self.alpha,
            color: &self.color,
            data: &self.data,
        }
    }
}
