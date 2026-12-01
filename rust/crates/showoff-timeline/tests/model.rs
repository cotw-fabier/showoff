//! The phase A samples, and the semantics of each command.

#![allow(clippy::unwrap_used)] // helpers outside #[test] functions

use showoff_annot::{Command as AnnotCommand, Shape, Step};
use showoff_timeline::*;

const SAMPLE: &str = include_str!("samples/document.json");
const COMMANDS: &str = include_str!("samples/commands.json");

/// Auto zoom that zooms on the frame's centre at 2 s and back at 3 s.
struct FakeFx;

impl Effects for FakeFx {
    fn auto_zoom(&self, doc: &VideoDocument, o: &ZoomOptions) -> Result<Vec<CameraKey>, String> {
        let f = doc.frame_rect();
        let (w, h) = (f.w / o.max_scale, f.h / o.max_scale);
        let zoom = Rect::new((f.w - w) / 2.0, (f.h - h) / 2.0, w, h);
        Ok(vec![
            CameraKey {
                t_us: 2_000_000,
                rect: zoom,
                ease: Ease::EaseInOut,
                auto: true,
            },
            CameraKey {
                t_us: 3_000_000,
                rect: f,
                ease: Ease::EaseInOut,
                auto: true,
            },
        ])
    }
}

fn cmd(json: &str) -> VideoCommand {
    serde_json::from_str(json).unwrap()
}

fn recording() -> VideoDocument {
    let media = Media::recording("recording.mp4", 10_000_000, 1920, 1080, true, true);
    VideoDocument::new_for_recording(
        media,
        RecordingTracks {
            scale: 2.0,
            markers_us: vec![3_000_000, 1_000_000],
        },
        CursorSettings::default(),
    )
}

fn starts(doc: &VideoDocument, track: usize) -> Vec<(i64, i64)> {
    doc.tracks[track]
        .clips
        .iter()
        .map(|c| (c.start_us, c.end_us()))
        .collect()
}

#[test]
fn sample_document_parses_checks_and_round_trips() {
    let doc = VideoDocument::from_json(SAMPLE).unwrap();
    assert_eq!(doc.tracks.len(), 3);
    assert_eq!(doc.annotations.objects.len(), 2);
    let back = VideoDocument::from_json(&doc.to_json()).unwrap();
    assert_eq!(back, doc);
    // 5 s at 1x then 6.5 s of source at 2x.
    assert_eq!(doc.duration_us(), 5_000_000 + 3_250_000);
    // The cut second plays nowhere; source 7 s plays at 5.5 s.
    assert!(doc.source_to_timeline(5_500_000).is_empty());
    assert_eq!(doc.source_to_timeline(7_000_000), vec![5_500_000]);
    assert_eq!(doc.timeline_to_source(5_500_000), Some(7_000_000));
    // Arrow 10 shows 1..4 s of source; text 11 from 7 s on.
    assert_eq!(doc.visible_annotations(2_000_000), vec![ObjectId(10)]);
    assert_eq!(doc.visible_annotations(5_500_000), vec![ObjectId(11)]);
    assert_eq!(
        doc.source_span_to_timeline(Some(7_000_000), None),
        vec![(5_500_000, 8_250_000)]
    );
}

#[test]
fn every_sample_command_parses_round_trips_and_applies() {
    let sample = VideoDocument::from_json(SAMPLE).unwrap();
    let cmds: Vec<serde_json::Value> = serde_json::from_str(COMMANDS).unwrap();
    let mut camera_doc = sample.clone();
    for v in cmds {
        let c: VideoCommand = serde_json::from_value(v.clone()).unwrap();
        let again: VideoCommand =
            serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(again, c, "{v}");
        // camera_key commands build on each other; the rest start fresh.
        let r = if v["op"] == "camera_key" {
            camera_doc.apply_with(&c, &FakeFx)
        } else {
            sample.clone().apply_with(&c, &FakeFx)
        };
        assert!(r.is_ok(), "{v}: {r:?}");
    }
}

#[test]
fn new_for_recording_links_one_clip_per_track() {
    let d = recording();
    assert_eq!(d.tracks.len(), 3);
    assert_eq!(d.tracks[1].role, Some(AudioRole::System));
    assert_eq!(d.tracks[2].role, Some(AudioRole::Mic));
    assert_eq!(d.tracks[2].clips[0].stream, Some(2));
    let link = d.tracks[0].clips[0].link;
    assert!(link.is_some());
    assert!(d.tracks.iter().all(|t| t.clips[0].link == link));
    assert_eq!(d.linked(d.tracks[0].clips[0].id).len(), 3);
    assert_eq!((d.output.width_px, d.output.height_px), (1920, 1080));
    assert_eq!(
        d.markers.iter().map(|m| m.t_us).collect::<Vec<_>>(),
        vec![1_000_000, 3_000_000]
    );
    assert_eq!(d.annotations.next_id, d.next_id);
    d.check().unwrap();
    // No system audio: the mic is stream 1.
    let m = Media::recording("r.mp4", 1_000_000, 101, 51, false, true);
    let d =
        VideoDocument::new_for_recording(m, RecordingTracks::default(), CursorSettings::default());
    assert_eq!(d.tracks.len(), 2);
    assert_eq!(d.tracks[1].clips[0].stream, Some(1));
    assert_eq!((d.output.width_px, d.output.height_px), (100, 50));
}

#[test]
fn split_then_ripple_delete_closes_the_gap_on_every_track() {
    let mut d = recording();
    d.apply(&cmd(r#"{"op":"split","at_us":4000000}"#)).unwrap();
    d.apply(&cmd(r#"{"op":"split","at_us":6000000}"#)).unwrap();
    for t in 0..3 {
        assert_eq!(
            starts(&d, t),
            vec![
                (0, 4_000_000),
                (4_000_000, 6_000_000),
                (6_000_000, 10_000_000)
            ]
        );
    }
    // The middle parts share a link of their own.
    let mid = d.tracks[0].clips[1].id;
    assert_eq!(d.linked(mid).len(), 3);
    assert_ne!(d.tracks[0].clips[1].link, d.tracks[0].clips[0].link);
    let applied = d
        .apply(&VideoCommand::Delete {
            clips: vec![mid],
            ripple: true,
            linked: true,
        })
        .unwrap();
    assert!(applied.touched.contains(&mid));
    for t in 0..3 {
        assert_eq!(starts(&d, t), vec![(0, 4_000_000), (4_000_000, 8_000_000)]);
    }
    assert_eq!(d.duration_us(), 8_000_000);
    assert!(d.source_to_timeline(5_000_000).is_empty());
    assert_eq!(d.timeline_to_source(4_000_000), Some(6_000_000));
}

#[test]
fn delete_without_ripple_leaves_a_gap_where_nothing_shows() {
    let mut d = recording();
    d.apply(&VideoCommand::Annot {
        command: AnnotCommand::Add {
            shape: Shape::Step(Step::new(Point::new(5.0, 5.0))),
            index: None,
        },
        media: None,
        in_us: None,
        out_us: None,
        keys: None,
    })
    .unwrap();
    d.apply(&cmd(r#"{"op":"split","at_us":4000000}"#)).unwrap();
    let first = d.tracks[0].clips[0].id;
    d.apply(&VideoCommand::Delete {
        clips: vec![first],
        ripple: false,
        linked: true,
    })
    .unwrap();
    assert_eq!(starts(&d, 0), vec![(4_000_000, 10_000_000)]);
    assert!(d.visible_annotations(1_000_000).is_empty());
    assert_eq!(d.visible_annotations(5_000_000).len(), 1);
    assert_eq!(d.camera_at_timeline(1_000_000), d.camera.base);
}

#[test]
fn trims_clamp_and_ripple() {
    let mut d = recording();
    let v = d.tracks[0].clips[0].id;
    // Out past the media end is clamped to it.
    d.apply(&VideoCommand::Trim {
        clip: v,
        edge: Edge::Out,
        to_us: 20_000_000,
        ripple: false,
        linked: true,
    })
    .unwrap();
    assert_eq!(d.duration_us(), 10_000_000);
    // In without ripple: the end stays, content stays in place.
    d.apply(&VideoCommand::Trim {
        clip: v,
        edge: Edge::In,
        to_us: 2_000_000,
        ripple: false,
        linked: true,
    })
    .unwrap();
    for t in 0..3 {
        assert_eq!(starts(&d, t), vec![(2_000_000, 10_000_000)]);
        assert_eq!(d.tracks[t].clips[0].source_in_us, 2_000_000);
    }
    assert_eq!(d.timeline_to_source(3_000_000), Some(3_000_000));
    // In with ripple: the head goes, the clip keeps its start.
    d.apply(&VideoCommand::Trim {
        clip: v,
        edge: Edge::In,
        to_us: 3_000_000,
        ripple: true,
        linked: true,
    })
    .unwrap();
    assert_eq!(starts(&d, 0), vec![(2_000_000, 9_000_000)]);
    assert_eq!(d.timeline_to_source(2_000_000), Some(3_000_000));
    // In without ripple stops at timeline 0 (and source 0).
    d.apply(&VideoCommand::Trim {
        clip: v,
        edge: Edge::In,
        to_us: -50_000_000,
        ripple: false,
        linked: true,
    })
    .unwrap();
    assert_eq!(d.tracks[0].clips[0].source_in_us, 1_000_000);
    assert_eq!(starts(&d, 0), vec![(0, 9_000_000)]);
    d.apply(&VideoCommand::Trim {
        clip: v,
        edge: Edge::In,
        to_us: -50_000_000,
        ripple: true,
        linked: true,
    })
    .unwrap();
    assert_eq!(d.tracks[0].clips[0].source_in_us, 0);
    assert_eq!(starts(&d, 0), vec![(0, 10_000_000)]);
    // Unlinked: only that clip.
    d.apply(&VideoCommand::Trim {
        clip: v,
        edge: Edge::Out,
        to_us: 9_000_000,
        ripple: false,
        linked: false,
    })
    .unwrap();
    assert_eq!(starts(&d, 0), vec![(0, 9_000_000)]);
    assert_eq!(starts(&d, 1), vec![(0, 10_000_000)]);
}

#[test]
fn trim_out_with_ripple_moves_later_clips() {
    let mut d = recording();
    d.apply(&cmd(r#"{"op":"split","at_us":5000000}"#)).unwrap();
    let first = d.tracks[0].clips[0].id;
    d.apply(&VideoCommand::Trim {
        clip: first,
        edge: Edge::Out,
        to_us: 4_000_000,
        ripple: true,
        linked: true,
    })
    .unwrap();
    for t in 0..3 {
        assert_eq!(starts(&d, t), vec![(0, 4_000_000), (4_000_000, 9_000_000)]);
    }
    // Without ripple the out edge stops at the next clip.
    d.apply(&VideoCommand::Trim {
        clip: first,
        edge: Edge::Out,
        to_us: 7_000_000,
        ripple: false,
        linked: true,
    })
    .unwrap();
    assert_eq!(starts(&d, 0), vec![(0, 4_000_000), (4_000_000, 9_000_000)]);
}

#[test]
fn speed_changes_length_and_ripples() {
    let mut d = recording();
    d.apply(&cmd(r#"{"op":"split","at_us":4000000}"#)).unwrap();
    let first = d.tracks[0].clips[0].id;
    d.apply(&VideoCommand::Speed {
        clips: vec![first],
        speed: 2.0,
        ripple: true,
        linked: true,
    })
    .unwrap();
    for t in 0..3 {
        assert_eq!(starts(&d, t), vec![(0, 2_000_000), (2_000_000, 8_000_000)]);
    }
    assert_eq!(d.timeline_to_source(1_000_000), Some(2_000_000));
    assert_eq!(d.source_to_timeline(3_000_000), vec![1_500_000]);
    // Slowing down without ripple would overlap.
    let r = d.apply(&VideoCommand::Speed {
        clips: vec![first],
        speed: 0.5,
        ripple: false,
        linked: true,
    });
    assert!(matches!(r, Err(TimelineError::Overlap { .. })), "{r:?}");
    assert!(
        d.apply(&VideoCommand::Speed {
            clips: vec![first],
            speed: 5.0,
            ripple: true,
            linked: true
        })
        .is_err()
    );
}

#[test]
fn move_refuses_overlap_and_negative_start() {
    let mut d = recording();
    d.apply(&cmd(r#"{"op":"split","at_us":4000000}"#)).unwrap();
    let (a, b) = (d.tracks[0].clips[0].id, d.tracks[0].clips[1].id);
    assert!(matches!(
        d.apply(&VideoCommand::Move {
            clip: b,
            start_us: 3_000_000,
            linked: true
        }),
        Err(TimelineError::Overlap { .. })
    ));
    assert!(
        d.apply(&VideoCommand::Move {
            clip: a,
            start_us: -1,
            linked: true
        })
        .is_err()
    );
    d.apply(&VideoCommand::Move {
        clip: b,
        start_us: 5_000_000,
        linked: true,
    })
    .unwrap();
    for t in 0..3 {
        assert_eq!(starts(&d, t), vec![(0, 4_000_000), (5_000_000, 11_000_000)]);
    }
}

#[test]
fn camera_keys_evaluate_and_auto_zoom_keeps_manual_keys() {
    let mut d = recording();
    let f = d.frame_rect();
    assert_eq!(d.camera_at(5_000_000), f);
    assert!(
        d.apply(&cmd(r#"{"op":"auto_zoom"}"#)).is_err(),
        "no effects"
    );
    d.apply_with(&cmd(r#"{"op":"auto_zoom"}"#), &FakeFx)
        .unwrap();
    assert_eq!(d.camera.keys.len(), 2);
    let mid = d.camera_at(2_500_000);
    assert!(mid.w > 960.0 && mid.w < 1920.0, "{mid:?}");
    assert_eq!(d.camera_at(0).w, 960.0);
    // A manual key at the current view, then regenerate: it stays.
    d.apply(&cmd(r#"{"op":"camera_key","t_us":2500000}"#))
        .unwrap();
    assert_eq!(d.camera.keys[1].rect, mid);
    d.apply_with(
        &cmd(r#"{"op":"auto_zoom","options":{"max_scale":4}}"#),
        &FakeFx,
    )
    .unwrap();
    assert_eq!(d.camera.keys.len(), 3);
    assert_eq!(d.camera.keys[0].rect.w, 480.0);
    assert!(!d.camera.keys[1].auto);
    d.apply(&cmd(r#"{"op":"clear_auto_zoom"}"#)).unwrap();
    assert_eq!(d.camera.keys.len(), 1);
    // Key rects are fitted to the output aspect and the frame.
    d.apply(&cmd(
        r#"{"op":"camera_key","t_us":1,"rect":{"x":1800,"y":0,"w":400,"h":10}}"#,
    ))
    .unwrap();
    let k = d.camera.keys[0].rect;
    assert_eq!((k.x, k.w, k.h), (1520.0, 400.0, 225.0));
    assert!(matches!(
        d.apply(&cmd(r#"{"op":"camera_key","t_us":7,"remove":true}"#)),
        Err(TimelineError::NoKey { t_us: 7 })
    ));
    d.apply(&cmd(r#"{"op":"camera_key","t_us":1,"move_to_us":9}"#))
        .unwrap();
    assert_eq!(d.camera.keys[0].t_us, 9);
}

#[test]
fn camera_base_and_output() {
    let mut d = recording();
    d.apply(&cmd(
        r#"{"op":"camera_base","rect":{"x":100.4,"y":0,"w":1001,"h":801}}"#,
    ))
    .unwrap();
    assert_eq!(d.camera.base, Rect::new(100.0, 0.0, 1001.0, 801.0));
    assert_eq!((d.output.width_px, d.output.height_px), (1000, 800));
    d.apply(&cmd(r#"{"op":"set_output","width_px":500}"#))
        .unwrap();
    assert_eq!((d.output.width_px, d.output.height_px), (500, 400));
    // A new aspect crops the base around its centre.
    d.apply(&cmd(
        r#"{"op":"set_output","width_px":400,"height_px":400}"#,
    ))
    .unwrap();
    assert_eq!((d.output.width_px, d.output.height_px), (400, 400));
    assert_eq!((d.camera.base.w, d.camera.base.h), (801.0, 801.0));
    assert!(
        d.apply(&cmd(
            r#"{"op":"camera_base","rect":{"x":5000,"y":0,"w":10,"h":10}}"#
        ))
        .is_err()
    );
}

#[test]
fn annotations_take_timing_and_refuse_set_crop() {
    let mut d = recording();
    let a = d
        .apply(&cmd(r#"{"op":"annot","command":{"kind":"add","shape":{"kind":"step","center":{"x":5,"y":5}}},
                       "in_us":1000000,"out_us":2000000,"keys":{"scale":[{"t_us":1000000,"value":2}]}}"#))
        .unwrap();
    let id = a.touched[0];
    // Ids are shared with clips: the new annotation does not reuse one.
    assert!(d.clip(id).is_none());
    assert_eq!(d.next_id, id + 1);
    assert_eq!(d.annotation_transform(ObjectId(id), 0).unwrap().scale, 2.0);
    assert_eq!(d.visible_annotations(1_500_000), vec![ObjectId(id)]);
    d.apply(&cmd(&format!(
        r#"{{"op":"annot_time","id":{id},"out_us":null}}"#
    )))
    .unwrap();
    assert_eq!(d.annotations.objects[0].out_us, None);
    assert_eq!(d.annotations.objects[0].in_us, Some(1_000_000));
    assert!(
        d.apply(&cmd(&format!(
            r#"{{"op":"annot_time","id":{id},"out_us":5}}"#
        )))
        .is_err()
    );
    assert!(
        d.apply(&cmd(
            r#"{"op":"annot","command":{"kind":"set_crop","crop":null}}"#
        ))
        .is_err()
    );
    assert!(matches!(
        d.apply(&cmd(
            r#"{"op":"annot","command":{"kind":"remove","id":999}}"#
        )),
        Err(TimelineError::UnknownAnnotation { .. })
    ));
    assert!(
        d.apply(&cmd(&format!(
            r#"{{"op":"keys","target":{{"annot":{id}}},"prop":"size","keys":[]}}"#
        )))
        .is_err()
    );
    // Timeline edits leave timing alone.
    let before = d.annotations.clone();
    d.apply(&cmd(r#"{"op":"split","at_us":1200000}"#)).unwrap();
    d.apply(&VideoCommand::Delete {
        clips: vec![d.tracks[0].clips[0].id],
        ripple: true,
        linked: true,
    })
    .unwrap();
    assert_eq!(d.annotations, before);
}

#[test]
fn history_coalesces_gestures_and_refusals_change_nothing() {
    let mut h = History::new(recording());
    let v = h.document().tracks[0].clips[0].id;
    for to in [9_000_000, 8_000_000, 7_000_000] {
        h.apply_in_gesture(
            &VideoCommand::Trim {
                clip: v,
                edge: Edge::Out,
                to_us: to,
                ripple: false,
                linked: true,
            },
            Some(1),
        )
        .unwrap();
    }
    h.end_gesture();
    assert_eq!(h.undo_len(), 1);
    assert_eq!(h.document().duration_us(), 7_000_000);
    assert!(
        h.apply(&VideoCommand::Speed {
            clips: vec![v],
            speed: 9.0,
            ripple: true,
            linked: true
        })
        .is_err()
    );
    assert_eq!(h.undo_len(), 1);
    // A split outside every clip changes nothing and adds no step.
    h.apply(&cmd(r#"{"op":"split","at_us":9500000}"#)).unwrap();
    assert_eq!(h.undo_len(), 1);
    h.apply(&cmd(r#"{"op":"batch","commands":[{"op":"split","at_us":1000000},{"op":"split","at_us":2000000}]}"#))
        .unwrap();
    assert_eq!(h.undo_len(), 2);
    assert_eq!(h.document().tracks[0].clips.len(), 3);
    let id_after = h.document().next_id;
    assert!(h.undo());
    assert_eq!(h.document().tracks[0].clips.len(), 1);
    assert_eq!(
        h.document().next_id,
        id_after,
        "ids keep growing across undo"
    );
    assert!(h.redo());
    assert_eq!(h.document().tracks[0].clips.len(), 3);
    // A batch with a refused command refuses everything.
    assert!(h.apply(&cmd(r#"{"op":"batch","commands":[{"op":"split","at_us":5000000},{"op":"move","clip":999,"start_us":0}]}"#)).is_err());
    assert_eq!(h.document().tracks[0].clips.len(), 3);
    // Revert is one undoable step.
    assert!(h.replace(recording()));
    assert_eq!(h.document().tracks[0].clips.len(), 1);
    assert!(h.document().next_id >= id_after);
    assert!(h.undo());
    assert_eq!(h.document().tracks[0].clips.len(), 3);
}

#[test]
fn cursor_markers_tracks_and_gains() {
    let mut d = recording();
    d.apply(&cmd(
        r#"{"op":"cursor","size":9,"hide_idle_ms":1500,"keystrokes":true}"#,
    ))
    .unwrap();
    assert_eq!(
        (d.cursor.size, d.cursor.hide_idle_ms, d.cursor.keystrokes),
        (3.0, Some(1500), true)
    );
    d.apply(&cmd(r#"{"op":"cursor","hide_idle_ms":null}"#))
        .unwrap();
    assert_eq!(d.cursor.hide_idle_ms, None);
    d.apply(&cmd(r#"{"op":"marker","t_us":2000000,"label":"x"}"#))
        .unwrap();
    assert_eq!(d.markers.len(), 3);
    assert_eq!(d.markers[1].label.as_deref(), Some("x"));
    d.apply(&cmd(r#"{"op":"marker","t_us":2000000,"remove":true}"#))
        .unwrap();
    assert_eq!(d.markers.len(), 2);
    d.apply(&cmd(
        r#"{"op":"track","track":3,"muted":true,"gain_db":-6}"#,
    ))
    .unwrap();
    assert!(d.tracks[2].muted);
    assert!(
        d.apply(&cmd(r#"{"op":"track","track":3,"gain_db":100}"#))
            .is_err()
    );
    assert!(matches!(
        d.apply(&cmd(r#"{"op":"track","track":77}"#)),
        Err(TimelineError::UnknownTrack { id: 77 })
    ));
    let c = d.tracks[1].clips[0].id;
    d.apply(&VideoCommand::ClipGain {
        clips: vec![c],
        gain_db: 2.0,
    })
    .unwrap();
    assert_eq!(d.tracks[1].clips[0].gain_db, 2.0);
}

#[test]
fn newer_documents_and_broken_ones_are_refused() {
    let newer = SAMPLE.replacen("\"version\": 1", "\"version\": 3", 1);
    assert!(matches!(
        VideoDocument::from_json(&newer),
        Err(DocumentError::Version(3))
    ));
    let overlap = SAMPLE.replacen("\"start_us\": 5000000", "\"start_us\": 4000000", 1);
    assert!(matches!(
        VideoDocument::from_json(&overlap),
        Err(DocumentError::Invalid(_))
    ));
    let errors = serde_json::to_string(&TimelineError::UnknownClip { id: 3 }).unwrap();
    assert_eq!(errors, r#"{"code":"unknown_clip","id":3}"#);
}
