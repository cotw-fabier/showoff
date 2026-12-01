//! Property tests: history invariants, numbering, JSON round trips.

#![allow(clippy::unwrap_used)] // helpers outside #[test] functions

use proptest::prelude::*;
use showoff_annot::*;

const W: u32 = 640;
const H: u32 = 480;

fn point() -> impl Strategy<Value = Point> {
    (-50.0..700.0f64, -50.0..530.0f64).prop_map(|(x, y)| Point::new(x, y))
}

fn rect() -> impl Strategy<Value = Rect> {
    (point(), 0.0..300.0f64, 0.0..300.0f64).prop_map(|(p, w, h)| Rect::new(p.x, p.y, w, h))
}

fn color() -> impl Strategy<Value = Color> {
    any::<[u8; 4]>().prop_map(|c| Color::rgba(c[0], c[1], c[2], c[3]))
}

fn stroke() -> impl Strategy<Value = Stroke> {
    (color(), 0.0..40.0f64).prop_map(|(color, width)| Stroke { color, width })
}

fn shape() -> impl Strategy<Value = Shape> {
    let unit = || 0.0..=1.0f64;
    prop_oneof![
        (point(), point(), stroke(), 0..3u8, 0..3u8, unit()).prop_map(
            |(from, to, stroke, head, tail, opacity)| {
                let heads = [ArrowHead::None, ArrowHead::Triangle, ArrowHead::Open];
                Arrow {
                    from,
                    to,
                    stroke,
                    head: heads[head as usize],
                    tail: heads[tail as usize],
                    opacity,
                }
                .into()
            }
        ),
        (point(), point(), stroke(), unit()).prop_map(|(from, to, stroke, opacity)| Line {
            from,
            to,
            stroke,
            opacity
        }
        .into()),
        (
            rect(),
            stroke(),
            proptest::option::of(color()),
            0.0..50.0f64,
            unit()
        )
            .prop_map(|(rect, stroke, fill, corner_radius, opacity)| Rectangle {
                rect,
                stroke,
                fill,
                corner_radius,
                opacity
            }
            .into()),
        (rect(), stroke(), proptest::option::of(color()), unit()).prop_map(
            |(rect, stroke, fill, opacity)| Ellipse {
                rect,
                stroke,
                fill,
                opacity
            }
            .into()
        ),
        (proptest::collection::vec(point(), 0..40), stroke(), unit()).prop_map(
            |(points, stroke, opacity)| Freehand {
                points,
                stroke,
                opacity
            }
            .into()
        ),
        (
            point(),
            ".{0,24}",
            proptest::option::of(0.0..400.0f64),
            1.0..120.0f64,
            color(),
            proptest::option::of(color()),
            unit()
        )
            .prop_map(
                |(origin, text, width, font_size, color, background, opacity)| Text {
                    origin,
                    text,
                    width,
                    font_size,
                    color,
                    background,
                    opacity
                }
                .into()
            ),
        (
            rect(),
            point(),
            ".{0,24}",
            1.0..60.0f64,
            color(),
            color(),
            stroke(),
            0.0..30.0f64,
            unit()
        )
            .prop_map(
                |(rect, tip, text, font_size, color, fill, stroke, corner_radius, opacity)| {
                    Callout {
                        rect,
                        tip,
                        text,
                        font_size,
                        color,
                        fill,
                        stroke,
                        corner_radius,
                        opacity,
                    }
                    .into()
                }
            ),
        (point(), 0.0..80.0f64, color(), color(), unit()).prop_map(
            |(center, radius, fill, color, opacity)| Step {
                center,
                radius,
                fill,
                color,
                opacity
            }
            .into()
        ),
        (rect(), color(), unit()).prop_map(|(rect, color, opacity)| Highlight {
            rect,
            color,
            opacity
        }
        .into()),
        (rect(), any::<bool>(), 0.0..40.0f64, unit()).prop_map(|(rect, e, corner_radius, dim)| {
            Spotlight {
                rect,
                shape: if e {
                    RegionShape::Ellipse
                } else {
                    RegionShape::Rectangle
                },
                corner_radius,
                dim,
            }
            .into()
        }),
        (rect(), 0.0..60.0f64, 0.0..30.0f64).prop_map(|(rect, radius, feather)| Blur {
            rect,
            radius,
            feather
        }
        .into()),
        (rect(), 0.0..60.0f64).prop_map(|(rect, cell_size)| Pixelate { rect, cell_size }.into()),
        laser(),
    ]
}

fn laser() -> impl Strategy<Value = Shape> {
    (
        proptest::collection::vec((point(), 0i64..40_000), 0..40),
        color(),
        0.0..40.0f64,
        0u32..1500,
    )
        .prop_map(|(pts, color, width, trail_ms)| {
            let mut t = 0;
            let points = pts
                .into_iter()
                .map(|(p, dt)| {
                    t += dt;
                    LaserPoint::new(p.x, p.y, t)
                })
                .collect();
            Laser {
                points,
                color,
                width,
                trail_ms,
            }
            .into()
        })
}

/// A step of a random editing session. Ids and indices are picked relative
/// to the document at the time (`pick` modulo the object count), so most
/// commands are valid; some are deliberately not.
#[derive(Debug, Clone)]
enum Op {
    Add(Shape, Option<u8>),
    Update(u8, Shape),
    Move(u8, f64, f64, Option<u64>),
    Remove(u8),
    Reorder(u8, u8),
    SetCrop(Option<Rect>),
    Clear,
    BadId,
    Undo,
    Redo,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => (shape(), proptest::option::of(any::<u8>())).prop_map(|(s, i)| Op::Add(s, i)),
        2 => (any::<u8>(), shape()).prop_map(|(i, s)| Op::Update(i, s)),
        3 => (any::<u8>(), -20.0..20.0f64, -20.0..20.0f64, proptest::option::of(0..3u64)).prop_map(|(i, dx, dy, g)| Op::Move(i, dx, dy, g)),
        2 => any::<u8>().prop_map(Op::Remove),
        2 => (any::<u8>(), any::<u8>()).prop_map(|(i, j)| Op::Reorder(i, j)),
        1 => proptest::option::of(rect()).prop_map(Op::SetCrop),
        1 => Just(Op::Clear),
        1 => Just(Op::BadId),
        3 => Just(Op::Undo),
        2 => Just(Op::Redo),
    ]
}

fn command(doc: &Document, op: &Op) -> Option<(Command, Option<u64>)> {
    let n = doc.objects.len();
    let id = |pick: u8| {
        doc.objects
            .get(pick as usize % n.max(1))
            .map(|o| o.id)
            .unwrap_or(ObjectId(0))
    };
    Some(match op {
        Op::Add(s, i) => (
            Command::Add {
                shape: s.clone(),
                index: i.map(|i| i as usize % (n + 1)),
            },
            None,
        ),
        Op::Update(i, s) => (
            Command::Update {
                id: id(*i),
                shape: s.clone(),
            },
            None,
        ),
        Op::Move(i, dx, dy, g) => (
            Command::Move {
                id: id(*i),
                dx: *dx,
                dy: *dy,
            },
            *g,
        ),
        Op::Remove(i) => (Command::Remove { id: id(*i) }, None),
        Op::Reorder(i, j) => (
            Command::Reorder {
                id: id(*i),
                index: *j as usize % n.max(1),
            },
            None,
        ),
        Op::SetCrop(c) => (Command::SetCrop { crop: *c }, None),
        Op::Clear => (Command::Clear, None),
        Op::BadId => (
            Command::Remove {
                id: ObjectId(u64::MAX),
            },
            None,
        ),
        Op::Undo | Op::Redo => return None,
    })
}

/// What undo and redo promise to restore: everything but the id counter.
fn content(d: &Document) -> (Option<Rect>, Vec<Object>) {
    (d.crop, d.objects.clone())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 256, ..ProptestConfig::default() })]

    #[test]
    fn history_invariants(ops in proptest::collection::vec(op(), 0..60)) {
        let start = Document::new(W, H, 2.0);
        let mut h = History::new(start.clone());
        // A model of the undo stack: the content after each step.
        let mut past: Vec<(Option<Rect>, Vec<Object>)> = vec![];
        let mut future: Vec<(Option<Rect>, Vec<Object>)> = vec![];
        let mut last_gesture: Option<u64> = None;
        let mut max_next_id = h.document().next_id;
        for op in &ops {
            let before = content(h.document());
            match op {
                Op::Undo => {
                    let did = h.undo();
                    prop_assert_eq!(did, !past.is_empty());
                    if let Some(want) = past.pop() {
                        prop_assert_eq!(&content(h.document()), &want, "undo restores the state before the step");
                        future.push(before);
                        last_gesture = None;
                    }
                }
                Op::Redo => {
                    let did = h.redo();
                    prop_assert_eq!(did, !future.is_empty());
                    if let Some(want) = future.pop() {
                        prop_assert_eq!(&content(h.document()), &want, "redo restores the state that was undone");
                        past.push(before);
                        last_gesture = None;
                    }
                }
                _ => {
                    let Some((cmd, gesture)) = command(h.document(), op) else { continue };
                    match h.apply_in_gesture(&cmd, gesture) {
                        Err(_) => prop_assert_eq!(&content(h.document()), &before, "a refused command changes nothing"),
                        Ok(_) if content(h.document()) == before => {}
                        Ok(_) => {
                            let joins = gesture.is_some() && gesture == last_gesture && future.is_empty();
                            if !joins {
                                past.push(before);
                            }
                            future.clear();
                            last_gesture = gesture;
                        }
                    }
                }
            }
            prop_assert_eq!(h.undo_len(), past.len());
            prop_assert_eq!(h.redo_len(), future.len());
            prop_assert_eq!(h.can_undo(), !past.is_empty());
            // The document is always consistent, ids never go backwards.
            prop_assert!(h.document().check().is_ok(), "{:?}", h.document().check());
            prop_assert!(h.document().next_id >= max_next_id);
            max_next_id = h.document().next_id;
            // Step numbers are 1..=n in paint order.
            let numbers: Vec<u32> = h.document().step_numbers().iter().map(|s| s.1).collect();
            let steps = h.document().objects.iter().filter(|o| matches!(o.shape, Shape::Step(_))).count();
            prop_assert_eq!(numbers, (1..=steps as u32).collect::<Vec<_>>());
        }
        // Undoing everything returns to the start; redoing everything returns to the end.
        let end = content(h.document());
        let mut undone = 0;
        while h.undo() { undone += 1; }
        prop_assert_eq!(content(h.document()), content(&start));
        for _ in 0..undone { prop_assert!(h.redo()); }
        prop_assert_eq!(content(h.document()), end);
    }

    #[test]
    fn documents_round_trip_through_json(shapes in proptest::collection::vec(shape(), 0..20), crop in proptest::option::of(rect())) {
        let mut d = Document::new(W, H, 1.5);
        for s in shapes {
            d.apply(&Command::Add { shape: s, index: None }).unwrap();
        }
        let _ = d.apply(&Command::SetCrop { crop });
        let json = d.to_json();
        let back = Document::from_json(&json).unwrap();
        prop_assert_eq!(&back, &d);
        prop_assert_eq!(back.to_json(), json);
    }

    #[test]
    fn commands_round_trip_through_json(s in shape(), id in any::<u64>(), index in any::<usize>(), crop in proptest::option::of(rect())) {
        for c in [
            Command::Add { shape: s.clone(), index: Some(index) },
            Command::Add { shape: s.clone(), index: None },
            Command::Update { id: ObjectId(id), shape: s.clone() },
            Command::Reorder { id: ObjectId(id), index },
            Command::SetCrop { crop },
        ] {
            let json = serde_json::to_string(&c).unwrap();
            prop_assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), c);
        }
    }

    #[test]
    fn lowering_never_panics_and_keeps_order(shapes in proptest::collection::vec(shape(), 0..20)) {
        let mut d = Document::new(W, H, 2.0);
        for s in shapes {
            d.apply(&Command::Add { shape: s, index: None }).unwrap();
        }
        let scene = lower(&d);
        let order: Vec<usize> = scene.drawings.iter().map(|x| d.index_of(x.object).unwrap()).collect();
        prop_assert!(order.windows(2).all(|w| w[0] < w[1]));
        for dr in &scene.drawings {
            for l in &dr.layers {
                if let showoff_annot::lower::Layer::Polygon { points, .. } = l {
                    prop_assert!(points.len() >= 3 && points.iter().all(|p| p.is_finite()));
                }
            }
        }
        let image = d.base.rect();
        for r in &scene.regions {
            prop_assert!(r.rect.intersect(image) == Some(r.rect));
        }
    }

    #[test]
    fn hits_lie_inside_inflated_bounds(s in shape(), p in point(), tol in 0.0..10.0f64) {
        if s.hit(p, tol) {
            // The arrow head and the callout tail reach a little past the
            // plain bounds; one stroke width of slack covers both.
            prop_assert!(s.bounds().inflate(tol + 45.0).contains(p), "{:?} hit at {:?} outside {:?}", s.kind(), p, s.bounds());
        }
    }

    /// A laser at any time draws finite polygons inside its bounds, with
    /// at most `LASER_BANDS` bands, alphas rising towards the dot; and the
    /// display list of every object of a random document has exactly the
    /// lowering's polygons.
    #[test]
    fn laser_frames_and_outlines_agree_with_the_lowering(
        shapes in proptest::collection::vec(shape(), 0..12),
        t in -100_000i64..2_000_000,
    ) {
        let mut d = Document::new(W, H, 2.0);
        for s in shapes {
            d.apply(&Command::Add { shape: s, index: None }).unwrap();
        }
        for o in &d.objects {
            if let Shape::Laser(l) = &o.shape {
                let f = l.frame(t);
                prop_assert!(f.bands.len() <= LASER_BANDS);
                let b = o.shape.bounds().inflate(1e-6);
                for (poly, alpha) in &f.bands {
                    prop_assert!(poly.len() >= 3);
                    prop_assert!(*alpha > 0.0 && *alpha <= 1.0);
                    prop_assert!(poly.iter().all(|p| p.is_finite() && b.contains(*p)), "{:?} outside {:?}", poly, b);
                }
                prop_assert!(f.bands.windows(2).all(|w| w[0].1 < w[1].1));
                prop_assert_eq!(f.head.is_some(), !l.points.is_empty() && t >= l.points[0].t_us);
            }
        }
        let scene = lower_at(&d, t);
        for o in &d.objects {
            let polys: Vec<Vec<[f64; 2]>> = outline(o, &d, t).into_iter().filter_map(|p| match p {
                Prim::Polygon { points, blend: showoff_annot::display::PrimBlend::Normal, .. } => Some(points),
                _ => None,
            }).collect();
            let lowered: Vec<Vec<[f64; 2]>> = scene.drawings.iter().filter(|dr| dr.object == o.id)
                .flat_map(|dr| dr.layers.iter().filter_map(|l| match l {
                    showoff_annot::lower::Layer::Polygon { points, .. } => Some(points.iter().map(|p| [p.x, p.y]).collect()),
                    _ => None,
                }).collect::<Vec<_>>())
                .collect();
            prop_assert_eq!(polys, lowered, "{}", o.shape.kind());
        }
    }
}
