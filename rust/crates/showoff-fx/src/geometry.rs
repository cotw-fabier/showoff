//! Where the video sits on the screen, over time (decision 7).

use serde::{Deserialize, Serialize};
use showoff_input::Track;

use crate::RectPt;
use crate::time::TimeMap;

/// What the video shows from `t_us` on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct GeometryFrame {
    /// Source time (no latency: the frames themselves carry this time).
    pub t_us: i64,
    /// The global-point rectangle the whole video frame covers.
    pub rect: RectPt,
    /// Video pixels per point as recorded (display scale, times the
    /// window's scaling for a window recording). Mapping uses the video
    /// size over `rect` instead, which is exact after even rounding.
    pub scale: f64,
}

/// Where the geometry came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GeometrySource {
    /// `capture_frame` records in the input track (recordings from M3 on).
    Recorded,
    /// The caller's rectangle (a display recording made before M3: the
    /// display's frame).
    Fallback,
}

/// Capture geometry: maps global points to video pixels at any time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    /// Sorted by time, distinct times, at least one; the first applies from
    /// time 0 whatever its time.
    pub frames: Vec<GeometryFrame>,
    /// The video's size in pixels.
    pub video_px: (u32, u32),
    /// Recorded or fallback.
    pub source: GeometrySource,
}

impl Geometry {
    /// A geometry that never changes: `rect` fills the whole video.
    #[must_use]
    pub fn fixed(rect: RectPt, video_px: (u32, u32)) -> Self {
        let scale = if rect.w > 0.0 {
            f64::from(video_px.0) / rect.w
        } else {
            1.0
        };
        Self {
            frames: vec![GeometryFrame {
                t_us: 0,
                rect,
                scale,
            }],
            video_px,
            source: GeometrySource::Fallback,
        }
    }

    /// The frame in effect at `t_us`.
    #[must_use]
    pub fn frame_at(&self, t_us: i64) -> &GeometryFrame {
        let i = self.frames.partition_point(|f| f.t_us <= t_us);
        &self.frames[i.saturating_sub(1)]
    }

    /// Video pixels of the global point `(x, y)` at `t_us`.
    #[must_use]
    pub fn to_video(&self, t_us: i64, x: f64, y: f64) -> (f64, f64) {
        let r = self.frame_at(t_us).rect;
        (
            (x - r.x) * f64::from(self.video_px.0) / r.w,
            (y - r.y) * f64::from(self.video_px.1) / r.h,
        )
    }

    /// Video pixels per point at `t_us` (horizontal).
    #[must_use]
    pub fn px_per_pt(&self, t_us: i64) -> f64 {
        f64::from(self.video_px.0) / self.frame_at(t_us).rect.w
    }
}

fn usable(r: &RectPt) -> bool {
    r.w.is_finite()
        && r.h.is_finite()
        && r.x.is_finite()
        && r.y.is_finite()
        && r.w > 0.0
        && r.h > 0.0
}

/// The capture geometry of a recording of `video_px` pixels.
///
/// From the track's `capture_frame` records when it has any; otherwise the
/// `fallback` rectangle (for a display recording made before M3, the
/// display's frame in global points). `None` when there is neither, when
/// the track has no `video_start` (nothing can be aligned) or the video
/// size is zero: the editor then turns cursor effects off and says why.
#[must_use]
pub fn geometry(track: &Track, video_px: (u32, u32), fallback: Option<RectPt>) -> Option<Geometry> {
    if video_px.0 == 0 || video_px.1 == 0 {
        return None;
    }
    let map = TimeMap::new(track)?;
    let mut frames: Vec<GeometryFrame> = Vec::new();
    for (t, c) in track.capture_frames() {
        let rect = RectPt {
            x: c.x,
            y: c.y,
            w: c.w,
            h: c.h,
        };
        if !usable(&rect) {
            continue;
        }
        let frame = GeometryFrame {
            t_us: map.source_us(t).max(0),
            rect,
            scale: c.scale,
        };
        match frames.last_mut() {
            // Several records at (or before) the same time: the last wins.
            Some(last) if last.t_us == frame.t_us => *last = frame,
            Some(last) if last.rect == frame.rect => {}
            _ => frames.push(frame),
        }
    }
    if !frames.is_empty() {
        return Some(Geometry {
            frames,
            video_px,
            source: GeometrySource::Recorded,
        });
    }
    let rect = fallback.filter(usable)?;
    Some(Geometry::fixed(rect, video_px))
}
