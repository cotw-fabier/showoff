//! Rectangles in points and their snapping to a display's pixel grid.

/// A rectangle in points, `f64`, origin top-left, y down.
///
/// Field names match the wire contract (`{"x","y","w","h"}`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

impl Rect {
    /// A rectangle from its origin and size.
    #[must_use]
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// Area of the overlap with `other`, zero when they do not touch.
    #[must_use]
    pub fn intersection_area(&self, other: &Self) -> f64 {
        let w = (self.x + self.w).min(other.x + other.w) - self.x.max(other.x);
        let h = (self.y + self.h).min(other.y + other.h) - self.y.max(other.y);
        if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
    }

    /// Whether `p` lies inside (left and top edges inclusive, right and
    /// bottom exclusive).
    #[must_use]
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.x + self.w && p.y >= self.y && p.y < self.y + self.h
    }

    /// The overlap with `other`, `None` when they do not overlap.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = (self.x + self.w).min(other.x + other.w);
        let y1 = (self.y + self.h).min(other.y + other.h);
        (x1 > x0 && y1 > y0).then(|| Self::new(x0, y0, x1 - x0, y1 - y0))
    }

    /// The parts of `self` not covered by `other`: at most four
    /// non-overlapping rectangles (full-width bands above and below, then
    /// the pieces left and right of the overlap).
    #[must_use]
    pub fn subtract(&self, other: &Self) -> Vec<Self> {
        let Some(cut) = self.intersect(other) else {
            return vec![*self];
        };
        let mut out = Vec::with_capacity(4);
        let (x1, y1) = (self.x + self.w, self.y + self.h);
        let (cx1, cy1) = (cut.x + cut.w, cut.y + cut.h);
        if cut.y > self.y {
            out.push(Self::new(self.x, self.y, self.w, cut.y - self.y));
        }
        if cy1 < y1 {
            out.push(Self::new(self.x, cy1, self.w, y1 - cy1));
        }
        if cut.x > self.x {
            out.push(Self::new(self.x, cut.y, cut.x - self.x, cut.h));
        }
        if cx1 < x1 {
            out.push(Self::new(cx1, cut.y, x1 - cx1, cut.h));
        }
        out
    }
}

/// A point in global points, origin top-left of the main display, y down
/// (the same space as [`Rect`] frames).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    /// Horizontal position.
    pub x: f64,
    /// Vertical position.
    pub y: f64,
}

impl Point {
    /// A point from its coordinates.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// Most rectangles a visible region is described with; past it the region
/// is left as it is (a few slivers too many shown is better than a stall).
pub(crate) const MAX_CLIP_RECTS: usize = 256;

/// What is left of `frame` once every rectangle in `fronts` is taken away:
/// non-overlapping rectangles, empty when it is fully covered.
pub(crate) fn visible_parts(frame: Rect, fronts: impl IntoIterator<Item = Rect>) -> Vec<Rect> {
    let mut parts = vec![frame];
    for front in fronts {
        if parts.is_empty() || parts.len() > MAX_CLIP_RECTS {
            break;
        }
        if front.w <= 0.0 || front.h <= 0.0 {
            continue;
        }
        parts = parts.iter().flat_map(|p| p.subtract(&front)).collect();
    }
    parts
}

/// A rectangle on a display's pixel grid, origin top-left of the display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PixelRect {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
}

/// Snaps a display-local rectangle in points to the display's pixel grid.
///
/// Each edge is rounded to the nearest pixel (so a rectangle already on the
/// grid is unchanged, and two rectangles sharing an edge still share it), then
/// clamped to the display. Returns `None` when nothing is left, or when an
/// input is not finite.
#[must_use]
pub fn snap_to_pixels(
    rect: &Rect,
    scale: f64,
    display_w_px: u32,
    display_h_px: u32,
) -> Option<PixelRect> {
    let all_finite = [rect.x, rect.y, rect.w, rect.h, scale]
        .iter()
        .all(|v| v.is_finite());
    if !all_finite || scale <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    let edge = |v: f64, max: u32| -> u32 {
        let px = (v * scale).round().clamp(0.0, f64::from(max));
        // In range by the clamp above, and integral by `round`.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let px = px as u32;
        px
    };
    let x0 = edge(rect.x, display_w_px);
    let y0 = edge(rect.y, display_h_px);
    let x1 = edge(rect.x + rect.w, display_w_px);
    let y1 = edge(rect.y + rect.h, display_h_px);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(PixelRect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    })
}

/// Rounds a size in points to whole pixels at `scale`, at least one pixel.
#[must_use]
pub fn points_to_pixels(points: f64, scale: f64) -> u32 {
    let px = (points * scale).round().clamp(1.0, f64::from(u32::MAX));
    // In range by the clamp above, and integral by `round`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let px = px as u32;
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_points_on_retina_double() {
        let r = snap_to_pixels(&Rect::new(10.0, 20.0, 300.0, 200.0), 2.0, 3024, 1964);
        assert_eq!(
            r,
            Some(PixelRect {
                x: 20,
                y: 40,
                w: 600,
                h: 400
            })
        );
    }

    #[test]
    fn half_points_on_retina_are_exact() {
        let r = snap_to_pixels(&Rect::new(10.5, 20.5, 100.5, 50.0), 2.0, 3024, 1964);
        assert_eq!(
            r,
            Some(PixelRect {
                x: 21,
                y: 41,
                w: 201,
                h: 100
            })
        );
    }

    #[test]
    fn one_x_rounds_edges_not_sizes() {
        // Edges 10.4 -> 10 and 110.6 -> 111: width 101, not round(100.2) = 100.
        let r = snap_to_pixels(&Rect::new(10.4, 0.0, 100.2, 10.0), 1.0, 3440, 1440);
        assert_eq!(
            r,
            Some(PixelRect {
                x: 10,
                y: 0,
                w: 101,
                h: 10
            })
        );
    }

    #[test]
    fn clamps_to_the_display() {
        let r = snap_to_pixels(&Rect::new(-50.0, -50.0, 100.0, 100.0), 1.0, 3440, 1440);
        assert_eq!(
            r,
            Some(PixelRect {
                x: 0,
                y: 0,
                w: 50,
                h: 50
            })
        );
        let r = snap_to_pixels(&Rect::new(3400.0, 1400.0, 100.0, 100.0), 1.0, 3440, 1440);
        assert_eq!(
            r,
            Some(PixelRect {
                x: 3400,
                y: 1400,
                w: 40,
                h: 40
            })
        );
    }

    #[test]
    fn empty_and_outside_are_none() {
        assert_eq!(
            snap_to_pixels(&Rect::new(0.0, 0.0, 0.0, 10.0), 2.0, 100, 100),
            None
        );
        assert_eq!(
            snap_to_pixels(&Rect::new(500.0, 0.0, 10.0, 10.0), 1.0, 100, 100),
            None
        );
        assert_eq!(
            snap_to_pixels(&Rect::new(0.0, 0.0, 0.2, 0.2), 1.0, 100, 100),
            None
        );
        assert_eq!(
            snap_to_pixels(&Rect::new(f64::NAN, 0.0, 10.0, 10.0), 1.0, 100, 100),
            None
        );
        assert_eq!(
            snap_to_pixels(&Rect::new(0.0, 0.0, 10.0, 10.0), 0.0, 100, 100),
            None
        );
    }

    #[test]
    fn intersection_area_picks_the_larger_overlap() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert!((a.intersection_area(&Rect::new(50.0, 50.0, 100.0, 100.0)) - 2500.0).abs() < 1e-9);
        assert!(
            a.intersection_area(&Rect::new(100.0, 0.0, 10.0, 10.0))
                .abs()
                < 1e-9
        );
    }

    fn area(rs: &[Rect]) -> f64 {
        rs.iter().map(|r| r.w * r.h).sum()
    }

    #[test]
    fn subtract_leaves_the_uncovered_parts() {
        let a = Rect::new(0.0, 0.0, 100.0, 100.0);
        // A hole in the middle: four pieces.
        let parts = a.subtract(&Rect::new(25.0, 25.0, 50.0, 50.0));
        assert_eq!(parts.len(), 4);
        assert!((area(&parts) - 7500.0).abs() < 1e-9);
        // A corner: two pieces.
        let parts = a.subtract(&Rect::new(50.0, 50.0, 100.0, 100.0));
        assert_eq!(parts.len(), 2);
        assert!((area(&parts) - 7500.0).abs() < 1e-9);
        // Disjoint: unchanged. Covering: nothing.
        assert_eq!(a.subtract(&Rect::new(200.0, 0.0, 10.0, 10.0)), vec![a]);
        assert!(a.subtract(&Rect::new(-1.0, -1.0, 200.0, 200.0)).is_empty());
    }

    #[test]
    fn visible_parts_do_not_overlap_and_add_up() {
        let frame = Rect::new(100.0, 100.0, 400.0, 300.0);
        let fronts = [
            Rect::new(50.0, 50.0, 200.0, 200.0),
            Rect::new(300.0, 200.0, 400.0, 100.0),
            Rect::new(150.0, 350.0, 50.0, 500.0),
        ];
        let parts = visible_parts(frame, fronts);
        for (i, p) in parts.iter().enumerate() {
            assert!(p.w > 0.0 && p.h > 0.0);
            assert!(frame.intersect(p) == Some(*p), "inside the frame");
            for f in &fronts {
                assert!(p.intersect(f).is_none(), "{p:?} overlaps {f:?}");
            }
            for q in &parts[i + 1..] {
                assert!(p.intersect(q).is_none(), "{p:?} overlaps {q:?}");
            }
        }
        // 120000 - 150*150 (first) - 200*100 (second) - 50*50 (third)
        assert!((area(&parts) - (120_000.0 - 22_500.0 - 20_000.0 - 2_500.0)).abs() < 1e-6);
        assert!(visible_parts(frame, [Rect::new(0.0, 0.0, 1000.0, 1000.0)]).is_empty());
    }

    #[test]
    fn contains_is_half_open() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(a.contains(Point::new(0.0, 0.0)));
        assert!(a.contains(Point::new(9.9, 9.9)));
        assert!(!a.contains(Point::new(10.0, 5.0)));
        assert!(!a.contains(Point::new(-0.1, 5.0)));
    }

    #[test]
    fn points_to_pixels_never_zero() {
        assert_eq!(points_to_pixels(0.1, 1.0), 1);
        assert_eq!(points_to_pixels(1512.0, 2.0), 3024);
    }
}
