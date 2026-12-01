//! The M4 contract's shapes (`docs/notes/WAVE_20261201002821.md`).

use super::*;

#[test]
fn m4_item_and_settings_shapes() {
    pin(&CaptureKind::Storyboard, r#""storyboard""#);
    pin(&SourceKind::Import, r#""import""#);
    pin(&LibraryChange::Imported, r#""imported""#);
    let imported = CaptureItem {
        kind: CaptureKind::Storyboard,
        source: CaptureSource {
            kind: SourceKind::Import,
            app: None,
            window_title: None,
            display: None,
            original_name: Some("photo.heic".into()),
        },
        slides: Some(3),
        ..item()
    };
    let json = serde_json::to_string(&imported).unwrap();
    assert!(
        json.contains(r#""source":{"kind":"import","original_name":"photo.heic"}"#)
            && json.ends_with(r#""recovered":false,"slides":3}"#),
        "{json}"
    );
    assert_eq!(
        serde_json::from_str::<CaptureItem>(&json).unwrap(),
        imported
    );

    // An M3 settings file takes the M4 defaults.
    let m3 = SETTINGS.replace(
        r#","slide_image_ms":5000,"voice_preroll_ms":2000,"voice_mute_track":true,"narrate_display":null"#,
        "",
    );
    let base = settings();
    let read = base
        .patched(&serde_json::from_str(&m3).unwrap(), false)
        .unwrap();
    assert_eq!(read, base);
    let patched = base
        .patched(
            &serde_json::json!({"narrate_display": 2, "voice_preroll_ms": 0}),
            true,
        )
        .unwrap();
    assert_eq!(patched.narrate_display, Some(2));
    assert_eq!(patched.voice_preroll_ms, 0);
    for bad in [
        serde_json::json!({"slide_image_ms": 0}),
        serde_json::json!({"voice_preroll_ms": 10_001}),
        serde_json::json!({"voice_mute_track": null}),
    ] {
        assert!(base.patched(&bad, true).is_err(), "{bad}");
    }
}

#[test]
fn import_and_storyboard_shapes() {
    pin(
        &LibraryImportRequest {
            paths: vec!["/tmp/a.png".into()],
            open_in: None,
        },
        r#"{"paths":["/tmp/a.png"]}"#,
    );
    pin(
        &LibraryImportRequest {
            paths: vec![],
            open_in: Some(4),
        },
        r#"{"paths":[],"open_in":4}"#,
    );
    pin(
        &ImportResult {
            items: vec![],
            failed: vec![ImportFailure {
                path: "/tmp/a.pdf".into(),
                code: ErrorCode::UnsupportedFormat,
                message: "pdf".into(),
            }],
        },
        r#"{"items":[],"failed":[{"path":"/tmp/a.pdf","code":"unsupported_format","message":"pdf"}]}"#,
    );
    pin(
        &StoryboardCreateRequest {
            ids: vec!["01A".into(), "01B".into()],
            title: None,
        },
        r#"{"ids":["01A","01B"]}"#,
    );
    pin(
        &VideoAddMediaRequest {
            session: 2,
            ids: vec!["01A".into()],
            at_index: Some(1),
        },
        r#"{"session":2,"ids":["01A"],"at_index":1}"#,
    );
}

#[test]
fn voice_and_narrate_shapes() {
    pin(
        &VoiceStartRequest {
            session: 2,
            at_us: None,
            out_us: Some(5_000_000),
            preroll_ms: None,
        },
        r#"{"session":2,"out_us":5000000}"#,
    );
    pin(
        &VoiceState {
            session: 2,
            state: VoicePhase::Preroll,
            at_us: 1_000_000,
            out_us: None,
            playhead_us: 0,
            elapsed_ms: 0,
            level_dbfs: None,
        },
        r#"{"session":2,"state":"preroll","at_us":1000000,"playhead_us":0,"elapsed_ms":0}"#,
    );
    pin(
        &NarrateStartRequest {
            session: 2,
            texture: 9,
            countdown_s: Some(0),
        },
        r#"{"session":2,"texture":9,"countdown_s":0}"#,
    );
    let state = NarrateState {
        session: 2,
        state: NarratePhase::Live,
        slide: 1,
        slides: 4,
        elapsed_ms: 2500,
        slide_elapsed_ms: 500,
        notes: Some("say hi".into()),
        next_notes: None,
        annotations: 2,
        level_dbfs: Some(-20.0),
        countdown_ms: None,
    };
    pin(
        &state,
        concat!(
            r#"{"session":2,"state":"live","slide":1,"slides":4,"elapsed_ms":2500,"#,
            r#""slide_elapsed_ms":500,"notes":"say hi","annotations":2,"level_dbfs":-20.0}"#
        ),
    );
    pin(
        &NarrateAnnotReply {
            state: NarrateState {
                state: NarratePhase::Paused,
                notes: None,
                level_dbfs: None,
                countdown_ms: None,
                ..state.clone()
            },
            touched: vec![7],
        },
        concat!(
            r#"{"state":{"session":2,"state":"paused","slide":1,"slides":4,"elapsed_ms":2500,"#,
            r#""slide_elapsed_ms":500,"annotations":2},"touched":[7]}"#
        ),
    );
    pin(
        &NarrateAnnotRequest {
            session: 2,
            command: Command::Remove {
                id: showoff_annot::ObjectId(3),
            },
            gesture: Some(1),
        },
        r#"{"session":2,"command":{"kind":"remove","id":3},"gesture":1}"#,
    );
    pin(
        &NarrateHitTestRequest {
            session: 2,
            point: PixelPoint::new(1.0, 2.0),
            tolerance: 3.0,
        },
        r#"{"session":2,"point":{"x":1.0,"y":2.0},"tolerance":3.0}"#,
    );
}

#[test]
fn m4_event_shapes() {
    pin_event(
        Event::LibraryImportProgress {
            done: 1,
            total: 3,
            path: "/tmp/b.mov".into(),
            bytes_done: 10,
            bytes_total: 20,
        },
        concat!(
            r#"{"k":"evt","t":"library.import_progress","v":{"done":1,"total":3,"#,
            r#""path":"/tmp/b.mov","bytes_done":10,"bytes_total":20}}"#
        ),
    );
    pin_event(
        Event::VoiceState { state: None },
        r#"{"k":"evt","t":"voice.state","v":{"state":null}}"#,
    );
    pin_event(
        Event::NarrateState { state: None },
        r#"{"k":"evt","t":"narrate.state","v":{"state":null}}"#,
    );
    pin_event(
        Event::LibraryChanged {
            reason: LibraryChange::Imported,
            id: Some("01J".into()),
        },
        r#"{"k":"evt","t":"library.changed","v":{"reason":"imported","id":"01J"}}"#,
    );
}
