//! Live annotation into a recording (M6, wave 20261201065826 decision 9):
//! objects drawn over the screen, in global points and host time, placed
//! on a recording's media in its pixels and source time.
//!
//! Pure: the recording is seen only through a [`LiveMap`] the core builds
//! from the bundle's input track (`showoff_fx::geometry`) and its clock
//! (`elapsed_at`), or, for a show, from a source's offset and geometry.

use serde::{Deserialize, Serialize};
use showoff_annot::{Ease, Key, Live, Object, Owner, Point, Shape};

/// A live object and its life on screen, as the core logs it while a
/// recording or show runs.
///
/// Time inside the object is **own time**, microseconds after
/// `start_host_ns`: its laser samples' `t_us` and its keys' `t_us` (a
/// pointer spotlight's `x` / `y`, a fade's `opacity`). Its `in_us` /
/// `out_us` are ignored (replaced). Key values of `x` / `y` are offsets in
/// global points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveObject {
    /// The object, geometry in global points (top-left origin).
    pub object: Object,
    /// Host time (ns) it appeared.
    pub start_host_ns: u64,
    /// Host time it left the screen (clear, fade, undo, delete, window
    /// closed), or `None` if it was still up when the recording stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_host_ns: Option<u64>,
    /// The window or display it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<Owner>,
    /// For a window's object: the window's offset (global points) from
    /// where it was when the object was drawn, at each host time it moved,
    /// in time order. Empty when it never moved.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<(u64, f64, f64)>,
}

/// A recording as [`place_live`] sees it.
pub trait LiveMap {
    /// Host times (ns) of the recording's first and last moments.
    fn host_span(&self) -> (u64, u64);
    /// Source time (µs) of a host time inside [`host_span`](Self::host_span),
    /// `None` outside the recording.
    fn source_time(&self, host_ns: u64) -> Option<i64>;
    /// Where a global point is in the media's pixels at a source time,
    /// `None` outside the captured area.
    fn to_media(&self, t_us: i64, p: Point) -> Option<Point>;
    /// Length of the media: placed objects end by then.
    fn duration_us(&self) -> i64;
}

/// Shortest span a placed object keeps, µs.
const MIN_SPAN_US: i64 = 1;

/// Place live objects on a recording: each object that overlaps the
/// recording in time and the captured area in space becomes an object in
/// media pixels with its source in / out (`(object, in_us, out_us)`; the
/// object carries them too). Objects wholly outside either are dropped; one
/// partly outside is kept (the camera clips it). Geometry is mapped with the
/// map's local scale and offset at the object's start (where its centre, or
/// failing that the first of its points inside the capture, lands).
///
/// - A window's object that moved gets `x` / `y` keys (linear, pixels,
///   source time) that follow the window, from its offset at the start.
/// - Keys the object already has (own time) are mapped to source time;
///   `x` / `y` values are scaled to pixels (and added to the window's).
/// - Laser sample times are rebased onto the new in point; samples after
///   the recording's end are dropped.
/// - `live` is set (with the owner) so the editor shows "drawn live";
///   `media` and `id` are left for the caller.
pub fn place_live(objs: &[LiveObject], map: &dyn LiveMap) -> Vec<(Object, i64, i64)> {
    objs.iter().filter_map(|o| place_one(o, map)).collect()
}

fn place_one(lo: &LiveObject, map: &dyn LiveMap) -> Option<(Object, i64, i64)> {
    let (a, b) = map.host_span();
    let duration = map.duration_us();
    if b < a || duration <= 0 {
        return None;
    }
    let s = lo.start_host_ns;
    let e = lo.end_host_ns.unwrap_or(b).max(s);
    let (hs, he) = (s.max(a), e.min(b));
    if hs > he || (hs == he && lo.end_host_ns.is_some()) {
        return None;
    }
    let in_us = map.source_time(hs)?.clamp(0, duration - 1);
    let out_us = map
        .source_time(he)
        .map_or(duration, |t| t.min(duration))
        .max(in_us + MIN_SPAN_US);

    // Where the object lies: its centre if captured, else any point that is.
    let samples = lo.object.shape.sample_points();
    let (anchor, at) = samples
        .iter()
        .find_map(|p| map.to_media(in_us, *p).map(|m| (*p, m)))?;
    let scale = local_scale(map, in_us, anchor, at);
    let mut obj = lo.object.clone();
    obj.shape
        .transform(scale, at.x - anchor.x * scale, at.y - anchor.y * scale);
    obj.in_us = Some(in_us);
    obj.out_us = Some(out_us);
    obj.live = Some(Live {
        owner: lo.owner.or(lo.object.live.and_then(|l| l.owner)),
    });

    // Own time -> source time, through host time.
    let to_source = |own_us: i64| -> Option<i64> {
        let host = s as i128 + i128::from(own_us) * 1000;
        if host > i128::from(b) {
            return None;
        }
        if host < i128::from(a) {
            // Before the recording: measured back from its start.
            let before = ((i128::from(a) - host) / 1000) as i64;
            return Some(map.source_time(a).unwrap_or(0) - before);
        }
        map.source_time(host as u64)
    };

    if let Shape::Laser(l) = &mut obj.shape {
        let mut last = i64::MIN;
        let mut kept = Vec::with_capacity(l.points.len());
        for p in &l.points {
            let Some(t) = to_source(p.t_us) else { continue };
            let t = (t - in_us).max(last);
            last = t;
            kept.push(showoff_annot::LaserPoint { t_us: t, ..*p });
        }
        l.points = kept;
    }

    // Keys: the object's own, then the window's moves.
    let mut keys = std::mem::take(&mut obj.keys);
    for (prop, list) in keys.iter_mut() {
        let k = if prop == "x" || prop == "y" {
            scale
        } else {
            1.0
        };
        let mut mapped: Vec<Key> = list
            .iter()
            .filter_map(|key| {
                to_source(key.t_us).map(|t| Key {
                    t_us: t,
                    value: key.value * k,
                    ..*key
                })
            })
            .collect();
        mapped.dedup_by_key(|key| key.t_us);
        *list = mapped;
    }
    let moves = window_moves(lo, map, in_us, out_us, anchor, at);
    if !moves.is_empty() {
        for (i, prop) in ["x", "y"].into_iter().enumerate() {
            let own = keys.remove(prop).unwrap_or_default();
            let mut times: Vec<i64> = moves.iter().map(|m| m.0).collect();
            times.extend(own.iter().map(|k| k.t_us));
            times.sort_unstable();
            times.dedup();
            let list: Vec<Key> = times
                .into_iter()
                .map(|t| {
                    let w = window_offset(&moves, t);
                    let w = if i == 0 { w.0 } else { w.1 };
                    let o = showoff_annot::evaluate(&own, t).unwrap_or(0.0);
                    Key {
                        t_us: t,
                        value: w + o,
                        ease: Ease::Linear,
                    }
                })
                .collect();
            keys.insert(prop.to_owned(), thin(list));
        }
    }
    keys.retain(|_, v| !v.is_empty());
    for list in keys.values_mut() {
        *list = showoff_annot::normalize_keys(list);
    }
    obj.keys = keys;
    Some((obj, in_us, out_us))
}

/// Pixels per point near `p` (which lands at `at`) at source time `t`.
fn local_scale(map: &dyn LiveMap, t: i64, p: Point, at: Point) -> f64 {
    for d in [100.0, -100.0, 10.0, -10.0, 1.0, -1.0] {
        for q in [p.offset(d, 0.0), p.offset(0.0, d)] {
            if let Some(m) = map.to_media(t, q) {
                let s = m.distance(at) / d.abs();
                if s.is_finite() && s > 0.0 {
                    return s;
                }
            }
        }
    }
    1.0
}

/// The window's move as media-pixel offsets of the object's anchor, at
/// source times inside `in_us..out_us`: one at the start (where it was by
/// then), one per move after it. Empty when the object is not a window's or
/// never moved, or when it stays put in the media (a recording of that
/// window).
fn window_moves(
    lo: &LiveObject,
    map: &dyn LiveMap,
    in_us: i64,
    out_us: i64,
    anchor: Point,
    at: Point,
) -> Vec<(i64, f64, f64)> {
    // A window's moves, or a display-owned object's own path (the spotlight
    // pointer's samples): both are offsets from where it was drawn.
    if lo.moves.is_empty() {
        return Vec::new();
    }
    let (a, b) = map.host_span();
    let offset_at = |host: u64| {
        lo.moves
            .iter()
            .take_while(|m| m.0 <= host)
            .last()
            .map_or((0.0, 0.0), |m| (m.1, m.2))
    };
    let start_host = lo.start_host_ns.max(a);
    let mut points: Vec<(i64, (f64, f64))> = vec![(in_us, offset_at(start_host))];
    for m in &lo.moves {
        if m.0 <= start_host || m.0 > b {
            continue;
        }
        let Some(t) = map.source_time(m.0) else {
            continue;
        };
        if t >= out_us {
            break;
        }
        points.push((t, (m.1, m.2)));
    }
    let mut out = Vec::with_capacity(points.len());
    for (t, (dx, dy)) in points {
        let Some(m) = map.to_media(t, anchor.offset(dx, dy)) else {
            // Moved out of the capture: keep the last place.
            continue;
        };
        out.push((t, m.x - at.x, m.y - at.y));
    }
    out.dedup_by_key(|m| m.0);
    if out.iter().all(|m| m.1.abs() < 0.01 && m.2.abs() < 0.01) {
        return Vec::new();
    }
    out
}

fn window_offset(moves: &[(i64, f64, f64)], t: i64) -> (f64, f64) {
    // Linear between moves, held outside.
    match moves.iter().rposition(|m| m.0 <= t) {
        None => moves.first().map_or((0.0, 0.0), |m| (m.1, m.2)),
        Some(i) => {
            let m = moves[i];
            match moves.get(i + 1) {
                Some(n) if n.0 > m.0 => {
                    let f = (t - m.0) as f64 / (n.0 - m.0) as f64;
                    (m.1 + (n.1 - m.1) * f, m.2 + (n.2 - m.2) * f)
                }
                _ => (m.1, m.2),
            }
        }
    }
}

/// Drop keys that repeat both neighbours' value.
fn thin(keys: Vec<Key>) -> Vec<Key> {
    if keys.len() < 3 {
        return keys;
    }
    let mut out: Vec<Key> = Vec::with_capacity(keys.len());
    for (i, k) in keys.iter().enumerate() {
        let same_before = out.last().is_some_and(|p| p.value == k.value);
        let same_after = keys.get(i + 1).is_some_and(|n| n.value == k.value);
        if same_before && same_after {
            continue;
        }
        out.push(*k);
    }
    out
}
