//! The cursor layer: path, images and visibility.

use std::collections::HashMap;

use showoff_input::{Event, Track};

use crate::arrow::{self, FallbackArrow};
use crate::geometry::Geometry;
use crate::smooth::{self, Anchor, P};
use crate::time::{TimeMap, sorted};
use crate::{CursorImage, CursorLayer, CursorSettings, Key};

/// Positions closer than this (video px) count as not moving, for idle
/// hiding.
const STILL_PX: f64 = 0.5;
/// Simplification tolerance for the position keys, in video pixels.
const TOLERANCE_PX: f64 = 0.2;

/// A position sample in source time (latency applied) and video pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub t: f64,
    pub x: f64,
    pub y: f64,
    pub button: Option<(u8, bool)>,
}

/// Every positioned event (moves, buttons, scrolls) as video-pixel samples,
/// sorted by time. Samples recorded before the video started are dropped
/// except the last one, which moves to 0 (where the cursor is when the
/// video starts); button samples before it are dropped.
pub(crate) fn samples(track: &Track, map: &TimeMap, geometry: &Geometry) -> Vec<Sample> {
    let mut out: Vec<Sample> = Vec::new();
    let mut before: Option<Sample> = None;
    for r in sorted(track) {
        let (x, y, button) = match r.event {
            Event::Move { x, y } => (x, y, None),
            Event::Scroll { x, y, .. } => (x, y, None),
            Event::Button {
                button, down, x, y, ..
            } => (x, y, Some((button, down))),
            _ => continue,
        };
        let t = map.shown_us(r.t_host_ns);
        let (vx, vy) = geometry.to_video(t.max(0), f64::from(x), f64::from(y));
        let s = Sample {
            t: t.max(0) as f64,
            x: vx,
            y: vy,
            button,
        };
        // Recorded before the video started: where the pointer is at 0.
        if map.source_us(r.t_host_ns) < 0 {
            before = Some(Sample {
                t: 0.0,
                button: None,
                ..s
            });
        } else {
            if let Some(b) = before.take()
                && out.is_empty()
                && s.t > 0.0
            {
                out.push(b);
            }
            out.push(s);
        }
    }
    if out.is_empty()
        && let Some(b) = before
    {
        out.push(b);
    }
    out
}

/// The cursor images in order of first use, and their switch times.
struct Images {
    images: Vec<CursorImage>,
    /// (time, image index) in time order.
    changes: Vec<(f64, u32)>,
}

/// PNG size from its header.
pub(crate) fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || png[..8] != [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

fn images(track: &Track, map: &TimeMap, px_per_pt: f64, size: f64) -> Images {
    struct Def<'a> {
        hot: (f32, f32),
        size_pt: (f32, f32),
        png: &'a [u8],
    }
    let mut defs: HashMap<u64, Def<'_>> = HashMap::new();
    for r in &track.records {
        if let Event::CursorDef {
            id,
            hot_x,
            hot_y,
            width_pt,
            height_pt,
            png,
        } = &r.event
        {
            defs.entry(*id).or_insert(Def {
                hot: (*hot_x, *hot_y),
                size_pt: (*width_pt, *height_pt),
                png,
            });
        }
    }
    let mut out = Images {
        images: Vec::new(),
        changes: Vec::new(),
    };
    let mut index: HashMap<u64, u32> = HashMap::new();
    for r in sorted(track) {
        let Event::Cursor { id } = r.event else {
            continue;
        };
        let Some(def) = defs.get(&id) else {
            continue;
        };
        let i = match index.get(&id) {
            Some(i) => *i,
            None => {
                let Some((w, h)) = png_size(def.png) else {
                    continue;
                };
                let Ok(i) = u32::try_from(out.images.len()) else {
                    continue;
                };
                let wpt = if def.size_pt.0 > 0.0 {
                    f64::from(def.size_pt.0)
                } else {
                    f64::from(w)
                };
                let hpt = if def.size_pt.1 > 0.0 {
                    f64::from(def.size_pt.1)
                } else {
                    f64::from(h)
                };
                let (kx, ky) = (f64::from(w) / wpt, f64::from(h) / hpt);
                out.images.push(CursorImage {
                    id: i,
                    source_id: id,
                    png: def.png.to_vec(),
                    width_px: w,
                    height_px: h,
                    hotspot_px: (f64::from(def.hot.0) * kx, f64::from(def.hot.1) * ky),
                    scale: px_per_pt * size / kx,
                });
                index.insert(id, i);
                i
            }
        };
        let t = map.shown_us(r.t_host_ns).max(0) as f64;
        match out.changes.last_mut() {
            // Several changes at one time (before 0 they all land on 0):
            // the last one is in effect.
            Some(last) if last.0 >= t => last.1 = i,
            Some(last) if last.1 == i => {}
            _ => out.changes.push((t, i)),
        }
    }
    out.changes.dedup_by(|b, a| a.1 == b.1);
    if out.images.is_empty() {
        // No cursor image recorded (NSCursor gave none): a standard arrow.
        let FallbackArrow {
            png,
            width_px,
            height_px,
            hotspot_px,
            px_per_pt: k,
        } = arrow::fallback_arrow();
        if !png.is_empty() {
            out.images.push(CursorImage {
                id: 0,
                source_id: 0,
                png,
                width_px,
                height_px,
                hotspot_px,
                scale: px_per_pt * size / k,
            });
            out.changes.push((0.0, 0));
        }
    }
    out
}

/// Merges intervals into a sorted, disjoint list.
fn merge(mut spans: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    spans.retain(|s| s.1 > s.0);
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(spans.len());
    for s in spans {
        match out.last_mut() {
            Some(last) if s.0 <= last.1 => last.1 = last.1.max(s.1),
            _ => out.push(s),
        }
    }
    out
}

/// The cursor layer: where the hotspot is (smoothed if asked, exact at
/// every button down and up), the images, and which shows when.
///
/// - Smoothing is a zero-phase Gaussian (σ up to 160 ms at 1.0) of the
///   120 Hz sample-and-hold path, then bent back through every button
///   event; while a button is held without moving the cursor stays exactly
///   on the press.
/// - Hidden before the first position, while idle (`hide_idle_ms`), while
///   the hotspot is outside the video, and everywhere when `show` is off.
/// - Without any recorded cursor image, a standard arrow stands in.
///
/// An empty layer (no keys, nothing shown) when the track has no
/// `video_start`.
#[must_use]
pub fn cursor(track: &Track, geometry: &Geometry, settings: &CursorSettings) -> CursorLayer {
    let size = f64::from(settings.size.clamp(0.5, 3.0));
    let empty = CursorLayer {
        images: Vec::new(),
        position: Vec::new(),
        image: vec![(0, None)],
        size: size as f32,
    };
    let Some(map) = TimeMap::new(track) else {
        return empty;
    };
    let imgs = images(track, &map, geometry.px_per_pt(0), size);
    let raw = samples(track, &map, geometry);
    let Some(first) = raw.first().copied() else {
        return CursorLayer {
            images: imgs.images,
            ..empty
        };
    };

    // The path.
    let pts: Vec<P> = raw
        .iter()
        .map(|s| P {
            t: s.t,
            x: s.x,
            y: s.y,
        })
        .collect();
    let mut path = smooth::grid(&pts, first.t);
    let sigma = f64::from(settings.smoothing.clamp(0.0, 1.0)) * smooth::SIGMA_MAX_US;
    smooth::gaussian(&mut path, sigma);
    let anchors: Vec<Anchor> = raw
        .iter()
        .filter(|s| s.button.is_some())
        .map(|s| Anchor {
            t: s.t,
            x: s.x,
            y: s.y,
        })
        .collect();
    let mut pinned = smooth::pin(&path, &anchors, (3.0 * sigma).max(smooth::GRID_US));
    // A press that does not move stays exactly on its point.
    for (from, to, x, y) in still_presses(&raw) {
        for (p, _) in pinned.iter_mut() {
            if p.t >= from && p.t <= to {
                p.x = x;
                p.y = y;
            }
        }
    }
    let simple = smooth::simplify(&pinned, TOLERANCE_PX);
    let mut position: Vec<Key<(f64, f64)>> = Vec::with_capacity(simple.len());
    for (p, pinned_here) in simple.iter().map(|(p, f)| (p, *f)) {
        let t_us = p.t.round() as i64;
        match position.last_mut() {
            Some(last) if last.t_us >= t_us => {
                // Same microsecond: an anchor wins over a path point.
                if pinned_here {
                    last.value = (p.x, p.y);
                }
            }
            _ => position.push(Key {
                t_us,
                value: (p.x, p.y),
            }),
        }
    }

    // Visibility.
    let mut hidden: Vec<(f64, f64)> = vec![(f64::NEG_INFINITY, first.t)];
    if !settings.show {
        hidden.push((f64::NEG_INFINITY, f64::INFINITY));
    }
    if let Some(idle) = settings.hide_idle_ms {
        let idle = f64::from(idle) * 1000.0;
        let mut active: Vec<f64> = Vec::new();
        let mut prev: Option<&Sample> = None;
        for s in &raw {
            let moved = prev.is_none_or(|p| (s.x - p.x).hypot(s.y - p.y) > STILL_PX);
            if moved || s.button.is_some() {
                active.push(s.t);
            }
            prev = Some(s);
        }
        for w in active.windows(2) {
            if w[1] - w[0] > idle {
                hidden.push((w[0] + idle, w[1]));
            }
        }
        if let Some(last) = active.last() {
            hidden.push((last + idle, f64::INFINITY));
        }
    }
    let (vw, vh) = (
        f64::from(geometry.video_px.0),
        f64::from(geometry.video_px.1),
    );
    let outside = |v: (f64, f64)| v.0 < 0.0 || v.1 < 0.0 || v.0 > vw || v.1 > vh;
    let mut out_from: Option<f64> = None;
    for k in &position {
        match (outside(k.value), out_from) {
            (true, None) => out_from = Some(k.t_us as f64),
            (false, Some(from)) => {
                hidden.push((from, k.t_us as f64));
                out_from = None;
            }
            _ => {}
        }
    }
    if let Some(from) = out_from {
        hidden.push((from, f64::INFINITY));
    }
    let hidden = merge(hidden);

    let mut bounds: Vec<f64> = vec![0.0];
    bounds.extend(imgs.changes.iter().map(|c| c.0));
    for (a, b) in &hidden {
        bounds.push(a.max(0.0));
        if b.is_finite() {
            bounds.push(*b);
        }
    }
    bounds.sort_by(f64::total_cmp);
    bounds.dedup();
    let mut image: Vec<(i64, Option<u32>)> = Vec::new();
    for t in bounds {
        let shown = {
            let i = imgs.changes.partition_point(|c| c.0 <= t);
            let current = if i == 0 {
                imgs.changes.first()
            } else {
                imgs.changes.get(i - 1)
            };
            current.map(|c| c.1)
        };
        let k = hidden.partition_point(|h| h.0 <= t);
        let is_hidden = k > 0 && t < hidden[k - 1].1;
        let value = if is_hidden { None } else { shown };
        let t_us = t.round() as i64;
        if image.last().is_some_and(|(_, v)| *v == value) {
            continue;
        }
        match image.last_mut() {
            Some(last) if last.0 >= t_us => last.1 = value,
            _ => image.push((t_us, value)),
        }
    }
    // Collapse neighbours made equal by same-microsecond overwrites.
    image.dedup_by(|b, a| a.1 == b.1);

    CursorLayer {
        images: imgs.images,
        position,
        image,
        size: size as f32,
    }
}

/// Presses (down to the matching up) during which the cursor did not move:
/// `(from, to, x, y)`.
fn still_presses(raw: &[Sample]) -> Vec<(f64, f64, f64, f64)> {
    let mut out = Vec::new();
    let mut open: HashMap<u8, (usize, Sample)> = HashMap::new();
    for (i, s) in raw.iter().enumerate() {
        let Some((button, down)) = s.button else {
            continue;
        };
        if down {
            open.insert(button, (i, *s));
        } else if let Some((at, d)) = open.remove(&button) {
            let still = raw[at..=i].iter().all(|m| m.x == d.x && m.y == d.y);
            if still {
                out.push((d.t, s.t, d.x, d.y));
            }
        }
    }
    out
}
