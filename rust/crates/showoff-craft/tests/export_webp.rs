//! The animated WebP writer, checked by decoding its output with
//! `image-webp`'s decoder: every frame comes back pixel-exact with its
//! duration. Frames are generated (a moving box over a busy still
//! background, like a cursor over a screen).

use std::io::Cursor;

use image_webp::WebPDecoder;
use showoff_craft::{AnimatedWebp, WebpError};

/// A busy, deterministic background (noise does not compress, so a full
/// frame is large and changed regions show).
fn gradient(w: u32, h: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    let mut s = 0x2545_f491_u32;
    for y in 0..h {
        for x in 0..w {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            v.extend_from_slice(&[
                (x * 255 / w) as u8,
                (y * 255 / h) as u8,
                (s >> 24) as u8,
                255,
            ]);
        }
    }
    v
}

/// The gradient with a `size` box of colour `c` at (`x`, `y`).
fn frame(w: u32, h: u32, x: u32, y: u32, size: u32, c: [u8; 4]) -> Vec<u8> {
    let mut v = gradient(w, h);
    for yy in y..(y + size).min(h) {
        for xx in x..(x + size).min(w) {
            let i = ((yy * w + xx) * 4) as usize;
            v[i..i + 4].copy_from_slice(&c);
        }
    }
    v
}

/// Decoded frames with their durations, ms.
type Frames = Vec<(Vec<u8>, u32)>;

fn decode_all(data: &[u8]) -> Result<(u32, u32, Frames), image_webp::DecodingError> {
    let mut d = WebPDecoder::new(Cursor::new(data))?;
    assert!(d.is_animated());
    let (w, h) = d.dimensions();
    let n = d.num_frames();
    let mut out = Vec::new();
    for _ in 0..n {
        let mut buf = vec![0u8; d.output_buffer_size().unwrap_or(0)];
        let ms = d.read_frame(&mut buf)?;
        if buf.len() == (w * h * 3) as usize {
            buf = buf
                .as_chunks::<3>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect();
        }
        out.push((buf, ms));
    }
    Ok((w, h, out))
}

fn le(b: &[u8]) -> u32 {
    b.iter().rev().fold(0, |acc, x| (acc << 8) | u32::from(*x))
}

/// Composites the file the way the WebP container specification (and
/// libwebp's animation decoder, which browsers use) does: each `ANMF`'s
/// VP8L bitstream decoded on its own by `image-webp`, then drawn at its
/// offset, replacing the canvas or alpha-blended over it (an opaque source
/// pixel replaces; a transparent one keeps the canvas). `image-webp`'s own
/// animation path also blends opaque pixels and comes out one step low
/// there, so this is the exact check; `decode_all` is checked within 1.
fn composite_per_spec(data: &[u8]) -> Result<Frames, image_webp::DecodingError> {
    assert_eq!(&data[..4], b"RIFF");
    assert_eq!(&data[8..12], b"WEBP");
    assert_eq!(le(&data[4..8]) as usize, data.len() - 8, "RIFF size");
    let mut pos = 12;
    let (mut cw, mut ch) = (0usize, 0usize);
    let mut canvas = Vec::new();
    let mut out = Vec::new();
    while pos + 8 <= data.len() {
        let id = &data[pos..pos + 4];
        let len = le(&data[pos + 4..pos + 8]) as usize;
        let body = &data[pos + 8..pos + 8 + len];
        match id {
            b"VP8X" => {
                assert_ne!(body[0] & 0x02, 0, "animation flag");
                cw = le(&body[4..7]) as usize + 1;
                ch = le(&body[7..10]) as usize + 1;
                canvas = vec![0u8; cw * ch * 4];
            }
            b"ANMF" => {
                let (x, y) = (le(&body[0..3]) as usize * 2, le(&body[3..6]) as usize * 2);
                let (w, h) = (le(&body[6..9]) as usize + 1, le(&body[9..12]) as usize + 1);
                let ms = le(&body[12..15]);
                let blend = body[15] & 0x02 == 0;
                assert_eq!(body[15] & 0x01, 0, "no disposal");
                assert_eq!(&body[16..20], b"VP8L");
                let vlen = le(&body[20..24]) as usize;
                let vp8l = &body[24..24 + vlen];
                let mut still = Vec::new();
                still.extend_from_slice(b"RIFF");
                still.extend_from_slice(&((4 + 8 + vlen + vlen % 2) as u32).to_le_bytes());
                still.extend_from_slice(b"WEBPVP8L");
                still.extend_from_slice(&(vlen as u32).to_le_bytes());
                still.extend_from_slice(vp8l);
                if vlen % 2 == 1 {
                    still.push(0);
                }
                let mut d = WebPDecoder::new(Cursor::new(&still))?;
                assert_eq!(d.dimensions(), (w as u32, h as u32));
                let mut px = vec![0u8; d.output_buffer_size().unwrap_or(0)];
                d.read_image(&mut px)?;
                if px.len() == w * h * 3 {
                    px = px
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .flat_map(|p| [p[0], p[1], p[2], 255])
                        .collect();
                }
                assert!(x + w <= cw && y + h <= ch, "frame inside the canvas");
                for r in 0..h {
                    for c in 0..w {
                        let s = &px[(r * w + c) * 4..][..4];
                        let d = &mut canvas[((y + r) * cw + x + c) * 4..][..4];
                        if !blend || s[3] == 255 {
                            d.copy_from_slice(s);
                        } else {
                            assert_eq!(s[3], 0, "the writer only blends fully transparent pixels");
                        }
                    }
                }
                out.push((canvas.clone(), ms));
            }
            _ => {}
        }
        pos += 8 + len + len % 2;
    }
    Ok(out)
}

fn max_diff(a: &[u8], b: &[u8]) -> u8 {
    a.iter()
        .zip(b)
        .map(|(p, q)| p.abs_diff(*q))
        .max()
        .unwrap_or(0)
}

#[test]
fn frames_round_trip_exactly_with_changed_regions() -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = (161u32, 97u32); // odd sizes on purpose
    let mut anim = AnimatedWebp::new(w, h)?;
    let mut expected = Vec::new();
    for i in 0..12u32 {
        let f = frame(w, h, 7 + i * 11, 5 + i * 6, 13, [255, 40, 40, 255]);
        anim.add_frame(&f, 67)?;
        expected.push(f);
    }
    // First frame whole, then small changed regions.
    let full = {
        let mut one = AnimatedWebp::new(w, h)?;
        one.add_frame(&expected[0], 67)?;
        one.encoded_bytes()
    };
    let total = anim.encoded_bytes();
    assert!(
        total < full * 4,
        "12 frames took {total} bytes, one full frame {full}"
    );
    let data = anim.finish()?;
    let exact = composite_per_spec(&data)?;
    assert_eq!(exact.len(), expected.len());
    for (i, ((got, ms), want)) in exact.iter().zip(&expected).enumerate() {
        assert!(got == want, "frame {i} differs (per spec)");
        assert_eq!(*ms, 67, "frame {i} duration");
    }
    let (dw, dh, frames) = decode_all(&data)?;
    assert_eq!((dw, dh), (w, h));
    assert_eq!(frames.len(), expected.len());
    for (i, ((got, ms), want)) in frames.iter().zip(&expected).enumerate() {
        assert!(max_diff(got, want) <= 1, "frame {i} differs (image-webp)");
        assert_eq!(*ms, 67, "frame {i} duration");
    }
    Ok(())
}

#[test]
fn unchanged_frames_extend_the_previous_one() -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = (32u32, 20u32);
    let a = frame(w, h, 2, 2, 4, [0, 0, 0, 255]);
    let b = frame(w, h, 20, 10, 4, [0, 0, 0, 255]);
    let mut anim = AnimatedWebp::new(w, h)?;
    anim.add_frame(&a, 100)?;
    anim.add_frame(&a, 100)?;
    anim.add_frame(&a, 50)?;
    anim.add_frame(&b, 100)?;
    assert_eq!(anim.frame_count(), 2);
    let (_, _, frames) = decode_all(&anim.finish()?)?;
    let ms: Vec<u32> = frames.iter().map(|f| f.1).collect();
    assert_eq!(ms, vec![250, 100]);
    Ok(())
}

#[test]
fn alpha_is_kept() -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = (16u32, 16u32);
    let clear = vec![0u8; (w * h * 4) as usize];
    let mut dot = clear.clone();
    for i in [0usize, 17 * 4, 255 * 4] {
        dot[i..i + 4].copy_from_slice(&[10, 200, 30, 128]);
    }
    let mut anim = AnimatedWebp::new(w, h)?;
    anim.add_frame(&dot, 40)?;
    anim.add_frame(&clear, 40)?;
    let data = anim.finish()?;
    let mut d = WebPDecoder::new(Cursor::new(&data))?;
    assert!(d.has_alpha());
    let mut buf = vec![0u8; d.output_buffer_size().unwrap_or(0)];
    d.read_frame(&mut buf)?;
    assert_eq!(buf, dot);
    d.read_frame(&mut buf)?;
    assert_eq!(buf, clear);
    Ok(())
}

#[test]
fn errors() {
    assert!(matches!(
        AnimatedWebp::new(0, 1),
        Err(WebpError::Size(0, 1))
    ));
}

#[test]
fn tolerance_drops_coding_noise() -> Result<(), Box<dyn std::error::Error>> {
    let (w, h) = (64u32, 48u32);
    let base = frame(w, h, 4, 4, 8, [0, 0, 255, 255]);
    // The same picture with +-1 noise everywhere, as a decoder gives it.
    let noisy: Vec<u8> = base
        .iter()
        .enumerate()
        .map(|(i, v)| {
            if i % 4 == 3 {
                *v
            } else if i % 3 == 0 {
                v.saturating_add(1)
            } else {
                v.saturating_sub(1)
            }
        })
        .collect();
    let moved = frame(w, h, 30, 20, 8, [0, 0, 255, 255]);
    let mut exact = AnimatedWebp::new(w, h)?;
    let mut loose = AnimatedWebp::new(w, h)?;
    loose.set_tolerance(2);
    for a in [&mut exact, &mut loose] {
        a.add_frame(&base, 100)?;
        a.add_frame(&noisy, 100)?;
        a.add_frame(&moved, 100)?;
    }
    assert_eq!(exact.frame_count(), 3);
    assert_eq!(loose.frame_count(), 2, "the noisy copy adds no frame");
    let frames = composite_per_spec(&loose.finish()?)?;
    let last = &frames[1].0;
    assert_eq!(frames[0].1, 200);
    // Where the box moved the pixels are exact; elsewhere within 2.
    let worst = last
        .as_chunks::<4>()
        .0
        .iter()
        .zip(moved.as_chunks::<4>().0.iter())
        .map(|(a, b)| {
            a.iter()
                .zip(b)
                .map(|(p, q)| p.abs_diff(*q))
                .max()
                .unwrap_or(0)
        })
        .max()
        .unwrap_or(0);
    assert!(worst <= 2, "worst {worst}");
    Ok(())
}
