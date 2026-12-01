//! Video timing on objects: JSON shape, stills unaffected, evaluation.

use showoff_annot::*;

#[test]
fn still_json_has_no_timing_fields() {
    let mut d = Document::new(100, 100, 1.0);
    d.apply(&Command::Add {
        shape: Step::new(Point::new(10.0, 10.0)).into(),
        index: None,
    })
    .unwrap();
    let json = d.to_json();
    assert!(!json.contains("in_us") && !json.contains("out_us") && !json.contains("keys"));
    let back = Document::from_json(&json).unwrap();
    assert_eq!(back, d);
    assert!(!back.objects[0].is_timed());
}

#[test]
fn timing_round_trips_and_evaluates() {
    let json = r##"{"version":1,"base":{"width_px":100,"height_px":100,"scale":1},
      "objects":[{"id":1,"kind":"step","center":{"x":5,"y":5},"in_us":100,"out_us":900,
        "keys":{"opacity":[{"t_us":100,"value":0},{"t_us":300,"value":1,"ease":"linear"}],
                "x":[{"t_us":0,"value":0,"ease":"linear"},{"t_us":1000,"value":100}]}}],
      "next_id":2}"##;
    let d = Document::from_json(json).unwrap();
    let o = &d.objects[0];
    assert!(!o.visible_at(99) && o.visible_at(100) && o.visible_at(899) && !o.visible_at(900));
    let t = o.transform_at(500);
    assert!((t.dx - 50.0).abs() < 1e-9);
    assert_eq!(t.opacity, 1.0);
    // ease_in_out at the midpoint is one half.
    assert!((o.transform_at(200).opacity - 0.5).abs() < 1e-9);
    assert_eq!(Document::from_json(&d.to_json()).unwrap(), d);
}

#[test]
fn update_keeps_timing() {
    let json = r#"{"version":1,"base":{"width_px":100,"height_px":100,"scale":1},
      "objects":[{"id":1,"kind":"step","center":{"x":5,"y":5},"in_us":100}],"next_id":2}"#;
    let mut d = Document::from_json(json).unwrap();
    d.apply(&Command::Update {
        id: ObjectId(1),
        shape: Step::new(Point::new(50.0, 50.0)).into(),
    })
    .unwrap();
    d.apply(&Command::Move {
        id: ObjectId(1),
        dx: 1.0,
        dy: 1.0,
    })
    .unwrap();
    assert_eq!(d.objects[0].in_us, Some(100));
}

#[test]
fn bad_timing_is_refused() {
    for objects in [
        r#"[{"id":1,"kind":"step","center":{"x":5,"y":5},"in_us":100,"out_us":100}]"#,
        r#"[{"id":1,"kind":"step","center":{"x":5,"y":5},"keys":{"size":[]}}]"#,
        r#"[{"id":1,"kind":"step","center":{"x":5,"y":5},"keys":{"x":[{"t_us":5,"value":1},{"t_us":1,"value":2}]}}]"#,
    ] {
        let json = format!(
            r#"{{"version":1,"base":{{"width_px":100,"height_px":100,"scale":1}},"objects":{objects},"next_id":2}}"#
        );
        assert!(Document::from_json(&json).is_err(), "{objects}");
    }
}
