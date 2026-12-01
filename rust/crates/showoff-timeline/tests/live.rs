//! M6 (wave 20261201065826): live annotation into recordings and shows:
//! `place_live`, live-source annotations in a `ShowTake`, `live_take`, and
//! the published sample `samples/show_take_live.json`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;
use showoff_timeline::annot::{
    Command as AnnotCommand, Freehand, Laser, LaserPoint, Live, Object, Owner, Rectangle, Shape,
};
use showoff_timeline::*;

const TAKE_LIVE: &str = include_str!("samples/show_take_live.json");

/// A display recording: the display's top-left at `origin` (global
/// points), `size` points, `scale` pixels per point; recording from host
/// `a` to `b` ns, source time = host time since `a`.
#[derive(Clone, Copy, Debug)]
struct DisplayMap {
    a: u64,
    b: u64,
    origin: (f64, f64),
    size: (f64, f64),
    scale: f64,
    /// The capture moves this many points per second right (a window
    /// recording following its window); 0 for a display.
    drift: f64,
}

impl DisplayMap {
    fn display() -> Self {
        DisplayMap {
            a: 1_000_000_000,
            b: 11_000_000_000,
            origin: (100.0, 50.0),
            size: (1000.0, 600.0),
            scale: 2.0,
            drift: 0.0,
        }
    }
    fn origin_at(&self, t_us: i64) -> (f64, f64) {
        (
            self.origin.0 + self.drift * t_us as f64 / 1e6,
            self.origin.1,
        )
    }
}

impl LiveMap for DisplayMap {
    fn host_span(&self) -> (u64, u64) {
        (self.a, self.b)
    }
    fn source_time(&self, host_ns: u64) -> Option<i64> {
        (self.a..=self.b)
            .contains(&host_ns)
            .then(|| ((host_ns - self.a) / 1000) as i64)
    }
    fn to_media(&self, t_us: i64, p: Point) -> Option<Point> {
        let o = self.origin_at(t_us);
        let (x, y) = (p.x - o.0, p.y - o.1);
        (x >= 0.0 && y >= 0.0 && x < self.size.0 && y < self.size.1)
            .then(|| Point::new(x * self.scale, y * self.scale))
    }
    fn duration_us(&self) -> i64 {
        ((self.b - self.a) / 1000) as i64
    }
}

fn rect_obj(x: f64, y: f64) -> Object {
    Object::new(
        ObjectId(1),
        Rectangle::new(Rect::new(x, y, 100.0, 50.0)).into(),
    )
}

fn live(object: Object, start_s: f64, end_s: Option<f64>) -> LiveObject {
    let ns = |s: f64| (s * 1e9) as u64;
    LiveObject {
        object,
        start_host_ns: ns(start_s),
        end_host_ns: end_s.map(ns),
        owner: None,
        moves: vec![],
    }
}

#[test]
fn objects_land_in_media_pixels_and_source_time() {
    let map = DisplayMap::display();
    let placed = place_live(&[live(rect_obj(200.0, 150.0), 3.0, Some(5.0))], &map);
    let [(o, i, out)] = &placed[..] else {
        panic!("{placed:?}")
    };
    assert_eq!((*i, *out), (2_000_000, 4_000_000));
    assert_eq!((o.in_us, o.out_us), (Some(2_000_000), Some(4_000_000)));
    let Shape::Rectangle(r) = &o.shape else {
        panic!()
    };
    assert_eq!(r.rect, Rect::new(200.0, 200.0, 200.0, 100.0));
    assert_eq!(r.stroke.width, 12.0, "widths scale too");
    assert_eq!(o.live, Some(Live { owner: None }));
    // Still up at stop: runs to the end. Begun before: starts at 0.
    let placed = place_live(&[live(rect_obj(200.0, 150.0), 0.5, None)], &map);
    assert_eq!((placed[0].1, placed[0].2), (0, 10_000_000));
}

#[test]
fn objects_outside_are_dropped_and_partly_outside_kept() {
    let map = DisplayMap::display();
    let objs = [
        live(rect_obj(2000.0, 150.0), 3.0, Some(5.0)), // off the display
        live(rect_obj(200.0, 150.0), 0.1, Some(0.9)),  // before the recording
        live(rect_obj(200.0, 150.0), 12.0, None),      // after it
        live(rect_obj(1050.0, 150.0), 3.0, Some(5.0)), // half off the right edge
    ];
    let placed = place_live(&objs, &map);
    assert_eq!(placed.len(), 1, "{placed:?}");
    let Shape::Rectangle(r) = &placed[0].0.shape else {
        panic!()
    };
    assert_eq!(r.rect.x, 1900.0);
}

#[test]
fn a_moving_window_gives_keys_that_follow_it() {
    let map = DisplayMap::display();
    let mut lo = live(rect_obj(200.0, 150.0), 2.0, Some(6.0));
    lo.owner = Some(Owner::Window { window: 7 });
    lo.moves = vec![
        (3_000_000_000, 10.0, 0.0),
        (3_500_000_000, 50.0, 20.0),
        (4_000_000_000, 50.0, 20.0),
        (4_500_000_000, 50.0, 20.0),
    ];
    let placed = place_live(&[lo], &map);
    let o = &placed[0].0;
    assert_eq!(o.live.unwrap().owner, Some(Owner::Window { window: 7 }));
    let x = &o.keys["x"];
    let y = &o.keys["y"];
    let at = |k: &[Key], t: i64| evaluate(k, t).unwrap();
    assert_eq!(at(x, 1_000_000), 0.0);
    assert_eq!(at(x, 2_000_000), 20.0);
    assert_eq!(at(x, 2_500_000), 100.0);
    assert_eq!(at(y, 2_500_000), 40.0);
    assert_eq!(at(x, 4_000_000), 100.0);
    assert!(x.len() <= 4, "repeats thinned: {x:?}");
    // A recording of that window (the capture moves with it): no keys.
    let follow = DisplayMap {
        drift: 10.0,
        ..DisplayMap::display()
    };
    let mut still = live(rect_obj(200.0, 150.0), 2.0, Some(6.0));
    still.owner = Some(Owner::Window { window: 7 });
    still.moves = vec![(3_000_000_000, 10.0, 0.0), (5_000_000_000, 30.0, 0.0)];
    assert!(place_live(&[still], &follow)[0].0.keys.is_empty());
}

/// The spotlight pointer is display-owned and its path is kept as moves:
/// they become keys too (integration found them dropped).
#[test]
fn a_display_owned_path_gives_keys_that_follow_it() {
    let map = DisplayMap::display();
    let mut lo = live(rect_obj(200.0, 150.0), 2.0, Some(6.0));
    lo.owner = Some(Owner::Display { display: 1 });
    lo.moves = vec![(3_000_000_000, 40.0, 0.0), (4_000_000_000, 80.0, 10.0)];
    let placed = place_live(&[lo], &map);
    let o = &placed[0].0;
    let at = |k: &[Key], t: i64| evaluate(k, t).unwrap();
    assert_eq!(at(&o.keys["x"], 1_000_000), 0.0);
    assert_eq!(at(&o.keys["x"], 2_000_000), 80.0);
    assert_eq!(at(&o.keys["x"], 3_000_000), 160.0);
    assert_eq!(at(&o.keys["y"], 3_000_000), 20.0);
}

#[test]
fn laser_times_are_rebased_and_keys_mapped() {
    let map = DisplayMap::display();
    // Begun 0.5 s before the recording: its samples move back by 0.5 s.
    let laser = Laser::new(vec![
        LaserPoint::new(200.0, 100.0, 0),
        LaserPoint::new(220.0, 100.0, 500_000),
        LaserPoint::new(240.0, 100.0, 700_000),
        LaserPoint::new(260.0, 100.0, 20_000_000), // after the end: dropped
    ]);
    let mut obj = Object::new(ObjectId(3), laser.into());
    obj.keys.insert(
        "opacity".into(),
        vec![
            Key {
                t_us: 600_000,
                value: 1.0,
                ease: Ease::Linear,
            },
            Key {
                t_us: 900_000,
                value: 0.0,
                ease: Ease::Linear,
            },
        ],
    );
    let placed = place_live(&[live(obj, 0.5, Some(1.5))], &map);
    let (o, i, out) = &placed[0];
    assert_eq!((*i, *out), (0, 500_000));
    let Shape::Laser(l) = &o.shape else { panic!() };
    let times: Vec<i64> = l.points.iter().map(|p| p.t_us).collect();
    assert_eq!(times, vec![-500_000, 0, 200_000]);
    assert_eq!((l.points[1].x, l.points[1].y), (240.0, 100.0));
    assert_eq!(l.width, 24.0);
    let keys: Vec<i64> = o.keys["opacity"].iter().map(|k| k.t_us).collect();
    assert_eq!(keys, vec![100_000, 400_000]);
}

#[test]
fn place_live_is_fast_enough() {
    // Budget: 1 000 objects over a 30-minute recording under 200 ms.
    let map = DisplayMap {
        b: 1_000_000_000 + 1_800_000_000_000,
        ..DisplayMap::display()
    };
    let objs: Vec<LiveObject> = (0..1000u32)
        .map(|i| {
            let pts: Vec<Point> = (0..200)
                .map(|k| Point::new(200.0 + f64::from(k), 100.0 + f64::from(i % 400)))
                .collect();
            let mut lo = live(
                Object::new(ObjectId(u64::from(i)), Freehand::new(pts).into()),
                1.0 + f64::from(i) * 1.7,
                Some(3.0 + f64::from(i) * 1.7),
            );
            lo.owner = Some(Owner::Window { window: 1 });
            lo.moves = (0..60)
                .map(|k| (lo.start_host_ns + k * 16_000_000, f64::from(k as u32), 0.0))
                .collect();
            lo
        })
        .collect();
    let t = std::time::Instant::now();
    let placed = place_live(&objs, &map);
    let ms = t.elapsed().as_secs_f64() * 1e3;
    assert_eq!(placed.len(), 1000);
    println!("place_live: 1000 objects in {ms:.1} ms");
    assert!(
        ms < 2000.0,
        "{ms} ms (debug build; the budget is for release)"
    );
}

#[test]
fn the_live_take_sample_lands_on_its_sources() {
    let take: ShowTake = serde_json::from_str(TAKE_LIVE).unwrap();
    let back: ShowTake = serde_json::from_str(&serde_json::to_string(&take).unwrap()).unwrap();
    assert_eq!(back, take);
    let live: Vec<&ShowAnnotation> = take
        .annotations
        .iter()
        .filter(|a| a.source.is_some())
        .collect();
    assert_eq!(live.len(), 2);
    assert!(live.iter().all(|a| a.scene.is_empty()));
    let doc = VideoDocument::new_show(&take, CursorSettings::default()).unwrap();
    doc.check().unwrap();
    let on = |m: &str| -> Vec<&Object> {
        doc.annotations
            .objects
            .iter()
            .filter(|o| o.media.as_deref() == Some(m))
            .collect()
    };
    // The laser on a1 = src-1 (show_offset 8 000).
    let [laser] = &on("src-1")[..] else {
        panic!("{:?}", on("src-1"))
    };
    assert_eq!(
        (laser.in_us, laser.out_us),
        (Some(3_992_000), Some(4_592_000))
    );
    let Shape::Laser(l) = &laser.shape else {
        panic!()
    };
    assert_eq!(l.points[0].t_us, 0, "samples stay relative to in");
    assert_eq!(
        laser.live.unwrap().owner,
        Some(Owner::Display { display: 1 })
    );
    // The rectangle on a2 = src-2 (show_offset 12 000): keys to source time.
    let [rect] = &on("src-2")[..] else { panic!() };
    assert_eq!(rect.in_us, Some(11_988_000));
    assert_eq!(rect.keys["x"][1].t_us, 12_988_000);
    // It shows when its source is on the program: src-2 plays 11..15 s.
    let t = 12_500_000;
    assert!(
        doc.visible_annotations(t).contains(&rect.id),
        "visible on the program"
    );
}

#[test]
fn live_source_annotations_are_checked_and_clamped() {
    let mut take: ShowTake = serde_json::from_str(TAKE_LIVE).unwrap();
    let base = take.annotations.len();
    // Before the source's first frame: clamped to 0, laser rebased.
    take.annotations[base - 2].in_us = 0;
    let doc = VideoDocument::new_show(&take, CursorSettings::default()).unwrap();
    let o = doc
        .annotations
        .objects
        .iter()
        .find(|o| matches!(o.shape, Shape::Laser(_)))
        .unwrap();
    assert_eq!(o.in_us, Some(0));
    let Shape::Laser(l) = &o.shape else { panic!() };
    assert_eq!(l.points[0].t_us, -8_000);
    // Wholly past the source's end: dropped.
    take.annotations[base - 2].in_us = 30_000_000;
    take.annotations[base - 2].out_us = 31_000_000;
    let doc = VideoDocument::new_show(&take, CursorSettings::default()).unwrap();
    assert!(
        !doc.annotations
            .objects
            .iter()
            .any(|o| matches!(o.shape, Shape::Laser(_)))
    );
    // An unknown angle is refused.
    take.annotations[base - 1].source = Some("a9".into());
    assert!(VideoDocument::new_show(&take, CursorSettings::default()).is_err());
}

#[test]
fn live_take_adds_objects_in_one_step_and_annot_time_keeps_lasers() {
    let media = Media::recording("recording.mp4", 10_000_000, 1920, 1080, true, true);
    let doc = VideoDocument::new_for_recording(
        media,
        RecordingTracks::default(),
        CursorSettings::default(),
    );
    let mut h = History::new(doc);
    let map = DisplayMap::display();
    let mut laser = Object::new(
        ObjectId(9),
        Laser::new(vec![
            LaserPoint::new(200.0, 100.0, 0),
            LaserPoint::new(300.0, 100.0, 100_000),
        ])
        .into(),
    );
    laser.live = Some(Live {
        owner: Some(Owner::Display { display: 1 }),
    });
    let placed = place_live(
        &[
            live(rect_obj(200.0, 150.0), 3.0, Some(5.0)),
            live(laser, 4.0, Some(4.5)),
        ],
        &map,
    );
    let objects: Vec<Object> = placed.into_iter().map(|p| p.0).collect();
    let cmd: VideoCommand = serde_json::from_value(serde_json::json!({
        "op": "live_take", "objects": objects
    }))
    .unwrap();
    let applied = h.apply(&cmd).unwrap();
    assert_eq!(applied.touched.len(), 2);
    let d = h.document();
    assert_eq!(d.annotations.objects.len(), 2);
    assert!(d.annotations.objects.iter().all(|o| o.live.is_some()));
    let id = d.annotations.objects[1].id;
    assert_eq!(d.annotations.objects[1].in_us, Some(3_000_000));
    // Trim the laser's in point: its samples stay put in source time.
    h.apply(&VideoCommand::AnnotTime {
        id,
        in_us: Some(Some(3_050_000)),
        out_us: None,
    })
    .unwrap();
    let Shape::Laser(l) = &h.document().annotations.objects[1].shape else {
        panic!()
    };
    assert_eq!(l.points[0].t_us, -50_000);
    assert!(h.undo());
    assert!(h.undo(), "live_take is one step");
    assert!(h.document().annotations.objects.is_empty());
    // A bad object refuses the whole command.
    let mut bad = objects_for_refusal();
    bad[1].in_us = Some(5);
    bad[1].out_us = Some(5);
    let cmd = VideoCommand::LiveTake { objects: bad };
    assert!(h.apply(&cmd).is_err());
    assert!(h.document().annotations.objects.is_empty());
}

fn objects_for_refusal() -> Vec<Object> {
    vec![rect_obj(1.0, 1.0), rect_obj(2.0, 2.0)]
}

#[test]
fn annot_add_of_a_laser_round_trips_through_the_document() {
    let media = Media::recording("recording.mp4", 10_000_000, 1920, 1080, true, true);
    let mut d = VideoDocument::new_for_recording(
        media,
        RecordingTracks::default(),
        CursorSettings::default(),
    );
    let laser: Shape = Laser::new(vec![LaserPoint::new(1.0, 2.0, 0)]).into();
    d.apply(&VideoCommand::Annot {
        command: AnnotCommand::Add {
            shape: laser,
            index: None,
        },
        media: None,
        in_us: Some(1_000),
        out_us: Some(2_000_000),
        keys: None,
    })
    .unwrap();
    let back = VideoDocument::from_json(&d.to_json()).unwrap();
    assert_eq!(back, d);
}

// Properties.

#[derive(Debug, Clone)]
struct Case {
    x: f64,
    y: f64,
    start_s: f64,
    end_s: Option<f64>,
    kind: u8,
    moves: Vec<(f64, f64, f64)>,
    window: bool,
}

fn case() -> impl Strategy<Value = Case> {
    (
        -300.0..1500.0f64,
        -300.0..900.0f64,
        0.0..13.0f64,
        proptest::option::of(0.001..6.0f64),
        0u8..3,
        proptest::collection::vec((0.0..8.0f64, -200.0..200.0f64, -200.0..200.0f64), 0..8),
        any::<bool>(),
    )
        .prop_map(|(x, y, start_s, len, kind, mut moves, window)| {
            moves.sort_by(|a, b| a.0.total_cmp(&b.0));
            Case {
                x,
                y,
                start_s,
                end_s: len.map(|l| start_s + l),
                kind,
                moves,
                window,
            }
        })
}

fn build(c: &Case) -> LiveObject {
    let shape: Shape = match c.kind {
        0 => Rectangle::new(Rect::new(c.x, c.y, 80.0, 40.0)).into(),
        1 => Freehand::new(vec![
            Point::new(c.x, c.y),
            Point::new(c.x + 30.0, c.y + 10.0),
            Point::new(c.x + 60.0, c.y - 5.0),
        ])
        .into(),
        _ => Laser::new(
            (0..20)
                .map(|k| LaserPoint::new(c.x + f64::from(k) * 3.0, c.y, i64::from(k) * 16_667))
                .collect(),
        )
        .into(),
    };
    let mut lo = live(Object::new(ObjectId(1), shape), c.start_s, c.end_s);
    if c.window {
        lo.owner = Some(Owner::Window { window: 3 });
        lo.moves = c
            .moves
            .iter()
            .map(|m| (lo.start_host_ns + (m.0 * 1e9) as u64, m.1, m.2))
            .collect();
    }
    lo
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(1000))]

    /// Placed objects stay inside the media span with in < out; objects
    /// wholly outside the recording (in time) or the capture (in space)
    /// are dropped; ones fully inside both are kept.
    #[test]
    fn placed_objects_stay_inside(cases in proptest::collection::vec(case(), 1..12)) {
        let map = DisplayMap::display();
        let objs: Vec<LiveObject> = cases.iter().map(build).collect();
        let placed = place_live(&objs, &map);
        let dur = map.duration_us();
        for (o, i, out) in &placed {
            prop_assert!(0 <= *i && i < out && *out <= dur, "{i} {out}");
            prop_assert_eq!((o.in_us, o.out_us), (Some(*i), Some(*out)));
            prop_assert!(o.live.is_some());
            o.shape.validate().map_err(TestCaseError::fail)?;
            for keys in o.keys.values() {
                prop_assert!(keys.windows(2).all(|w| w[0].t_us < w[1].t_us));
            }
        }
        let (a, b) = map.host_span();
        let mut expected_max = 0;
        let mut expected_min = 0;
        for lo in &objs {
            let e = lo.end_host_ns.unwrap_or(u64::MAX);
            let overlaps = lo.start_host_ns <= b && e > a;
            let pts = lo.object.shape.sample_points();
            let start_t = map.source_time(lo.start_host_ns.max(a)).unwrap_or(0);
            let any_in = pts.iter().any(|p| map.to_media(start_t, *p).is_some());
            let all_in = pts.iter().all(|p| map.to_media(start_t, *p).is_some());
            if overlaps && any_in {
                expected_max += 1;
                if all_in && lo.start_host_ns >= a && e <= b {
                    expected_min += 1;
                }
            }
        }
        prop_assert!(placed.len() <= expected_max, "{} > {}", placed.len(), expected_max);
        prop_assert!(placed.len() >= expected_min, "{} < {}", placed.len(), expected_min);
    }

    /// A window's object gets keys whose positions follow the window: at
    /// each move inside the recording (while the anchor stays captured),
    /// the key is the window's offset since the object's start, in pixels.
    #[test]
    fn window_moves_give_keys_that_follow(c in case()) {
        let map = DisplayMap::display();
        let mut c = c;
        c.window = true;
        c.kind = 0;
        c.x = 300.0;
        c.y = 200.0;
        c.start_s = 2.0;
        c.end_s = Some(9.0);
        c.moves.iter_mut().for_each(|m| { m.1 = m.1.clamp(-150.0, 150.0); m.2 = m.2.clamp(-100.0, 100.0); });
        let lo = build(&c);
        let placed = place_live(std::slice::from_ref(&lo), &map);
        prop_assert_eq!(placed.len(), 1);
        let (o, i, out) = &placed[0];
        let start_off = lo.moves.iter().take_while(|m| m.0 <= lo.start_host_ns).last().map_or((0.0, 0.0), |m| (m.1, m.2));
        for m in &lo.moves {
            let Some(t) = map.source_time(m.0) else { continue };
            if t <= *i || t >= *out { continue; }
            // Of several moves at one source time the last wins.
            if lo.moves.iter().any(|n| n.0 > m.0 && map.source_time(n.0) == Some(t)) { continue; }
            let want = ((m.1 - 0.0) * map.scale, (m.2 - 0.0) * map.scale);
            match (o.keys.get("x"), o.keys.get("y")) {
                (Some(x), Some(y)) => {
                    let got = (evaluate(x, t).unwrap(), evaluate(y, t).unwrap());
                    prop_assert!((got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6,
                        "at {t}: {got:?} != {want:?}");
                }
                _ => prop_assert!(want.0.abs() < 0.01 && want.1.abs() < 0.01 && start_off.0.abs() < 0.01 && start_off.1.abs() < 0.01,
                    "no keys for a moving window"),
            }
        }
    }
}
