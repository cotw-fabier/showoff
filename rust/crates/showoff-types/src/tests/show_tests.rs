//! The M5 contract's shapes (`docs/notes/WAVE_20261201054417.md`).

use super::*;

fn state() -> ShowState {
    ShowState {
        show: 3,
        id: "01S".into(),
        state: ShowPhase::Live,
        scene: "sc2".into(),
        scene_index: 1,
        scenes: 4,
        scene_kind: SceneKind::Window,
        stage: StageVisibility::Hidden,
        activate_pid: Some(812),
        elapsed_ms: 2500,
        scene_elapsed_ms: 400,
        countdown_ms: None,
        sources: vec![ShowSourceStatus {
            angle: "a1".into(),
            label: "Editor".into(),
            fps: 59.5,
            dropped: 0,
            ok: true,
        }],
        annotations: 0,
        level_dbfs: None,
        notes: Some("show the build".into()),
        next_scene: Some("Diagram".into()),
        hotkeys_failed: vec![],
    }
}

#[test]
fn m5_item_and_settings_shapes() {
    pin(&CaptureKind::Show, r#""show""#);
    pin(&LibraryChange::ShowRecorded, r#""show_recorded""#);
    let show = CaptureItem {
        kind: CaptureKind::Show,
        scenes: Some(4),
        ..item()
    };
    let json = serde_json::to_string(&show).unwrap();
    assert!(json.ends_with(r#""recovered":false,"scenes":4}"#), "{json}");
    assert_eq!(serde_json::from_str::<CaptureItem>(&json).unwrap(), show);

    // An M4 settings file takes the M5 defaults.
    let m4 = SETTINGS.replace(
        r#","show_stage_display":null,"show_source_fps":60,"show_countdown_s":3,"show_hotkey_mods":"ctrl+alt""#,
        "",
    );
    assert_ne!(m4, SETTINGS);
    let base = settings();
    let read = base
        .patched(&serde_json::from_str(&m4).unwrap(), false)
        .unwrap();
    assert_eq!(read, base);
    let patched = base
        .patched(
            &serde_json::json!({"show_stage_display": 2, "show_source_fps": 30,
                                "show_countdown_s": 0, "show_hotkey_mods": "cmd+shift"}),
            true,
        )
        .unwrap();
    assert_eq!(patched.show_stage_display, Some(2));
    assert_eq!(patched.show_source_fps, 30);
    assert_eq!(patched.show_countdown_s, 0);
    assert_eq!(patched.show_hotkey_mods, "cmd+shift");
    for bad in [
        serde_json::json!({"show_source_fps": 0}),
        serde_json::json!({"show_source_fps": 61}),
        serde_json::json!({"show_countdown_s": 11}),
        serde_json::json!({"show_hotkey_mods": ""}),
        serde_json::json!({"show_hotkey_mods": "ctrl+x"}),
        serde_json::json!({"show_hotkey_mods": null}),
    ] {
        assert!(base.patched(&bad, true).is_err(), "{bad}");
    }
}

#[test]
fn m5_request_shapes() {
    pin(
        &ShowCreateRequest {
            ids: vec!["01A".into(), "01B".into()],
            title: Some("Demo".into()),
        },
        r#"{"ids":["01A","01B"],"title":"Demo"}"#,
    );
    pin(
        &ShowCreateRequest {
            ids: vec![],
            title: None,
        },
        r#"{"ids":[]}"#,
    );
    pin(
        &ShowEditRequest {
            id: "01S".into(),
            command: serde_json::json!({"op": "remove", "scene": "sc1"}),
        },
        r#"{"id":"01S","command":{"op":"remove","scene":"sc1"}}"#,
    );
    pin(
        &ShowStartRequest {
            id: "01S".into(),
            texture: 9,
            countdown_s: Some(0),
            scene: Some("sc2".into()),
        },
        r#"{"id":"01S","texture":9,"countdown_s":0,"scene":"sc2"}"#,
    );
    pin(
        &ShowStartRequest {
            id: "01S".into(),
            texture: 9,
            countdown_s: None,
            scene: None,
        },
        r#"{"id":"01S","texture":9}"#,
    );
    pin(
        &ShowSwitchRequest {
            show: 3,
            scene: "sc2".into(),
            host_ns: Some(123_456_789),
        },
        r#"{"show":3,"scene":"sc2","host_ns":123456789}"#,
    );
    pin(
        &ShowStepRequest {
            show: 3,
            host_ns: None,
        },
        r#"{"show":3}"#,
    );
    pin(&ShowSessionRef { show: 3 }, r#"{"show":3}"#);
    pin(
        &ShowMarkerRequest {
            show: 3,
            label: Some("here".into()),
        },
        r#"{"show":3,"label":"here"}"#,
    );
    pin(
        &ShowHitTestRequest {
            show: 3,
            point: PixelPoint { x: 1.0, y: 2.0 },
            tolerance: 3.0,
        },
        r#"{"show":3,"point":{"x":1.0,"y":2.0},"tolerance":3.0}"#,
    );
    let annot: ShowAnnotRequest =
        serde_json::from_str(r#"{"show":3,"command":{"kind":"remove","id":3},"gesture":1}"#)
            .unwrap();
    assert_eq!(annot.show, 3);
    assert_eq!(annot.gesture, Some(1));
    pin(
        &AnglesAttachRequest {
            session: 2,
            texture: 7,
            width: None,
        },
        r#"{"session":2,"texture":7}"#,
    );
}

#[test]
fn m5_reply_shapes() {
    pin(
        &state(),
        concat!(
            r#"{"show":3,"id":"01S","state":"live","scene":"sc2","scene_index":1,"scenes":4,"#,
            r#""scene_kind":"window","stage":"hidden","activate_pid":812,"elapsed_ms":2500,"#,
            r#""scene_elapsed_ms":400,"sources":[{"angle":"a1","label":"Editor","fps":59.5,"#,
            r#""dropped":0,"ok":true}],"annotations":0,"notes":"show the build","#,
            r#""next_scene":"Diagram","hotkeys_failed":[]}"#
        ),
    );
    pin(
        &ShowInfo {
            id: "01S".into(),
            plan: serde_json::json!({"version": 1}),
            scenes: vec![
                SceneAvailability {
                    scene: "sc1".into(),
                    available: true,
                    reason: None,
                },
                SceneAvailability {
                    scene: "sc2".into(),
                    available: false,
                    reason: Some("the window is closed".into()),
                },
            ],
            recorded: false,
            duration_us: None,
        },
        concat!(
            r#"{"id":"01S","plan":{"version":1},"scenes":[{"scene":"sc1","available":true},"#,
            r#"{"scene":"sc2","available":false,"reason":"the window is closed"}],"recorded":false}"#
        ),
    );
    let result = ShowResult {
        item: CaptureItem {
            kind: CaptureKind::Show,
            ..item()
        },
        duration_us: 5_000_000,
        sources: 2,
    };
    let json = serde_json::to_string(&result).unwrap();
    assert!(
        json.ends_with(r#","duration_us":5000000,"sources":2}"#),
        "{json}"
    );
    assert_eq!(serde_json::from_str::<ShowResult>(&json).unwrap(), result);
    pin(
        &AnglesInfo {
            angles: vec![AngleTile {
                angle: "a1".into(),
                label: "Editor".into(),
                rect: TextureRect {
                    x: 0,
                    y: 0,
                    width: 480,
                    height: 270,
                },
            }],
            width: 960,
            height: 540,
        },
        r#"{"angles":[{"angle":"a1","label":"Editor","rect":{"x":0,"y":0,"width":480,"height":270}}],"width":960,"height":540}"#,
    );
    let reply = ShowAnnotReply {
        state: state(),
        touched: vec![7],
    };
    let json = serde_json::to_string(&reply).unwrap();
    assert!(json.ends_with(r#""touched":[7]}"#), "{json}");
}

#[test]
fn m5_events() {
    pin_event(
        Event::ShowState { state: None },
        r#"{"k":"evt","t":"show.state","v":{"state":null}}"#,
    );
    pin_event(
        Event::LibraryChanged {
            reason: LibraryChange::ShowRecorded,
            id: Some("01S".into()),
        },
        r#"{"k":"evt","t":"library.changed","v":{"reason":"show_recorded","id":"01S"}}"#,
    );
    assert!(SceneKind::Region.is_live() && !SceneKind::Clip.is_live());
}
