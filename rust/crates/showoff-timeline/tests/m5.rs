//! M5: show plans, the take builder, angle commands, and the phase A
//! samples.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use showoff_timeline::*;

const PLAN: &str = include_str!("samples/show_plan.json");
const PLAN_COMMANDS: &str = include_str!("samples/plan_commands.json");
const TAKE: &str = include_str!("samples/show_take.json");
const SHOW: &str = include_str!("samples/show.json");
const COMMANDS: &str = include_str!("samples/commands_m5.json");
const STORYBOARD: &str = include_str!("samples/storyboard.json");

fn plan() -> ShowPlan {
    ShowPlan::from_json(PLAN).unwrap()
}

fn take() -> ShowTake {
    serde_json::from_str(TAKE).unwrap()
}

fn show() -> VideoDocument {
    VideoDocument::from_json(SHOW).unwrap()
}

fn cmd(json: &str) -> VideoCommand {
    serde_json::from_str(json).unwrap()
}

/// (media, start, end, source_in, hold, scene) of the program's clips.
fn program(d: &VideoDocument) -> Vec<(String, i64, i64, i64, bool, String)> {
    d.program()
        .unwrap()
        .clips
        .iter()
        .map(|c| {
            (
                c.media.clone(),
                c.start_us,
                c.end_us(),
                c.source_in_us,
                c.hold,
                c.scene.clone().unwrap_or_default(),
            )
        })
        .collect()
}

fn p(
    m: &str,
    a: i64,
    b: i64,
    s: i64,
    hold: bool,
    scene: &str,
) -> (String, i64, i64, i64, bool, String) {
    (m.into(), a, b, s, hold, scene.into())
}

/// No gaps, no overlaps, from 0 to `len`.
fn covers(d: &VideoDocument, len: i64) {
    let clips = &d.program().unwrap().clips;
    assert_eq!(clips.first().unwrap().start_us, 0);
    for w in clips.windows(2) {
        assert_eq!(w[0].end_us(), w[1].start_us, "{w:?}");
    }
    assert_eq!(clips.last().unwrap().end_us(), len);
}

#[test]
fn plan_sample_parses_checks_and_round_trips() {
    let pl = plan();
    assert_eq!(ShowPlan::from_json(&pl.to_json()).unwrap(), pl);
    assert_eq!(pl.scenes.len(), 5);
    assert_eq!(pl.scene_for_key(4).unwrap().id, "scene-4");
    assert_eq!(pl.step("scene-1", -1).unwrap().id, "scene-1");
    assert_eq!(pl.step("scene-1", 1).unwrap().id, "scene-2");
    assert_eq!(pl.step("scene-5", 1).unwrap().id, "scene-5");
    assert_eq!(
        pl.scene("scene-2").unwrap().source.clip_range(),
        Some((1_000_000, 4_000_000))
    );
    let live = pl.live_sources();
    assert_eq!(live.len(), 3);
    assert_eq!(live[0].scenes, vec!["scene-3"]);
    // Two scenes of one display share a source.
    let mut pl2 = pl.clone();
    pl2.apply(&PlanCommand::AddScenes {
        media: vec![],
        live: vec![SceneSource::Display { display: 1 }],
        at_index: None,
    })
    .unwrap();
    let live = pl2.live_sources();
    assert_eq!(live.len(), 3);
    assert_eq!(live[0].scenes, vec!["scene-3", "scene-6"]);
}

#[test]
fn every_plan_command_applies_to_the_sample() {
    let commands: Vec<PlanCommand> = serde_json::from_str(PLAN_COMMANDS).unwrap();
    for c in &commands {
        let mut pl = plan();
        pl.apply(c).unwrap_or_else(|e| panic!("{c:?}: {e}"));
        pl.check().unwrap();
        let back: PlanCommand = serde_json::from_str(&serde_json::to_string(c).unwrap()).unwrap();
        assert_eq!(&back, c);
    }
    // All in sequence.
    let mut pl = plan();
    let first = pl.apply(&commands[0]).unwrap();
    assert_eq!(first.scenes, vec!["scene-6"]);
    assert_eq!(pl.scenes[5].label, "chart");
    assert_eq!(pl.scenes[5].key, Some(6));
    let live = pl.apply(&commands[1]).unwrap();
    assert_eq!(live.scenes, vec!["scene-7", "scene-8"]);
    assert_eq!(pl.scenes[1].label, "Display 2");
    assert_eq!(pl.scenes[2].label, "Safari: Docs");
    assert_eq!((pl.scenes[1].key, pl.scenes[2].key), (Some(7), Some(8)));
    for c in &commands[2..] {
        pl.apply(c).unwrap();
    }
    let ids: Vec<&str> = pl.scenes.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "scene-3", "scene-1", "scene-7", "scene-8", "scene-2", "scene-4", "scene-6"
        ]
    );
    let s1 = pl.scene("scene-1").unwrap();
    assert_eq!(
        (s1.label.as_str(), s1.key, s1.notes.as_deref(), s1.fill),
        ("Opening", None, None, true)
    );
    // Key 2 moved to scene-1 and was then cleared: scene-2 lost it.
    assert_eq!(pl.scene("scene-2").unwrap().key, None);
    assert_eq!(pl.title, "Q4 demo");
    assert_eq!((pl.output.width, pl.output.height), (2560, 1440));
    assert_eq!(pl.background, Color::rgb(0, 0, 0));
    assert_eq!(pl.stage_display, None);
    assert_eq!(pl.next_scene, 9);
    assert!(matches!(
        pl.scene("scene-3").unwrap().source,
        SceneSource::Region { .. }
    ));
}

#[test]
fn plan_refusals_change_nothing() {
    let pl = plan();
    let bad = [
        r#"{"op":"remove","scene":"scene-9"}"#,
        r#"{"op":"set","scene":"scene-1","key":10}"#,
        r#"{"op":"set","scene":"scene-1","key":0}"#,
        r#"{"op":"add_scenes"}"#,
        r#"{"op":"add_scenes","live":[{"kind":"slide","media":{"id":"x","path":"x.png","kind":"image","duration_us":0}}]}"#,
        r#"{"op":"add_scenes","media":[{"id":"v","path":"v.m4a","kind":"audio","duration_us":1000000}]}"#,
        r#"{"op":"add_scenes","media":[{"id":"m-title","path":"media/other.png","kind":"image","duration_us":0}]}"#,
        r#"{"op":"source","scene":"scene-2","source":{"kind":"clip","in_us":5000000,"out_us":4000000,"media":{"id":"m-teaser","path":"media/9c1d07.mp4","kind":"video","duration_us":6000000}}}"#,
        r#"{"op":"source","scene":"scene-5","source":{"kind":"region","display":1,"rect":{"x":0,"y":0,"w":0,"h":10}}}"#,
        r#"{"op":"output","width":0,"height":100}"#,
    ];
    for json in bad {
        let mut q = pl.clone();
        let c: Result<PlanCommand, _> = serde_json::from_str(json);
        if let Ok(c) = c {
            assert!(q.apply(&c).is_err(), "{json}");
            assert_eq!(q, pl);
        }
    }
    let err = plan()
        .apply(&PlanCommand::Remove {
            scene: "nope".into(),
        })
        .unwrap_err();
    assert_eq!(
        serde_json::to_string(&err).unwrap(),
        r#"{"code":"unknown_scene","scene":"nope"}"#
    );
    // Files with duplicate keys or ids are refused.
    let dup_key = PLAN.replace(r#""key": 2"#, r#""key": 1"#);
    assert!(ShowPlan::from_json(&dup_key).is_err());
    let dup_id = PLAN.replace(r#""id": "scene-2""#, r#""id": "scene-1""#);
    assert!(ShowPlan::from_json(&dup_id).is_err());
    let old_next = PLAN.replace(r#""next_scene": 6"#, r#""next_scene": 5"#);
    assert!(ShowPlan::from_json(&old_next).is_err());
    let newer = PLAN.replace(r#""version": 1"#, r#""version": 2"#);
    assert!(ShowPlan::from_json(&newer).is_err());
}

#[test]
fn new_plan_from_items() {
    let pl = ShowPlan::new(
        "Talk",
        (1921, 1081),
        vec![
            Media::image("a", "media/a.png", 100, 100),
            Media::video("b", "media/b.mp4", 2_000_000, 640, 480, &[2]),
            Media::voice("v", "media/v.m4a", 1_000_000),
            Media::image("a", "media/a.png", 100, 100),
        ],
    );
    assert_eq!((pl.output.width, pl.output.height), (1920, 1080));
    let kinds: Vec<SceneKind> = pl.scenes.iter().map(|s| s.source.kind()).collect();
    assert_eq!(kinds, [SceneKind::Slide, SceneKind::Clip, SceneKind::Slide]);
    let keys: Vec<Option<u8>> = pl.scenes.iter().map(|s| s.key).collect();
    assert_eq!(keys, [Some(1), Some(2), Some(3)]);
    pl.check().unwrap();
    // Keys run out after nine.
    let many: Vec<Media> = (0..11)
        .map(|i| Media::image(&format!("i{i}"), &format!("media/{i}.png"), 10, 10))
        .collect();
    let pl = ShowPlan::new("Many", (1920, 1080), many);
    assert_eq!(pl.scenes[8].key, Some(9));
    assert_eq!(pl.scenes[9].key, None);
}

#[test]
fn the_take_builds_the_sample_document() {
    let built = VideoDocument::new_show(&take(), CursorSettings::default()).unwrap();
    if std::env::var_os("SHOWOFF_BLESS").is_some() {
        let pretty = serde_json::to_string_pretty(&built).unwrap();
        std::fs::write(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/samples/show.json"),
            pretty + "\n",
        )
        .unwrap();
    }
    let sample = show();
    assert_eq!(built, sample);
    assert_eq!(VideoDocument::from_json(&sample.to_json()).unwrap(), sample);
    assert!(sample.is_show() && !sample.is_storyboard() && !sample.has_primary());
    assert_eq!(sample.version, 3);
    assert_eq!(
        program(&sample),
        vec![
            p("m-title", 0, 3_000_000, 0, false, "scene-1"),
            p("src-1", 3_000_000, 7_000_000, 2_992_000, false, "scene-3"),
            p(
                "m-teaser", 7_000_000, 10_000_000, 1_000_000, false, "scene-2"
            ),
            p(
                "m-teaser", 10_000_000, 11_000_000, 4_000_000, true, "scene-2"
            ),
            p(
                "src-2", 11_000_000, 15_000_000, 10_988_000, false, "scene-4"
            ),
            p(
                "m-title#2",
                15_000_000,
                17_000_000,
                15_000_000,
                false,
                "scene-1"
            ),
            p(
                "src-1", 17_000_000, 19_998_000, 16_992_000, false, "scene-3"
            ),
            p("src-1", 19_998_000, 20_000_000, 19_990_000, true, "scene-3"),
        ]
    );
    covers(&sample, 20_000_000);
    // Show time runs with the timeline everywhere.
    for t in (0..20_000_000).step_by(250_000) {
        assert_eq!(sample.show_time_at(t), Some(t), "t {t}");
    }
    assert_eq!(sample.angle_at(4_000_000).unwrap().id, "a1");
    assert_eq!(sample.angle_at(8_000_000), None);
    assert_eq!(sample.scene_at(12_000_000), Some("scene-4"));
    assert_eq!(
        sample.media("m-teaser").unwrap().show_offset_us,
        Some(6_000_000)
    );
    // The teaser's sound is linked; mic and system span the show unlinked.
    let teaser = &sample.program().unwrap().clips[2];
    assert_eq!(sample.linked(teaser.id).len(), 2);
    let roles: Vec<Option<AudioRole>> = sample.tracks.iter().map(|t| t.role).collect();
    assert_eq!(
        roles,
        [None, Some(AudioRole::System), Some(AudioRole::Mic), None]
    );
    for t in &sample.tracks[1..3] {
        assert_eq!(t.clips.len(), 1);
        let c = &t.clips[0];
        assert_eq!(
            (c.start_us, c.source_in_us, c.end_us(), c.link),
            (8_000, 0, 19_998_000, None)
        );
    }
    // Annotations on their visit's media, in its source time.
    let objects: Vec<(Option<&str>, Option<i64>, Option<i64>)> = sample
        .annotations
        .objects
        .iter()
        .map(|o| (o.media.as_deref(), o.in_us, o.out_us))
        .collect();
    assert_eq!(
        objects,
        [
            (Some("m-title"), Some(1_000_000), Some(3_000_000)),
            (Some("m-teaser"), Some(2_000_000), Some(5_000_000)),
            (Some("m-title#2"), Some(15_500_000), Some(17_000_000)),
        ]
    );
    let shown = |t: i64| sample.visible_annotations(t).len();
    assert_eq!(
        (
            shown(500_000),
            shown(2_000_000),
            shown(9_000_000),
            shown(10_500_000)
        ),
        (0, 1, 1, 1)
    );
    assert_eq!(
        (shown(11_500_000), shown(16_000_000), shown(18_000_000)),
        (0, 1, 0)
    );
    assert_eq!(sample.angles.len(), 3);
    assert_eq!(sample.angles[1].label, "Xcode");
    assert_eq!(
        sample.scene_info("scene-5").unwrap().angle.as_deref(),
        Some("a3")
    );
    assert_eq!(sample.markers.len(), 1);
    assert_eq!(sample.frame_rect(), Rect::new(0.0, 0.0, 1920.0, 1080.0));
}

#[test]
fn every_m5_command_applies_to_the_sample() {
    let commands: Vec<VideoCommand> = serde_json::from_str(COMMANDS).unwrap();
    for c in &commands {
        let mut d = show();
        let before = d.duration_us();
        d.apply(c).unwrap_or_else(|e| panic!("{c:?}: {e}"));
        covers(&d, before);
        let back: VideoCommand = serde_json::from_str(&serde_json::to_string(c).unwrap()).unwrap();
        assert_eq!(&back, c);
    }
    let run = |c: &VideoCommand| {
        let mut d = show();
        d.apply(c).unwrap();
        program(&d)
    };
    // Display segment to the window angle: same span, the window at show time.
    assert_eq!(
        run(&commands[0])[1],
        p("src-2", 3_000_000, 7_000_000, 2_988_000, false, "scene-4")
    );
    // Window segment to the title slide: a new instance at show time.
    assert_eq!(
        run(&commands[1])[4],
        p(
            "m-title#3",
            11_000_000,
            15_000_000,
            11_000_000,
            false,
            "scene-1"
        )
    );
    // Slide to the display angle: its first frame held until it exists.
    let r = run(&commands[2]);
    assert_eq!(r[0], p("src-1", 0, 8_000, -8_000, true, "scene-3"));
    assert_eq!(r[1], p("src-1", 8_000, 3_000_000, 0, false, "scene-3"));
    // The last display segment (not its hold) to the teaser: 2.998 s of its 3 s.
    let r = run(&commands[3]);
    assert_eq!(
        r[6],
        p(
            "m-teaser#2",
            17_000_000,
            19_998_000,
            1_000_000,
            false,
            "scene-2"
        )
    );
    assert_eq!(
        r[7],
        p("src-1", 19_998_000, 20_000_000, 19_990_000, true, "scene-3")
    );
    // Cut at 5 s to the region angle.
    let r = run(&commands[4]);
    assert_eq!(
        r[1],
        p("src-1", 3_000_000, 5_000_000, 2_992_000, false, "scene-3")
    );
    assert_eq!(
        r[2],
        p("src-3", 5_000_000, 7_000_000, 4_990_000, false, "scene-5")
    );
    // Cut inside the window segment to the teaser.
    let r = run(&commands[5]);
    assert_eq!(
        r[4],
        p(
            "src-2", 11_000_000, 12_000_000, 10_988_000, false, "scene-4"
        )
    );
    assert_eq!(
        r[5],
        p(
            "m-teaser#2",
            12_000_000,
            15_000_000,
            1_000_000,
            false,
            "scene-2"
        )
    );
    // Roll the first cut to 2.5 s and the second to 6 s.
    let r = run(&commands[6]);
    assert_eq!(r[0], p("m-title", 0, 2_500_000, 0, false, "scene-1"));
    assert_eq!(
        r[1],
        p("src-1", 2_500_000, 7_000_000, 2_492_000, false, "scene-3")
    );
    let mut d = show();
    d.apply(&commands[7]).unwrap();
    let r = program(&d);
    assert_eq!(
        r[1],
        p("src-1", 3_000_000, 6_000_000, 2_992_000, false, "scene-3")
    );
    assert_eq!(
        r[2],
        p("m-teaser", 6_000_000, 10_000_000, 0, false, "scene-2")
    );
    let sound = d.linked(d.program().unwrap().clips[2].id);
    assert_eq!(sound.len(), 2);
    let (_, a) = d
        .clip(
            *sound
                .iter()
                .find(|&&id| id != d.program().unwrap().clips[2].id)
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        (a.start_us, a.source_in_us, a.end_us()),
        (6_000_000, 0, 10_000_000)
    );
}

#[test]
fn angle_edits_keep_spans_and_sync() {
    let mut h = History::new(show());
    // Same angle: nothing happens, no undo step.
    h.apply(&cmd(
        r#"{"op":"switch_angle","clip":5,"to":{"angle":"a1"}}"#,
    ))
    .unwrap();
    h.apply(&cmd(
        r#"{"op":"cut","at_us":4000000,"to":{"scene":"scene-3"}}"#,
    ))
    .unwrap();
    assert_eq!(h.undo_len(), 0);
    // Switching the teaser away removes its sound.
    h.apply(&cmd(
        r#"{"op":"switch_angle","clip":7,"to":{"angle":"a2"}}"#,
    ))
    .unwrap();
    let d = h.document();
    assert!(d.tracks[3].clips.is_empty());
    assert_eq!(
        program(d)[2],
        p("src-2", 7_000_000, 10_000_000, 6_988_000, false, "scene-4")
    );
    assert_eq!(d.program().unwrap().clips[2].id, 7);
    // The hold after it switched to a live angle stays in sync.
    h.apply(&cmd(
        r#"{"op":"switch_angle","clip":9,"to":{"angle":"a2"}}"#,
    ))
    .unwrap();
    assert_eq!(
        program(h.document())[3],
        p("src-2", 10_000_000, 11_000_000, 9_988_000, false, "scene-4")
    );
    for t in (0..20_000_000).step_by(100_000) {
        assert_eq!(h.document().show_time_at(t), Some(t));
    }
    // Undo is exact.
    assert!(h.undo() && h.undo());
    let mut s = show();
    s.next_id = h.document().next_id;
    s.annotations.next_id = h.document().annotations.next_id;
    assert_eq!(h.document(), &s);
}

#[test]
fn angle_edit_refusals() {
    let mut d = show();
    let bad = [
        r#"{"op":"switch_angle","clip":14,"to":{"angle":"a2"}}"#,
        r#"{"op":"switch_angle","clip":5,"to":{"angle":"a9"}}"#,
        r#"{"op":"switch_angle","clip":5,"to":{"scene":"scene-9"}}"#,
        r#"{"op":"switch_angle","clip":99,"to":{"angle":"a2"}}"#,
        r#"{"op":"cut","at_us":3000500,"to":{"angle":"a2"}}"#,
        r#"{"op":"cut","at_us":25000000,"to":{"angle":"a2"}}"#,
        r#"{"op":"roll","clip":13,"edge_us":1000}"#,
    ];
    for json in bad {
        assert!(d.apply(&cmd(json)).is_err(), "{json}");
    }
    assert_eq!(d, show());
    // Roll clamps: the left clip keeps 1 ms, the display can't start before its first frame.
    d.apply(&cmd(r#"{"op":"roll","clip":4,"edge_us":-5}"#))
        .unwrap();
    assert_eq!(program(&d)[0].2, 8_000);
    let mut d = show();
    d.apply(&cmd(r#"{"op":"roll","clip":5,"edge_us":19000000}"#))
        .unwrap();
    // The teaser's in point can only go back to source 0: 1 s earlier at most... the other
    // way, the display can run on until the teaser keeps 1 ms.
    assert_eq!(program(&d)[1].2, 9_999_000);
    // Not a show.
    let mut sb = VideoDocument::from_json(STORYBOARD).unwrap();
    assert!(
        sb.apply(&cmd(r#"{"op":"roll","clip":4,"edge_us":1000000}"#))
            .is_err()
    );
    assert!(
        sb.apply(&VideoCommand::ShowTake {
            take: Box::new(take())
        })
        .is_err()
    );
}

#[test]
fn a_retake_is_one_undo_step() {
    let mut h = History::new(show());
    h.apply(&cmd(r#"{"op":"cut","at_us":5000000,"to":{"angle":"a3"}}"#))
        .unwrap();
    let mut t = take();
    t.switches = vec![
        Switch {
            at_us: 0,
            scene: "scene-4".into(),
        },
        Switch {
            at_us: 2_000_000,
            scene: "scene-2".into(),
        },
    ];
    t.annotations.clear();
    let before_next = h.document().next_id;
    let applied = h
        .apply(&VideoCommand::ShowTake { take: Box::new(t) })
        .unwrap();
    let d = h.document();
    assert!(!applied.touched.is_empty());
    assert!(
        d.tracks
            .iter()
            .flat_map(|t| &t.clips)
            .all(|c| c.id >= before_next)
    );
    assert_eq!(
        program(d)[0],
        p("src-2", 0, 12_000, -12_000, true, "scene-4")
    );
    assert_eq!(
        program(d)[1],
        p("src-2", 12_000, 2_000_000, 0, false, "scene-4")
    );
    assert_eq!(
        program(d)[2],
        p(
            "m-teaser", 2_000_000, 5_000_000, 1_000_000, false, "scene-2"
        )
    );
    covers(d, 20_000_000);
    assert_eq!(h.undo_len(), 2);
    assert!(h.undo());
    assert_eq!(program(h.document())[2].0, "src-3");
}

#[test]
fn take_edge_cases() {
    let base = take();
    let build = |f: &dyn Fn(&mut ShowTake)| {
        let mut t = base.clone();
        f(&mut t);
        VideoDocument::new_show(&t, CursorSettings::default())
    };
    // The first switch late, a repeat, a tiny visit and switches past the end.
    let d = build(&|t| {
        t.switches = vec![
            Switch {
                at_us: 500_000,
                scene: "scene-3".into(),
            },
            Switch {
                at_us: 1_000_000,
                scene: "scene-3".into(),
            },
            Switch {
                at_us: 2_000_000,
                scene: "scene-1".into(),
            },
            Switch {
                at_us: 2_000_400,
                scene: "scene-4".into(),
            },
            Switch {
                at_us: 4_000_000,
                scene: "scene-1".into(),
            },
            Switch {
                at_us: 4_000_000,
                scene: "scene-2".into(),
            },
            Switch {
                at_us: 30_000_000,
                scene: "scene-4".into(),
            },
        ];
        t.annotations.clear();
    })
    .unwrap();
    let r = program(&d);
    // The 400 us visit of scene-1 is dropped: scene-3 runs on to the next cut.
    // (Its first 8 ms, before the display's first frame, hold that frame.)
    assert_eq!(r[0], p("src-1", 0, 8_000, -8_000, true, "scene-3"));
    assert_eq!(r[1], p("src-1", 8_000, 2_000_400, 0, false, "scene-3"));
    // The zero-length scene-1 at 4 s is dropped too.
    assert_eq!(
        r[2],
        p("src-2", 2_000_400, 4_000_000, 1_988_400, false, "scene-4")
    );
    assert_eq!(r[3].0, "m-teaser");
    assert_eq!(r[3].1, 4_000_000);
    covers(&d, 20_000_000);
    // A tiny visit between two of one scene merges them (no new instance).
    let d = build(&|t| {
        t.switches = vec![
            Switch {
                at_us: 0,
                scene: "scene-1".into(),
            },
            Switch {
                at_us: 1_000_000,
                scene: "scene-4".into(),
            },
            Switch {
                at_us: 1_000_500,
                scene: "scene-1".into(),
            },
        ];
        t.annotations = vec![ShowAnnotation {
            scene: "scene-1".into(),
            source: None,
            at_visit: 1,
            object: base.annotations[0].object.clone(),
            in_us: 5_000_000,
            out_us: 30_000_000,
        }];
    })
    .unwrap();
    assert_eq!(
        program(&d),
        vec![p("m-title", 0, 20_000_000, 0, false, "scene-1")]
    );
    assert_eq!(d.annotations.objects[0].out_us, Some(20_000_000));
    // A source that ended early holds its last frame.
    let d = build(&|t| {
        t.sources[1].media.duration_us = 12_000_000;
    })
    .unwrap();
    let r = program(&d);
    assert_eq!(
        r[4],
        p(
            "src-2", 11_000_000, 12_012_000, 10_988_000, false, "scene-4"
        )
    );
    assert_eq!(
        r[5],
        p("src-2", 12_012_000, 15_000_000, 12_000_000, true, "scene-4")
    );
    // A microphone take without live sources.
    let d = build(&|t| {
        t.plan.scenes.retain(|s| !s.source.is_live());
        t.sources.clear();
        t.audio_from = None;
        let mut v = Media::voice("mic", "mic.m4a", 25_000_000);
        v.show_offset_us = Some(-40_000);
        t.voice = Some(v);
        t.switches
            .retain(|s| s.scene == "scene-1" || s.scene == "scene-2");
    })
    .unwrap();
    let mic = d
        .tracks
        .iter()
        .find(|t| t.role == Some(AudioRole::Mic))
        .unwrap();
    let c = &mic.clips[0];
    assert_eq!(
        (c.start_us, c.source_in_us, c.end_us()),
        (0, 40_000, 20_000_000)
    );
    assert!(d.angles.is_empty());
    // Refusals.
    let refused: [&dyn Fn(&mut ShowTake); 8] = [
        &|t| t.pauses_removed = false,
        &|t| t.switches.clear(),
        &|t| t.switches[1].scene = "scene-9".into(),
        &|t| {
            t.sources.remove(1);
        },
        &|t| t.sources[0].media.id = "m-title".into(),
        &|t| t.annotations[0].scene = "scene-3".into(),
        &|t| t.switches.swap(1, 2),
        &|t| t.duration_us = 10,
    ];
    for (i, f) in refused.iter().enumerate() {
        assert!(build(f).is_err(), "case {i}");
    }
}

#[test]
fn shows_frame_like_storyboards() {
    let mut d = show();
    d.apply(&cmd(
        r#"{"op":"set_output","width_px":1280,"height_px":720}"#,
    ))
    .unwrap();
    assert_eq!(d.frame_rect(), Rect::new(0.0, 0.0, 1280.0, 720.0));
    assert_eq!(d.camera_time(3_000_000), Some(3_000_000));
    // A live media fitted in the output; annotations need a media.
    let r = d.media_rect("src-2", false).unwrap();
    assert!((r.h - 720.0).abs() < 1e-6 && r.w < 1280.0);
    assert!(
        d.apply(&cmd(r#"{"op":"annot","command":{"kind":"add","shape":{"kind":"step","center":{"x":5,"y":5}}}}"#))
            .is_err()
    );
    d.apply(&cmd(
        r#"{"op":"annot","media":"src-1","command":{"kind":"add","shape":{"kind":"step","center":{"x":5,"y":5}}},"in_us":3000000,"out_us":4000000}"#,
    ))
    .unwrap();
}

/// (start, end, source_in) of a track's clips.
fn pieces(d: &VideoDocument, track: u64) -> Vec<(i64, i64, i64)> {
    d.track(track)
        .unwrap()
        .clips
        .iter()
        .map(|c| (c.start_us, c.end_us(), c.source_in_us))
        .collect()
}

#[test]
fn ripple_edits_carry_the_locked_audio() {
    let d = show();
    assert_eq!(d.locked_tracks(), vec![2, 3]);
    // Ripple delete of the first display segment (3..7 s): cut out of mic and system too.
    let mut x = d.clone();
    x.apply(&cmd(r#"{"op":"delete","clips":[5],"ripple":true}"#))
        .unwrap();
    for t in [2, 3] {
        assert_eq!(
            pieces(&x, t),
            vec![(8_000, 3_000_000, 0), (3_000_000, 15_998_000, 6_992_000)]
        );
    }
    // The teaser's own sound (not locked) followed as M3 does.
    assert_eq!(pieces(&x, 6), vec![(3_000_000, 6_000_000, 1_000_000)]);
    // Rippled speed-up of the window segment (11..15 s at 2x ends at 13 s):
    // the locked audio under it is not stretched; 13..15 s is removed.
    let mut x = d.clone();
    x.apply(&cmd(
        r#"{"op":"speed","clips":[10],"speed":2.0,"ripple":true}"#,
    ))
    .unwrap();
    assert_eq!(
        pieces(&x, 3),
        vec![(8_000, 13_000_000, 0), (13_000_000, 17_998_000, 14_992_000)]
    );
    // Slowing it down opens a gap after it.
    let mut x = d.clone();
    x.apply(&cmd(
        r#"{"op":"speed","clips":[10],"speed":0.5,"ripple":true}"#,
    ))
    .unwrap();
    assert_eq!(
        pieces(&x, 3),
        vec![(8_000, 15_000_000, 0), (19_000_000, 23_998_000, 14_992_000)]
    );
    // Rippled trim of a live clip's head removes the same head from the audio.
    let mut x = d.clone();
    x.apply(&cmd(
        r#"{"op":"trim","clip":5,"edge":"in","to_us":4000000,"ripple":true}"#,
    ))
    .unwrap();
    assert_eq!(
        pieces(&x, 2),
        vec![(8_000, 3_000_000, 0), (3_000_000, 18_998_000, 3_992_000)]
    );
    assert_eq!(x.show_time_at(3_000_000), Some(4_000_000));
    // Slide duration and remove_slide ripple too.
    let mut x = d.clone();
    x.apply(&cmd(
        r#"{"op":"slide_duration","clip":4,"duration_us":4000000}"#,
    ))
    .unwrap();
    assert_eq!(
        pieces(&x, 2),
        vec![(8_000, 3_000_000, 0), (4_000_000, 20_998_000, 2_992_000)]
    );
    let mut x = d.clone();
    x.apply(&cmd(r#"{"op":"remove_slide","clip":11}"#)).unwrap();
    assert_eq!(
        pieces(&x, 2),
        vec![(8_000, 15_000_000, 0), (15_000_000, 17_998_000, 16_992_000)]
    );
    // Lift, angle edits and edits of a locked track itself leave it alone
    // (the last as M3).
    for json in [
        r#"{"op":"delete","clips":[5],"ripple":false}"#,
        r#"{"op":"cut","at_us":5000000,"to":{"angle":"a2"}}"#,
        r#"{"op":"roll","clip":5,"edge_us":6000000}"#,
        r#"{"op":"speed","clips":[10],"speed":2.0,"ripple":false}"#,
    ] {
        let mut x = d.clone();
        x.apply(&cmd(json)).unwrap();
        assert_eq!(pieces(&x, 2), pieces(&d, 2), "{json}");
    }
    let mut x = d.clone();
    x.apply(&cmd(
        r#"{"op":"delete","clips":[14],"ripple":true,"linked":false}"#,
    ))
    .unwrap();
    assert!(x.track(2).unwrap().clips.is_empty());
    assert_eq!(pieces(&x, 3), pieces(&d, 3));
    // Not a show: no lock.
    let sb = VideoDocument::from_json(STORYBOARD).unwrap();
    assert!(sb.locked_tracks().is_empty());
}
