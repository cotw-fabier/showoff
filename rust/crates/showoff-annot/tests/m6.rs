//! M6 (wave 20261201065826): the laser shape, `Object.live`, and display
//! lists (`outline`) checked against the lowering. The samples under
//! `tests/samples/` are the contract for `-1`, `-5` and `-6`;
//! `SHOWOFF_BLESS=1 cargo test -p showoff-annot --test m6` rewrites
//! `prims.json` from the code.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use showoff_annot::display::{Align, Font, HoleShape, PrimBlend};
use showoff_annot::lower::{BlendMode, Layer, TextPlacement};
use showoff_annot::*;

fn sample(name: &str) -> String {
    let path = format!("{}/tests/samples/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

/// One object of every kind the live overlay draws, in global points.
fn every_kind() -> Document {
    let mut d = Document::new(1920, 1080, 1.0);
    let shapes: Vec<Shape> = vec![
        Arrow::new(p(100.0, 100.0), p(300.0, 180.0)).into(),
        Arrow {
            tail: ArrowHead::Open,
            head: ArrowHead::Triangle,
            ..Arrow::new(p(100.0, 240.0), p(300.0, 240.0))
        }
        .into(),
        Line::new(p(100.0, 300.0), p(300.0, 320.0)).into(),
        Rectangle {
            corner_radius: 8.0,
            ..Rectangle::new(Rect::new(350.0, 100.0, 200.0, 120.0))
        }
        .into(),
        Ellipse::new(Rect::new(350.0, 260.0, 200.0, 120.0)).into(),
        Freehand::new(vec![
            p(600.0, 100.0),
            p(640.0, 130.0),
            p(690.0, 120.0),
            p(720.0, 160.0),
        ])
        .into(),
        Text::new(p(600.0, 220.0), "Look here").into(),
        Text {
            background: Some(Color::rgba(0, 0, 0, 0xcc)),
            width: Some(220.0),
            color: Color::WHITE,
            ..Text::new(p(600.0, 300.0), "Wrapped text on a plate")
        }
        .into(),
        Callout::new(
            Rect::new(800.0, 100.0, 220.0, 80.0),
            p(780.0, 240.0),
            "Click this",
        )
        .into(),
        Step::new(p(860.0, 300.0)).into(),
        Highlight::new(Rect::new(800.0, 360.0, 240.0, 30.0)).into(),
        Spotlight {
            shape: RegionShape::Ellipse,
            ..Spotlight::new(Rect::new(1100.0, 100.0, 220.0, 220.0))
        }
        .into(),
    ];
    for shape in shapes {
        d.apply(&Command::Add { shape, index: None }).unwrap();
    }
    // The laser sample, as the core would hold it.
    let mut laser: Object = serde_json::from_str(&sample("laser_object.json")).unwrap();
    laser.id = ObjectId(d.next_id);
    d.next_id += 1;
    d.objects.push(laser);
    d.check().unwrap();
    d
}

/// The time the samples are drawn at: 0.15 s into the laser.
const T: i64 = 2_150_000;

#[test]
fn laser_and_live_samples_parse_check_and_round_trip() {
    for name in ["laser_object.json", "live_object.json"] {
        let o: Object = serde_json::from_str(&sample(name)).unwrap();
        o.shape.validate().unwrap();
        let back: Object = serde_json::from_str(&serde_json::to_string(&o).unwrap()).unwrap();
        assert_eq!(back, o, "{name}");
    }
    let laser: Object = serde_json::from_str(&sample("laser_object.json")).unwrap();
    assert_eq!(
        laser.live,
        Some(Live {
            owner: Some(Owner::Display { display: 1 })
        })
    );
    let Shape::Laser(l) = &laser.shape else {
        panic!("not a laser")
    };
    assert_eq!((l.width, l.trail_ms), (12.0, 400));
    let free: Object = serde_json::from_str(&sample("live_object.json")).unwrap();
    assert_eq!(
        free.live.and_then(|l| l.owner),
        Some(Owner::Window { window: 4711 })
    );
    // Defaults, and objects without `live` write no key.
    let bare: Object =
        serde_json::from_str(r#"{"id":1,"kind":"laser","points":[{"x":1,"y":2,"t_us":0}]}"#)
            .unwrap();
    let Shape::Laser(l) = &bare.shape else {
        panic!()
    };
    assert_eq!((l.color, l.width, l.trail_ms), (Color::RED, 12.0, 400));
    assert!(!serde_json::to_string(&bare).unwrap().contains("live"));
    let empty: Object =
        serde_json::from_str(r#"{"id":1,"live":{},"kind":"step","center":{"x":1,"y":2}}"#).unwrap();
    assert_eq!(empty.live, Some(Live { owner: None }));
}

#[test]
fn laser_validation_hit_and_bounds() {
    let mut l = Laser::new(vec![
        LaserPoint::new(0.0, 0.0, 0),
        LaserPoint::new(100.0, 0.0, 10_000),
    ]);
    assert!(Shape::Laser(l.clone()).validate().is_ok());
    let s = Shape::Laser(l.clone());
    assert!(s.hit(p(50.0, 5.0), 0.0));
    assert!(!s.hit(p(50.0, 20.0), 0.0));
    assert!(s.bounds().contains(p(-11.0, 0.0)), "glow included");
    let mut moved = s.clone();
    moved.translate(10.0, 5.0);
    assert!(moved.hit(p(60.0, 10.0), 0.0));
    l.points.swap(0, 1);
    assert!(Shape::Laser(l.clone()).validate().is_err(), "out of order");
    l.points[0].x = f64::NAN;
    assert!(Shape::Laser(l).validate().is_err());
}

#[test]
fn laser_frames_follow_the_samples() {
    let l = Laser::new(vec![
        LaserPoint::new(0.0, 0.0, 0),
        LaserPoint::new(100.0, 0.0, 100_000),
        LaserPoint::new(100.0, 100.0, 200_000),
    ]);
    assert_eq!(l.frame(-1), LaserFrame::default(), "nothing before it");
    assert_eq!(l.position_at(50_000), Some(p(50.0, 0.0)));
    assert_eq!(l.position_at(10_000_000), Some(p(100.0, 100.0)));
    let f = l.frame(150_000);
    assert_eq!(f.head, Some(p(100.0, 50.0)));
    assert!(!f.bands.is_empty() && f.bands.len() <= LASER_BANDS);
    // Newer bands are more opaque; the newest is full.
    let alphas: Vec<f64> = f.bands.iter().map(|b| b.1).collect();
    assert!(alphas.windows(2).all(|w| w[0] < w[1]), "{alphas:?}");
    assert_eq!(alphas.last(), Some(&1.0));
    // The trail reaches back 400 ms (to the first sample here) and no
    // further, and tapers: no band is wider than the trail at the dot.
    let all: Vec<Point> = f.bands.iter().flat_map(|b| b.0.clone()).collect();
    let r = Rect::bounding(&all).unwrap();
    assert!(r.x >= -0.01 && r.x < 1.0, "{r:?}");
    assert!(r.bottom() <= 50.0 + 12.0 * LASER_TRAIL_WIDTH / 2.0 + 1e-6);
    // 350 ms after the end only the last 50 ms of path is left (from
    // 150 ms); 400 ms after, none: the dot alone.
    let late = l.frame(550_000);
    let pts: Vec<Point> = late.bands.iter().flat_map(|b| b.0.clone()).collect();
    assert!(pts.iter().all(|q| q.y > 50.0 - 1e-9), "{pts:?}");
    let gone = l.frame(600_000);
    assert!(gone.bands.is_empty());
    assert_eq!(gone.head, Some(p(100.0, 100.0)));
    // A still pointer leaves no trail.
    let still = Laser::new(vec![
        LaserPoint::new(5.0, 5.0, 0),
        LaserPoint::new(5.0, 5.0, 100_000),
    ]);
    assert!(still.frame(50_000).bands.is_empty());
}

#[test]
fn laser_lowers_at_a_time_and_at_its_end() {
    let mut d = Document::new(800, 600, 1.0);
    let id = d
        .apply(&Command::Add {
            shape: Laser::new(vec![
                LaserPoint::new(10.0, 10.0, 0),
                LaserPoint::new(200.0, 10.0, 100_000),
            ])
            .into(),
            index: None,
        })
        .unwrap()
        .unwrap();
    d.objects[0].in_us = Some(1_000_000);
    let head = |s: &lower::Scene| match s.drawings[0].layers.last() {
        Some(Layer::Ellipse { rect, .. }) => rect.center(),
        other => panic!("{other:?}"),
    };
    assert_eq!(head(&lower(&d)), p(200.0, 10.0), "a still shows the end");
    assert_eq!(head(&lower_at(&d, 1_050_000)), p(105.0, 10.0));
    assert!(
        lower_at(&d, 999_999).drawings.is_empty(),
        "before the first sample"
    );
    assert_eq!(lower(&d).drawings[0].object, id);
    // Moving the in point keeps the samples on the content.
    let mut o = d.objects[0].clone();
    o.set_in_keeping_time(Some(1_040_000));
    let Shape::Laser(l) = &o.shape else { panic!() };
    assert_eq!(l.points[0].t_us, -40_000);
    d.objects[0] = o;
    assert_eq!(head(&lower_at(&d, 1_050_000)), p(105.0, 10.0));
}

#[test]
fn laser_slices_cover_the_span_on_the_frame_grid() {
    let mut o = Object::new(
        ObjectId(1),
        Laser::new(vec![
            LaserPoint::new(0.0, 0.0, 0),
            LaserPoint::new(100.0, 0.0, 100_000),
        ])
        .into(),
    );
    o.in_us = Some(1_000_000);
    o.out_us = Some(2_000_000);
    let frame = 1e6 / 60.0;
    let s = laser_slices(&o, frame);
    assert_eq!(s[0].start_us, 1_000_000);
    assert_eq!(s.last().unwrap().end_us, Some(2_000_000));
    assert!(
        s.windows(2).all(|w| w[0].end_us == Some(w[1].start_us)),
        "contiguous"
    );
    // Moving for 0.5 s (0.1 s of samples + 0.4 s of trail), then still.
    assert!((29..=31).contains(&(s.len() - 1)), "{}", s.len());
    for x in &s[1..s.len() - 1] {
        let k = (x.start_us as f64 / frame).round();
        assert_eq!(x.start_us, (k * frame).round() as i64, "on the grid");
        let Shape::Laser(l) = &o.shape else { panic!() };
        assert_eq!(x.layers, laser_layers(l, x.start_us - 1_000_000));
    }
    assert_eq!(s.last().unwrap().layers.len(), 2, "the dot and its glow");
    // Open out point: the last slice is open.
    o.out_us = None;
    assert_eq!(laser_slices(&o, frame).last().unwrap().end_us, None);
    // Other kinds: none.
    let r = Object::new(
        ObjectId(2),
        Rectangle::new(Rect::new(0.0, 0.0, 1.0, 1.0)).into(),
    );
    assert!(laser_slices(&r, frame).is_empty());
}

/// The same geometry in `outline` as in `lower`, object by object.
#[test]
fn outline_matches_the_lowering() {
    let d = every_kind();
    let scene = lower_at(&d, T);
    for o in &d.objects {
        let prims = outline(o, &d, T);
        if let Shape::Spotlight(s) = &o.shape {
            {
                let spot = scene.spotlight.as_ref().unwrap();
                let hole = spot.holes.iter().find(|h| h.object == o.id).unwrap();
                match &prims[..] {
                    [Prim::Matte { dim, holes }] => {
                        assert_eq!(*dim, s.dim);
                        assert_eq!(holes.len(), 1);
                        assert_eq!(holes[0].rect, hole.rect);
                        assert_eq!(holes[0].shape, HoleShape::Ellipse);
                    }
                    other => panic!("{other:?}"),
                }
                continue;
            }
        }
        let drawing = scene
            .drawings
            .iter()
            .find(|dr| dr.object == o.id)
            .unwrap_or_else(|| panic!("{} not lowered", o.shape.kind()));
        let mut layers: Vec<&Layer> = drawing.layers.iter().collect();
        let mut prims: &[Prim] = &prims;
        if let Shape::Laser(l) = &o.shape {
            // The dot: the last layer; its glow the one before.
            let Some(Prim::Dot {
                center,
                radius,
                color,
                glow,
            }) = prims.last()
            else {
                panic!("no dot: {prims:?}")
            };
            let Some(Layer::Ellipse { rect, .. }) = layers.pop() else {
                panic!()
            };
            assert_eq!(
                (*center, *radius, *color, *glow),
                (rect.center(), 6.0, l.color, true)
            );
            let Some(Layer::Ellipse { rect: g, .. }) = layers.pop() else {
                panic!()
            };
            assert_eq!(g.w / 2.0, 6.0 * LASER_GLOW_RADIUS);
            prims = &prims[..prims.len() - 1];
        }
        let mut it = prims.iter();
        for layer in layers {
            match layer {
                Layer::Polygon {
                    points,
                    fill,
                    stroke,
                } => match it.next() {
                    Some(Prim::Polygon {
                        points: q,
                        fill: f,
                        stroke: s,
                        blend,
                    }) => {
                        let q: Vec<Point> = q.iter().map(|a| p(a[0], a[1])).collect();
                        assert_eq!(&q, points, "{}", o.shape.kind());
                        assert_eq!((f, s, *blend), (fill, stroke, PrimBlend::Normal));
                    }
                    other => panic!("{}: {other:?}", o.shape.kind()),
                },
                Layer::Rect {
                    rect,
                    corner_radius,
                    fill,
                    stroke,
                } => match it.next() {
                    Some(Prim::Rect {
                        rect: r,
                        corner_radius: c,
                        fill: f,
                        stroke: s,
                    }) => assert_eq!((r, c, f, s), (rect, corner_radius, fill, stroke)),
                    Some(Prim::Polygon { points, blend, .. }) => {
                        assert_eq!(drawing.blend, BlendMode::Multiply);
                        assert_eq!(*blend, PrimBlend::Translucent);
                        let q: Vec<Point> = points.iter().map(|a| p(a[0], a[1])).collect();
                        assert_eq!(Rect::bounding(&q), Some(*rect));
                    }
                    other => panic!("{}: {other:?}", o.shape.kind()),
                },
                Layer::Ellipse { rect, fill, stroke } => match it.next() {
                    Some(Prim::Ellipse {
                        rect: r,
                        fill: f,
                        stroke: s,
                    }) => assert_eq!((r, f, s), (rect, fill, stroke)),
                    other => panic!("{}: {other:?}", o.shape.kind()),
                },
                Layer::Text(t) => {
                    if let Some(plate) = t.plate {
                        match it.next() {
                            Some(Prim::Rect {
                                fill,
                                corner_radius,
                                ..
                            }) => assert_eq!(
                                (*fill, *corner_radius),
                                (Some(plate.color), plate.radius)
                            ),
                            other => panic!("plate: {other:?}"),
                        }
                    }
                    match it.next() {
                        Some(Prim::Text {
                            rect,
                            text,
                            font,
                            size,
                            color,
                            align,
                            wrap,
                        }) => {
                            assert_eq!((text, *size, *color), (&t.text, t.font_size, t.color));
                            assert_eq!(*font == Font::Bold, t.bold);
                            match t.placement {
                                TextPlacement::Left(q) => {
                                    assert_eq!(*align, Align::Left);
                                    assert!(!wrap);
                                    assert_eq!(rect.x, q.x);
                                    assert!((rect.y + size * TEXT_ASCENT - q.y).abs() < 1e-9);
                                }
                                TextPlacement::Centered(q) => {
                                    assert_eq!(*align, Align::Center);
                                    assert!((rect.center().x - q.x).abs() < 1e-9);
                                    assert!((rect.y + size * TEXT_ASCENT - q.y).abs() < 1e-9);
                                }
                                TextPlacement::Boxed(b) => {
                                    assert!(*wrap);
                                    assert_eq!((rect.x, rect.y, rect.w), (b.x, b.y, b.w));
                                }
                            }
                        }
                        other => panic!("{other:?}"),
                    }
                }
            }
        }
        assert!(it.next().is_none(), "{}: extra prims", o.shape.kind());
    }
}

#[test]
fn outline_follows_timing_keys_and_opacity() {
    let mut d = Document::new(800, 600, 1.0);
    d.apply(&Command::Add {
        shape: Rectangle::new(Rect::new(100.0, 100.0, 100.0, 50.0)).into(),
        index: None,
    })
    .unwrap();
    let o = &mut d.objects[0];
    o.in_us = Some(1_000);
    o.out_us = Some(2_000);
    o.keys.insert(
        "x".into(),
        vec![
            Key {
                t_us: 1_000,
                value: 0.0,
                ease: Ease::Linear,
            },
            Key {
                t_us: 2_000,
                value: 100.0,
                ease: Ease::Linear,
            },
        ],
    );
    o.keys.insert(
        "opacity".into(),
        vec![Key {
            t_us: 0,
            value: 0.5,
            ease: Ease::Linear,
        }],
    );
    let o = d.objects[0].clone();
    assert!(outline(&o, &d, 999).is_empty());
    assert!(outline(&o, &d, 2_000).is_empty());
    match &outline(&o, &d, 1_500)[..] {
        [Prim::Rect { rect, stroke, .. }] => {
            assert_eq!(rect.x, 150.0);
            assert_eq!(stroke.unwrap().color.a, 128);
        }
        other => panic!("{other:?}"),
    }
    // Blur and pixelate draw nothing live.
    d.apply(&Command::Add {
        shape: Blur::new(Rect::new(0.0, 0.0, 50.0, 50.0)).into(),
        index: None,
    })
    .unwrap();
    let blur = d.objects[1].clone();
    assert!(outline(&blur, &d, 0).is_empty());
}

#[test]
fn step_badges_take_their_number_from_the_document() {
    let mut d = Document::new(800, 600, 1.0);
    for i in 0..12 {
        d.apply(&Command::Add {
            shape: Step::new(p(30.0 * f64::from(i), 30.0)).into(),
            index: None,
        })
        .unwrap();
    }
    let last = d.objects[11].clone();
    let text = outline(&last, &d, 0).into_iter().find_map(|pr| match pr {
        Prim::Text { text, .. } => Some(text),
        _ => None,
    });
    assert_eq!(text.as_deref(), Some("12"));
}

/// The published prims sample is what the code makes.
#[test]
fn prims_sample_is_current() {
    let d = every_kind();
    let entries: Vec<serde_json::Value> = d
        .objects
        .iter()
        .map(|o| {
            serde_json::json!({
                "object": o,
                "t_us": T,
                "prims": outline(o, &d, T),
            })
        })
        .collect();
    let text = serde_json::to_string_pretty(&entries).unwrap() + "\n";
    let path = format!("{}/tests/samples/prims.json", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("SHOWOFF_BLESS").is_some() {
        std::fs::write(&path, &text).unwrap();
    }
    let on_disk = std::fs::read_to_string(&path).expect("run with SHOWOFF_BLESS=1 once");
    let a: serde_json::Value = serde_json::from_str(&on_disk).unwrap();
    let b: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(a, b, "prims.json is stale: SHOWOFF_BLESS=1");
    // And every prim reads back.
    for e in a.as_array().unwrap() {
        let prims: Vec<Prim> = serde_json::from_value(e["prims"].clone()).unwrap();
        assert!(!prims.is_empty());
        let _: Object = serde_json::from_value(e["object"].clone()).unwrap();
    }
}
