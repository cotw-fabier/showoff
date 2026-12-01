//! Live drawings into recordings and shows (`WAVE_20261201065826.md`
//! decision 9): the lifetime log ([`LiveEntry`]) placed on the recorded
//! media with `showoff-timeline`'s `place_live`.

use std::path::Path;

use showoff_annot::{Owner, Point};
use showoff_fx::{Geometry, RectPt};
use showoff_input::Track;
use showoff_timeline::{LiveMap, LiveObject, ShowAnnotation, place_live};
use showoff_types::LiveOwner;

use crate::live::LiveEntry;

/// `-3`'s owner for ours.
fn owner(o: LiveOwner) -> Owner {
    match o {
        LiveOwner::Window(window) => Owner::Window { window },
        LiveOwner::Display(display) => Owner::Display { display },
    }
}

/// The log as `place_live` takes it. A window's object is kept in the
/// window's anchored space (see `live.rs`); here it is moved to where it
/// was drawn, and its moves made relative to that.
pub(crate) fn live_objects(entries: &[LiveEntry]) -> Vec<LiveObject> {
    entries
        .iter()
        .map(|e| {
            let mut object = e.object.clone();
            let base = e
                .moves
                .iter()
                .take_while(|m| m.0 <= e.start_host_ns)
                .last()
                .map_or((0.0, 0.0), |m| (m.1, m.2));
            let is_window = matches!(e.owner, Some(LiveOwner::Window(_)));
            // A window's moves are made relative to where the object was
            // drawn; a display-owned object's moves are its own path (the
            // spotlight pointer's samples, offsets from where it began).
            let base = if is_window { base } else { (0.0, 0.0) };
            if base != (0.0, 0.0) {
                object.shape.translate(base.0, base.1);
            }
            let moves = e
                .moves
                .iter()
                .filter(|m| m.0 > e.start_host_ns)
                .map(|m| (m.0, m.1 - base.0, m.2 - base.1))
                .collect();
            LiveObject {
                object,
                start_host_ns: e.start_host_ns,
                end_host_ns: e.end_host_ns,
                owner: e.owner.map(owner),
                moves,
            }
        })
        .collect()
}

/// A plain recording (M2) as `place_live` sees it: host time through the
/// input track's clock (video start and pauses), global points through its
/// capture geometry.
pub(crate) struct RecordingMap {
    track: Option<Track>,
    geometry: Geometry,
    /// When there is no input track: host time of video time 0.
    start_host_ns: u64,
    stop_host_ns: u64,
    duration_us: i64,
}

impl RecordingMap {
    /// The map of the recording in `bundle`: `video_px` its size, `frame`
    /// the captured area in global points (used when the input track has no
    /// geometry), `start_host_ns` / `stop_host_ns` when it ran.
    pub(crate) fn load(
        bundle: &Path,
        video_px: (u32, u32),
        frame: Option<RectPt>,
        start_host_ns: u64,
        stop_host_ns: u64,
        duration_us: i64,
    ) -> Option<Self> {
        let track = showoff_input::read(bundle.join(showoff_library::INPUT_FILE)).ok();
        let geometry = track
            .as_ref()
            .and_then(|t| showoff_fx::geometry(t, video_px, frame))
            .or_else(|| frame.map(|f| Geometry::fixed(f, video_px)))?;
        let track = track.filter(|t| t.video_start().is_some());
        let start_host_ns = track
            .as_ref()
            .and_then(Track::video_start)
            .unwrap_or(start_host_ns);
        Some(Self {
            track,
            geometry,
            start_host_ns,
            stop_host_ns,
            duration_us,
        })
    }
}

impl LiveMap for RecordingMap {
    fn host_span(&self) -> (u64, u64) {
        (
            self.start_host_ns,
            self.stop_host_ns.max(self.start_host_ns),
        )
    }

    fn source_time(&self, host_ns: u64) -> Option<i64> {
        let (a, b) = self.host_span();
        if host_ns < a || host_ns > b {
            return None;
        }
        match &self.track {
            Some(t) => t.video_time_ns(host_ns).map(|ns| ns.div_euclid(1000)),
            None => i64::try_from((host_ns - a) / 1000).ok(),
        }
    }

    fn to_media(&self, t_us: i64, p: Point) -> Option<Point> {
        let (x, y) = self.geometry.to_video(t_us, p.x, p.y);
        let (w, h) = self.geometry.video_px;
        ((0.0..=f64::from(w)).contains(&x) && (0.0..=f64::from(h)).contains(&y))
            .then(|| Point::new(x, y))
    }

    fn duration_us(&self) -> i64 {
        self.duration_us
    }
}

/// The log's objects that a recording of `window` may keep: that window's
/// and the display's (the capture clips them); every other window's go.
pub(crate) fn for_window(entries: Vec<LiveEntry>, window: Option<u32>) -> Vec<LiveEntry> {
    match window {
        None => entries,
        Some(w) => entries
            .into_iter()
            .filter(|e| match e.owner {
                Some(LiveOwner::Window(o)) => o == w,
                _ => true,
            })
            .collect(),
    }
}

/// One live source of a show as `place_live` sees it: show time on the
/// show's clock, pixels through the source's own input track.
pub(crate) struct SourceMap<'a> {
    pub origin_host_ns: u64,
    pub stop_host_ns: u64,
    pub pauses: &'a [(u64, u64)],
    /// Show time of the source's first frame.
    pub offset_us: i64,
    pub geometry: Geometry,
    pub duration_us: i64,
}

impl LiveMap for SourceMap<'_> {
    fn host_span(&self) -> (u64, u64) {
        (
            self.origin_host_ns,
            self.stop_host_ns.max(self.origin_host_ns),
        )
    }

    /// Show time (the take builder moves it into the source's time).
    fn source_time(&self, host_ns: u64) -> Option<i64> {
        let (a, b) = self.host_span();
        if host_ns < a || host_ns > b {
            return None;
        }
        Some(crate::show_backend::show_time_us(
            self.origin_host_ns,
            self.pauses,
            host_ns,
        ))
    }

    fn to_media(&self, t_us: i64, p: Point) -> Option<Point> {
        let t = t_us - self.offset_us;
        let (x, y) = self.geometry.to_video(t, p.x, p.y);
        let (w, h) = self.geometry.video_px;
        ((0.0..=f64::from(w)).contains(&x) && (0.0..=f64::from(h)).contains(&y))
            .then(|| Point::new(x, y))
    }

    fn duration_us(&self) -> i64 {
        self.duration_us
    }
}

/// The capture geometry of a show source in `dir`.
pub(crate) fn source_geometry(dir: &Path, video_px: (u32, u32)) -> Option<Geometry> {
    let track = showoff_input::read(dir.join(showoff_library::INPUT_FILE)).ok()?;
    showoff_fx::geometry(&track, video_px, None)
}

/// Place `entries` with `map` as live-source annotations of `angle`.
pub(crate) fn show_annotations(
    entries: &[LiveEntry],
    map: &dyn LiveMap,
    angle: &str,
) -> Vec<ShowAnnotation> {
    place_live(&live_objects(entries), map)
        .into_iter()
        .map(|(object, in_us, out_us)| ShowAnnotation {
            scene: String::new(),
            source: Some(angle.to_owned()),
            at_visit: 0,
            object,
            in_us,
            out_us,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use showoff_annot::{Freehand, Object, ObjectId, Shape};

    fn stroke(points: &[(f64, f64)]) -> Object {
        Object::new(
            ObjectId(1),
            Shape::Freehand(Freehand::new(
                points.iter().map(|p| Point::new(p.0, p.1)).collect(),
            )),
        )
    }

    fn map() -> RecordingMap {
        // 200 x 100 pt at (100, 100) recorded at 400 x 200 px, host time
        // 1 s to 11 s, no pauses.
        RecordingMap {
            track: None,
            geometry: Geometry::fixed(
                RectPt {
                    x: 100.0,
                    y: 100.0,
                    w: 200.0,
                    h: 100.0,
                },
                (400, 200),
            ),
            start_host_ns: 1_000_000_000,
            stop_host_ns: 11_000_000_000,
            duration_us: 10_000_000,
        }
    }

    #[test]
    fn drawings_land_in_the_recordings_pixels_and_time() {
        let entries = vec![
            LiveEntry {
                object: stroke(&[(110.0, 120.0), (150.0, 140.0)]),
                start_host_ns: 2_000_000_000,
                end_host_ns: Some(3_500_000_000),
                owner: Some(LiveOwner::Display(1)),
                moves: vec![],
            },
            // Outside the capture: dropped.
            LiveEntry {
                object: stroke(&[(900.0, 900.0), (950.0, 950.0)]),
                start_host_ns: 2_000_000_000,
                end_host_ns: None,
                owner: Some(LiveOwner::Display(1)),
                moves: vec![],
            },
            // A window's, drawn when the window was 10 pt right of its
            // anchor, then moved 20 more.
            LiveEntry {
                object: stroke(&[(150.0, 150.0), (160.0, 150.0)]),
                start_host_ns: 4_000_000_000,
                end_host_ns: None,
                owner: Some(LiveOwner::Window(7)),
                moves: vec![(4_000_000_000, 10.0, 0.0), (5_000_000_000, 30.0, 0.0)],
            },
        ];
        let objs = live_objects(&entries);
        assert_eq!(objs[2].moves, vec![(5_000_000_000, 20.0, 0.0)]);
        let placed = place_live(&objs, &map());
        assert_eq!(placed.len(), 2);
        let (o, in_us, out_us) = &placed[0];
        assert_eq!((*in_us, *out_us), (1_000_000, 2_500_000));
        let Shape::Freehand(f) = &o.shape else {
            panic!()
        };
        assert!((f.points[0].x - 20.0).abs() < 1e-6 && (f.points[0].y - 40.0).abs() < 1e-6);
        let (w, in_us, out_us) = &placed[1];
        assert_eq!((*in_us, *out_us), (3_000_000, 10_000_000));
        let Shape::Freehand(f) = &w.shape else {
            panic!()
        };
        // Drawn at 150 + 10 = 160 pt -> 120 px.
        assert!((f.points[0].x - 120.0).abs() < 1e-6, "{f:?}");
        assert!(w.keys.contains_key("x"), "the window move is keyed");
        assert!(w.live.is_some());
    }

    #[test]
    fn a_window_recording_keeps_its_own_window_and_the_displays() {
        let e = |owner| LiveEntry {
            object: stroke(&[(0.0, 0.0)]),
            start_host_ns: 0,
            end_host_ns: None,
            owner,
            moves: vec![],
        };
        let all = vec![
            e(Some(LiveOwner::Window(7))),
            e(Some(LiveOwner::Window(8))),
            e(Some(LiveOwner::Display(1))),
        ];
        assert_eq!(for_window(all.clone(), None).len(), 3);
        let kept = for_window(all, Some(7));
        assert_eq!(kept.len(), 2);
        assert!(!kept.iter().any(|e| e.owner == Some(LiveOwner::Window(8))));
    }
}
