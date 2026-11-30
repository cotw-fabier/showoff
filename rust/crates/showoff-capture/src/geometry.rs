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

    #[test]
    fn points_to_pixels_never_zero() {
        assert_eq!(points_to_pixels(0.1, 1.0), 1);
        assert_eq!(points_to_pixels(1512.0, 2.0), 3024);
    }
}
