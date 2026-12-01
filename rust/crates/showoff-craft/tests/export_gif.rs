//! Our GIF writer, checked by decoding its output with the `gif` crate and
//! compositing the frames as a browser does (each frame drawn at its
//! offset; transparent pixels keep the canvas; no disposal). Frames are
//! generated: a flat "UI" with a moving square (few colours: exact), and a
//! colour ramp (many colours: NeuQuant).

use showoff_craft::{AnimatedGif, GifError};

type R<T> = Result<T, Box<dyn std::error::Error>>;
/// Composited frames with their delays, centiseconds.
type Frames = Vec<(Vec<u8>, u16)>;

fn ui(w: u32, h: u32, sq: (u32, u32)) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let c: [u8; 4] = if x >= sq.0 && x < sq.0 + 6 && y >= sq.1 && y < sq.1 + 6 {
                [10, 10, 10, 255]
            } else if y < 8 {
                [60, 60, 70, 255] // title bar
            } else if x < 20 {
                [230, 230, 235, 255] // sidebar
            } else if (y / 6) % 3 == 0 && x % 9 < 6 {
                [40, 40, 40, 255] // "text"
            } else {
                [255, 255, 255, 255]
            };
            v.extend_from_slice(&c);
        }
    }
    v
}

fn ramp(w: u32, h: u32, shift: u32) -> Vec<u8> {
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            v.extend_from_slice(&[
                ((x + shift) * 255 / (w + shift)) as u8,
                (y * 255 / h) as u8,
                ((x + y) * 255 / (w + h)) as u8,
                255,
            ]);
        }
    }
    v
}

fn decode(data: &[u8]) -> R<(u16, u16, Frames)> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut d = opts.read_info(data)?;
    let (w, h) = (d.width(), d.height());
    let (cw, ch) = (usize::from(w), usize::from(h));
    let mut canvas = vec![0u8; cw * ch * 4];
    let mut out = Vec::new();
    while let Some(f) = d.read_next_frame()? {
        assert_eq!(f.dispose, gif::DisposalMethod::Keep);
        let (fx, fy, fw) = (
            usize::from(f.left),
            usize::from(f.top),
            usize::from(f.width),
        );
        for (i, p) in f.buffer.as_chunks::<4>().0.iter().enumerate() {
            if p[3] == 0 {
                continue;
            }
            let (x, y) = (fx + i % fw, fy + i / fw);
            canvas[(y * cw + x) * 4..][..4].copy_from_slice(p);
        }
        out.push((canvas.clone(), f.delay));
    }
    Ok((w, h, out))
}

#[test]
fn screen_like_frames_are_exact_and_small() -> R<()> {
    let (w, h) = (161u32, 97u32);
    let mut g = AnimatedGif::new(w, h)?;
    let mut want = Vec::new();
    for i in 0..15u32 {
        let f = ui(w, h, (25 + i * 8, 15 + i * 5));
        g.add_frame(&f, 67)?;
        want.push(f);
    }
    // Two unchanged frames merge into the last delay.
    g.add_frame(&want[14], 67)?;
    g.add_frame(&want[14], 66)?;
    assert_eq!(g.frame_count(), 15);
    let data = g.finish()?;
    let (dw, dh, frames) = decode(&data)?;
    assert_eq!((u32::from(dw), u32::from(dh)), (w, h));
    assert_eq!(frames.len(), 15);
    for (i, ((got, _), want)) in frames.iter().zip(&want).enumerate() {
        assert!(got == want, "frame {i} differs");
    }
    let delays: u32 = frames.iter().map(|f| u32::from(f.1)).sum();
    assert_eq!(delays, 114, "1138 ms in all"); // delays telescope: exact sum
    // Far smaller than storing every frame whole.
    let first_only = {
        let mut one = AnimatedGif::new(w, h)?;
        one.add_frame(&want[0], 67)?;
        one.finish()?.len()
    };
    assert!(
        data.len() < first_only * 15 / 4,
        "{} vs one frame {first_only}",
        data.len()
    );
    Ok(())
}

#[test]
fn many_colours_are_quantised_close() -> R<()> {
    let (w, h) = (96u32, 64u32);
    for dither in [false, true] {
        let mut g = AnimatedGif::new(w, h)?;
        g.set_dither(dither);
        let frames: Vec<Vec<u8>> = (0..4).map(|i| ramp(w, h, i * 9)).collect();
        for f in &frames {
            g.add_frame(f, 100)?;
        }
        let (_, _, got) = decode(&g.finish()?)?;
        assert_eq!(got.len(), 4);
        for ((g, _), want) in got.iter().zip(&frames) {
            let mean: f64 = g
                .iter()
                .zip(want)
                .map(|(a, b)| f64::from(a.abs_diff(*b)))
                .sum::<f64>()
                / g.len() as f64;
            // Dithering trades per-pixel error for a right average.
            let bias = (g.iter().map(|v| f64::from(*v)).sum::<f64>()
                - want.iter().map(|v| f64::from(*v)).sum::<f64>())
                / g.len() as f64;
            let limit = if dither { 10.0 } else { 6.0 };
            assert!(mean < limit, "dither {dither}: mean error {mean}");
            assert!(bias.abs() < 1.5, "dither {dither}: bias {bias}");
        }
        assert!(got.iter().all(|f| f.1 == 10));
    }
    Ok(())
}

#[test]
fn tolerance_and_errors() -> R<()> {
    let (w, h) = (40u32, 30u32);
    let a = ui(w, h, (22, 10));
    let noisy: Vec<u8> = a
        .iter()
        .enumerate()
        .map(|(i, v)| if i % 4 == 1 { v.saturating_sub(1) } else { *v })
        .collect();
    let mut g = AnimatedGif::new(w, h)?;
    g.set_tolerance(2);
    g.add_frame(&a, 100)?;
    g.add_frame(&noisy, 100)?;
    assert_eq!(g.frame_count(), 1);
    assert!(matches!(
        g.add_frame(&[0; 3], 10),
        Err(GifError::BufferLength { .. })
    ));
    assert!(matches!(AnimatedGif::new(0, 1), Err(GifError::Size(0, 1))));
    Ok(())
}
