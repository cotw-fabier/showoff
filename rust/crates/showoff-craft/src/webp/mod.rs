//! Animated WebP: our own RIFF `ANIM` / `ANMF` container over `image-webp`'s
//! lossless (VP8L) frames (wave 20261130221546 decision 10; the engine has
//! no WebP format and `image-webp` encodes stills only).
//!
//! Each frame after the first is stored as the smallest rectangle that
//! changed since the canvas (its origin rounded down to even coordinates,
//! as `ANMF` stores offsets halved). While the frames are opaque, the
//! pixels inside that rectangle that did not change are written fully
//! transparent and the frame is alpha-blended, so they keep the canvas and
//! cost almost nothing (libwebp's animation encoder does the same); frames
//! with transparency replace their rectangle instead. Nothing is disposed.
//! A frame with no change adds its duration to the previous one. Exact by
//! default; [`AnimatedWebp::set_tolerance`] lets a decoded video's coding
//! noise count as "unchanged".
//!
//! Container layout (WebP container specification, "Extended file format"):
//!
//! ```text
//! RIFF size WEBP
//!   VP8X  flags (animation, alpha), canvas width-1, height-1 (24-bit each)
//!   ANIM  background colour (BGRA), loop count (0 = forever)
//!   ANMF  x/2, y/2, width-1, height-1, duration ms (24-bit each), flags
//!         VP8L ...                      (one per stored frame)
//! ```
//!
//! Safe Rust, no `unsafe`.

use std::io::Write;

use image_webp::{ColorType, WebPEncoder};

/// Largest canvas side WebP allows.
pub const MAX_SIDE: u32 = 16_384;
/// Largest frame duration an `ANMF` chunk holds, ms (24 bits).
const MAX_DURATION_MS: u32 = (1 << 24) - 1;

/// Why an animated WebP could not be made.
#[derive(Debug, thiserror::Error)]
pub enum WebpError {
    /// The canvas is empty or larger than WebP allows.
    #[error("canvas {0}x{1} is outside 1 to 16384 pixels a side")]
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
    /// The lossless encoder failed.
    #[error("WebP encode: {0}")]
    Encode(String),
    /// The file would pass the 4 GiB RIFF limit.
    #[error("the animation is larger than a RIFF file can hold")]
    TooLarge,
}

/// One stored frame.
struct Anmf {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    duration_ms: u32,
    /// Alpha-blend over the canvas (transparent pixels keep it) rather
    /// than replace it.
    blend: bool,
    /// The VP8L bitstream (the payload of a `VP8L` chunk).
    vp8l: Vec<u8>,
}

/// An animated WebP being built, frame by frame. Each encoded frame is
/// kept (compressed) until [`AnimatedWebp::finish`].
pub struct AnimatedWebp {
    width: u32,
    height: u32,
    /// The canvas after the frames so far (with a tolerance, not always
    /// equal to the last frame given).
    canvas: Vec<u8>,
    frames: Vec<Anmf>,
    /// A frame given had transparency.
    alpha: bool,
    /// A stored frame uses transparent pixels for "unchanged".
    blended: bool,
    tolerance: u8,
    loop_count: u16,
    background_bgra: [u8; 4],
    bytes: usize,
}

impl std::fmt::Debug for AnimatedWebp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimatedWebp")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("frames", &self.frames.len())
            .field("bytes", &self.bytes)
            .finish()
    }
}

impl AnimatedWebp {
    /// A new animation on a `width` x `height` canvas that loops forever.
    pub fn new(width: u32, height: u32) -> Result<Self, WebpError> {
        if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
            return Err(WebpError::Size(width, height));
        }
        Ok(Self {
            width,
            height,
            canvas: Vec::new(),
            frames: Vec::new(),
            alpha: false,
            blended: false,
            tolerance: 0,
            loop_count: 0,
            background_bgra: [0, 0, 0, 0],
            bytes: 0,
        })
    }

    /// How many times the animation plays; 0 (the default) loops forever.
    pub fn set_loop_count(&mut self, count: u16) {
        self.loop_count = count;
    }

    /// The largest difference in any channel that counts as "unchanged"
    /// (0, the default, is exact). A small tolerance (2 or 3) keeps a
    /// decoded video's coding noise in still areas out of the file; those
    /// pixels then show the earlier frame's value, off by at most this
    /// much.
    pub fn set_tolerance(&mut self, tolerance: u8) {
        self.tolerance = tolerance;
    }

    /// Frames stored so far (an unchanged frame extends the previous one
    /// and is not counted).
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Bytes of encoded frame data so far.
    pub fn encoded_bytes(&self) -> usize {
        self.bytes
    }

    /// Adds a frame of straight-alpha RGBA8 pixels, row-major, shown for
    /// `duration_ms` (at least 1).
    pub fn add_frame(&mut self, rgba: &[u8], duration_ms: u32) -> Result<(), WebpError> {
        let expected = self.width as usize * self.height as usize * 4;
        if rgba.len() != expected {
            return Err(WebpError::BufferLength {
                expected,
                got: rgba.len(),
            });
        }
        let duration_ms = duration_ms.clamp(1, MAX_DURATION_MS);
        let frame_alpha = rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
        if self.canvas.is_empty() {
            let vp8l = encode_vp8l(rgba, self.width, self.height)?;
            self.push(0, 0, self.width, self.height, duration_ms, false, vp8l);
            self.canvas.extend_from_slice(rgba);
            self.alpha |= frame_alpha;
            return Ok(());
        }
        let tol = self.tolerance;
        let Some((x, y, w, h)) = changed_rect(&self.canvas, rgba, self.width, tol) else {
            if let Some(last) = self.frames.last_mut() {
                last.duration_ms = last
                    .duration_ms
                    .saturating_add(duration_ms)
                    .min(MAX_DURATION_MS);
            }
            return Ok(());
        };
        // While every frame is opaque, unchanged pixels inside the rectangle
        // become transparent and the frame is alpha-blended, so they keep
        // the canvas (runs of transparent pixels cost almost nothing). With
        // real transparency the rectangle replaces the canvas instead.
        let blend = !frame_alpha && !self.alpha;
        let row = self.width as usize * 4;
        let mut region = Vec::with_capacity(w as usize * h as usize * 4);
        for r in y as usize..(y + h) as usize {
            let start = r * row + x as usize * 4;
            let end = start + w as usize * 4;
            let new = &rgba[start..end];
            let old = &mut self.canvas[start..end];
            if blend {
                for (n, o) in new
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(old.as_chunks_mut::<4>().0.iter_mut())
                {
                    if same(n, o, tol) {
                        region.extend_from_slice(&[0, 0, 0, 0]);
                    } else {
                        region.extend_from_slice(n);
                        o.copy_from_slice(n);
                    }
                }
            } else {
                region.extend_from_slice(new);
                old.copy_from_slice(new);
            }
        }
        let vp8l = encode_vp8l(&region, w, h)?;
        self.push(x, y, w, h, duration_ms, blend, vp8l);
        self.alpha |= frame_alpha;
        self.blended |= blend;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        duration_ms: u32,
        blend: bool,
        vp8l: Vec<u8>,
    ) {
        self.bytes += vp8l.len();
        self.frames.push(Anmf {
            x,
            y,
            width,
            height,
            duration_ms,
            blend,
            vp8l,
        });
    }

    /// The finished file.
    pub fn finish(self) -> Result<Vec<u8>, WebpError> {
        if self.frames.is_empty() {
            return Err(WebpError::Empty);
        }
        let mut body: Vec<u8> = Vec::with_capacity(self.bytes + 64 + self.frames.len() * 32);
        body.extend_from_slice(b"WEBP");

        let mut vp8x = [0u8; 10];
        // Alpha is flagged when a frame carries any: real transparency, or
        // the transparent "unchanged" pixels of blended frames.
        vp8x[0] = 0x02 | if self.alpha || self.blended { 0x10 } else { 0 };
        vp8x[4..7].copy_from_slice(&u24(self.width - 1));
        vp8x[7..10].copy_from_slice(&u24(self.height - 1));
        chunk(&mut body, b"VP8X", &vp8x);

        let mut anim = [0u8; 6];
        anim[..4].copy_from_slice(&self.background_bgra);
        anim[4..6].copy_from_slice(&self.loop_count.to_le_bytes());
        chunk(&mut body, b"ANIM", &anim);

        for f in &self.frames {
            let vp8l_chunk = 8 + f.vp8l.len() + f.vp8l.len() % 2;
            let mut anmf = Vec::with_capacity(16 + vp8l_chunk);
            anmf.extend_from_slice(&u24(f.x / 2));
            anmf.extend_from_slice(&u24(f.y / 2));
            anmf.extend_from_slice(&u24(f.width - 1));
            anmf.extend_from_slice(&u24(f.height - 1));
            anmf.extend_from_slice(&u24(f.duration_ms));
            // Reserved (6 bits), blending (0 = alpha-blend, 1 = do not
            // blend), disposal (0 = keep).
            anmf.push(if f.blend { 0x00 } else { 0x02 });
            chunk(&mut anmf, b"VP8L", &f.vp8l);
            chunk(&mut body, b"ANMF", &anmf);
        }

        let size = u32::try_from(body.len()).map_err(|_| WebpError::TooLarge)?;
        let mut out = Vec::with_capacity(body.len() + 8);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&body);
        Ok(out)
    }
}

fn u24(v: u32) -> [u8; 3] {
    let b = v.to_le_bytes();
    [b[0], b[1], b[2]]
}

/// Appends a RIFF chunk (padded to an even size).
fn chunk(out: &mut Vec<u8>, fourcc: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(fourcc);
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
}

/// Whether two RGBA pixels differ by at most `tol` in every channel.
pub(crate) fn same(a: &[u8; 4], b: &[u8; 4], tol: u8) -> bool {
    a.iter().zip(b).all(|(p, q)| p.abs_diff(*q) <= tol)
}

/// The smallest rectangle holding every pixel of `b` that differs from
/// `a` by more than `tol`, with its origin moved to even coordinates;
/// `None` if there is none.
pub(crate) fn changed_rect(
    a: &[u8],
    b: &[u8],
    width: u32,
    tol: u8,
) -> Option<(u32, u32, u32, u32)> {
    let row = width as usize * 4;
    let rows_a = a.chunks_exact(row);
    let rows_b = b.chunks_exact(row);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0usize, 0usize);
    for (y, (ra, rb)) in rows_a.zip(rows_b).enumerate() {
        if ra == rb {
            continue;
        }
        // First and last differing pixel in this row.
        let differs = |(p, q): (&[u8; 4], &[u8; 4])| !same(p, q, tol);
        let first = ra
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rb.as_chunks::<4>().0.iter())
            .position(differs);
        let Some(f) = first else {
            continue;
        };
        let l = ra
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rb.as_chunks::<4>().0.iter())
            .rposition(differs)
            .unwrap_or(f);
        x0 = x0.min(f);
        x1 = x1.max(l + 1);
        y0 = y0.min(y);
        y1 = y + 1;
    }
    if x0 == usize::MAX {
        return None;
    }
    let (x0, y0) = (x0 & !1, y0 & !1);
    Some((x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// Encodes one RGBA frame losslessly and returns its VP8L bitstream.
fn encode_vp8l(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, WebpError> {
    let mut file = Vec::new();
    WebPEncoder::new(&mut file)
        .encode(rgba, width, height, ColorType::Rgba8)
        .map_err(|e| WebpError::Encode(e.to_string()))?;
    // A metadata-free still is "RIFF size WEBP VP8L len payload".
    if file.len() < 20 || &file[12..16] != b"VP8L" {
        return Err(WebpError::Encode(
            "the encoder did not write a VP8L chunk".into(),
        ));
    }
    let len = u32::from_le_bytes([file[16], file[17], file[18], file[19]]) as usize;
    let payload = file
        .get(20..20 + len)
        .ok_or_else(|| WebpError::Encode("truncated VP8L chunk".into()))?;
    let mut out = Vec::with_capacity(len);
    out.write_all(payload)
        .map_err(|e| WebpError::Encode(e.to_string()))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_rect_finds_the_difference_on_even_origins() {
        let (w, h) = (8u32, 6u32);
        let a = vec![0u8; (w * h * 4) as usize];
        let mut b = a.clone();
        assert_eq!(changed_rect(&a, &b, w, 0), None);
        // Pixels (3,1) and (5,4) change.
        b[((w + 3) * 4) as usize] = 9;
        b[((4 * w + 5) * 4 + 2) as usize] = 9;
        assert_eq!(changed_rect(&a, &b, w, 0), Some((2, 0, 4, 5)));
    }

    #[test]
    fn rejects_bad_sizes_and_buffers() {
        assert!(matches!(
            AnimatedWebp::new(0, 4),
            Err(WebpError::Size(0, 4))
        ));
        assert!(AnimatedWebp::new(MAX_SIDE + 1, 4).is_err());
        let Ok(mut a) = AnimatedWebp::new(2, 2) else {
            panic!("2x2 canvas refused");
        };
        assert!(matches!(
            a.add_frame(&[0; 15], 10),
            Err(WebpError::BufferLength {
                expected: 16,
                got: 15
            })
        ));
        assert!(matches!(a.finish(), Err(WebpError::Empty)));
    }
}
