//! Vision against generated pictures: known text is drawn into a bitmap with
//! CoreText, read back, and compared. Nothing comes from the screen or from
//! the user's files.

use objc2_core_foundation::{CFAttributedString, CFDictionary, CFString, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGBitmapContextCreate, CGContext, CGImageAlphaInfo};
use objc2_core_text::{CTFont, CTLine, kCTFontAttributeName};

use super::*;
use crate::{TextRecognizer, joined};

/// Text to draw: what, where its top-left corner goes (points from the top
/// left of the picture) and how tall.
struct Draw<'a> {
    text: &'a str,
    x: f64,
    top: f64,
    size: f64,
}

const W: usize = 1200;
const H: usize = 600;

/// A white `W` x `H` picture, opaque RGBA, with each text drawn in black.
fn picture(draws: &[Draw<'_>]) -> Vec<u8> {
    let stride = W * 4;
    let mut data = vec![0u8; stride * H];
    // SAFETY: an immutable CFString constant exported by CoreGraphics.
    let srgb = unsafe { kCGColorSpaceSRGB };
    let space = CGColorSpace::with_name(Some(srgb)).unwrap();
    {
        // SAFETY: `data` holds `stride * H` bytes, matching the geometry (8
        // bits x 4 channels, RGBX); it outlives the context, released at
        // the end of this block.
        let context = unsafe {
            CGBitmapContextCreate(
                data.as_mut_ptr().cast(),
                W,
                H,
                8,
                stride,
                Some(&space),
                CGImageAlphaInfo::NoneSkipLast.0,
            )
        }
        .unwrap();
        let ctx = Some(&*context);
        CGContext::set_rgb_fill_color(ctx, 1.0, 1.0, 1.0, 1.0);
        CGContext::fill_rect(
            ctx,
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(W as f64, H as f64)),
        );
        for draw in draws {
            // SAFETY: a font by name; a null matrix means identity.
            let font = unsafe {
                CTFont::with_name(&CFString::from_str("Helvetica"), draw.size, ptr::null())
            };
            // SAFETY: an immutable CFString constant exported by CoreText.
            let key = unsafe { kCTFontAttributeName };
            let attributes = CFDictionary::<CFString, CTFont>::from_slices(&[key], &[&*font]);
            // SAFETY: the attributes map the font attribute to a CTFont, which
            // is what CoreText expects; both are copied by the call.
            let string = unsafe {
                CFAttributedString::new(
                    None,
                    Some(&CFString::from_str(draw.text)),
                    Some(attributes.as_opaque()),
                )
            }
            .unwrap();
            // SAFETY: a valid attributed string, copied by the call.
            let line = unsafe { CTLine::with_attributed_string(&string) };
            // CoreGraphics puts the origin at the bottom left; the baseline
            // sits about 80 % of the size below the top.
            let baseline = H as f64 - draw.top - draw.size * 0.8;
            CGContext::set_text_position(ctx, draw.x, baseline);
            // SAFETY: draws into the live bitmap context above.
            unsafe { line.draw(&context) };
        }
    }
    data
}

fn rgba(data: &[u8]) -> Pixels<'_> {
    Pixels {
        width: W as u32,
        height: H as u32,
        stride: W * 4,
        format: PixelFormat::Rgba8,
        alpha: Alpha::Opaque,
        data,
    }
}

fn two_lines() -> Vec<u8> {
    picture(&[
        Draw {
            text: "The quick brown fox",
            x: 120.0,
            top: 100.0,
            size: 56.0,
        },
        Draw {
            text: "jumps over the lazy dog",
            x: 120.0,
            top: 300.0,
            size: 56.0,
        },
    ])
}

fn texts(lines: &[TextLine]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

#[test]
fn reads_known_text_from_rgba_pixels() {
    let data = two_lines();
    let lines = VisionRecognizer
        .recognize(Image::Pixels(rgba(&data)))
        .unwrap();
    assert_eq!(
        texts(&lines),
        ["The quick brown fox", "jumps over the lazy dog"]
    );
    assert_eq!(
        joined(&lines),
        "The quick brown fox\njumps over the lazy dog"
    );
    // The boxes are where the text was drawn, origin at the top left.
    let (first, second) = (&lines[0].bounds, &lines[1].bounds);
    let near = |a: f64, b: f64| (a - b).abs() < 0.04;
    assert!(near(first.x, 120.0 / W as f64), "{first:?}");
    assert!(near(second.x, 120.0 / W as f64), "{second:?}");
    assert!(
        first.y > 100.0 / H as f64 - 0.04 && first.y < 0.3,
        "{first:?}"
    );
    assert!(second.y > 0.45 && second.y < 0.6, "{second:?}");
    for line in &lines {
        let b = line.bounds;
        assert!(b.w > 0.2 && b.w < 0.9 && b.h > 0.03 && b.h < 0.25, "{b:?}");
        assert!(line.confidence > 0.3 && line.confidence <= 1.0);
    }
}

#[test]
fn reads_bgra_pixels() {
    let mut data = two_lines();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let pixels = Pixels {
        format: PixelFormat::Bgra8,
        alpha: Alpha::Premultiplied,
        ..rgba(&data)
    };
    let lines = VisionRecognizer.recognize(Image::Pixels(pixels)).unwrap();
    assert_eq!(
        texts(&lines),
        ["The quick brown fox", "jumps over the lazy dog"]
    );
}

#[test]
fn reads_an_encoded_png() {
    let data = two_lines();
    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, W as u32, H as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let opaque: Vec<u8> = data
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect();
        writer.write_image_data(&opaque).unwrap();
    }
    let lines = VisionRecognizer
        .recognize(Image::Encoded(&png_bytes))
        .unwrap();
    assert_eq!(
        texts(&lines),
        ["The quick brown fox", "jumps over the lazy dog"]
    );
}

#[test]
fn two_columns_read_row_by_row() {
    let data = picture(&[
        Draw {
            text: "Monday",
            x: 100.0,
            top: 120.0,
            size: 48.0,
        },
        Draw {
            text: "Breakfast",
            x: 700.0,
            top: 124.0,
            size: 48.0,
        },
        Draw {
            text: "Tuesday",
            x: 100.0,
            top: 360.0,
            size: 48.0,
        },
        Draw {
            text: "Dinner",
            x: 700.0,
            top: 356.0,
            size: 48.0,
        },
    ]);
    let lines = crate::system()
        .recognize(Image::Pixels(rgba(&data)))
        .unwrap();
    assert_eq!(texts(&lines), ["Monday", "Breakfast", "Tuesday", "Dinner"]);
}

#[test]
fn a_blank_picture_has_no_lines() {
    let data = picture(&[]);
    let lines = VisionRecognizer
        .recognize(Image::Pixels(rgba(&data)))
        .unwrap();
    assert!(lines.is_empty());
}

#[test]
fn bad_input_is_refused() {
    assert!(matches!(
        VisionRecognizer.recognize(Image::Encoded(b"not an image")),
        Err(OcrError::InvalidImage(_))
    ));
    assert!(matches!(
        VisionRecognizer.recognize(Image::Encoded(&[])),
        Err(OcrError::InvalidImage(_))
    ));
    let short = [0u8; 8];
    assert!(matches!(
        VisionRecognizer.recognize(Image::Pixels(rgba(&short))),
        Err(OcrError::InvalidImage(_))
    ));
}
