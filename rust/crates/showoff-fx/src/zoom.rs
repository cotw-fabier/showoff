//! Auto zoom: camera keys from clicks.

use crate::{CameraKey, Click, CursorLayer, Ease, RectPx, ZoomOptions};

/// Zooming in takes this long and arrives [`LEAD_US`] before the first
/// click of a group.
const ZOOM_IN_US: i64 = 700_000;
/// Zooming out takes this long, after the hold.
const ZOOM_OUT_US: i64 = 800_000;
/// The view is in place this long before a click.
const LEAD_US: i64 = 150_000;
/// A pan to bring a click or the cursor into view takes this long.
const PAN_US: i64 = 500_000;
/// The shortest pan, when a click comes too soon after the last one.
const PAN_MIN_US: i64 = 200_000;
/// The cursor must stay out of the dead zone this long before the camera
/// follows it.
const DWELL_US: i64 = 250_000;
/// Time step of the follow pass.
const STEP_US: i64 = 50_000;
/// Clicks this close in time are kept in view together (they decide how
/// far a group can zoom in).
const NEAR_US: i64 = 1_000_000;
/// Clicks are kept at least this fraction of the view away from its edges.
const MARGIN: f64 = 0.12;
/// The cursor roams freely inside this fraction of the view.
const DEADZONE: f64 = 0.6;
/// A group that cannot zoom in further than this is left unzoomed.
const MIN_SCALE: f64 = 1.05;

/// The view rect at `t_us` from camera keys, as the document evaluates
/// them (`-3`'s rule): before the first key its rect, after the last its
/// rect, between key i and i+1 eased by **key i's** `ease` (the outgoing
/// ease); `base` when there are no keys.
#[must_use]
pub fn camera_at(keys: &[CameraKey], base: RectPx, t_us: i64) -> RectPx {
    let Some(first) = keys.first() else {
        return base;
    };
    if t_us <= first.t_us {
        return first.rect;
    }
    let i = keys.partition_point(|k| k.t_us <= t_us);
    let a = keys[i - 1];
    let Some(b) = keys.get(i) else {
        return a.rect;
    };
    let u = a
        .ease
        .apply((t_us - a.t_us) as f64 / (b.t_us - a.t_us) as f64);
    let l = |p: f64, q: f64| p + (q - p) * u;
    RectPx {
        x: l(a.rect.x, b.rect.x),
        y: l(a.rect.y, b.rect.y),
        w: l(a.rect.w, b.rect.w),
        h: l(a.rect.h, b.rect.h),
    }
}

struct View {
    base: RectPx,
    w: f64,
    h: f64,
}

impl View {
    fn clamp(&self, c: (f64, f64)) -> (f64, f64) {
        let b = &self.base;
        let x = c.0.clamp(b.x + self.w / 2.0, b.x + b.w - self.w / 2.0);
        let y = c.1.clamp(b.y + self.h / 2.0, b.y + b.h - self.h / 2.0);
        (x, y)
    }

    fn rect(&self, c: (f64, f64)) -> RectPx {
        RectPx {
            x: c.0 - self.w / 2.0,
            y: c.1 - self.h / 2.0,
            w: self.w,
            h: self.h,
        }
    }

    /// Whether `p` is within `inner` (a fraction of the half sizes) of the
    /// centre `c`.
    fn holds(&self, c: (f64, f64), p: (f64, f64), inner: f64) -> bool {
        (p.0 - c.0).abs() <= self.w / 2.0 * inner + 1e-9
            && (p.1 - c.1).abs() <= self.h / 2.0 * inner + 1e-9
    }

    /// The nearest centre to `c` that has `p` within `inner`, kept inside
    /// the base.
    fn include(&self, c: (f64, f64), p: (f64, f64), inner: f64) -> (f64, f64) {
        let (hx, hy) = (self.w / 2.0 * inner, self.h / 2.0 * inner);
        let x = c.0.clamp(p.0 - hx, p.0 + hx);
        let y = c.1.clamp(p.1 - hy, p.1 + hy);
        self.clamp((x, y))
    }
}

/// How far in a view of `base`'s aspect can zoom and still show both
/// points with the margin.
fn fit_scale(base: &RectPx, a: (f64, f64), b: (f64, f64)) -> f64 {
    let aspect = base.w / base.h;
    let need = ((a.0 - b.0).abs()).max((a.1 - b.1).abs() * aspect) / (1.0 - 2.0 * MARGIN);
    if need <= 0.0 {
        f64::INFINITY
    } else {
        base.w / need
    }
}

/// Camera keys (all `auto: true`) that zoom in on groups of clicks, follow
/// the cursor while zoomed, and zoom out.
///
/// - Clicks inside `base` (the static crop, in source pixels) count; the
///   views keep `base`'s aspect, stay inside it, and never zoom in past
///   `max_scale` (a view is never narrower than `base.w / max_scale`).
/// - A group of clicks zooms in over 0.7 s to arrive 150 ms before its
///   first click, holds `hold_ms` after its last, and zooms out over
///   0.8 s. Groups that would come closer than `min_gap_ms` merge: the
///   camera pans instead of zooming out and in.
/// - A group zooms as far as `max_scale` allows while clicks less than a
///   second apart still fit in one view; a group that cannot zoom past
///   1.05x is skipped.
/// - While zoomed the camera pans (0.5 s) to have each click well inside
///   the view by the time it happens, and follows the cursor when it stays
///   out of the middle 60 % of the view for 250 ms.
///
/// A key's `ease` is its outgoing ease (the move to the next key):
/// `ease_in_out` on the keys where a zoom or a pan starts, `linear` on the
/// keys that hold a view until the next move.
#[must_use]
pub fn auto_zoom(
    clicks: &[Click],
    cursor: &CursorLayer,
    base: RectPx,
    options: &ZoomOptions,
) -> Vec<CameraKey> {
    let max_scale = options.max_scale;
    if !(base.w > 0.0 && base.h > 0.0 && max_scale.is_finite() && max_scale > MIN_SCALE) {
        return Vec::new();
    }
    let hold = i64::from(options.hold_ms) * 1000;
    let min_gap = i64::from(options.min_gap_ms) * 1000;
    let mut downs: Vec<&Click> = clicks
        .iter()
        .filter(|c| c.t_us >= 0 && base.contains(c.x, c.y))
        .collect();
    downs.sort_by_key(|c| c.t_us);

    let mut groups: Vec<Vec<&Click>> = Vec::new();
    for c in downs {
        if let Some(g) = groups.last_mut()
            && let Some(last) = g.last()
            && (c.t_us - LEAD_US - ZOOM_IN_US) - (last.t_us + hold + ZOOM_OUT_US) < min_gap
        {
            g.push(c);
            continue;
        }
        groups.push(vec![c]);
    }

    let mut keys: Vec<CameraKey> = Vec::new();
    let key = |t_us: i64, rect: RectPx, ease: Ease| CameraKey {
        t_us,
        rect,
        ease,
        auto: true,
    };
    // A key at (or before) the last key's time replaces it: the newer key
    // knows the next move, which is what its (outgoing) ease describes.
    let push = |keys: &mut Vec<CameraKey>, k: CameraKey| match keys.last_mut() {
        Some(last) if last.t_us >= k.t_us => {
            *last = CameraKey {
                t_us: last.t_us,
                ..k
            };
        }
        _ => keys.push(k),
    };
    for group in groups {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let mut scale = max_scale;
        for w in group.windows(2) {
            if w[1].t_us - w[0].t_us <= NEAR_US {
                scale = scale.min(fit_scale(&base, (w[0].x, w[0].y), (w[1].x, w[1].y)));
            }
        }
        if scale < MIN_SCALE {
            continue;
        }
        let view = View {
            base,
            w: base.w / scale,
            h: base.h / scale,
        };
        let floor = keys.last().map_or(0, |k| k.t_us);
        let mut arrive = first.t_us - LEAD_US;
        let start = (arrive - ZOOM_IN_US).max(floor);
        if arrive <= start {
            arrive = start + ZOOM_IN_US / 2;
        }
        let hold_end = (last.t_us + hold).max(arrive);
        let out_end = hold_end + ZOOM_OUT_US;

        // The first view: the clicks near the first one, centred.
        let near: Vec<&&Click> = group
            .iter()
            .take_while(|c| c.t_us - first.t_us <= NEAR_US)
            .collect();
        let (mut x0, mut x1, mut y0, mut y1) = (first.x, first.x, first.y, first.y);
        for c in &near {
            x0 = x0.min(c.x);
            x1 = x1.max(c.x);
            y0 = y0.min(c.y);
            y1 = y1.max(c.y);
        }
        let mut center = view.clamp(((x0 + x1) / 2.0, (y0 + y1) / 2.0));
        let inner = 1.0 - 2.0 * MARGIN;
        for c in &near {
            center = view.include(center, (c.x, c.y), inner);
        }

        push(&mut keys, key(start, base, Ease::EaseInOut));
        push(&mut keys, key(arrive, view.rect(center), Ease::Linear));
        let mut busy_until = arrive;
        let mut pending = group.iter().skip(1).peekable();
        let mut away_since: Option<i64> = None;
        let mut t = arrive;
        while t < hold_end {
            let mut panned = false;
            while let Some(c) = pending.peek() {
                if c.t_us - LEAD_US - PAN_US > t {
                    break;
                }
                let p = (c.x, c.y);
                if !view.holds(center, p, inner) {
                    let to = view.include(center, p, inner);
                    let from_t = busy_until.max(c.t_us - LEAD_US - PAN_US).max(t);
                    let to_t = (c.t_us - LEAD_US).max(from_t + PAN_MIN_US);
                    push(&mut keys, key(from_t, view.rect(center), Ease::EaseInOut));
                    push(&mut keys, key(to_t, view.rect(to), Ease::Linear));
                    center = to;
                    busy_until = to_t;
                    panned = true;
                }
                pending.next();
            }
            if !panned && t >= busy_until {
                match cursor.position_at(t) {
                    Some(p) if !view.holds(center, p, DEADZONE) => {
                        let since = *away_since.get_or_insert(t);
                        if t - since >= DWELL_US {
                            let to = view.include(center, p, DEADZONE);
                            if to != center {
                                let to_t = (t + PAN_US).min(hold_end.max(t + PAN_MIN_US));
                                push(&mut keys, key(t, view.rect(center), Ease::EaseInOut));
                                push(&mut keys, key(to_t, view.rect(to), Ease::Linear));
                                center = to;
                                busy_until = to_t;
                            }
                            away_since = None;
                        }
                    }
                    _ => away_since = None,
                }
            }
            t += STEP_US;
        }
        let hold_end = hold_end.max(busy_until);
        push(&mut keys, key(hold_end, view.rect(center), Ease::EaseInOut));
        push(&mut keys, key(hold_end.max(out_end), base, Ease::EaseInOut));
    }
    keys
}
