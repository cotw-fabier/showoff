//! Encoders: round trips, alpha handling, colour profiles.
// Test code: helpers outside `#[test]` functions unwrap too.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use proptest::prelude::*;
use showoff_dest::{
    AlphaMode, ColorProfile, DestError, EncodeOptions, Format, Image, ImageRef, PixelFormat,
    PngDeflate, PngFilter, PngOptions, encode, encode_imageio, encode_with,
};

struct Decoded {
    width: u32,
    height: u32,
    channels: usize,
    data: Vec<u8>,
    icc: Option<Vec<u8>>,
    srgb: bool,
}

fn decode_png(bytes: &[u8]) -> Decoded {
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().unwrap();
    let mut data = vec![0u8; reader.output_buffer_size().unwrap()];
    let frame = reader.next_frame(&mut data).unwrap();
    data.truncate(frame.buffer_size());
    let info = reader.info();
    Decoded {
        width: frame.width,
        height: frame.height,
        channels: frame.color_type.samples(),
        data,
        icc: info.icc_profile.as_ref().map(|p| p.to_vec()),
        srgb: info.srgb.is_some(),
    }
}

/// What the PNG should hold for one source pixel, as RGBA.
fn expected_rgba(px: &[u8], format: PixelFormat, alpha: AlphaMode) -> [u8; 4] {
    let (r, g, b, a) = match format {
        PixelFormat::Bgra8 => (px[2], px[1], px[0], px[3]),
        PixelFormat::Rgba8 => (px[0], px[1], px[2], px[3]),
    };
    let un = |c: u8| match a {
        255 => c,
        0 => 0,
        _ => ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8,
    };
    match alpha {
        AlphaMode::Opaque => [r, g, b, 255],
        AlphaMode::Straight => [r, g, b, a],
        AlphaMode::Premultiplied => [un(r), un(g), un(b), a],
    }
}

fn arb_image() -> impl Strategy<Value = Image> {
    (1u32..24, 1u32..24, 0usize..9, any::<bool>(), 0u8..3).prop_flat_map(
        |(w, h, pad, bgra, alpha)| {
            let stride = w as usize * 4 + pad;
            proptest::collection::vec(any::<u8>(), stride * h as usize).prop_map(move |data| {
                Image {
                    width_px: w,
                    height_px: h,
                    stride,
                    format: if bgra {
                        PixelFormat::Bgra8
                    } else {
                        PixelFormat::Rgba8
                    },
                    alpha: match alpha {
                        0 => AlphaMode::Opaque,
                        1 => AlphaMode::Straight,
                        _ => AlphaMode::Premultiplied,
                    },
                    color: ColorProfile::Unspecified,
                    data,
                }
            })
        },
    )
}

fn check_lossless(image: &Image, width: u32, height: u32, channels: usize, data: &[u8]) {
    assert_eq!((width, height), (image.width_px, image.height_px));
    let opaque = image.alpha == AlphaMode::Opaque;
    assert_eq!(channels, if opaque { 3 } else { 4 });
    let view = image.as_ref();
    for y in 0..image.height_px as usize {
        for (x, px) in view.row(y).as_chunks::<4>().0.iter().enumerate() {
            let want = expected_rgba(px, image.format, image.alpha);
            let got = &data[(y * image.width_px as usize + x) * channels..][..channels];
            assert_eq!(got, &want[..channels], "pixel {x},{y}");
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn png_round_trips_every_layout(image in arb_image(), setting in 0usize..4) {
        let png = [
            PngOptions::FAST,
            PngOptions::SMALL,
            PngOptions { deflate: PngDeflate::UltraFast, filter: PngFilter::None },
            PngOptions { deflate: PngDeflate::Level(1), filter: PngFilter::Up },
        ][setting];
        let bytes = encode_with(image.as_ref(), Format::Png, &EncodeOptions { quality: 90, png })
            .unwrap();
        let decoded = decode_png(&bytes);
        check_lossless(&image, decoded.width, decoded.height, decoded.channels, &decoded.data);
    }

    #[test]
    fn webp_round_trips_every_layout(image in arb_image()) {
        let bytes = encode(image.as_ref(), Format::WebP, 0).unwrap();
        let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(&bytes)).unwrap();
        let (width, height) = decoder.dimensions();
        let channels = if decoder.has_alpha() { 4 } else { 3 };
        let mut data = vec![0u8; decoder.output_buffer_size().unwrap()];
        decoder.read_image(&mut data).unwrap();
        check_lossless(&image, width, height, channels, &data);
    }

    #[test]
    fn short_buffers_are_refused(w in 1u32..40, h in 1u32..40, missing in 1usize..16) {
        let need = w as usize * 4 * h as usize;
        let data = vec![0u8; need.saturating_sub(missing)];
        let color = ColorProfile::Unspecified;
        let view = ImageRef {
            width_px: w,
            height_px: h,
            stride: w as usize * 4,
            format: PixelFormat::Bgra8,
            alpha: AlphaMode::Opaque,
            color: &color,
            data: &data,
        };
        for format in [Format::Png, Format::Jpeg, Format::WebP] {
            prop_assert!(matches!(encode(view, format, 90), Err(DestError::InvalidImage(_))));
        }
    }
}

fn gradient(width: u32, height: u32, alpha: AlphaMode) -> Image {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&[
                (x * 255 / width.max(1)) as u8,
                (y * 255 / height.max(1)) as u8,
                96,
                255,
            ]);
        }
    }
    Image::new(width, height, PixelFormat::Bgra8, alpha, data).unwrap()
}

#[test]
fn png_tags_display_p3_with_the_system_profile() {
    let image = gradient(32, 16, AlphaMode::Opaque).with_color(ColorProfile::DisplayP3);
    let decoded = decode_png(&encode(image.as_ref(), Format::Png, 0).unwrap());
    let icc = decoded.icc.expect("an iCCP chunk");
    assert!(icc.len() > 128, "profile is {} bytes", icc.len());
    assert_eq!(&icc[36..40], b"acsp", "ICC signature");
    assert!(!decoded.srgb);
    // Pixels pass through unchanged: tagging is not conversion.
    check_lossless(
        &image,
        decoded.width,
        decoded.height,
        decoded.channels,
        &decoded.data,
    );
}

#[test]
fn png_marks_srgb_and_leaves_unspecified_untagged() {
    let srgb = gradient(8, 8, AlphaMode::Opaque).with_color(ColorProfile::Srgb);
    let decoded = decode_png(&encode(srgb.as_ref(), Format::Png, 0).unwrap());
    assert!(decoded.srgb && decoded.icc.is_none());

    let plain = gradient(8, 8, AlphaMode::Opaque);
    let decoded = decode_png(&encode(plain.as_ref(), Format::Png, 0).unwrap());
    assert!(!decoded.srgb && decoded.icc.is_none());
}

#[test]
fn png_embeds_a_given_icc_profile_verbatim() {
    let p3 = gradient(8, 8, AlphaMode::Opaque).with_color(ColorProfile::DisplayP3);
    let system = decode_png(&encode(p3.as_ref(), Format::Png, 0).unwrap())
        .icc
        .unwrap();
    let custom =
        gradient(8, 8, AlphaMode::Opaque).with_color(ColorProfile::Icc(Arc::from(system.clone())));
    let decoded = decode_png(&encode(custom.as_ref(), Format::Png, 0).unwrap());
    assert_eq!(decoded.icc.unwrap(), system);
}

fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
        if (0xC0..=0xC2).contains(&marker) {
            let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]);
            let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]);
            return Some((u32::from(w), u32::from(h)));
        }
        i += 2 + len;
    }
    None
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn jpeg_is_a_jpeg_of_the_right_size_and_quality_matters() {
    for alpha in [
        AlphaMode::Opaque,
        AlphaMode::Premultiplied,
        AlphaMode::Straight,
    ] {
        let image = gradient(203, 101, alpha).with_color(ColorProfile::DisplayP3);
        let high = encode(image.as_ref(), Format::Jpeg, 95).unwrap();
        let low = encode(image.as_ref(), Format::Jpeg, 20).unwrap();
        assert_eq!(&high[..2], &[0xFF, 0xD8]);
        assert_eq!(jpeg_size(&high), Some((203, 101)));
        assert!(low.len() < high.len(), "{} vs {}", low.len(), high.len());
        assert!(
            contains(&high, b"ICC_PROFILE"),
            "Display P3 profile embedded"
        );
    }
}

#[test]
fn webp_carries_the_profile() {
    let image = gradient(40, 30, AlphaMode::Opaque).with_color(ColorProfile::DisplayP3);
    let bytes = encode(image.as_ref(), Format::WebP, 0).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    assert!(contains(&bytes, b"ICCP"));
}

#[test]
fn imageio_png_decodes_to_the_same_pixels() {
    let image = gradient(64, 48, AlphaMode::Opaque).with_color(ColorProfile::Srgb);
    let decoded = decode_png(&encode_imageio(image.as_ref(), Format::Png, 0).unwrap());
    assert_eq!((decoded.width, decoded.height), (64, 48));
    let view = image.as_ref();
    for y in 0..48usize {
        for (x, px) in view.row(y).as_chunks::<4>().0.iter().enumerate() {
            let got = &decoded.data[(y * 64 + x) * decoded.channels..][..3];
            assert_eq!(got, &[px[2], px[1], px[0]], "pixel {x},{y}");
        }
    }
}

#[test]
fn format_names() {
    assert_eq!(Format::from_name("PNG"), Some(Format::Png));
    assert_eq!(Format::from_name("jpeg"), Some(Format::Jpeg));
    assert_eq!(Format::from_name("jpg"), Some(Format::Jpeg));
    assert_eq!(Format::from_name("webp"), Some(Format::WebP));
    assert_eq!(Format::from_name("gif"), None);
    assert_eq!(Format::Jpeg.extension(), "jpg");
    assert_eq!(Format::Png.uti(), "public.png");
}

#[test]
fn zero_sized_images_are_refused() {
    assert!(Image::new(0, 4, PixelFormat::Bgra8, AlphaMode::Opaque, vec![]).is_err());
    assert!(Image::new(4, 4, PixelFormat::Bgra8, AlphaMode::Opaque, vec![0; 63]).is_err());
}

#[test]
fn imageio_honours_a_padded_stride() {
    // IOSurface rows are often longer than width * 4; the padding must not
    // leak into the picture, and the last row has no padding after it.
    let (w, h, pad) = (37usize, 11usize, 12usize);
    let stride = w * 4 + pad;
    let mut data = vec![0xEEu8; stride * (h - 1) + w * 4];
    for y in 0..h {
        for x in 0..w {
            data[y * stride + x * 4..][..4].copy_from_slice(&[x as u8 * 3, y as u8 * 7, 99, 255]);
        }
    }
    let image = Image {
        width_px: w as u32,
        height_px: h as u32,
        stride,
        format: PixelFormat::Bgra8,
        alpha: AlphaMode::Opaque,
        color: ColorProfile::Srgb,
        data,
    };
    let decoded = decode_png(&encode_imageio(image.as_ref(), Format::Png, 0).unwrap());
    check_lossless(&image, decoded.width, decoded.height, 3, &decoded.data[..]);
    assert_eq!(decoded.channels, 3);
    let jpeg = encode(image.as_ref(), Format::Jpeg, 90).unwrap();
    assert_eq!(jpeg_size(&jpeg), Some((37, 11)));
}
