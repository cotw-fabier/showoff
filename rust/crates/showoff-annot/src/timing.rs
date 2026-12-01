//! Time on video annotations: eases, keyframes and the transform they
//! produce. Stills ignore all of it.
//!
//! Times are microseconds of the primary recording's *source* time (the
//! video document maps them to the timeline), so trimming or splitting the
//! video never moves a key.

use serde::{Deserialize, Serialize};

use crate::geom::{Point, Rect};

/// The props an object's keys may animate.
///
/// - `x`, `y`: offset added to the object's position, pixels.
/// - `scale`: size factor (1 at rest), greater than 0.
/// - `rotation`: degrees, clockwise.
/// - `opacity`: factor 0 to 1, times the object's own opacity.
///
/// Scale and rotation pivot on the centre of the object's bounds at rest.
pub const ANIMATED_PROPS: [&str; 5] = ["x", "y", "scale", "rotation", "opacity"];

/// How a value moves from one key to the next. A key's ease is its
/// *outgoing* one: it shapes the move from that key to the following key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// Constant speed.
    Linear,
    /// Keeps the key's value until the next key, then jumps.
    Hold,
    /// Starts slowly: `u^3`.
    EaseIn,
    /// Ends slowly: `1 - (1 - u)^3`.
    EaseOut,
    /// Starts and ends slowly: `4u^3` below one half, `1 - (2 - 2u)^3 / 2`
    /// above.
    #[default]
    EaseInOut,
}

impl Ease {
    /// Progress (0 to 1) at the fraction `u` (0 to 1, clamped) of the way
    /// to the next key.
    pub fn apply(self, u: f64) -> f64 {
        let u = if u.is_nan() { 0.0 } else { u.clamp(0.0, 1.0) };
        match self {
            Ease::Linear => u,
            Ease::Hold => {
                if u >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Ease::EaseIn => u * u * u,
            Ease::EaseOut => {
                let v = 1.0 - u;
                1.0 - v * v * v
            }
            Ease::EaseInOut => {
                if u < 0.5 {
                    4.0 * u * u * u
                } else {
                    let v = -2.0 * u + 2.0;
                    1.0 - v * v * v / 2.0
                }
            }
        }
    }
}

/// One keyframe of a numeric prop. JSON:
/// `{"t_us": 1000000, "value": 0.5, "ease": "ease_out"}`; `ease` may be
/// left out (`ease_in_out`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Source time, microseconds.
    pub t_us: i64,
    /// The prop's value at that time.
    pub value: f64,
    /// How the value moves on to the next key.
    #[serde(default)]
    pub ease: Ease,
}

/// Where between the keys `t_us` falls: the index of the key at or before
/// it and the eased progress to the next key. `None` for an empty list.
/// Keys must be sorted by time. Before the first key: `(0, 0.0)`; at or
/// after the last: `(last, 0.0)`.
pub fn locate<T>(
    keys: &[T],
    t_us: i64,
    time: impl Fn(&T) -> i64,
    ease: impl Fn(&T) -> Ease,
) -> Option<(usize, f64)> {
    let first = keys.first()?;
    if t_us <= time(first) {
        return Some((0, 0.0));
    }
    // Index of the last key at or before t.
    let i = keys.partition_point(|k| time(k) <= t_us) - 1;
    if i + 1 >= keys.len() {
        return Some((i, 0.0));
    }
    let (a, b) = (time(&keys[i]), time(&keys[i + 1]));
    let u = if b > a {
        (t_us - a) as f64 / (b - a) as f64
    } else {
        1.0
    };
    Some((i, ease(&keys[i]).apply(u)))
}

/// The value of a key list at `t_us` (keys sorted by time), or `None` when
/// there are no keys. Before the first key the first value, after the last
/// the last; in between the outgoing ease of the earlier key.
pub fn evaluate(keys: &[Key], t_us: i64) -> Option<f64> {
    let (i, p) = locate(keys, t_us, |k| k.t_us, |k| k.ease)?;
    let a = keys[i].value;
    match keys.get(i + 1) {
        Some(b) if p > 0.0 => Some(a + (b.value - a) * p),
        _ => Some(a),
    }
}

/// Sort keys by time; of two at the same time the later in the list wins.
pub fn normalize_keys(keys: &[Key]) -> Vec<Key> {
    let mut out: Vec<Key> = Vec::with_capacity(keys.len());
    // Stable sort keeps list order among equal times; then keep the last.
    let mut sorted = keys.to_vec();
    sorted.sort_by_key(|k| k.t_us);
    for k in sorted {
        match out.last_mut() {
            Some(last) if last.t_us == k.t_us => *last = k,
            _ => out.push(k),
        }
    }
    out
}

/// The animated state of an object at one time, from its keys.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Offset to the right, pixels.
    pub dx: f64,
    /// Offset down, pixels.
    pub dy: f64,
    /// Size factor about the pivot.
    pub scale: f64,
    /// Degrees, clockwise, about the pivot.
    pub rotation: f64,
    /// Opacity factor, 0 to 1.
    pub opacity: f64,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    /// No change.
    pub const IDENTITY: Transform = Transform {
        dx: 0.0,
        dy: 0.0,
        scale: 1.0,
        rotation: 0.0,
        opacity: 1.0,
    };

    /// Whether this changes nothing.
    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }

    /// Where `p` is drawn: scaled and rotated about `pivot`, then offset.
    pub fn apply_point(&self, p: Point, pivot: Point) -> Point {
        let (s, c) = self.rotation.to_radians().sin_cos();
        let (x, y) = ((p.x - pivot.x) * self.scale, (p.y - pivot.y) * self.scale);
        // y points down, so a positive angle turns clockwise on screen.
        Point::new(
            pivot.x + x * c - y * s + self.dx,
            pivot.y + x * s + y * c + self.dy,
        )
    }

    /// The point that [`apply_point`](Self::apply_point) draws at `p`: for
    /// hit testing an animated object against its shape at rest. A scale
    /// of zero maps everything to the pivot.
    pub fn inverse_point(&self, p: Point, pivot: Point) -> Point {
        let (s, c) = self.rotation.to_radians().sin_cos();
        let (x, y) = (p.x - self.dx - pivot.x, p.y - self.dy - pivot.y);
        let (rx, ry) = (x * c + y * s, -x * s + y * c);
        if self.scale.abs() < 1e-12 {
            return pivot;
        }
        Point::new(pivot.x + rx / self.scale, pivot.y + ry / self.scale)
    }

    /// The box `r` covers when drawn, pivoting on `r`'s centre.
    pub fn apply_rect(&self, r: Rect) -> Rect {
        let pivot = r.center();
        let corners = [
            Point::new(r.x, r.y),
            Point::new(r.right(), r.y),
            Point::new(r.x, r.bottom()),
            Point::new(r.right(), r.bottom()),
        ]
        .map(|p| self.apply_point(p, pivot));
        Rect::bounding(&corners).unwrap_or(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eases_start_at_zero_and_end_at_one() {
        for e in [Ease::Linear, Ease::EaseIn, Ease::EaseOut, Ease::EaseInOut] {
            assert_eq!(e.apply(0.0), 0.0);
            assert!((e.apply(1.0) - 1.0).abs() < 1e-12);
            assert!((e.apply(0.5) - 0.5).abs() < 0.5);
        }
        assert_eq!(Ease::Hold.apply(0.99), 0.0);
        assert!((Ease::EaseInOut.apply(0.5) - 0.5).abs() < 1e-12);
    }

    #[test]
    fn evaluate_holds_outside_and_eases_inside() {
        let keys = [
            Key {
                t_us: 100,
                value: 0.0,
                ease: Ease::Linear,
            },
            Key {
                t_us: 200,
                value: 10.0,
                ease: Ease::Hold,
            },
            Key {
                t_us: 300,
                value: 20.0,
                ease: Ease::Linear,
            },
        ];
        assert_eq!(evaluate(&[], 5), None);
        assert_eq!(evaluate(&keys, 0), Some(0.0));
        assert_eq!(evaluate(&keys, 150), Some(5.0));
        assert_eq!(evaluate(&keys, 200), Some(10.0));
        assert_eq!(evaluate(&keys, 299), Some(10.0));
        assert_eq!(evaluate(&keys, 300), Some(20.0));
        assert_eq!(evaluate(&keys, 900), Some(20.0));
    }

    #[test]
    fn transform_inverse_undoes_apply() {
        let t = Transform {
            dx: 5.0,
            dy: -3.0,
            scale: 1.7,
            rotation: 33.0,
            opacity: 1.0,
        };
        let pivot = Point::new(10.0, 20.0);
        let p = Point::new(-4.0, 7.5);
        let q = t.inverse_point(t.apply_point(p, pivot), pivot);
        assert!((q.x - p.x).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9);
        let r = Transform {
            rotation: 90.0,
            ..Transform::IDENTITY
        }
        .apply_rect(Rect::new(0.0, 0.0, 20.0, 10.0));
        assert!((r.w - 10.0).abs() < 1e-9 && (r.h - 20.0).abs() < 1e-9);
    }

    #[test]
    fn normalize_sorts_and_later_wins() {
        let k = |t, v| Key {
            t_us: t,
            value: v,
            ease: Ease::Linear,
        };
        let n = normalize_keys(&[k(5, 1.0), k(1, 2.0), k(5, 3.0)]);
        assert_eq!(n, vec![k(1, 2.0), k(5, 3.0)]);
    }
}
