//! Decoding image files through ImageIO (M4 import), on generated files.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use showoff_dest::{
    AlphaMode, ColorProfile, DestError, Format, Image, PixelFormat, decode_image, encode,
    encode_imageio_type,
};

/// A 64x40 picture: left half red, right half blue, opaque.
fn picture() -> Image {
    let (w, h) = (64u32, 40u32);
    let mut data = Vec::new();
    for _y in 0..h {
        for x in 0..w {
            data.extend_from_slice(if x < w / 2 {
                &[255, 0, 0, 255]
            } else {
                &[0, 0, 255, 255]
            });
        }
    }
    Image::new(w, h, PixelFormat::Rgba8, AlphaMode::Opaque, data)
        .unwrap()
        .with_color(ColorProfile::Srgb)
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let at = y as usize * image.stride + x as usize * 4;
    image.data[at..at + 4].try_into().unwrap()
}

#[test]
fn every_listed_format_decodes_to_srgb_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let source = picture();
    let png = encode(source.as_ref(), Format::Png, 0).unwrap();
    let jpeg = encode(source.as_ref(), Format::Jpeg, 95).unwrap();
    let webp = encode(source.as_ref(), Format::WebP, 0).unwrap();
    let mut files = vec![("a.png", png), ("a.jpg", jpeg), ("a.webp", webp)];
    for (name, uti) in [
        ("a.tiff", "public.tiff"),
        ("a.gif", "com.compuserve.gif"),
        ("a.heic", "public.heic"),
    ] {
        match encode_imageio_type(source.as_ref(), uti, Some(0.95)) {
            Ok(bytes) => files.push((name, bytes)),
            // HEIC encoding needs hardware some machines lack.
            Err(e) => eprintln!("skipping {name}: {e}"),
        }
    }
    for (name, bytes) in files {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        let decoded = decode_image(&path, 16384).unwrap_or_else(|e| panic!("{name}: {e}"));
        let image = &decoded.image;
        assert_eq!((image.width_px, image.height_px), (64, 40), "{name}");
        assert_eq!(image.format, PixelFormat::Rgba8);
        assert_eq!(image.color, ColorProfile::Srgb);
        let left = pixel(image, 8, 20);
        let right = pixel(image, 56, 20);
        assert!(left[0] > 200 && left[2] < 60, "{name}: left {left:?}");
        assert!(right[2] > 200 && right[0] < 60, "{name}: right {right:?}");
        assert!(!decoded.uti.is_empty(), "{name}");
    }
}

#[test]
fn non_images_and_huge_images_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let text = dir.path().join("notes.png");
    std::fs::write(&text, b"not an image at all").unwrap();
    assert!(matches!(
        decode_image(&text, 16384),
        Err(DestError::UnsupportedFormat(_))
    ));
    let png = dir.path().join("a.png");
    std::fs::write(&png, encode(picture().as_ref(), Format::Png, 0).unwrap()).unwrap();
    assert!(matches!(
        decode_image(&png, 32),
        Err(DestError::TooLarge(_))
    ));
    assert!(matches!(
        decode_image(&dir.path().join("missing.png"), 16384),
        Err(DestError::Io { .. })
    ));
}

#[test]
fn transparency_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut data = vec![0u8; 16 * 16 * 4];
    for (i, px) in data.chunks_mut(4).enumerate() {
        if i % 2 == 0 {
            px.copy_from_slice(&[0, 255, 0, 255]);
        }
    }
    let image = Image::new(16, 16, PixelFormat::Rgba8, AlphaMode::Straight, data).unwrap();
    let path = dir.path().join("t.png");
    std::fs::write(&path, encode(image.as_ref(), Format::Png, 0).unwrap()).unwrap();
    let decoded = decode_image(&path, 16384).unwrap().image;
    assert_eq!(decoded.alpha, AlphaMode::Premultiplied);
    assert_eq!(pixel(&decoded, 1, 0)[3], 0);
    assert_eq!(pixel(&decoded, 0, 0)[3], 255);
}
