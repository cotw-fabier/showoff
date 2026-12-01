//! Our own animated GIF writer (integrator decision, wave 20261130221546),
//! in place of the engine's (which quantises every whole frame with
//! NeuQuant on one thread and stores every frame whole).
//!
//! Frames go through the same path as [`crate::AnimatedWebp`]:
//!
//! - Each frame after the first is stored as the rectangle that changed
//!   since the canvas (within a tolerance). Pixels inside it that did not
//!   change are written as the transparent index and the frame is kept
//!   (disposal "do not dispose"), so they show the canvas and cost almost
//!   nothing after LZW. A frame with no change adds its time to the
//!   previous frame's delay.
//! - Each stored frame gets its own palette. If its changed pixels have at
//!   most 255 colours (256 without transparency), the palette is exact and
//!   nothing is lost: the usual case for screen content. Otherwise NeuQuant
//!   (`color_quant`, MIT) picks 255 colours from the changed pixels only,
//!   optionally with Floyd–Steinberg dithering (off by default: it adds
//!   noise to flat UI colours and defeats LZW).
//! - Palette choice, index mapping and LZW run in parallel across frames
//!   (rayon), in batches; the container is written in order.
//!
//! Delays are in centiseconds and are rounded so the sum stays exact; a
//! delay under 2 cs is raised to 2 (browsers show shorter delays as 10 cs),
//! so the export caps GIF frame rates at 50 fps. The animation loops
//! forever.
//!
//! Licences: `gif` (MIT OR Apache-2.0), `color_quant` (MIT), `rayon`
//! (MIT OR Apache-2.0). Never gifski or imagequant.

use std::borrow::Cow;
use std::collections::HashMap;

use color_quant::NeuQuant;
use gif::{DisposalMethod, Encoder, Frame, Repeat};
use rayon::prelude::*;

use crate::webp::{changed_rect, same};

/// Frames quantised together (bounds memory: each holds one region).
const BATCH: usize = 24;
/// NeuQuant's sampling factor (1 best, 30 fastest; 10 is its usual).
const NEUQUANT_SAMPLE: i32 = 10;

/// Why an animated GIF could not be made.
#[derive(Debug, thiserror::Error)]
pub enum GifError {
    /// The canvas is empty or larger than GIF allows.
    #[error("canvas {0}x{1} is outside 1 to 65535 pixels a side")]
    Size(u32, u32),
    /// A frame's buffer does not hold width x height RGBA pixels.
    #[error("frame has {got} bytes, expected {expected}")]
    BufferLength {
        /// Bytes a frame must have.
        expected: usize,
        /// Bytes it had.
        got: usize,
    },
    /// No frame was added.
    #[error("no frames")]
    Empty,
    /// The GIF encoder failed.
    #[error("GIF encode: {0}")]
    Encode(String),
}

/// A changed region waiting to be quantised.
struct Raw {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    /// RGBA of the region (alpha ignored).
    rgba: Vec<u8>,
    /// Per pixel: changed (written) or not (transparent).
    changed: Vec<bool>,
    start_ms: u64,
    dur_ms: u64,
}

/// A region quantised and LZW-coded, waiting to be written.
struct Coded {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    palette: Vec<u8>,
    transparent: Option<u8>,
    lzw: Vec<u8>,
    start_ms: u64,
    dur_ms: u64,
}

/// An animated GIF being built, frame by frame.
pub struct AnimatedGif {
    width: u32,
    height: u32,
    canvas: Vec<u8>,
    tolerance: u8,
    dither: bool,
    time_ms: u64,
    raw: Vec<Raw>,
    coded: Vec<Coded>,
    out: Encoder<Vec<u8>>,
    stored: usize,
}

impl std::fmt::Debug for AnimatedGif {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimatedGif")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("frames", &self.stored)
            .finish()
    }
}

impl AnimatedGif {
    /// A new animation on a `width` x `height` canvas that loops forever.
    pub fn new(width: u32, height: u32) -> Result<Self, GifError> {
        let (Ok(w), Ok(h)) = (u16::try_from(width), u16::try_from(height)) else {
            return Err(GifError::Size(width, height));
        };
        if w == 0 || h == 0 {
            return Err(GifError::Size(width, height));
        }
        let mut out = Encoder::new(Vec::new(), w, h, &[]).map_err(enc)?;
        out.set_repeat(Repeat::Infinite).map_err(enc)?;
        Ok(Self {
            width,
            height,
            canvas: Vec::new(),
            tolerance: 0,
            dither: false,
            time_ms: 0,
            raw: Vec::new(),
            coded: Vec::new(),
            out,
            stored: 0,
        })
    }

    /// The largest difference in any channel that counts as "unchanged"
    /// (0, the default, is exact), as [`crate::AnimatedWebp::set_tolerance`].
    pub fn set_tolerance(&mut self, tolerance: u8) {
        self.tolerance = tolerance;
    }

    /// Floyd–Steinberg dithering for frames that need NeuQuant (off by
    /// default; exact-palette frames are never dithered).
    pub fn set_dither(&mut self, dither: bool) {
        self.dither = dither;
    }

    /// Frames stored so far (an unchanged frame extends the previous one
    /// and is not counted).
    pub fn frame_count(&self) -> usize {
        self.stored
    }

    /// Adds a frame of RGBA8 pixels (alpha ignored), row-major, shown for
    /// `duration_ms`.
    pub fn add_frame(&mut self, rgba: &[u8], duration_ms: u32) -> Result<(), GifError> {
        let expected = self.width as usize * self.height as usize * 4;
        if rgba.len() != expected {
            return Err(GifError::BufferLength {
                expected,
                got: rgba.len(),
            });
        }
        let start_ms = self.time_ms;
        let dur_ms = u64::from(duration_ms.max(1));
        self.time_ms += dur_ms;
        if self.canvas.is_empty() {
            self.canvas.extend_from_slice(rgba);
            self.push(Raw {
                x: 0,
                y: 0,
                w: self.width,
                h: self.height,
                rgba: rgba.to_vec(),
                changed: vec![true; (self.width * self.height) as usize],
                start_ms,
                dur_ms,
            })?;
            return Ok(());
        }
        let tol = self.tolerance;
        let Some((x, y, w, h)) = changed_rect(&self.canvas, rgba, self.width, tol) else {
            // Nothing changed: the newest frame shows longer.
            if let Some(r) = self.raw.last_mut() {
                r.dur_ms += dur_ms;
            } else if let Some(c) = self.coded.last_mut() {
                c.dur_ms += dur_ms;
            }
            return Ok(());
        };
        let row = self.width as usize * 4;
        let mut region = Vec::with_capacity(w as usize * h as usize * 4);
        let mut changed = Vec::with_capacity(w as usize * h as usize);
        for r in y as usize..(y + h) as usize {
            let start = r * row + x as usize * 4;
            let end = start + w as usize * 4;
            let new = &rgba[start..end];
            region.extend_from_slice(new);
            let old = &mut self.canvas[start..end];
            for (n, o) in new
                .as_chunks::<4>()
                .0
                .iter()
                .zip(old.as_chunks_mut::<4>().0.iter_mut())
            {
                let c = !same(n, o, tol);
                if c {
                    o.copy_from_slice(n);
                }
                changed.push(c);
            }
        }
        self.push(Raw {
            x,
            y,
            w,
            h,
            rgba: region,
            changed,
            start_ms,
            dur_ms,
        })
    }

    fn push(&mut self, r: Raw) -> Result<(), GifError> {
        self.raw.push(r);
        self.stored += 1;
        if self.raw.len() >= BATCH {
            self.code_batch();
            self.write_ready(false)?;
        }
        Ok(())
    }

    /// Quantises and LZW-codes the waiting regions in parallel.
    fn code_batch(&mut self) {
        let dither = self.dither;
        let raw = std::mem::take(&mut self.raw);
        let coded: Vec<Coded> = raw.into_par_iter().map(|r| code(r, dither)).collect();
        self.coded.extend(coded);
    }

    /// Writes the coded frames whose delay is final (all but the newest,
    /// unless `all`).
    fn write_ready(&mut self, all: bool) -> Result<(), GifError> {
        let keep = usize::from(!all && self.raw.is_empty()).min(self.coded.len());
        let n = self.coded.len() - keep;
        for c in self.coded.drain(..n) {
            let cs = |ms: u64| (ms + 5) / 10;
            let delay = (cs(c.start_ms + c.dur_ms) - cs(c.start_ms)).clamp(2, u64::from(u16::MAX));
            let frame = Frame {
                delay: delay as u16,
                dispose: DisposalMethod::Keep,
                transparent: c.transparent,
                left: c.x as u16,
                top: c.y as u16,
                width: c.w as u16,
                height: c.h as u16,
                palette: Some(c.palette),
                buffer: Cow::Owned(c.lzw),
                ..Frame::default()
            };
            self.out.write_lzw_pre_encoded_frame(&frame).map_err(enc)?;
        }
        Ok(())
    }

    /// The finished file.
    pub fn finish(mut self) -> Result<Vec<u8>, GifError> {
        if self.stored == 0 {
            return Err(GifError::Empty);
        }
        self.code_batch();
        self.write_ready(true)?;
        self.out.into_inner().map_err(enc)
    }
}

fn enc(e: impl std::fmt::Display) -> GifError {
    GifError::Encode(e.to_string())
}

/// Palette and indices for one region, then LZW.
fn code(r: Raw, dither: bool) -> Coded {
    let has_transparent = r.changed.iter().any(|c| !c);
    let max_colors = if has_transparent { 255 } else { 256 };
    let px = r.rgba.as_chunks::<4>().0;
    let (mut palette, mut indices) = exact_palette(px, &r.changed, max_colors)
        .unwrap_or_else(|| quantised(px, &r.changed, r.w as usize, max_colors, dither));
    let transparent = has_transparent.then(|| {
        let t = (palette.len() / 3) as u8;
        palette.extend_from_slice(&[0, 0, 0]);
        for (i, c) in indices.iter_mut().zip(&r.changed) {
            if !c {
                *i = t;
            }
        }
        t
    });
    let mut frame = Frame {
        width: r.w as u16,
        height: r.h as u16,
        buffer: Cow::Owned(indices),
        ..Frame::default()
    };
    frame.make_lzw_pre_encoded();
    Coded {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
        palette,
        transparent,
        lzw: frame.buffer.into_owned(),
        start_ms: r.start_ms,
        dur_ms: r.dur_ms,
    }
}

/// The changed pixels' own colours, if there are at most `max` of them.
fn exact_palette(px: &[[u8; 4]], changed: &[bool], max: usize) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut map: HashMap<[u8; 3], u8> = HashMap::new();
    let mut palette = Vec::new();
    let mut indices = Vec::with_capacity(px.len());
    for (p, c) in px.iter().zip(changed) {
        if !c {
            indices.push(0);
            continue;
        }
        let key = [p[0], p[1], p[2]];
        let i = match map.get(&key) {
            Some(i) => *i,
            None => {
                if map.len() >= max {
                    return None;
                }
                let i = map.len() as u8;
                map.insert(key, i);
                palette.extend_from_slice(&key);
                i
            }
        };
        indices.push(i);
    }
    if palette.is_empty() {
        palette.extend_from_slice(&[0, 0, 0]);
    }
    Some((palette, indices))
}

/// NeuQuant over the changed pixels, then each mapped (with a small cache,
/// or dithered).
fn quantised(
    px: &[[u8; 4]],
    changed: &[bool],
    width: usize,
    max: usize,
    dither: bool,
) -> (Vec<u8>, Vec<u8>) {
    let sample: Vec<u8> = px
        .iter()
        .zip(changed)
        .filter(|(_, c)| **c)
        .flat_map(|(p, _)| [p[0], p[1], p[2], 255])
        .collect();
    let nq = NeuQuant::new(NEUQUANT_SAMPLE, max, &sample);
    let palette = nq.color_map_rgb();
    let indices = if dither {
        dithered(px, changed, width, &nq, &palette)
    } else {
        let mut cache = vec![u32::MAX; 1 << 16];
        px.iter()
            .zip(changed)
            .map(|(p, c)| {
                if !c {
                    return 0;
                }
                let key = (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2]);
                let slot = ((key ^ (key >> 11)).wrapping_mul(0x9E37_79B1) >> 16) as usize;
                let hit = cache[slot];
                if hit != u32::MAX && hit >> 8 == key {
                    return (hit & 0xff) as u8;
                }
                let i = nq.index_of(&[p[0], p[1], p[2], 255]) as u8;
                cache[slot] = (key << 8) | u32::from(i);
                i
            })
            .collect()
    };
    (palette, indices)
}

/// Floyd–Steinberg over the changed pixels (unchanged ones neither take
/// nor pass on error).
fn dithered(
    px: &[[u8; 4]],
    changed: &[bool],
    width: usize,
    nq: &NeuQuant,
    palette: &[u8],
) -> Vec<u8> {
    let height = px.len() / width.max(1);
    let mut err = vec![[0f32; 3]; width * 2];
    let mut out = vec![0u8; px.len()];
    for y in 0..height {
        let (cur, next) = err.split_at_mut(width);
        if y > 0 {
            cur.copy_from_slice(next);
            next.iter_mut().for_each(|e| *e = [0.0; 3]);
        }
        for x in 0..width {
            let i = y * width + x;
            if !changed[i] {
                continue;
            }
            let p = px[i];
            let want = [0, 1, 2].map(|k| (f32::from(p[k]) + cur[x][k]).clamp(0.0, 255.0));
            let q = nq.index_of(&[want[0] as u8, want[1] as u8, want[2] as u8, 255]);
            out[i] = q as u8;
            let got = [0, 1, 2].map(|k| f32::from(palette.get(q * 3 + k).copied().unwrap_or(0)));
            let e = [0, 1, 2].map(|k| want[k] - got[k]);
            let spread = |row: &mut [[f32; 3]], xx: usize, f: f32| {
                if let Some(cell) = row.get_mut(xx) {
                    for k in 0..3 {
                        cell[k] += e[k] * f;
                    }
                }
            };
            spread(cur, x + 1, 7.0 / 16.0);
            if x > 0 {
                spread(next, x - 1, 3.0 / 16.0);
            }
            spread(next, x, 5.0 / 16.0);
            spread(next, x + 1, 1.0 / 16.0);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_palette_when_few_colours() {
        let px = [[1, 2, 3, 255], [4, 5, 6, 255], [1, 2, 3, 255]];
        let Some((pal, idx)) = exact_palette(&px, &[true, true, true], 256) else {
            panic!("three colours refused");
        };
        assert_eq!(pal, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(idx, vec![0, 1, 0]);
        assert!(exact_palette(&px, &[true; 3], 1).is_none());
    }

    #[test]
    fn rejects_bad_sizes() {
        assert!(matches!(AnimatedGif::new(0, 2), Err(GifError::Size(0, 2))));
        assert!(AnimatedGif::new(70_000, 2).is_err());
    }
}
