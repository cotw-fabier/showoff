//! PNG, JPEG and WebP encoding of a pixel buffer.
//!
//! The defaults were chosen by measurement; see
//! `docs/notes/20261130153507-3.md` and `examples/dest_demo.rs bench`.

use std::borrow::Cow;

use crate::error::DestError;
use crate::image::{AlphaMode, ColorProfile, ImageRef, PixelFormat};
use crate::sys;

/// A still image file format.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// PNG, lossless.
    Png,
    /// JPEG, lossy, no transparency (flattened onto white).
    Jpeg,
    /// WebP, lossless.
    WebP,
}

impl Format {
    /// File extension without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::WebP => "webp",
        }
    }

    /// Uniform type identifier, as the pasteboard and ImageIO name it.
    pub fn uti(self) -> &'static str {
        match self {
            Format::Png => "public.png",
            Format::Jpeg => "public.jpeg",
            Format::WebP => "org.webmproject.webp",
        }
    }

    /// Parses the contract's names (`png`, `jpeg`, `webp`) and common file
    /// extensions, ignoring case.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.to_ascii_lowercase().as_str() {
            "png" => Some(Format::Png),
            "jpeg" | "jpg" => Some(Format::Jpeg),
            "webp" => Some(Format::WebP),
            _ => None,
        }
    }
}

/// How hard the PNG compressor works.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PngDeflate {
    /// `fdeflate`: a fixed Huffman table tuned for filtered PNG rows. By far
    /// the fastest, with files somewhat larger than zlib level 6.
    UltraFast,
    /// zlib-style compression at level 1 (fast) to 9 (small).
    Level(u8),
}

/// The PNG row filter applied before compression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PngFilter {
    /// No filter.
    None,
    /// Difference from the pixel to the left.
    Sub,
    /// Difference from the pixel above.
    Up,
    /// Paeth predictor.
    Paeth,
    /// Tries every filter on each row and keeps the best by a cheap heuristic.
    Adaptive,
}

/// PNG settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PngOptions {
    /// Compressor.
    pub deflate: PngDeflate,
    /// Row filter.
    pub filter: PngFilter,
}

impl PngOptions {
    /// The default, and what the capture path uses: about 9 ms for
    /// 3440x1440 and 26 ms for 5120x2880 on an M4 Max, with files within
    /// roughly 10 % of ImageIO's, which takes 14 times as long.
    pub const FAST: Self = Self {
        deflate: PngDeflate::UltraFast,
        filter: PngFilter::Paeth,
    };
    /// For "save as", where a smaller file (about 20 % smaller) is worth
    /// some 35 times the encode time.
    pub const SMALL: Self = Self {
        deflate: PngDeflate::Level(6),
        filter: PngFilter::Adaptive,
    };
}

impl Default for PngOptions {
    fn default() -> Self {
        Self::FAST
    }
}

/// Everything an encode can be told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodeOptions {
    /// JPEG quality, 1 to 100. Ignored by PNG and WebP (both lossless).
    pub quality: u8,
    /// PNG settings.
    pub png: PngOptions,
}

/// JPEG quality used when the caller gives none.
pub const DEFAULT_JPEG_QUALITY: u8 = 90;

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            quality: DEFAULT_JPEG_QUALITY,
            png: PngOptions::default(),
        }
    }
}

/// Encodes `image` with the default settings. `quality` (1 to 100) applies
/// to JPEG only.
pub fn encode(image: ImageRef<'_>, format: Format, quality: u8) -> Result<Vec<u8>, DestError> {
    encode_with(
        image,
        format,
        &EncodeOptions {
            quality,
            ..EncodeOptions::default()
        },
    )
}

/// Encodes `image` with explicit settings.
///
/// PNG is written by the pure-Rust `png` crate, JPEG by Apple's ImageIO and
/// WebP (lossless) by the pure-Rust `image-webp`; each was the fastest
/// measured for its format.
///
/// The colour profile is embedded, never applied: pixel values pass through
/// unchanged. Premultiplied input is un-premultiplied for PNG and WebP; JPEG
/// has no alpha and is flattened onto white.
pub fn encode_with(
    image: ImageRef<'_>,
    format: Format,
    options: &EncodeOptions,
) -> Result<Vec<u8>, DestError> {
    image.validate()?;
    match format {
        Format::Png => encode_png(image, &options.png),
        Format::Jpeg => encode_imageio(image, Format::Jpeg, options.quality),
        Format::WebP => encode_webp(image),
    }
}

/// Encodes through Apple's ImageIO: PNG or JPEG (`quality` 1 to 100, JPEG
/// only). [`encode_with`] already uses this for JPEG; it is public so the
/// PNG path can be measured against the default encoder.
pub fn encode_imageio(
    image: ImageRef<'_>,
    format: Format,
    quality: u8,
) -> Result<Vec<u8>, DestError> {
    image.validate()?;
    match format {
        Format::Png => sys::imageio_encode(image, format.uti(), None).map_err(DestError::Encode),
        Format::Jpeg => {
            let quality = Some(f64::from(quality.clamp(1, 100)) / 100.0);
            if image.alpha == AlphaMode::Opaque {
                return sys::imageio_encode(image, format.uti(), quality)
                    .map_err(DestError::Encode);
            }
            // Flatten here so the matte is ours (white), not ImageIO's.
            let flat = rgb_to_rgbx(&pack(image, Pack::FlattenWhite).data);
            let flat = ImageRef {
                width_px: image.width_px,
                height_px: image.height_px,
                stride: image.width_px as usize * 4,
                format: PixelFormat::Rgba8,
                alpha: AlphaMode::Opaque,
                color: image.color,
                data: &flat,
            };
            sys::imageio_encode(flat, format.uti(), quality).map_err(DestError::Encode)
        }
        Format::WebP => Err(DestError::Encode("ImageIO cannot write WebP".into())),
    }
}

/// Encodes to any type ImageIO can write, named by its type identifier
/// (`public.tiff`, `public.heic`, `com.compuserve.gif`, …), `quality` 0 to 1
/// for lossy types. For tools and tests that need such files.
pub fn encode_imageio_type(
    image: ImageRef<'_>,
    uti: &str,
    quality: Option<f64>,
) -> Result<Vec<u8>, DestError> {
    image.validate()?;
    sys::imageio_encode(image, uti, quality).map_err(DestError::Encode)
}

fn encode_png(image: ImageRef<'_>, options: &PngOptions) -> Result<Vec<u8>, DestError> {
    let packed = pack(image, Pack::KeepAlpha);
    let mut info = png::Info::with_size(image.width_px, image.height_px);
    info.color_type = if packed.channels == 3 {
        png::ColorType::Rgb
    } else {
        png::ColorType::Rgba
    };
    info.bit_depth = png::BitDepth::Eight;
    if *image.color == ColorProfile::Srgb {
        info.srgb = Some(png::SrgbRenderingIntent::Perceptual);
    }
    info.icc_profile = icc_bytes(image.color);
    let mut out = Vec::with_capacity(packed.data.len() / 4);
    let failed = |e: png::EncodingError| DestError::Encode(e.to_string());
    let mut encoder = png::Encoder::with_info(&mut out, info).map_err(failed)?;
    encoder.set_deflate_compression(match options.deflate {
        PngDeflate::UltraFast => png::DeflateCompression::FdeflateUltraFast,
        PngDeflate::Level(n) => png::DeflateCompression::Level(n.clamp(1, 9)),
    });
    encoder.set_filter(match options.filter {
        PngFilter::None => png::Filter::NoFilter,
        PngFilter::Sub => png::Filter::Sub,
        PngFilter::Up => png::Filter::Up,
        PngFilter::Paeth => png::Filter::Paeth,
        PngFilter::Adaptive => png::Filter::Adaptive,
    });
    let mut writer = encoder.write_header().map_err(failed)?;
    writer.write_image_data(&packed.data).map_err(failed)?;
    writer.finish().map_err(failed)?;
    Ok(out)
}

/// The ICC bytes to embed for a profile, if any.
pub(crate) fn icc_bytes(color: &ColorProfile) -> Option<Cow<'_, [u8]>> {
    match color {
        ColorProfile::Unspecified | ColorProfile::Srgb => None,
        ColorProfile::DisplayP3 => sys::display_p3_icc().map(Cow::Borrowed),
        ColorProfile::Icc(bytes) => Some(Cow::Borrowed(&bytes[..])),
    }
}

/// How [`pack`] treats alpha.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pack {
    /// RGB for opaque input, straight RGBA otherwise.
    KeepAlpha,
    /// Always RGB, composited onto white.
    FlattenWhite,
}

/// Tightly packed RGB or straight RGBA rows.
pub(crate) struct Packed {
    pub data: Vec<u8>,
    /// 3 or 4.
    pub channels: usize,
}

/// Converts any accepted layout to tightly packed RGB or straight RGBA.
pub(crate) fn pack(image: ImageRef<'_>, mode: Pack) -> Packed {
    let (w, h) = (image.width_px as usize, image.height_px as usize);
    let rgb = image.alpha == AlphaMode::Opaque || mode == Pack::FlattenWhite;
    let channels = if rgb { 3 } else { 4 };
    let mut data = vec![0u8; w * h * channels];
    let row_len = w * channels;
    // Conversion is memory-bound and splits cleanly by rows.
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let bands = (w * h / 1_000_000).clamp(1, cores.min(6));
    let rows_per_band = h.div_ceil(bands).max(1);
    std::thread::scope(|scope| {
        for (band, out) in data.chunks_mut(rows_per_band * row_len).enumerate() {
            let first_row = band * rows_per_band;
            let work = move || {
                for (i, out_row) in out.chunks_exact_mut(row_len).enumerate() {
                    pack_row(image.row(first_row + i), out_row, image, mode);
                }
            };
            if bands == 1 {
                let mut work = work;
                work();
            } else {
                scope.spawn(work);
            }
        }
    });
    Packed { data, channels }
}

fn pack_row(src: &[u8], dst: &mut [u8], image: ImageRef<'_>, mode: Pack) {
    let (r, b) = match image.format {
        PixelFormat::Bgra8 => (2, 0),
        PixelFormat::Rgba8 => (0, 2),
    };
    match (image.alpha, mode) {
        (AlphaMode::Opaque, _) => {
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<3>().0.iter_mut())
            {
                d[0] = s[r];
                d[1] = s[1];
                d[2] = s[b];
            }
        }
        (AlphaMode::Straight, Pack::KeepAlpha) => {
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0.iter_mut())
            {
                d[0] = s[r];
                d[1] = s[1];
                d[2] = s[b];
                d[3] = s[3];
            }
        }
        (AlphaMode::Premultiplied, Pack::KeepAlpha) => {
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0.iter_mut())
            {
                let a = s[3];
                d[0] = unpremultiply(s[r], a);
                d[1] = unpremultiply(s[1], a);
                d[2] = unpremultiply(s[b], a);
                d[3] = a;
            }
        }
        (AlphaMode::Straight, Pack::FlattenWhite) => {
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<3>().0.iter_mut())
            {
                let a = s[3];
                d[0] = over_white(mul_div_255(s[r], a), a);
                d[1] = over_white(mul_div_255(s[1], a), a);
                d[2] = over_white(mul_div_255(s[b], a), a);
            }
        }
        (AlphaMode::Premultiplied, Pack::FlattenWhite) => {
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<3>().0.iter_mut())
            {
                let a = s[3];
                d[0] = over_white(s[r], a);
                d[1] = over_white(s[1], a);
                d[2] = over_white(s[b], a);
            }
        }
    }
}

/// Straight colour from a premultiplied channel.
#[inline]
pub(crate) fn unpremultiply(c: u8, a: u8) -> u8 {
    match a {
        255 => c,
        0 => 0,
        _ => ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8,
    }
}

#[inline]
fn mul_div_255(c: u8, a: u8) -> u8 {
    ((u32::from(c) * u32::from(a) + 127) / 255) as u8
}

/// A premultiplied channel composited onto white.
#[inline]
fn over_white(premultiplied: u8, a: u8) -> u8 {
    (u32::from(premultiplied) + 255 - u32::from(a)).min(255) as u8
}

fn rgb_to_rgbx(rgb: &[u8]) -> Vec<u8> {
    let mut out = vec![255u8; rgb.len() / 3 * 4];
    for (s, d) in rgb
        .as_chunks::<3>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        d[..3].copy_from_slice(s);
    }
    out
}

fn encode_webp(image: ImageRef<'_>) -> Result<Vec<u8>, DestError> {
    let (w, h) = (image.width_px, image.height_px);
    if w > 16383 || h > 16383 {
        return Err(DestError::Encode(format!(
            "{w}x{h} exceeds WebP's 16383 pixel limit"
        )));
    }
    let packed = pack(image, Pack::KeepAlpha);
    let color = if packed.channels == 3 {
        image_webp::ColorType::Rgb8
    } else {
        image_webp::ColorType::Rgba8
    };
    let mut out = Vec::with_capacity(packed.data.len() / 4);
    let mut encoder = image_webp::WebPEncoder::new(&mut out);
    if let Some(icc) = icc_bytes(image.color) {
        encoder.set_icc_profile(icc.into_owned());
    }
    encoder
        .encode(&packed.data, w, h, color)
        .map_err(|e| DestError::Encode(e.to_string()))?;
    Ok(out)
}
