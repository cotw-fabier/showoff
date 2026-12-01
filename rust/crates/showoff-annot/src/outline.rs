//! Outline generation: the closed polygons that stand for strokes the engine
//! has no primitive for (lines, arrows, freehand ink, callout bubbles).
//!
//! Every polygon here is meant for a **non-zero winding** fill. Stroke
//! outlines overlap themselves on the inside of joins and where a stroke
//! crosses itself; under non-zero winding those overlaps fill solid, under
//! even-odd they would punch holes.

use crate::geom::{Point, Rect};

/// Length and half-width of an arrow head for a shaft of `width`.
pub fn arrow_head_size(width: f64) -> (f64, f64) {
    let len = (width * 4.0).max(14.0);
    (len, len * 0.5)
}

/// Width of the ring drawn around a step badge of `radius`.
pub fn step_ring_width(radius: f64) -> f64 {
    (radius * 0.12).max(1.5)
}

/// Half the width of a callout tail where it meets the bubble.
pub fn callout_tail_half_width(rect: Rect, font_size: f64) -> f64 {
    (font_size * 0.5).max(6.0).min(rect.w.min(rect.h) / 2.0)
}

/// How many straight pieces approximate an arc of `sweep` radians at
/// `radius` so that the polygon stays within a quarter pixel of the curve.
fn arc_steps(radius: f64, sweep: f64) -> usize {
    if radius <= 0.25 {
        return 1;
    }
    let step = 2.0 * (1.0 - 0.25 / radius).clamp(-1.0, 1.0).acos();
    ((sweep.abs() / step.max(0.05)).ceil() as usize).clamp(1, 256)
}

/// Append the arc around `c` from angle `a0`, sweeping `sweep` radians, to
/// `out`. The start point is included only when `with_start` is set; the end
/// point always is.
fn push_arc(out: &mut Vec<Point>, c: Point, radius: f64, a0: f64, sweep: f64, with_start: bool) {
    let n = arc_steps(radius, sweep);
    let first = if with_start { 0 } else { 1 };
    for i in first..=n {
        let a = a0 + sweep * i as f64 / n as f64;
        out.push(Point::new(c.x + radius * a.cos(), c.y + radius * a.sin()));
    }
}

/// A regular polygon approximating the circle around `center`.
pub fn circle(center: Point, radius: f64) -> Vec<Point> {
    let mut out = Vec::new();
    let n = arc_steps(radius, std::f64::consts::TAU).max(8);
    for i in 0..n {
        let a = std::f64::consts::TAU * i as f64 / n as f64;
        out.push(Point::new(
            center.x + radius * a.cos(),
            center.y + radius * a.sin(),
        ));
    }
    out
}

/// Drop points that repeat the one before them.
fn dedup(points: &[Point]) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(points.len());
    for p in points {
        if out.last().is_none_or(|q| q.distance(*p) > 1e-6) {
            out.push(*p);
        }
    }
    out
}

/// The outline of the stroke of `width` along the open polyline `points`,
/// with round joins and round ends, as one closed polygon for a non-zero
/// fill. A single point gives a dot; no points give an empty polygon.
///
/// Outer sides of joins are arcs. Inner sides go through the vertex itself,
/// which keeps the outline correct under non-zero winding however sharp the
/// turn, including a full reversal.
pub fn stroke_polyline(points: &[Point], width: f64) -> Vec<Point> {
    use std::f64::consts::PI;
    let pts = dedup(points);
    let h = (width / 2.0).max(0.0);
    match pts.len() {
        0 => return Vec::new(),
        1 => return circle(pts[0], h),
        _ => {}
    }
    // Unit direction of each segment.
    let dirs: Vec<(f64, f64)> = pts
        .windows(2)
        .map(|w| {
            let len = w[0].distance(w[1]);
            ((w[1].x - w[0].x) / len, (w[1].y - w[0].y) / len)
        })
        .collect();
    let last = dirs.len() - 1;
    // `n` is `d` turned a quarter turn; the "plus" side of a segment is
    // `p + n * h`. All arcs sweep the same way (negative angle), so the
    // whole outline has one orientation.
    let normal = |d: (f64, f64)| (-d.1, d.0);
    let side = |p: Point, d: (f64, f64), sign: f64| {
        let n = normal(d);
        Point::new(p.x + sign * n.0 * h, p.y + sign * n.1 * h)
    };
    let angle = |v: (f64, f64)| v.1.atan2(v.0);
    let mut out = Vec::with_capacity(pts.len() * 4 + 32);

    // Plus side, start to end.
    out.push(side(pts[0], dirs[0], 1.0));
    for i in 1..pts.len() - 1 {
        let (a, b) = (dirs[i - 1], dirs[i]);
        let cross = a.0 * b.1 - a.1 * b.0;
        let dot = a.0 * b.0 + a.1 * b.1;
        let theta = cross.abs().atan2(dot);
        if theta < 1e-9 {
            continue;
        }
        if cross < 0.0 || (cross == 0.0 && dot < 0.0) {
            // The plus side is the outside of the turn: a round join.
            push_arc(&mut out, pts[i], h, angle(normal(a)), -theta, true);
        } else {
            out.push(side(pts[i], a, 1.0));
            out.push(pts[i]);
            out.push(side(pts[i], b, 1.0));
        }
    }
    // End cap: from the plus side round the front to the minus side.
    push_arc(
        &mut out,
        pts[pts.len() - 1],
        h,
        angle(normal(dirs[last])),
        -PI,
        true,
    );
    // Minus side, end to start.
    for i in (1..pts.len() - 1).rev() {
        let (a, b) = (dirs[i - 1], dirs[i]);
        let cross = a.0 * b.1 - a.1 * b.0;
        let dot = a.0 * b.0 + a.1 * b.1;
        let theta = cross.abs().atan2(dot);
        if theta < 1e-9 {
            continue;
        }
        if cross > 0.0 {
            // The minus side is the outside of the turn.
            let nb = normal(b);
            push_arc(&mut out, pts[i], h, angle((-nb.0, -nb.1)), -theta, true);
        } else {
            out.push(side(pts[i], b, -1.0));
            out.push(pts[i]);
            out.push(side(pts[i], a, -1.0));
        }
    }
    // Start cap: from the minus side round the back to the plus side.
    let n0 = normal(dirs[0]);
    push_arc(&mut out, pts[0], h, angle((-n0.0, -n0.1)), -PI, false);
    out
}

/// Thin a polyline: drop every point that lies within `tolerance` of the
/// line through its kept neighbours (Ramer-Douglas-Peucker). Ends are kept.
pub fn simplify(points: &[Point], tolerance: f64) -> Vec<Point> {
    let pts = dedup(points);
    if pts.len() < 3 {
        return pts;
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0usize, pts.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let mut worst = (0.0f64, a);
        for i in a + 1..b {
            let d = pts[i].distance_to_segment(pts[a], pts[b]);
            if d > worst.0 {
                worst = (d, i);
            }
        }
        if worst.0 > tolerance {
            keep[worst.1] = true;
            stack.push((a, worst.1));
            stack.push((worst.1, b));
        }
    }
    pts.iter()
        .zip(keep)
        .filter(|(_, k)| *k)
        .map(|(p, _)| *p)
        .collect()
}

/// The outline of an arrow with a filled triangular head at `to` and a
/// round tail at `from`, as one closed polygon. Shorter than its head, the
/// arrow is the head alone.
pub fn arrow_triangle(from: Point, to: Point, width: f64) -> Vec<Point> {
    let len = from.distance(to);
    if len <= 1e-6 {
        return circle(from, width / 2.0);
    }
    let d = ((to.x - from.x) / len, (to.y - from.y) / len);
    let n = (-d.1, d.0);
    let h = width / 2.0;
    let (head_len, head_half) = arrow_head_size(width);
    let head_len = head_len.min(len);
    let head_half = head_half * (head_len / arrow_head_size(width).0).max(0.5);
    let base = Point::new(to.x - d.0 * head_len, to.y - d.1 * head_len);
    let at = |p: Point, k: f64| Point::new(p.x + n.0 * k, p.y + n.1 * k);
    let mut out = Vec::new();
    if head_len < len {
        out.push(at(from, h));
        out.push(at(base, h));
    }
    out.push(at(base, head_half));
    out.push(to);
    out.push(at(base, -head_half));
    if head_len < len {
        out.push(at(base, -h));
        // Round tail: from the minus side round the back to the plus side.
        push_arc(
            &mut out,
            from,
            h,
            (-n.1).atan2(-n.0),
            -std::f64::consts::PI,
            true,
        );
        out.pop();
    }
    out
}

/// The outline of an arrow whose head is two strokes forming a V at `to`,
/// as one closed polygon (the stroke of tail, tip, one barb, tip, other
/// barb).
pub fn arrow_open(from: Point, to: Point, width: f64) -> Vec<Point> {
    let len = from.distance(to);
    if len <= 1e-6 {
        return circle(from, width / 2.0);
    }
    let d = ((to.x - from.x) / len, (to.y - from.y) / len);
    let n = (-d.1, d.0);
    let (head_len, head_half) = arrow_head_size(width);
    let head_len = head_len.min(len);
    let barb = |sign: f64| {
        Point::new(
            to.x - d.0 * head_len + sign * n.0 * head_half,
            to.y - d.1 * head_len + sign * n.1 * head_half,
        )
    };
    stroke_polyline(&[from, to, barb(1.0), to, barb(-1.0)], width)
}

/// The outline of an arrow's shaft with a filled triangular head at either
/// end, both ends or neither, as one closed polygon. An end without a
/// triangle is round. With two heads each takes at most half the length.
pub fn arrow_shaft(
    from: Point,
    to: Point,
    width: f64,
    triangle_at_from: bool,
    triangle_at_to: bool,
) -> Vec<Point> {
    use std::f64::consts::PI;
    let len = from.distance(to);
    if len <= 1e-6 {
        return circle(from, width / 2.0);
    }
    let d = ((to.x - from.x) / len, (to.y - from.y) / len);
    let n = (-d.1, d.0);
    let h = width / 2.0;
    let (full_len, full_half) = arrow_head_size(width);
    let heads = f64::from(u8::from(triangle_at_from) + u8::from(triangle_at_to));
    let head_len = full_len.min(len / heads.max(1.0));
    let head_half = full_half * (head_len / full_len).max(0.5);
    let at = |p: Point, k: f64| Point::new(p.x + n.0 * k, p.y + n.1 * k);
    let along = |p: Point, k: f64| Point::new(p.x + d.0 * k, p.y + d.1 * k);
    // Heads that meet in the middle leave no shaft between them.
    let shaft = head_len * heads < len - 1e-9;
    let mut out = Vec::new();
    // The `to` end, from the plus side round to the minus side.
    if triangle_at_to {
        let base = along(to, -head_len);
        if shaft {
            out.push(at(base, h));
        }
        out.extend([at(base, head_half), to, at(base, -head_half)]);
        if shaft {
            out.push(at(base, -h));
        }
    } else {
        push_arc(&mut out, to, h, n.1.atan2(n.0), -PI, true);
    }
    // The `from` end, from the minus side round to the plus side.
    if triangle_at_from {
        let base = along(from, head_len);
        if shaft {
            out.push(at(base, -h));
        }
        out.extend([at(base, -head_half), from, at(base, head_half)]);
        if shaft {
            out.push(at(base, h));
        }
    } else {
        push_arc(&mut out, from, h, (-n.1).atan2(-n.0), -PI, true);
    }
    dedup(&out)
}

/// The two barbs of an open arrow head at `tip`, for an arrow that comes
/// from `other`: barb, tip, barb, ready for [`stroke_polyline`]. `None` when
/// the two points coincide. `max_len` limits the head's length (half the
/// arrow when it has a head at each end).
pub fn arrow_barbs(tip: Point, other: Point, width: f64, max_len: f64) -> Option<[Point; 3]> {
    let len = other.distance(tip);
    if len <= 1e-6 {
        return None;
    }
    let d = ((tip.x - other.x) / len, (tip.y - other.y) / len);
    let n = (-d.1, d.0);
    let (head_len, head_half) = arrow_head_size(width);
    let head_len = head_len.min(max_len.max(0.0));
    let barb = |sign: f64| {
        Point::new(
            tip.x - d.0 * head_len + sign * n.0 * head_half,
            tip.y - d.1 * head_len + sign * n.1 * head_half,
        )
    };
    Some([barb(1.0), tip, barb(-1.0)])
}

/// The outline of a callout bubble: the rounded box `rect` with a triangular
/// tail to `tip` on the side of the box that faces it. No tail when `tip`
/// is inside the box.
pub fn callout_bubble(
    rect: Rect,
    tip: Point,
    corner_radius: f64,
    tail_half_width: f64,
) -> Vec<Point> {
    use std::f64::consts::FRAC_PI_2;
    let r = rect.normalized();
    let rad = corner_radius.clamp(0.0, r.w.min(r.h) / 2.0);
    // Which side the tail leaves from: 0 top, 1 right, 2 bottom, 3 left.
    let dx = tip.x - tip.x.clamp(r.x, r.right());
    let dy = tip.y - tip.y.clamp(r.y, r.bottom());
    let tail_side = if dx == 0.0 && dy == 0.0 {
        None
    } else if dy.abs() >= dx.abs() {
        Some(if dy < 0.0 { 0 } else { 2 })
    } else {
        Some(if dx > 0.0 { 1 } else { 3 })
    };
    // The tail's base on an edge running from `lo` to `hi` (corners removed).
    let base = |want: f64, lo: f64, hi: f64| -> Option<(f64, f64)> {
        let half = tail_half_width.min((hi - lo) / 2.0);
        if half <= 0.0 {
            return None;
        }
        // When the tail is as wide as the edge, `lo + half` can round past
        // `hi - half`; `f64::clamp` would panic, so clamp by hand.
        let (min, max) = (lo + half, hi - half);
        let mid = if min >= max {
            (lo + hi) / 2.0
        } else {
            want.clamp(min, max)
        };
        Some((mid - half, mid + half))
    };
    let mut out = Vec::new();
    // Clockwise on screen from the top-left corner's end on the top edge.
    out.push(Point::new(r.x + rad, r.y));
    if tail_side == Some(0)
        && let Some((a, b)) = base(tip.x, r.x + rad, r.right() - rad)
    {
        out.extend([Point::new(a, r.y), tip, Point::new(b, r.y)]);
    }
    push_arc(
        &mut out,
        Point::new(r.right() - rad, r.y + rad),
        rad,
        -FRAC_PI_2,
        FRAC_PI_2,
        true,
    );
    if tail_side == Some(1)
        && let Some((a, b)) = base(tip.y, r.y + rad, r.bottom() - rad)
    {
        out.extend([Point::new(r.right(), a), tip, Point::new(r.right(), b)]);
    }
    push_arc(
        &mut out,
        Point::new(r.right() - rad, r.bottom() - rad),
        rad,
        0.0,
        FRAC_PI_2,
        true,
    );
    if tail_side == Some(2)
        && let Some((a, b)) = base(tip.x, r.x + rad, r.right() - rad)
    {
        out.extend([Point::new(b, r.bottom()), tip, Point::new(a, r.bottom())]);
    }
    push_arc(
        &mut out,
        Point::new(r.x + rad, r.bottom() - rad),
        rad,
        FRAC_PI_2,
        FRAC_PI_2,
        true,
    );
    if tail_side == Some(3)
        && let Some((a, b)) = base(tip.y, r.y + rad, r.bottom() - rad)
    {
        out.extend([Point::new(r.x, b), tip, Point::new(r.x, a)]);
    }
    push_arc(
        &mut out,
        Point::new(r.x + rad, r.y + rad),
        rad,
        2.0 * FRAC_PI_2,
        FRAC_PI_2,
        true,
    );
    dedup(&out)
}

/// The picture of a laser at its own time `t_us` (see
/// [`Laser::frame`](crate::Laser::frame)): the trail is a ribbon along the
/// pointer's path over the last `trail_ms`, `LASER_TRAIL_WIDTH` of the dot
/// wide at the dot and tapering linearly to nothing at its oldest end, cut
/// into at most `LASER_BANDS` bands by age, each filled with one alpha (the
/// fraction of the trail still to live, rounded up to a band step).
pub fn laser_frame(l: &crate::object::Laser, t_us: i64) -> crate::object::LaserFrame {
    use crate::object::{LASER_BANDS, LASER_TRAIL_WIDTH, LaserFrame};
    let Some(head) = l.position_at(t_us) else {
        return LaserFrame::default();
    };
    let mut frame = LaserFrame {
        bands: Vec::new(),
        head: Some(head),
    };
    let trail = i64::from(l.trail_ms) * 1000;
    if trail <= 0 || l.width.is_nan() || l.width <= 0.0 {
        return frame;
    }
    let start = (t_us - trail).max(l.first_t_us());
    if start >= t_us {
        return frame;
    }
    let life = |t: i64| (1.0 - (t_us - t) as f64 / trail as f64).clamp(0.0, 1.0);
    // Samples along the trail, oldest first: position and life (1 at the dot).
    let mut samples: Vec<(Point, f64)> = Vec::new();
    let mut push = |p: Point, f: f64| match samples.last_mut() {
        Some(last) if last.0.distance(p) < 0.25 => *last = (p, f),
        _ => samples.push((p, f)),
    };
    if let Some(tail) = l.position_at(start) {
        push(tail, life(start));
    }
    for p in l.points.iter().filter(|p| p.t_us > start && p.t_us < t_us) {
        push(p.point(), life(p.t_us));
    }
    push(head, 1.0);
    if samples.len() < 2 {
        return frame;
    }
    let half = l.width * LASER_TRAIL_WIDTH / 2.0;
    let dirs: Vec<(f64, f64)> = samples
        .windows(2)
        .map(|w| {
            let len = w[0].0.distance(w[1].0);
            ((w[1].0.x - w[0].0.x) / len, (w[1].0.y - w[0].0.y) / len)
        })
        .collect();
    let normal = |d: (f64, f64)| (-d.1, d.0);
    let sides: Vec<(Point, Point)> = samples
        .iter()
        .enumerate()
        .map(|(i, &(p, f))| {
            let before = i.checked_sub(1).map(|j| normal(dirs[j]));
            let after = dirs.get(i).map(|d| normal(*d));
            let n = match (before, after) {
                (Some(a), Some(b)) => {
                    let s = (a.0 + b.0, a.1 + b.1);
                    let len = s.0.hypot(s.1);
                    if len < 1e-3 {
                        a
                    } else {
                        (s.0 / len, s.1 / len)
                    }
                }
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => (0.0, 0.0),
            };
            let h = half * f;
            (
                Point::new(p.x + n.0 * h, p.y + n.1 * h),
                Point::new(p.x - n.0 * h, p.y - n.1 * h),
            )
        })
        .collect();
    let bands = LASER_BANDS.max(1) as f64;
    let level = |i: usize| {
        ((samples[i].1 + samples[i + 1].1) / 2.0 * bands)
            .ceil()
            .max(1.0)
    };
    let mut a = 0;
    while a < dirs.len() {
        let lv = level(a);
        let mut b = a + 1;
        while b < dirs.len() && level(b) == lv {
            b += 1;
        }
        // Segments a..b, vertices a..=b.
        let mut poly: Vec<Point> = (a..=b).map(|i| sides[i].0).collect();
        poly.extend((a..=b).rev().map(|i| sides[i].1));
        let poly = dedup(&poly);
        if poly.len() >= 3 {
            frame.bands.push((poly, lv / bands));
        }
        a = b;
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Non-zero winding number of `poly` around `p`.
    fn winding(poly: &[Point], p: Point) -> i32 {
        let mut w = 0;
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let side = (b.x - a.x) * (p.y - a.y) - (p.x - a.x) * (b.y - a.y);
            if a.y <= p.y {
                if b.y > p.y && side > 0.0 {
                    w += 1;
                }
            } else if b.y <= p.y && side < 0.0 {
                w -= 1;
            }
        }
        w
    }

    /// Distance from `p` to the polyline.
    fn dist(points: &[Point], p: Point) -> f64 {
        if points.len() == 1 {
            return p.distance(points[0]);
        }
        points
            .windows(2)
            .map(|w| p.distance_to_segment(w[0], w[1]))
            .fold(f64::INFINITY, f64::min)
    }

    /// The polygon must cover exactly the points within `width / 2` of the
    /// polyline, checked on a grid away from the boundary.
    fn check_stroke(points: &[Point], width: f64) {
        let poly = stroke_polyline(points, width);
        assert!(poly.iter().all(|p| p.is_finite()));
        let b = Rect::bounding(points).unwrap().inflate(width);
        let mut y = b.y;
        while y <= b.bottom() {
            let mut x = b.x;
            while x <= b.right() {
                let p = Point::new(x + 0.013, y + 0.017);
                let d = dist(points, p);
                let inside = winding(&poly, p) != 0;
                if d < width / 2.0 - 0.6 {
                    assert!(inside, "hole at {p:?} (distance {d}) for {points:?}");
                }
                if d > width / 2.0 + 0.6 {
                    assert!(!inside, "spill at {p:?} (distance {d}) for {points:?}");
                }
                x += 0.5;
            }
            y += 0.5;
        }
    }

    #[test]
    fn stroke_covers_the_stroke_and_nothing_else() {
        let p = Point::new;
        check_stroke(&[p(0.0, 0.0), p(40.0, 0.0)], 8.0);
        check_stroke(&[p(0.0, 0.0), p(40.0, 0.0), p(40.0, 30.0)], 8.0);
        check_stroke(&[p(0.0, 0.0), p(40.0, 0.0), p(5.0, 12.0)], 10.0); // sharp
        check_stroke(&[p(0.0, 0.0), p(40.0, 0.0), p(0.0, 0.0)], 6.0); // reversal
        check_stroke(
            &[p(0.0, 0.0), p(40.0, 40.0), p(40.0, 0.0), p(0.0, 40.0)],
            6.0,
        ); // crosses itself
        check_stroke(
            &[
                p(0.0, 0.0),
                p(20.0, 5.0),
                p(40.0, 0.0),
                p(60.0, -5.0),
                p(80.0, 0.0),
            ],
            4.0,
        );
        check_stroke(&[p(3.0, 3.0)], 9.0);
        // A zigzag whose segments are shorter than the stroke is wide.
        check_stroke(
            &[
                p(0.0, 0.0),
                p(4.0, 6.0),
                p(8.0, 0.0),
                p(12.0, 6.0),
                p(16.0, 0.0),
            ],
            12.0,
        );
    }

    #[test]
    fn open_arrow_is_a_valid_stroke() {
        let poly = arrow_open(Point::new(0.0, 0.0), Point::new(100.0, 0.0), 6.0);
        assert!(winding(&poly, Point::new(50.0, 0.3)) != 0);
        assert!(winding(&poly, Point::new(88.0, 6.0)) != 0, "on a barb");
        assert!(winding(&poly, Point::new(50.0, 10.0)) == 0);
    }

    #[test]
    fn triangle_arrow_shape() {
        let poly = arrow_triangle(Point::new(0.0, 0.0), Point::new(100.0, 0.0), 6.0);
        assert!(winding(&poly, Point::new(50.0, 2.0)) != 0);
        assert!(
            winding(&poly, Point::new(80.0, 8.0)) != 0,
            "inside the head"
        );
        assert!(winding(&poly, Point::new(50.0, 8.0)) == 0);
        assert!(winding(&poly, Point::new(-2.0, 0.0)) != 0, "round tail");
        // Shorter than its head: still a sane triangle.
        let tiny = arrow_triangle(Point::new(0.0, 0.0), Point::new(5.0, 0.0), 6.0);
        assert_eq!(tiny.len(), 3);
    }

    #[test]
    fn double_headed_arrow_shape() {
        let (a, b) = (Point::new(0.0, 0.0), Point::new(100.0, 0.0));
        let poly = arrow_shaft(a, b, 6.0, true, true);
        assert!(
            poly.contains(&a) && poly.contains(&b),
            "both tips are vertices"
        );
        assert!(winding(&poly, Point::new(50.0, 2.0)) != 0, "shaft");
        assert!(winding(&poly, Point::new(80.0, 8.0)) != 0, "head at to");
        assert!(winding(&poly, Point::new(20.0, -8.0)) != 0, "head at from");
        assert!(winding(&poly, Point::new(50.0, 8.0)) == 0);
        assert!(winding(&poly, Point::new(-2.0, 0.0)) == 0, "no round tail");
        // One head only: the same shape as `arrow_triangle`.
        let one = arrow_shaft(a, b, 6.0, false, true);
        let old = arrow_triangle(a, b, 6.0);
        for (x, y) in [
            (50.0, 2.0),
            (80.0, 8.0),
            (-2.0, 0.0),
            (20.0, 8.0),
            (50.0, 4.0),
        ] {
            let p = Point::new(x + 0.01, y + 0.01);
            assert_eq!(winding(&one, p) != 0, winding(&old, p) != 0, "{p:?}");
        }
        // Shorter than two heads: two triangles tip to tip, no shaft.
        let tiny = arrow_shaft(a, Point::new(10.0, 0.0), 6.0, true, true);
        assert!(tiny.iter().all(|p| p.is_finite()));
        assert!(winding(&tiny, Point::new(2.5, 0.5)) != 0);
        assert!(winding(&tiny, Point::new(7.5, 0.5)) != 0);
        // Barbs sit behind the tip, one on each side.
        let [l, tip, r] = arrow_barbs(a, b, 6.0, 50.0).unwrap();
        assert_eq!(tip, a);
        assert!(l.x > 0.0 && r.x > 0.0 && l.y * r.y < 0.0);
        assert!(arrow_barbs(a, a, 6.0, 50.0).is_none());
    }

    #[test]
    fn callout_has_a_tail_only_when_the_tip_is_outside() {
        let r = Rect::new(10.0, 10.0, 200.0, 80.0);
        let with = callout_bubble(r, Point::new(60.0, 150.0), 10.0, 12.0);
        assert!(with.contains(&Point::new(60.0, 150.0)));
        assert!(winding(&with, Point::new(60.0, 120.0)) != 0);
        let without = callout_bubble(r, Point::new(60.0, 50.0), 10.0, 12.0);
        assert!(!without.contains(&Point::new(60.0, 50.0)));
        for side_tip in [
            Point::new(100.0, -40.0),
            Point::new(300.0, 50.0),
            Point::new(-50.0, 50.0),
        ] {
            let poly = callout_bubble(r, side_tip, 10.0, 12.0);
            assert!(poly.contains(&side_tip));
            assert!(winding(&poly, r.center()) != 0);
        }
    }

    #[test]
    fn simplify_keeps_corners() {
        let pts: Vec<Point> = (0..=100)
            .map(|i| Point::new(i as f64, 0.0))
            .chain((1..=100).map(|i| Point::new(100.0, i as f64)))
            .collect();
        let s = simplify(&pts, 0.5);
        assert_eq!(
            s,
            vec![
                Point::new(0.0, 0.0),
                Point::new(100.0, 0.0),
                Point::new(100.0, 100.0)
            ]
        );
    }
}
