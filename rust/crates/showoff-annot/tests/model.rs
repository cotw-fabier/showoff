//! Unit tests of the document, commands, hit testing and JSON.

#![allow(clippy::unwrap_used)] // helpers outside #[test] functions

use showoff_annot::*;

fn doc() -> Document {
    Document::new(800, 600, 2.0)
}

fn add(h: &mut History, s: impl Into<Shape>) -> ObjectId {
    h.apply(&Command::Add {
        shape: s.into(),
        index: None,
    })
    .unwrap()
    .unwrap()
}

/// One object of every kind, with non-default styles where there are any.
fn one_of_each() -> Vec<Shape> {
    let p = Point::new;
    vec![
        Arrow {
            head: ArrowHead::Open,
            ..Arrow::new(p(10.0, 10.0), p(200.0, 80.0))
        }
        .into(),
        Line::new(p(20.0, 300.0), p(220.0, 320.0)).into(),
        Rectangle {
            fill: Some(Color::rgba(0, 0, 255, 64)),
            corner_radius: 8.0,
            ..Rectangle::new(Rect::new(300.0, 40.0, 120.0, 80.0))
        }
        .into(),
        Ellipse::new(Rect::new(450.0, 40.0, 120.0, 80.0)).into(),
        Freehand::new(vec![
            p(30.0, 400.0),
            p(60.0, 380.0),
            p(90.0, 420.0),
            p(120.0, 390.0),
        ])
        .into(),
        Text {
            background: Some(Color::BLACK),
            ..Text::new(p(300.0, 200.0), "Line one\nLine two")
        }
        .into(),
        Callout::new(
            Rect::new(500.0, 300.0, 200.0, 80.0),
            p(450.0, 450.0),
            "Look here",
        )
        .into(),
        Step::new(p(700.0, 60.0)).into(),
        Highlight::new(Rect::new(300.0, 500.0, 200.0, 30.0)).into(),
        Spotlight {
            shape: RegionShape::Ellipse,
            ..Spotlight::new(Rect::new(100.0, 100.0, 300.0, 200.0))
        }
        .into(),
        Blur::new(Rect::new(600.0, 500.0, 120.0, 40.0)).into(),
        Pixelate::new(Rect::new(600.0, 550.0, 120.0, 40.0)).into(),
    ]
}

#[test]
fn every_kind_round_trips_through_json() {
    let mut h = History::new(doc());
    for s in one_of_each() {
        add(&mut h, s);
    }
    h.apply(&Command::SetCrop {
        crop: Some(Rect::new(10.2, 10.7, 500.0, 400.0)),
    })
    .unwrap();
    let json = h.document().to_json();
    let back = Document::from_json(&json).unwrap();
    assert_eq!(&back, h.document());
    // Stable: writing what was read gives the same bytes.
    assert_eq!(back.to_json(), json);
    let kinds: Vec<&str> = back.objects.iter().map(|o| o.shape.kind()).collect();
    assert_eq!(
        kinds,
        [
            "arrow",
            "line",
            "rectangle",
            "ellipse",
            "freehand",
            "text",
            "callout",
            "step",
            "highlight",
            "spotlight",
            "blur",
            "pixelate"
        ]
    );
}

#[test]
fn the_wire_form_is_flat_snake_case_tagged_on_kind() {
    let mut d = doc();
    d.apply(&Command::Add {
        shape: Arrow::new(Point::new(1.0, 2.0), Point::new(3.0, 4.0)).into(),
        index: None,
    })
    .unwrap();
    d.apply(&Command::Add {
        shape: Spotlight::new(Rect::new(0.0, 0.0, 10.0, 10.0)).into(),
        index: None,
    })
    .unwrap();
    let v: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "version": 1,
            "base": {"width_px": 800, "height_px": 600, "scale": 2.0},
            "crop": null,
            "objects": [
                {"id": 1, "kind": "arrow", "from": {"x": 1.0, "y": 2.0}, "to": {"x": 3.0, "y": 4.0},
                 "stroke": {"color": "#ff3b30ff", "width": 6.0}, "head": "triangle", "opacity": 1.0},
                {"id": 2, "kind": "spotlight", "rect": {"x": 0.0, "y": 0.0, "w": 10.0, "h": 10.0},
                 "shape": "rectangle", "corner_radius": 0.0, "dim": 0.6},
            ],
            "next_id": 3,
        })
    );
}

#[test]
fn input_may_omit_style_and_carry_unknown_keys() {
    let cmd: Command = serde_json::from_str(r##"{"kind":"add","shape":{"kind":"rectangle","rect":{"x":1,"y":2,"w":3,"h":4},"stroke":{"color":"#00ff00"},"in_ms":0,"keyframes":[]}}"##).unwrap();
    let Command::Add {
        shape: Shape::Rectangle(r),
        index: None,
    } = &cmd
    else {
        panic!("{cmd:?}")
    };
    assert_eq!(
        r.stroke,
        Stroke {
            color: Color::rgb(0, 255, 0),
            width: 6.0
        }
    );
    assert_eq!((r.fill, r.corner_radius, r.opacity), (None, 0.0, 1.0));
}

#[test]
fn commands_round_trip_through_json() {
    let cmds = vec![
        Command::Add {
            shape: Step::new(Point::new(5.0, 5.0)).into(),
            index: Some(0),
        },
        Command::Update {
            id: ObjectId(1),
            shape: Blur::new(Rect::new(0.0, 0.0, 5.0, 5.0)).into(),
        },
        Command::Move {
            id: ObjectId(1),
            dx: 1.5,
            dy: -2.0,
        },
        Command::Remove { id: ObjectId(1) },
        Command::Reorder {
            id: ObjectId(1),
            index: 0,
        },
        Command::SetCrop { crop: None },
        Command::SetCrop {
            crop: Some(Rect::new(0.0, 0.0, 5.0, 5.0)),
        },
        Command::Clear,
    ];
    for c in cmds {
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Command>(&json).unwrap(), c, "{json}");
    }
    assert_eq!(
        serde_json::to_string(&Command::Clear).unwrap(),
        r#"{"kind":"clear"}"#
    );
    assert_eq!(
        serde_json::to_string(&Command::Remove { id: ObjectId(7) }).unwrap(),
        r#"{"kind":"remove","id":7}"#
    );
    assert_eq!(
        serde_json::to_string(&CommandError::UnknownObject { id: ObjectId(7) }).unwrap(),
        r#"{"code":"unknown_object","id":7}"#
    );
}

#[test]
fn step_numbers_follow_order_and_are_never_stored() {
    let mut h = History::new(doc());
    let a = add(&mut h, Step::new(Point::new(10.0, 10.0)));
    let line = add(
        &mut h,
        Line::new(Point::new(0.0, 0.0), Point::new(9.0, 9.0)),
    );
    let b = add(&mut h, Step::new(Point::new(20.0, 10.0)));
    let c = add(&mut h, Step::new(Point::new(30.0, 10.0)));
    assert_eq!(h.document().step_numbers(), vec![(a, 1), (b, 2), (c, 3)]);
    assert_eq!(h.document().step_number(line), None);
    assert!(!h.document().to_json().contains("number"));

    h.apply(&Command::Remove { id: a }).unwrap();
    assert_eq!(h.document().step_numbers(), vec![(b, 1), (c, 2)]);
    h.undo();
    assert_eq!(h.document().step_numbers(), vec![(a, 1), (b, 2), (c, 3)]);
    h.apply(&Command::Reorder { id: c, index: 0 }).unwrap();
    assert_eq!(h.document().step_numbers(), vec![(c, 1), (a, 2), (b, 3)]);
    h.apply(&Command::Add {
        shape: Step::new(Point::new(0.0, 0.0)).into(),
        index: Some(1),
    })
    .unwrap();
    assert_eq!(
        h.document()
            .step_numbers()
            .iter()
            .map(|x| x.1)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
}

#[test]
fn refused_commands_change_nothing() {
    let mut h = History::new(doc());
    let id = add(
        &mut h,
        Line::new(Point::new(0.0, 0.0), Point::new(9.0, 9.0)),
    );
    h.undo();
    let before = h.document().clone();
    let bad = [
        Command::Remove { id: ObjectId(99) },
        Command::Update {
            id,
            shape: Step::new(Point::new(0.0, 0.0)).into(),
        },
        Command::Reorder {
            id: ObjectId(99),
            index: 0,
        },
        Command::Add {
            shape: Line::new(Point::new(f64::NAN, 0.0), Point::new(1.0, 1.0)).into(),
            index: None,
        },
        Command::Add {
            shape: Step::new(Point::new(0.0, 0.0)).into(),
            index: Some(5),
        },
        Command::Add {
            shape: Highlight {
                opacity: 1.5,
                ..Highlight::new(Rect::new(0.0, 0.0, 1.0, 1.0))
            }
            .into(),
            index: None,
        },
        Command::SetCrop {
            crop: Some(Rect::new(900.0, 0.0, 10.0, 10.0)),
        },
    ];
    for c in bad {
        assert!(h.apply(&c).is_err(), "{c:?}");
        assert_eq!(h.document(), &before);
        assert!(h.can_redo(), "a refused command must keep the redo stack");
    }
}

#[test]
fn crop_is_rounded_and_clipped() {
    let mut h = History::new(doc());
    h.apply(&Command::SetCrop {
        crop: Some(Rect::new(-20.4, 10.6, 100.0, 1000.0)),
    })
    .unwrap();
    assert_eq!(h.document().crop, Some(Rect::new(0.0, 11.0, 80.0, 589.0)));
    assert_eq!(h.document().output_size_px(), (80, 589));
    h.apply(&Command::SetCrop { crop: None }).unwrap();
    assert_eq!(h.document().output_size_px(), (800, 600));
    // Clear removes objects, not the crop.
    h.apply(&Command::SetCrop {
        crop: Some(Rect::new(0.0, 0.0, 10.0, 10.0)),
    })
    .unwrap();
    add(&mut h, Step::new(Point::new(1.0, 1.0)));
    h.apply(&Command::Clear).unwrap();
    assert!(h.document().objects.is_empty());
    assert!(h.document().crop.is_some());
}

#[test]
fn a_gesture_is_one_undo_step() {
    let mut h = History::new(doc());
    let id = add(&mut h, Step::new(Point::new(10.0, 10.0)));
    for _ in 0..30 {
        h.apply_in_gesture(
            &Command::Move {
                id,
                dx: 1.0,
                dy: 0.0,
            },
            Some(1),
        )
        .unwrap();
    }
    assert_eq!(h.undo_len(), 2);
    // The same number after end_gesture, or another number, starts a new step.
    h.end_gesture();
    h.apply_in_gesture(
        &Command::Move {
            id,
            dx: 1.0,
            dy: 0.0,
        },
        Some(1),
    )
    .unwrap();
    h.apply_in_gesture(
        &Command::Move {
            id,
            dx: 1.0,
            dy: 0.0,
        },
        Some(2),
    )
    .unwrap();
    assert_eq!(h.undo_len(), 4);
    h.undo();
    h.undo();
    h.undo();
    let Shape::Step(s) = &h.document().object(id).unwrap().shape else {
        panic!()
    };
    assert_eq!(s.center, Point::new(10.0, 10.0));
    // A no-op adds no step and keeps redo.
    h.apply(&Command::Move {
        id,
        dx: 0.0,
        dy: 0.0,
    })
    .unwrap();
    assert_eq!((h.undo_len(), h.redo_len()), (1, 3));
}

#[test]
fn ids_are_not_reused_after_undo() {
    let mut h = History::new(doc());
    let a = add(&mut h, Step::new(Point::new(10.0, 10.0)));
    h.undo();
    let b = add(&mut h, Step::new(Point::new(10.0, 10.0)));
    assert_ne!(a, b);
}

#[test]
fn undo_limit_drops_the_oldest_steps() {
    let mut h = History::new(doc()).with_limit(3);
    for i in 0..10 {
        add(&mut h, Step::new(Point::new(f64::from(i), 0.0)));
    }
    assert_eq!(h.undo_len(), 3);
    while h.undo() {}
    assert_eq!(h.document().objects.len(), 7);
}

#[test]
fn hit_testing_picks_the_frontmost_and_respects_shape() {
    let mut h = History::new(doc());
    let p = Point::new;
    let outline = add(
        &mut h,
        Rectangle::new(Rect::new(100.0, 100.0, 200.0, 100.0)),
    );
    let filled = add(
        &mut h,
        Rectangle {
            fill: Some(Color::BLUE),
            ..Rectangle::new(Rect::new(400.0, 100.0, 200.0, 100.0))
        },
    );
    let line = add(&mut h, Line::new(p(100.0, 400.0), p(300.0, 400.0)));
    let ring = add(&mut h, Ellipse::new(Rect::new(400.0, 300.0, 200.0, 100.0)));
    let d = h.document();
    // An unfilled rectangle is hit on its edge, not in its middle.
    assert_eq!(d.object_at(p(100.0, 150.0), 2.0), Some(outline));
    assert_eq!(d.object_at(p(200.0, 150.0), 2.0), None);
    assert_eq!(d.object_at(p(500.0, 150.0), 2.0), Some(filled));
    // Tolerance widens a thin line.
    assert_eq!(d.object_at(p(200.0, 408.0), 2.0), None);
    assert_eq!(d.object_at(p(200.0, 408.0), 6.0), Some(line));
    assert_eq!(d.object_at(p(500.0, 300.0), 2.0), Some(ring));
    assert_eq!(d.object_at(p(500.0, 350.0), 2.0), None);
    // Frontmost wins; objects_at lists all.
    let over = add(&mut h, Highlight::new(Rect::new(90.0, 90.0, 600.0, 400.0)));
    let d = h.document();
    assert_eq!(d.object_at(p(500.0, 150.0), 0.0), Some(over));
    assert_eq!(d.objects_at(p(500.0, 150.0), 0.0), vec![over, filled]);
}

#[test]
fn every_kind_is_hit_at_a_point_it_paints_and_inside_its_bounds() {
    let p = Point::new;
    let on: Vec<Point> = vec![
        p(105.0, 45.0),  // arrow shaft
        p(120.0, 310.0), // line
        p(360.0, 80.0),  // filled rectangle
        p(450.0, 80.0),  // ellipse edge
        p(60.0, 380.0),  // freehand vertex
        p(320.0, 220.0), // text
        p(600.0, 340.0), // callout box
        p(700.0, 60.0),  // step
        p(400.0, 515.0), // highlight
        p(250.0, 200.0), // spotlight
        p(660.0, 520.0), // blur
        p(660.0, 570.0), // pixelate
    ];
    for (shape, at) in one_of_each().into_iter().zip(on) {
        assert!(shape.hit(at, 1.0), "{} not hit at {at:?}", shape.kind());
        assert!(
            shape.bounds().contains(at),
            "{} bounds miss {at:?}",
            shape.kind()
        );
        assert!(!shape.hit(p(-500.0, -500.0), 1.0), "{}", shape.kind());
        let mut moved = shape.clone();
        moved.translate(7.0, -3.0);
        assert!(
            moved.hit(at.offset(7.0, -3.0), 1.0),
            "{} after a move",
            shape.kind()
        );
        assert_eq!(
            moved.bounds(),
            shape.bounds().translate(7.0, -3.0),
            "{}",
            shape.kind()
        );
    }
}

#[test]
fn a_bad_document_is_refused() {
    assert!(matches!(
        Document::from_json("{"),
        Err(DocumentError::Json(_))
    ));
    let newer = r#"{"version":99,"base":{"width_px":1,"height_px":1,"scale":1.0}}"#;
    assert!(matches!(
        Document::from_json(newer),
        Err(DocumentError::Version(99))
    ));
    let twice = r#"{"version":1,"base":{"width_px":9,"height_px":9,"scale":1.0},"next_id":5,"objects":[
        {"id":1,"kind":"step","center":{"x":1,"y":1}},{"id":1,"kind":"step","center":{"x":2,"y":2}}]}"#;
    assert!(matches!(
        Document::from_json(twice),
        Err(DocumentError::Invalid(_))
    ));
    let crop = r#"{"version":1,"base":{"width_px":9,"height_px":9,"scale":1.0},"crop":{"x":0,"y":0,"w":50,"h":5}}"#;
    assert!(matches!(
        Document::from_json(crop),
        Err(DocumentError::Invalid(_))
    ));
    let minimal = r#"{"version":1,"base":{"width_px":9,"height_px":9,"scale":1.0}}"#;
    assert_eq!(
        Document::from_json(minimal).unwrap(),
        Document::new(9, 9, 1.0)
    );
}

#[test]
fn fields_added_for_the_editor_are_optional_and_left_out_at_their_defaults() {
    // Objects written before the fields existed.
    let old = [
        r##"{"kind":"arrow","from":{"x":0,"y":0},"to":{"x":50,"y":0},"head":"open"}"##,
        r##"{"kind":"text","origin":{"x":1,"y":2},"text":"hi","font_size":20}"##,
        r##"{"kind":"blur","rect":{"x":0,"y":0,"w":10,"h":10},"radius":4}"##,
    ];
    let shapes: Vec<Shape> = old
        .iter()
        .map(|j| serde_json::from_str(j).unwrap())
        .collect();
    let Shape::Arrow(arrow) = &shapes[0] else {
        unreachable!()
    };
    assert_eq!((arrow.tail, arrow.head), (ArrowHead::None, ArrowHead::Open));
    let Shape::Text(text) = &shapes[1] else {
        unreachable!()
    };
    assert_eq!(text.width, None);
    let Shape::Blur(blur) = &shapes[2] else {
        unreachable!()
    };
    assert_eq!(blur.feather, 0.0);
    // At their defaults they are not written, so the JSON an older reader
    // sees is what it always was.
    for (shape, absent) in shapes.iter().zip(["tail", "width", "feather"]) {
        let json = serde_json::to_value(shape).unwrap();
        assert!(json.get(absent).is_none(), "{json}");
    }
    // Set, they are written and read back.
    let set: Vec<Shape> = vec![
        Arrow {
            tail: ArrowHead::Triangle,
            ..arrow.clone()
        }
        .into(),
        Text {
            width: Some(120.0),
            ..text.clone()
        }
        .into(),
        Blur {
            feather: 6.0,
            ..blur.clone()
        }
        .into(),
    ];
    for (shape, (key, value)) in set.iter().zip([
        ("tail", serde_json::json!("triangle")),
        ("width", serde_json::json!(120.0)),
        ("feather", serde_json::json!(6.0)),
    ]) {
        let json = serde_json::to_value(shape).unwrap();
        assert_eq!(json[key], value);
        assert_eq!(&serde_json::from_value::<Shape>(json).unwrap(), shape);
    }
    // Bad values are refused like any other.
    let mut h = History::new(doc());
    for bad in [
        Shape::from(Text {
            width: Some(-1.0),
            ..text.clone()
        }),
        Shape::from(Blur {
            feather: f64::NAN,
            ..blur.clone()
        }),
    ] {
        assert!(
            h.apply(&Command::Add {
                shape: bad,
                index: None
            })
            .is_err()
        );
    }
}

#[test]
fn a_double_headed_arrow_is_hit_at_both_heads() {
    let p = Point::new;
    let single = Shape::from(Arrow::new(p(100.0, 100.0), p(300.0, 100.0)));
    let double = Shape::from(Arrow {
        tail: ArrowHead::Triangle,
        ..Arrow::new(p(100.0, 100.0), p(300.0, 100.0))
    });
    // Beside the shaft, within a head's half-width of the line.
    let at_tail = p(110.0, 109.0);
    let at_head = p(290.0, 109.0);
    assert!(single.hit(at_head, 0.0) && !single.hit(at_tail, 0.0));
    assert!(double.hit(at_head, 0.0) && double.hit(at_tail, 0.0));
    assert!(!double.hit(p(200.0, 109.0), 0.0));
    assert_eq!(single.bounds(), double.bounds());
    // Lowering: one polygon for two triangles; the barbs of open heads are
    // separate layers of the same drawing.
    let mut h = History::new(doc());
    add(&mut h, double);
    add(
        &mut h,
        Arrow {
            head: ArrowHead::Open,
            tail: ArrowHead::Open,
            opacity: 0.5,
            ..Arrow::new(p(100.0, 200.0), p(300.0, 200.0))
        },
    );
    let scene = lower(h.document());
    assert_eq!(scene.drawings[0].layers.len(), 1);
    assert_eq!(scene.drawings[1].layers.len(), 3);
    assert_eq!(scene.drawings[1].opacity, 0.5);
}

#[test]
fn text_and_callouts_are_sized_by_the_measurer() {
    /// Every character is exactly one font size wide and tall.
    struct Square;
    impl TextMeasure for Square {
        fn measure(&self, text: &str, size: f64, _bold: bool, wrap: Option<f64>) -> TextExtent {
            let chars = text.chars().count() as f64;
            let per_line = wrap.map_or(chars, |w| (w / size).floor().max(1.0));
            let lines = (chars / per_line).ceil().max(1.0);
            TextExtent {
                width: chars.min(per_line) * size,
                height: lines * size,
                ascent: size * 0.8,
                lines: lines as u32,
            }
        }
    }
    let p = Point::new;
    let text = Shape::from(Text {
        font_size: 10.0,
        ..Text::new(p(5.0, 5.0), "abcdefgh")
    });
    assert_eq!(text.bounds_with(&Square), Rect::new(5.0, 5.0, 80.0, 10.0));
    let wrapped = Shape::from(Text {
        font_size: 10.0,
        width: Some(40.0),
        ..Text::new(p(5.0, 5.0), "abcdefgh")
    });
    assert_eq!(
        wrapped.bounds_with(&Square),
        Rect::new(5.0, 5.0, 40.0, 20.0)
    );
    assert!(wrapped.hit_with(p(20.0, 20.0), 0.0, &Square));
    assert!(!wrapped.hit_with(p(60.0, 10.0), 0.0, &Square));
    // A callout 60 wide with padding 5 wraps at 50: 12 characters need
    // three lines, 30 tall, 40 with the padding. The box was 20 tall.
    let callout = Callout {
        font_size: 10.0,
        ..Callout::new(
            Rect::new(100.0, 100.0, 60.0, 20.0),
            p(110.0, 105.0),
            "abcdefghijkl",
        )
    };
    let placed = callout.layout(&Square);
    assert_eq!(placed.bubble, Rect::new(100.0, 100.0, 60.0, 40.0));
    assert_eq!(placed.text, Some(Rect::new(105.0, 105.0, 50.0, 30.0)));
    let shape = Shape::from(callout.clone());
    assert_eq!(shape.bounds_with(&Square), placed.bubble);
    assert!(shape.hit_with(p(130.0, 135.0), 0.0, &Square));
    // The scene carries the grown bubble and the text box.
    let mut h = History::new(doc());
    let id = add(&mut h, callout.clone());
    let scene = lower_with(h.document(), &Square);
    let drawing = &scene.drawings[0];
    assert_eq!(drawing.object, id);
    let lower::Layer::Polygon { points, .. } = &drawing.layers[0] else {
        panic!("bubble first");
    };
    assert_eq!(Rect::bounding(points), Some(placed.bubble));
    let lower::Layer::Text(t) = &drawing.layers[1] else {
        panic!("then text");
    };
    assert_eq!(
        t.placement,
        lower::TextPlacement::Boxed(Rect::new(105.0, 105.0, 50.0, 30.0))
    );
    // Text that fits, or no text: the box as stored.
    for fits in ["abc", ""] {
        let c = Callout {
            text: fits.into(),
            ..callout.clone()
        };
        assert_eq!(c.layout(&Square).bubble, callout.rect);
    }
    // Documents report every object, back to front.
    add(&mut h, text);
    let all = h.document().bounds_with(&Square);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0], (id, placed.bubble));
    assert_eq!(
        h.document().objects_at_with(p(130.0, 135.0), 0.0, &Square),
        vec![id]
    );
}
