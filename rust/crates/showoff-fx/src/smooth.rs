//! Path smoothing that keeps anchors exact, and keyframe simplification.

/// A point of a path: time (µs, fractional on the grid) and position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct P {
    pub t: f64,
    pub x: f64,
    pub y: f64,
}

/// A point the smoothed path must pass through exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Anchor {
    pub t: f64,
    pub x: f64,
    pub y: f64,
}

/// Grid step: 120 Hz, finer than any frame rate we record.
pub(crate) const GRID_US: f64 = 1e6 / 120.0;

/// The heaviest smoothing (setting 1.0) is a Gaussian of this σ.
pub(crate) const SIGMA_MAX_US: f64 = 160_000.0;

/// Samples the sample-and-hold path of `samples` (sorted by time, at least
/// one) on the grid from `t0` to the last sample.
pub(crate) fn grid(samples: &[P], t0: f64) -> Vec<P> {
    let Some(last) = samples.last() else {
        return Vec::new();
    };
    let span = (last.t - t0).max(0.0);
    // At most about a day of 120 Hz samples; a longer span is not a
    // recording.
    let n = ((span / GRID_US).ceil() as usize).min(12_000_000) + 1;
    let mut out = Vec::with_capacity(n);
    let mut j = 0usize;
    for i in 0..n {
        let t = (t0 + i as f64 * GRID_US).min(last.t.max(t0));
        while j + 1 < samples.len() && samples[j + 1].t <= t {
            j += 1;
        }
        let s = samples[j];
        out.push(P { t, x: s.x, y: s.y });
    }
    out
}

/// Zero-phase Gaussian smoothing of a uniformly sampled path, edges held.
pub(crate) fn gaussian(path: &mut [P], sigma_us: f64) {
    let sigma = sigma_us / GRID_US;
    if sigma < 0.5 || path.len() < 3 {
        return;
    }
    let radius = (sigma * 3.0).ceil() as isize;
    let kernel: Vec<f64> = (-radius..=radius)
        .map(|k| (-(k as f64).powi(2) / (2.0 * sigma * sigma)).exp())
        .collect();
    let norm: f64 = kernel.iter().sum();
    let n = path.len() as isize;
    let src: Vec<(f64, f64)> = path.iter().map(|p| (p.x, p.y)).collect();
    for (i, p) in path.iter_mut().enumerate() {
        let (mut x, mut y) = (0.0, 0.0);
        for (k, w) in kernel.iter().enumerate() {
            let j = (i as isize + k as isize - radius).clamp(0, n - 1) as usize;
            x += w * src[j].0;
            y += w * src[j].1;
        }
        p.x = x / norm;
        p.y = y / norm;
    }
}

/// Linear interpolation of a time-sorted path at `t` (held outside it).
pub(crate) fn sample(path: &[P], t: f64) -> (f64, f64) {
    let Some(first) = path.first() else {
        return (0.0, 0.0);
    };
    if t <= first.t {
        return (first.x, first.y);
    }
    let i = path.partition_point(|p| p.t <= t);
    let a = path[i - 1];
    let Some(b) = path.get(i) else {
        return (a.x, a.y);
    };
    if b.t <= a.t {
        return (b.x, b.y);
    }
    let u = (t - a.t) / (b.t - a.t);
    (a.x + (b.x - a.x) * u, a.y + (b.y - a.y) * u)
}

/// 1 at 0, 0 at `r` and beyond, smooth in between.
fn falloff(d: f64, r: f64) -> f64 {
    if d >= r {
        return 0.0;
    }
    let u = d / r;
    1.0 - u * u * (3.0 - 2.0 * u)
}

/// Bends the smoothed `path` so it passes exactly through every anchor
/// (sorted by time), changing it only near them: within `reach` of an
/// isolated anchor, and between anchors closer than twice `reach` by a
/// linear blend of their offsets. Returns the path with the anchors
/// inserted as points of their own (flagged `true`).
pub(crate) fn pin(path: &[P], anchors: &[Anchor], reach: f64) -> Vec<(P, bool)> {
    if anchors.is_empty() {
        return path.iter().map(|p| (*p, false)).collect();
    }
    let offsets: Vec<(f64, f64, f64)> = anchors
        .iter()
        .map(|a| {
            let (x, y) = sample(path, a.t);
            (a.t, a.x - x, a.y - y)
        })
        .collect();
    let offset_at = |t: f64| -> (f64, f64) {
        let i = offsets.partition_point(|o| o.0 <= t);
        let before = i.checked_sub(1).map(|k| offsets[k]);
        let after = offsets.get(i).copied();
        match (before, after) {
            (Some(a), Some(b)) => {
                let gap = b.0 - a.0;
                if gap <= 2.0 * reach || gap <= 0.0 {
                    let u = if gap > 0.0 { (t - a.0) / gap } else { 1.0 };
                    (a.1 + (b.1 - a.1) * u, a.2 + (b.2 - a.2) * u)
                } else {
                    let wa = falloff(t - a.0, reach);
                    let wb = falloff(b.0 - t, reach);
                    (a.1 * wa + b.1 * wb, a.2 * wa + b.2 * wb)
                }
            }
            (Some(a), None) => {
                let w = falloff(t - a.0, reach);
                (a.1 * w, a.2 * w)
            }
            (None, Some(b)) => {
                let w = falloff(b.0 - t, reach);
                (b.1 * w, b.2 * w)
            }
            (None, None) => (0.0, 0.0),
        }
    };
    let mut out: Vec<(P, bool)> = Vec::with_capacity(path.len() + anchors.len());
    let mut k = 0usize;
    for p in path {
        while k < anchors.len() && anchors[k].t <= p.t {
            let a = anchors[k];
            out.push((
                P {
                    t: a.t,
                    x: a.x,
                    y: a.y,
                },
                true,
            ));
            k += 1;
        }
        if out.last().is_some_and(|(q, pinned)| *pinned && q.t == p.t) {
            continue;
        }
        let (dx, dy) = offset_at(p.t);
        out.push((
            P {
                t: p.t,
                x: p.x + dx,
                y: p.y + dy,
            },
            false,
        ));
    }
    for a in &anchors[k..] {
        out.push((
            P {
                t: a.t,
                x: a.x,
                y: a.y,
            },
            true,
        ));
    }
    out
}

/// Drops points whose removal moves the path (at their own time) by less
/// than `tolerance`, keeping the first, the last and every flagged point.
/// Ramer-Douglas-Peucker on time-parameterised positions, without
/// recursion.
pub(crate) fn simplify(points: &[(P, bool)], tolerance: f64) -> Vec<(P, bool)> {
    let n = points.len();
    if n <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    // Split at the flagged points first; each span is simplified alone.
    let mut bounds: Vec<usize> = vec![0];
    for (i, (_, pinned)) in points.iter().enumerate().take(n - 1).skip(1) {
        if *pinned {
            keep[i] = true;
            bounds.push(i);
        }
    }
    bounds.push(n - 1);
    let mut stack: Vec<(usize, usize)> = bounds.windows(2).map(|w| (w[0], w[1])).collect();
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let (pa, pb) = (points[a].0, points[b].0);
        let mut worst = (0.0f64, a);
        for (i, (p, _)) in points.iter().enumerate().take(b).skip(a + 1) {
            let u = if pb.t > pa.t {
                (p.t - pa.t) / (pb.t - pa.t)
            } else {
                0.5
            };
            let (x, y) = (pa.x + (pb.x - pa.x) * u, pa.y + (pb.y - pa.y) * u);
            let d = (p.x - x).hypot(p.y - y);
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
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(t: f64, x: f64, y: f64) -> P {
        P { t, x, y }
    }

    #[test]
    fn grid_holds_between_samples() {
        let g = grid(&[p(0.0, 0.0, 0.0), p(20_000.0, 10.0, 0.0)], 0.0);
        assert_eq!(g.first().map(|q| q.x), Some(0.0));
        assert_eq!(g.last().map(|q| (q.t, q.x)), Some((20_000.0, 10.0)));
        assert!(g.iter().filter(|q| q.t < 20_000.0).all(|q| q.x == 0.0));
    }

    #[test]
    fn pin_is_exact_at_anchors_and_local() {
        let path: Vec<P> = (0..600).map(|i| p(i as f64 * GRID_US, 0.0, 0.0)).collect();
        let anchors = [
            Anchor {
                t: 1_000_000.0,
                x: 5.0,
                y: -3.0,
            },
            Anchor {
                t: 1_050_000.0,
                x: 6.0,
                y: -3.0,
            },
        ];
        let pinned = pin(&path, &anchors, 100_000.0);
        for a in &anchors {
            let hit = pinned.iter().find(|(q, f)| *f && q.t == a.t);
            assert_eq!(hit.map(|(q, _)| (q.x, q.y)), Some((a.x, a.y)));
        }
        // Far from the anchors nothing moved.
        for (q, _) in &pinned {
            if (q.t - 1_025_000.0).abs() > 200_000.0 {
                assert_eq!((q.x, q.y), (0.0, 0.0), "at {}", q.t);
            }
        }
    }

    #[test]
    fn simplify_keeps_corners_and_flags() {
        let mut pts: Vec<(P, bool)> = (0..=100)
            .map(|i| (p(f64::from(i), f64::from(i.min(50)), 0.0), false))
            .collect();
        pts[20].1 = true;
        let s = simplify(&pts, 0.01);
        let ts: Vec<f64> = s.iter().map(|(q, _)| q.t).collect();
        assert_eq!(ts, vec![0.0, 20.0, 50.0, 100.0]);
    }
}
