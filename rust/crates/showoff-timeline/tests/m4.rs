//! M4: storyboards, slides, voice takes, narration, and the phase A samples.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use showoff_timeline::*;

const M3: &str = include_str!("samples/document.json");
const STORYBOARD: &str = include_str!("samples/storyboard.json");
const RECORDING_VOICE: &str = include_str!("samples/recording_voice.json");
const COMMANDS: &str = include_str!("samples/commands_m4.json");

fn cmd(json: &str) -> VideoCommand {
    serde_json::from_str(json).unwrap()
}

fn board() -> VideoDocument {
    VideoDocument::from_json(STORYBOARD).unwrap()
}

/// (media, start, end, source_in, hold) of a track's clips.
fn layout(d: &VideoDocument, track: usize) -> Vec<(String, i64, i64, i64, bool)> {
    d.tracks[track]
        .clips
        .iter()
        .map(|c| {
            (
                c.media.clone(),
                c.start_us,
                c.end_us(),
                c.source_in_us,
                c.hold,
            )
        })
        .collect()
}

fn l(m: &str, a: i64, b: i64, s: i64, hold: bool) -> (String, i64, i64, i64, bool) {
    (m.to_string(), a, b, s, hold)
}

#[test]
fn samples_parse_check_and_round_trip() {
    for json in [STORYBOARD, RECORDING_VOICE, M3] {
        let doc = VideoDocument::from_json(json).unwrap();
        assert_eq!(doc.version, DOCUMENT_VERSION);
        let back = VideoDocument::from_json(&doc.to_json()).unwrap();
        assert_eq!(back, doc);
    }
    let sb = board();
    assert!(sb.is_storyboard());
    assert_eq!(sb.primary_id(), None);
    assert_eq!(sb.background, Color::rgb(0x10, 0x10, 0x14));
    assert_eq!(sb.media("s1#2").unwrap().root(), "s1");
    assert_eq!(sb.voice_track().unwrap().id, 3);
    assert_eq!(
        sb.slides().iter().map(|c| c.id).collect::<Vec<_>>(),
        vec![4, 5, 8]
    );
    let rv = VideoDocument::from_json(RECORDING_VOICE).unwrap();
    assert_eq!(rv.annotation_media(ObjectId(7)), Some("recording"));
    assert_eq!(rv.visible_annotations(3_000_000), vec![ObjectId(7)]);
    assert_eq!(
        rv.timeline_to_source_in("voice-1", 2_500_000),
        Some(500_000)
    );
}

#[test]
fn m3_documents_still_load_with_primary_annotations() {
    let doc = VideoDocument::from_json(M3).unwrap();
    assert_eq!(doc.primary_id(), Some("recording"));
    assert_eq!(doc.kind, DocKind::Video);
    assert!(doc.annotations.objects.iter().all(|o| o.media.is_none()));
    assert_eq!(doc.annotation_media(ObjectId(10)), Some("recording"));
    assert_eq!(doc.background, Color::rgb(0, 0, 0));
    assert_eq!(doc.visible_annotations(2_000_000), vec![ObjectId(10)]);
    assert_eq!(
        doc.annotation_span(ObjectId(10)),
        vec![(1_000_000, 4_000_000)]
    );
    // Written back, the new fields that are unset stay out of the JSON.
    let json = doc.to_json();
    assert!(!json.contains("\"media\":\"recording\",\"kind\""));
    let clips = serde_json::to_string(&doc.tracks).unwrap();
    assert!(!clips.contains("notes") && !clips.contains("hold") && !clips.contains("fill"));
    assert!(!clips.contains("scene") && !json.contains("angles") && !json.contains("show_offset"));
    // Written back as the current version (M5: 3).
    assert!(json.contains(&format!("\"version\":{DOCUMENT_VERSION}")));
    // Kind and primary must agree.
    let broken = M3.replacen("\"kind\": \"video\"", "\"kind\": \"storyboard\"", 1);
    assert!(VideoDocument::from_json(&broken).is_err());
    let no_primary = STORYBOARD.replacen("\"kind\": \"storyboard\"", "\"kind\": \"video\"", 1);
    assert!(VideoDocument::from_json(&no_primary).is_err());
}

#[test]
fn every_m4_command_round_trips_and_applies_to_the_storyboard() {
    let sb = board();
    let cmds: Vec<serde_json::Value> = serde_json::from_str(COMMANDS).unwrap();
    assert_eq!(cmds.len(), 14);
    for v in cmds {
        let c: VideoCommand = serde_json::from_value(v.clone()).unwrap();
        let again: VideoCommand =
            serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(again, c, "{v}");
        let mut d = sb.clone();
        let r = d.apply(&c);
        assert!(r.is_ok(), "{v}: {r:?}");
        assert_ne!(d, sb, "{v} changed nothing");
        d.check().unwrap();
    }
}

#[test]
fn the_storyboard_sample_shows_annotations_per_media() {
    let d = board();
    assert_eq!(d.visible_annotations(1_000_000), vec![ObjectId(10)]);
    assert_eq!(d.visible_annotations(300_000), Vec::<ObjectId>::new());
    // s2 plays from 3 s: source 1 s at 4 s.
    assert_eq!(d.visible_annotations(4_000_000), vec![ObjectId(11)]);
    // Through the hold (source 4.0 to 5.0 s at 7 to 8 s) until source 4.5 s.
    assert_eq!(d.visible_annotations(7_200_000), vec![ObjectId(11)]);
    assert!(d.visible_annotations(7_600_000).is_empty());
    // The revisit has its own annotations, not the first visit's.
    assert_eq!(d.visible_annotations(8_500_000), vec![ObjectId(12)]);
    assert_eq!(
        d.annotation_span(ObjectId(11)),
        vec![(4_000_000, 7_500_000)]
    );
    assert_eq!(
        d.annotation_source_at(ObjectId(12), 8_500_000),
        Some(500_000)
    );
    assert_eq!(d.timeline_to_source_in("s2", 7_500_000), Some(4_500_000));
    assert_eq!(d.source_to_timeline_in("s2", 4_500_000), vec![7_500_000]);
    // No primary: the M3 maps say nothing; the camera runs on timeline time.
    assert_eq!(d.timeline_to_source(1_000_000), None);
    assert_eq!(d.camera_time(1_000_000), Some(1_000_000));
    assert_eq!(
        d.camera_at_timeline(9_500_000),
        Rect::new(480.0, 270.0, 960.0, 540.0)
    );
    assert_eq!(d.frame_rect(), Rect::new(0.0, 0.0, 1920.0, 1080.0));
}

#[test]
fn pictures_fit_or_fill_the_frame_and_preview_points_map_to_media_pixels() {
    let d = board();
    // 2880x1800 (16:10) in 1920x1080: fitted 1728x1080, centred.
    assert_eq!(
        d.media_rect("s1", false),
        Some(Rect::new(96.0, 0.0, 1728.0, 1080.0))
    );
    // Filled: 1920x1200, centred vertically.
    assert_eq!(
        d.media_rect("s1", true),
        Some(Rect::new(0.0, -60.0, 1920.0, 1200.0))
    );
    // Output point (96, 0) at 1 s is s1's pixel (0, 0); (960, 540) its centre.
    let (m, p) = d.output_to_media(Point::new(96.0, 0.0), 1_000_000).unwrap();
    assert_eq!(m, "s1");
    assert!(p.x.abs() < 1e-9 && p.y.abs() < 1e-9);
    let (_, p) = d
        .output_to_media(Point::new(960.0, 540.0), 1_000_000)
        .unwrap();
    assert!((p.x - 1440.0).abs() < 1e-9 && (p.y - 900.0).abs() < 1e-9);
    assert!(
        d.output_to_media(Point::new(0.0, 0.0), 20_000_000)
            .is_none()
    );
    // The primary of a recording is the frame itself.
    let rv = VideoDocument::from_json(RECORDING_VOICE).unwrap();
    let (m, p) = rv.output_to_media(Point::new(10.0, 20.0), 0).unwrap();
    assert_eq!((m.as_str(), p.x, p.y), ("recording", 10.0, 20.0));
}

#[test]
fn new_storyboard_lays_out_slides_with_instances_and_linked_sound() {
    let img = Media::image("a", "media/a.png", 3000, 2000);
    let vid = Media::video("v", "media/v.mp4", 2_000_000, 1280, 720, &[2]);
    let slides = vec![img.clone(), vid.clone(), img.clone()];
    let out = storyboard_output(&slides);
    assert_eq!(out, (3000, 2000));
    let d = VideoDocument::new_storyboard(
        slides,
        out,
        StoryboardDefaults {
            image_us: 3_000_000,
            ..Default::default()
        },
    );
    d.check().unwrap();
    assert!(d.is_storyboard());
    assert_eq!(
        layout(&d, 0),
        vec![
            l("a", 0, 3_000_000, 0, false),
            l("v", 3_000_000, 5_000_000, 0, false),
            l("a#2", 5_000_000, 8_000_000, 0, false),
        ]
    );
    assert_eq!(d.media("a#2").unwrap().instance_of.as_deref(), Some("a"));
    assert_eq!(d.tracks.len(), 2);
    assert_eq!(d.tracks[1].kind, TrackKind::Audio);
    assert_eq!(layout(&d, 1), vec![l("v", 3_000_000, 5_000_000, 0, false)]);
    assert_eq!(d.tracks[1].clips[0].stream, Some(1));
    assert_eq!(d.linked(d.tracks[0].clips[1].id).len(), 2);
    assert_eq!((d.output.width_px, d.output.height_px), (3000, 2000));
    assert_eq!(d.annotations.next_id, d.next_id);
    // Audio media are left out; the output follows the cap.
    let d = VideoDocument::new_storyboard(
        vec![Media::voice("x", "x.m4a", 1_000_000)],
        (1920, 1080),
        StoryboardDefaults::default(),
    );
    assert!(d.tracks[0].clips.is_empty());
    assert_eq!(
        storyboard_output(&[Media::image("big", "b.png", 7680, 4320)]),
        (3840, 2160)
    );
    assert_eq!(
        storyboard_output(&[Media::image("tall", "t.png", 1081, 4001)]),
        (582, 2160)
    );
    assert_eq!(storyboard_output(&[]), (1920, 1080));
}

#[test]
fn reorder_moves_linked_sound_and_closes_up() {
    let mut d = board();
    // [s1 0-3, s2 3-7 (+audio), hold 7-8, s1#2 8-10] -> s1#2 first.
    d.apply(&cmd(r#"{"op":"reorder","clip":8,"index":0}"#))
        .unwrap();
    assert_eq!(
        layout(&d, 0),
        vec![
            l("s1#2", 0, 2_000_000, 0, false),
            l("s1", 2_000_000, 5_000_000, 0, false),
            l("s2", 5_000_000, 9_000_000, 0, false),
            l("s2", 9_000_000, 10_000_000, 4_000_000, true),
        ]
    );
    assert_eq!(layout(&d, 1), vec![l("s2", 5_000_000, 9_000_000, 0, false)]);
    // The voice never moves.
    assert_eq!(d.tracks[2], board().tracks[2]);
    // Annotations stay in their media's time.
    assert_eq!(d.annotations, board().annotations);
    assert_eq!(d.visible_annotations(1_000_000), vec![ObjectId(12)]);
    // Same position: no undo step.
    let mut h = History::new(board());
    h.apply(&cmd(r#"{"op":"reorder","clip":4,"index":0}"#))
        .unwrap();
    assert!(!h.can_undo());
    // Only video clips are slides.
    assert!(
        board()
            .apply(&cmd(r#"{"op":"reorder","clip":6,"index":0}"#))
            .is_err()
    );
}

#[test]
fn add_media_inserts_with_ripple_and_appends_to_recordings() {
    let mut d = board();
    let a = d
        .apply(&VideoCommand::AddMedia {
            media: vec![Media::video("w", "w.mp4", 1_000_000, 640, 480, &[1])],
            at_index: Some(1),
            image_us: None,
        })
        .unwrap();
    assert_eq!(
        layout(&d, 0),
        vec![
            l("s1", 0, 3_000_000, 0, false),
            l("w", 3_000_000, 4_000_000, 0, false),
            l("s2", 4_000_000, 8_000_000, 0, false),
            l("s2", 8_000_000, 9_000_000, 4_000_000, true),
            l("s1#2", 9_000_000, 11_000_000, 0, false),
        ]
    );
    // w's sound goes on the slide-sound track; s2's sound followed s2.
    assert_eq!(
        layout(&d, 1),
        vec![
            l("w", 3_000_000, 4_000_000, 0, false),
            l("s2", 4_000_000, 8_000_000, 0, false)
        ]
    );
    assert!(!a.touched.is_empty());
    // An image at the end, default 5 s, a taken id becomes an instance.
    d.apply(&cmd(
        r#"{"op":"add_media","media":[{"id":"s1","path":"media/3f2a9c.png","kind":"image","duration_us":0,"width_px":2880,"height_px":1800}]}"#,
    ))
    .unwrap();
    let last = d.tracks[0].clips.last().unwrap();
    assert_eq!(
        (last.media.as_str(), last.start_us, last.len_us()),
        ("s1#3", 11_000_000, 5_000_000)
    );
    // Audio is not a slide; a too short image is refused.
    assert!(
        d.clone()
            .apply(&VideoCommand::AddMedia {
                media: vec![Media::voice("x", "x.m4a", 1_000_000)],
                at_index: None,
                image_us: None
            })
            .is_err()
    );
    assert!(
        d.clone()
            .apply(&VideoCommand::AddMedia {
                media: vec![Media::image("y", "y.png", 10, 10)],
                at_index: None,
                image_us: Some(10)
            })
            .is_err()
    );
    // On a recording: after the end, sound on a new role-less track.
    let mut rec = VideoDocument::from_json(RECORDING_VOICE).unwrap();
    rec.apply(&VideoCommand::AddMedia {
        media: vec![Media::video("clip", "c.mov", 2_000_000, 1280, 720, &[2])],
        at_index: None,
        image_us: None,
    })
    .unwrap();
    assert_eq!(
        layout(&rec, 0),
        vec![
            l("recording", 0, 10_000_000, 0, false),
            l("clip", 10_000_000, 12_000_000, 0, false)
        ]
    );
    let t = rec.tracks.last().unwrap();
    assert_eq!((t.kind, t.role), (TrackKind::Audio, None));
    assert_eq!(t.clips[0].start_us, 10_000_000);
    // The primary's annotations and maps are unchanged.
    assert_eq!(rec.visible_annotations(3_000_000), vec![ObjectId(7)]);
    assert_eq!(rec.timeline_to_source(11_000_000), None);
    assert_eq!(
        rec.timeline_to_source_in("clip", 11_000_000),
        Some(1_000_000)
    );
}

#[test]
fn remove_slide_and_slide_duration_ripple_with_partners() {
    let mut d = board();
    d.apply(&cmd(r#"{"op":"remove_slide","clip":4}"#)).unwrap();
    assert_eq!(
        layout(&d, 0),
        vec![
            l("s2", 0, 4_000_000, 0, false),
            l("s2", 4_000_000, 5_000_000, 4_000_000, true),
            l("s1#2", 5_000_000, 7_000_000, 0, false),
        ]
    );
    assert_eq!(layout(&d, 1), vec![l("s2", 0, 4_000_000, 0, false)]);
    let mut d = board();
    d.apply(&cmd(r#"{"op":"remove_slide","clip":5}"#)).unwrap();
    assert!(d.tracks[1].clips.is_empty());
    assert_eq!(d.tracks[0].clips[1].start_us, 3_000_000);

    let mut d = board();
    d.apply(&cmd(
        r#"{"op":"slide_duration","clip":4,"duration_us":1000000}"#,
    ))
    .unwrap();
    assert_eq!(
        layout(&d, 0),
        vec![
            l("s1", 0, 1_000_000, 0, false),
            l("s2", 1_000_000, 5_000_000, 0, false),
            l("s2", 5_000_000, 6_000_000, 4_000_000, true),
            l("s1#2", 6_000_000, 8_000_000, 0, false),
        ]
    );
    assert_eq!(layout(&d, 1), vec![l("s2", 1_000_000, 5_000_000, 0, false)]);
    assert_eq!(d.tracks[2], board().tracks[2]);
    // A hold is retimed too; a playing video clip is not.
    d.apply(&cmd(
        r#"{"op":"slide_duration","clip":7,"duration_us":2000000}"#,
    ))
    .unwrap();
    assert_eq!(d.tracks[0].clips[3].start_us, 7_000_000);
    assert!(
        d.apply(&cmd(
            r#"{"op":"slide_duration","clip":5,"duration_us":2000000}"#
        ))
        .is_err()
    );
    assert!(
        d.apply(&cmd(r#"{"op":"slide_duration","clip":4,"duration_us":10}"#))
            .is_err()
    );
}

#[test]
fn notes_fill_background_and_storyboard_annotations() {
    let mut d = board();
    d.apply(&cmd(r#"{"op":"notes","clip":8,"notes":"x"}"#))
        .unwrap();
    assert_eq!(d.clip(8).unwrap().1.notes.as_deref(), Some("x"));
    d.apply(&cmd(r#"{"op":"notes","clip":8,"notes":""}"#))
        .unwrap();
    assert_eq!(d.clip(8).unwrap().1.notes, None);
    d.apply(&cmd(r#"{"op":"fill","clip":4,"fill":true}"#))
        .unwrap();
    assert!(d.clip(4).unwrap().1.fill);
    d.apply(&cmd(r##"{"op":"background","color":"#336699"}"##))
        .unwrap();
    assert_eq!(d.background, Color::rgb(0x33, 0x66, 0x99));
    // An annotation in a storyboard needs a media that exists.
    let add = r#"{"kind":"add","shape":{"kind":"step","center":{"x":5,"y":5}}}"#;
    assert!(
        d.clone()
            .apply(&cmd(&format!(r#"{{"op":"annot","command":{add}}}"#)))
            .is_err()
    );
    assert!(
        d.clone()
            .apply(&cmd(&format!(
                r#"{{"op":"annot","media":"nope","command":{add}}}"#
            )))
            .is_err()
    );
    let a = d
        .apply(&cmd(&format!(
            r#"{{"op":"annot","media":"s1#2","command":{add},"in_us":0,"out_us":1000000}}"#
        )))
        .unwrap();
    let id = ObjectId(a.touched[0]);
    assert_eq!(d.annotation_media(id), Some("s1#2"));
    assert_eq!(d.annotation_span(id), vec![(8_000_000, 9_000_000)]);
    // On a recording, naming the primary stores nothing (M3 shape).
    let mut rec = VideoDocument::from_json(RECORDING_VOICE).unwrap();
    let a = rec
        .apply(&cmd(&format!(
            r#"{{"op":"annot","media":"recording","command":{add}}}"#
        )))
        .unwrap();
    assert_eq!(
        rec.annotations
            .object(ObjectId(a.touched[0]))
            .unwrap()
            .media,
        None
    );
}

#[test]
fn storyboard_output_and_crop_keep_the_frame_the_output() {
    let mut d = board();
    d.apply(&cmd(
        r#"{"op":"set_output","width_px":1280,"height_px":720}"#,
    ))
    .unwrap();
    assert_eq!((d.output.width_px, d.output.height_px), (1280, 720));
    assert_eq!(d.frame_rect(), Rect::new(0.0, 0.0, 1280.0, 720.0));
    assert_eq!(d.camera.base, Rect::new(0.0, 0.0, 1280.0, 720.0));
    assert_eq!(d.camera.keys[1].rect, Rect::new(320.0, 180.0, 640.0, 360.0));
    // Another aspect: square output, pictures refit.
    d.apply(&cmd(
        r#"{"op":"set_output","width_px":1080,"height_px":1080}"#,
    ))
    .unwrap();
    assert_eq!(d.frame_rect(), Rect::new(0.0, 0.0, 1080.0, 1080.0));
    assert_eq!(
        d.media_rect("s2", false),
        Some(Rect::new(0.0, 236.25, 1080.0, 607.5))
    );
    d.apply(&cmd(
        r#"{"op":"camera_base","rect":{"x":0,"y":0,"w":540,"h":540}}"#,
    ))
    .unwrap();
    assert_eq!((d.output.width_px, d.output.height_px), (1080, 1080));
    assert_eq!(d.camera.base, Rect::new(0.0, 0.0, 540.0, 540.0));
}

#[test]
fn place_voice_overwrites_and_never_ripples() {
    let mut d = board();
    let before = d.clone();
    d.apply(&VideoCommand::PlaceVoice {
        media: Media::voice("v2", "media/voice-2.m4a", 2_000_000),
        at_us: 1_000_000,
        overwrite: true,
        track: None,
    })
    .unwrap();
    assert_eq!(
        layout(&d, 2),
        vec![
            l("voice-1", 0, 1_000_000, 0, false),
            l("v2", 1_000_000, 3_000_000, 0, false),
            l("voice-1", 3_000_000, 10_000_000, 3_000_000, false),
        ]
    );
    assert_eq!(d.tracks[..2], before.tracks[..2]);
    // Without overwrite an overlap is refused; past the end it is placed.
    let mut e = d.clone();
    assert!(matches!(
        e.apply(&VideoCommand::PlaceVoice {
            media: Media::voice("v3", "v3.m4a", 1_000_000),
            at_us: 500_000,
            overwrite: false,
            track: None,
        }),
        Err(TimelineError::Overlap { .. })
    ));
    // Covering whole clips removes them.
    d.apply(&VideoCommand::PlaceVoice {
        media: Media::voice("v4", "v4.m4a", 11_000_000),
        at_us: 0,
        overwrite: true,
        track: None,
    })
    .unwrap();
    assert_eq!(layout(&d, 2), vec![l("v4", 0, 11_000_000, 0, false)]);
    // A reused id with another file is refused; the same media is fine.
    assert!(
        d.clone()
            .apply(&VideoCommand::PlaceVoice {
                media: Media::voice("v4", "other.m4a", 1_000_000),
                at_us: 20_000_000,
                overwrite: true,
                track: None,
            })
            .is_err()
    );
    // A recording without a voice track gets one, after the others.
    let mut rec = VideoDocument::from_json(M3).unwrap();
    rec.apply(&VideoCommand::PlaceVoice {
        media: Media::voice("v1", "media/voice-1.m4a", 1_000_000),
        at_us: 2_000_000,
        overwrite: true,
        track: None,
    })
    .unwrap();
    let t = rec.tracks.last().unwrap();
    assert_eq!(t.role, Some(AudioRole::Voice));
    assert_eq!(rec.tracks.len(), 4);
}

#[test]
fn narration_builds_the_timeline_the_sample_describes() {
    let cmds: Vec<serde_json::Value> = serde_json::from_str(COMMANDS).unwrap();
    let narration: VideoCommand = serde_json::from_value(cmds[13].clone()).unwrap();
    let mut h = History::new(board());
    let applied = h.apply(&narration).unwrap();
    assert!(!applied.touched.is_empty());
    let d = h.document().clone();
    assert_eq!(
        layout(&d, 0),
        vec![
            l("s1", 0, 4_000_000, 0, false),
            l("s2", 4_000_000, 8_000_000, 0, false),
            l("s2", 8_000_000, 9_500_000, 4_000_000, true),
            l("s1#3", 9_500_000, 11_800_000, 0, false),
        ]
    );
    assert_eq!(layout(&d, 1), vec![l("s2", 4_000_000, 8_000_000, 0, false)]);
    // The slide's sound keeps its gain; notes and fill come from the plan.
    assert_eq!(d.tracks[1].clips[0].gain_db, -6.0);
    assert_eq!(
        d.tracks[0].clips[0].notes.as_deref(),
        Some("What we are building today.")
    );
    assert_eq!(d.linked(d.tracks[0].clips[1].id).len(), 2);
    assert_eq!(
        layout(&d, 2),
        vec![l("voice-4", 0, 11_960_000, 40_000, false)]
    );
    assert_eq!(d.media("s1#3").unwrap().instance_of.as_deref(), Some("s1"));
    // Live annotations, in their showing's source time.
    let live: Vec<_> = d
        .annotations
        .objects
        .iter()
        .filter(|o| o.id.0 >= 13)
        .map(|o| {
            (
                o.media.clone().unwrap(),
                o.in_us.unwrap(),
                o.out_us.unwrap(),
            )
        })
        .collect();
    assert!(live.contains(&("s1".into(), 1_200_000, 4_000_000)));
    assert!(live.contains(&("s2".into(), 4_000_000, 5_500_000)));
    assert!(live.contains(&("s1#3".into(), 500_000, 2_300_000)));
    // Annotation 10 (on s1 before the pass) is copied onto the revisit.
    assert!(live.contains(&("s1#3".into(), 500_000, 3_000_000)));
    assert_eq!(live.len(), 4);
    // The arrow drawn during the hold shows there, and only there.
    let arrow = d
        .annotations
        .objects
        .iter()
        .find(|o| o.media.as_deref() == Some("s2") && o.in_us == Some(4_000_000))
        .unwrap()
        .id;
    assert_eq!(d.annotation_span(arrow), vec![(8_000_000, 9_500_000)]);
    // One undo step back to the plan.
    assert!(h.undo());
    let mut plan = board();
    // Ids keep growing across undo, so none is ever reused.
    plan.next_id = h.document().next_id;
    plan.annotations.next_id = h.document().annotations.next_id;
    assert_eq!(h.document(), &plan);
    assert!(!h.can_undo());
}

#[test]
fn narration_refuses_bad_passes_and_recordings() {
    let d = board();
    let take = |shown: Vec<Shown>| VideoCommand::Narration {
        take: NarrationTake {
            voice: None,
            voice_offset_us: 0,
            shown,
            annotations: vec![],
        },
    };
    let s = |m: &str, a: i64, b: i64| Shown {
        media: m.into(),
        from_us: a,
        to_us: b,
        source_in_us: 0,
    };
    assert!(d.clone().apply(&take(vec![])).is_err());
    assert!(
        d.clone()
            .apply(&take(vec![s("nope", 0, 1_000_000)]))
            .is_err()
    );
    assert!(
        d.clone()
            .apply(&take(vec![s("voice-1", 0, 1_000_000)]))
            .is_err()
    );
    assert!(
        d.clone()
            .apply(&take(vec![
                s("s1", 0, 2_000_000),
                s("s2", 1_000_000, 3_000_000)
            ]))
            .is_err()
    );
    assert!(d.clone().apply(&take(vec![s("s1", 5, 5)])).is_err());
    let rec = VideoDocument::from_json(RECORDING_VOICE).unwrap();
    assert!(
        rec.clone()
            .apply(&take(vec![s("recording", 0, 1_000_000)]))
            .is_err()
    );
    // A clip slide started from its in point, shorter than the file: trimmed, no hold.
    let mut e = d.clone();
    e.apply(&take(vec![Shown {
        media: "s2".into(),
        from_us: 0,
        to_us: 1_500_000,
        source_in_us: 2_000_000,
    }]))
    .unwrap();
    assert_eq!(layout(&e, 0), vec![l("s2", 0, 1_500_000, 2_000_000, false)]);
    // An annotation on a media not shown is refused.
    let mut bad = NarrationTake {
        voice: None,
        voice_offset_us: 0,
        shown: vec![s("s1", 0, 1_000_000)],
        annotations: vec![],
    };
    bad.annotations.push(LiveAnnotation {
        media: "s2".into(),
        object: d.annotations.objects[0].clone(),
        in_us: 0,
        out_us: 10,
    });
    assert!(d.build_narration(&bad).is_err());
}
