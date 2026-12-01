//! A standard arrow, drawn here, for recordings without cursor images
//! (`NSCursor.currentSystemCursor` may return nil in a future macOS; spec
//! risk 6).

/// The stand-in arrow as PNG.
#[derive(Clone, Debug, PartialEq)]
pub struct FallbackArrow {
    /// The image; empty if encoding failed (never seen).
    pub png: Vec<u8>,
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
    /// The tip, in pixels from the top-left corner.
    pub hotspot_px: (f64, f64),
    /// Pixels per point of the image (it is drawn at 2x).
    pub px_per_pt: f64,
}

/// Size of the arrow image in points, and its pixels per point.
const SIZE_PT: (f64, f64) = (20.0, 28.0);
const PX_PER_PT: f64 = 2.0;
/// The arrow's outline in points: tip at (3, 2).
const SHAPE: [(f64, f64); 7] = [
    (3.0, 2.0),
    (3.0, 21.0),
    (7.5, 17.0),
    (10.5, 24.0),
    (13.5, 22.8),
    (10.6, 16.0),
    (16.5, 16.0),
];
/// White border width in points.
const BORDER_PT: f64 = 1.3;

fn inside(x: f64, y: f64) -> bool {
    let mut odd = false;
    let n = SHAPE.len();
    for i in 0..n {
        let (ax, ay) = SHAPE[i];
        let (bx, by) = SHAPE[(i + 1) % n];
        if (ay > y) != (by > y) && x < ax + (y - ay) * (bx - ax) / (by - ay) {
            odd = !odd;
        }
    }
    odd
}

fn edge_distance(x: f64, y: f64) -> f64 {
    let n = SHAPE.len();
    (0..n)
        .map(|i| {
            let (ax, ay) = SHAPE[i];
            let (bx, by) = SHAPE[(i + 1) % n];
            let (dx, dy) = (bx - ax, by - ay);
            let len2 = dx * dx + dy * dy;
            let u = if len2 > 0.0 {
                (((x - ax) * dx + (y - ay) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (x - (ax + u * dx)).hypot(y - (ay + u * dy))
        })
        .fold(f64::INFINITY, f64::min)
}

/// The standard arrow: black with a white border, 20x28 pt drawn at 2x,
/// anti-aliased (4x4 samples per pixel).
#[must_use]
pub fn fallback_arrow() -> FallbackArrow {
    let w = (SIZE_PT.0 * PX_PER_PT) as u32;
    let h = (SIZE_PT.1 * PX_PER_PT) as u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    const N: u32 = 4;
    for py in 0..h {
        for px in 0..w {
            let (mut cover, mut white) = (0.0f64, 0.0f64);
            for sy in 0..N {
                for sx in 0..N {
                    let x = (f64::from(px) + (f64::from(sx) + 0.5) / f64::from(N)) / PX_PER_PT;
                    let y = (f64::from(py) + (f64::from(sy) + 0.5) / f64::from(N)) / PX_PER_PT;
                    let d = edge_distance(x, y);
                    if inside(x, y) {
                        cover += 1.0;
                        if d < BORDER_PT {
                            white += 1.0;
                        }
                    } else if d < BORDER_PT {
                        cover += 1.0;
                        white += 1.0;
                    }
                }
            }
            let samples = f64::from(N * N);
            let a = cover / samples;
            let i = ((py * w + px) * 4) as usize;
            if a > 0.0 {
                let v = (255.0 * white / cover).round() as u8;
                rgba[i..i + 4].copy_from_slice(&[v, v, v, (255.0 * a).round() as u8]);
            }
        }
    }
    let png = encode(w, h, &rgba).unwrap_or_default();
    FallbackArrow {
        png,
        width_px: w,
        height_px: h,
        hotspot_px: (SHAPE[0].0 * PX_PER_PT, SHAPE[0].1 * PX_PER_PT),
        px_per_pt: PX_PER_PT,
    }
}

fn encode(w: u32, h: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
        writer.finish().ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_is_a_png_with_its_tip_opaque_and_corner_clear() {
        let a = fallback_arrow();
        assert_eq!(crate::cursor::png_size(&a.png), Some((40, 56)));
        assert_eq!(a.hotspot_px, (6.0, 4.0));
        let decoder = png::Decoder::new(std::io::Cursor::new(&a.png));
        let Ok(mut reader) = decoder.read_info() else {
            panic!("not a PNG");
        };
        let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
        assert!(reader.next_frame(&mut buf).is_ok());
        let px = |x: usize, y: usize| &buf[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4];
        assert_eq!(px(0, 55)[3], 0, "bottom-left corner is clear");
        // Inside the body, well away from the border: black and opaque.
        assert_eq!(px(9, 20), &[0, 0, 0, 255]);
    }
}
