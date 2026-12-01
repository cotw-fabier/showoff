//! The M6 contract's shapes (`docs/notes/WAVE_20261201065826.md`).

use super::*;
use showoff_annot::Color;

fn state() -> LiveState {
    LiveState {
        state: LiveMode::Drawing,
        tool: "pen".into(),
        color: Color::RED,
        width: 6.0,
        fade: false,
        pointer: LivePointer::None,
        objects: 2,
        can_undo: true,
        can_redo: false,
        recording: false,
        hotkeys_failed: vec![],
        editing_text: None,
    }
}

const STATE: &str = concat!(
    r##"{"state":"drawing","tool":"pen","color":"#ff3b30ff","width":6.0,"fade":false,"##,
    r##""pointer":"none","objects":2,"can_undo":true,"can_redo":false,"recording":false,"##,
    r##""hotkeys_failed":[]}"##
);

#[test]
fn live_state_and_events() {
    pin(&state(), STATE);
    let editing = LiveState {
        state: LiveMode::Pointing,
        pointer: LivePointer::Laser,
        recording: true,
        hotkeys_failed: vec!["ctrl+alt+KeyQ".into()],
        editing_text: Some(7),
        ..state()
    };
    let json = serde_json::to_string(&editing).unwrap();
    assert!(json.contains(r#""state":"pointing""#), "{json}");
    assert!(json.contains(r#""pointer":"laser""#), "{json}");
    assert!(json.ends_with(r#""hotkeys_failed":["ctrl+alt+KeyQ"],"editing_text":7}"#));
    for (p, s) in [
        (LivePointer::None, "none"),
        (LivePointer::Laser, "laser"),
        (LivePointer::Spotlight, "spotlight"),
        (LivePointer::Lens, "lens"),
    ] {
        pin(&p, &format!("\"{s}\""));
    }
    pin_event(
        Event::LiveState { state: None },
        r#"{"k":"evt","t":"live.state","v":{"state":null}}"#,
    );
    pin_event(
        Event::LiveState {
            state: Some(state()),
        },
        &format!(r#"{{"k":"evt","t":"live.state","v":{{"state":{STATE}}}}}"#),
    );
}

#[test]
fn live_scene_and_geometry() {
    let scene = LiveScene {
        objects: vec![
            LiveSceneObject {
                id: 3,
                owner: Some(LiveOwner::Window(812)),
                prims: vec![serde_json::json!({"kind":"polygon",
                    "points":[[10.0,10.0],[20.0,10.0],[20.0,16.0]],"fill":"#ff3b30ff"})],
                fade: Some(LiveFade {
                    start_ms: 120,
                    hold_ms: 2500,
                    out_ms: 500,
                }),
            },
            LiveSceneObject {
                id: 4,
                owner: Some(LiveOwner::Display(1)),
                prims: vec![],
                fade: None,
            },
        ],
        selection: vec![3],
    };
    pin(
        &scene,
        concat!(
            r##"{"objects":[{"id":3,"owner":{"window":812},"prims":[{"fill":"#ff3b30ff","##,
            r##""kind":"polygon","points":[[10.0,10.0],[20.0,10.0],[20.0,16.0]]}],"##,
            r##""fade":{"start_ms":120,"hold_ms":2500,"out_ms":500}},"##,
            r##"{"id":4,"owner":{"display":1},"prims":[]}],"selection":[3]}"##
        ),
    );
    pin_event(
        Event::LiveScene(LiveScene::default()),
        r#"{"k":"evt","t":"live.scene","v":{"objects":[],"selection":[]}}"#,
    );
    pin_event(
        Event::LiveGeometry(LiveGeometry {
            windows: vec![LiveWindowGeometry {
                window: 812,
                dx: 40.0,
                dy: -12.5,
                visible: true,
                clip: vec![LiveRect {
                    x: 100.0,
                    y: 80.0,
                    width: 640.0,
                    height: 400.0,
                }],
            }],
        }),
        concat!(
            r#"{"k":"evt","t":"live.geometry","v":{"windows":[{"window":812,"dx":40.0,"#,
            r#""dy":-12.5,"visible":true,"clip":[{"x":100.0,"y":80.0,"width":640.0,"#,
            r#""height":400.0}]}]}}"#
        ),
    );
}

#[test]
fn live_requests() {
    pin(&LiveStartRequest::default(), "{}");
    pin(
        &LiveStartRequest {
            mode: Some(LiveMode::Pointing),
            pointer: Some(LivePointer::Spotlight),
        },
        r#"{"mode":"pointing","pointer":"spotlight"}"#,
    );
    pin(
        &LiveModeRequest {
            mode: LiveMode::Drawing,
        },
        r#"{"mode":"drawing"}"#,
    );
    pin(
        &LiveToolRequest {
            tool: Some("arrow".into()),
            color: Some(Color::BLUE),
            width: Some(4.0),
            fade: Some(true),
            pointer: Some(LivePointer::Lens),
        },
        r##"{"tool":"arrow","color":"#0a84ffff","width":4.0,"fade":true,"pointer":"lens"}"##,
    );
    pin(
        &LiveGestureRequest {
            phase: GesturePhase::Move,
            point: PixelPoint { x: 10.0, y: 20.5 },
            host_ns: 123_456_789,
            shift: true,
            alt: false,
        },
        r#"{"phase":"move","point":{"x":10.0,"y":20.5},"host_ns":123456789,"shift":true}"#,
    );
    pin(
        &LiveGestureReply {
            state: state(),
            scene_changed: true,
        },
        &format!(r#"{{"state":{STATE},"scene_changed":true}}"#),
    );
    let annot: LiveAnnotRequest =
        serde_json::from_str(r#"{"command":{"kind":"move","id":3,"dx":4,"dy":-2},"gesture":9}"#)
            .unwrap();
    assert_eq!(annot.gesture, Some(9));
    assert!(matches!(
        annot.command,
        LiveCommand::Annot(Command::Move { .. })
    ));
    pin(
        &LiveAnnotRequest {
            command: LiveCommand::SetText(LiveSetText {
                kind: SetTextKind::SetText,
                id: 7,
                text: "Hello".into(),
            }),
            gesture: None,
        },
        r#"{"command":{"kind":"set_text","id":7,"text":"Hello"}}"#,
    );
    assert!(
        serde_json::from_str::<LiveAnnotRequest>(r#"{"command":{"kind":"set_text","id":7}}"#)
            .is_err()
    );
    pin(
        &LiveAnnotRequest {
            command: LiveCommand::EditText(LiveEditText {
                kind: EditTextKind::EditText,
                id: 7,
            }),
            gesture: None,
        },
        r#"{"command":{"kind":"edit_text","id":7}}"#,
    );
    pin(
        &LiveAnnotReply {
            state: state(),
            touched: vec![3],
        },
        &format!(r#"{{"state":{STATE},"touched":[3]}}"#),
    );
    pin(
        &LiveHitTestRequest {
            point: PixelPoint { x: 1.0, y: 2.0 },
            tolerance: 3.0,
        },
        r#"{"point":{"x":1.0,"y":2.0},"tolerance":3.0}"#,
    );
    pin(
        &LivePointerRequest {
            point: PixelPoint { x: 1.0, y: 2.0 },
            host_ns: 5,
        },
        r#"{"point":{"x":1.0,"y":2.0},"host_ns":5}"#,
    );
    pin(
        &LiveLensRequest {
            on: true,
            display: Some(1),
            token: Some(42),
        },
        r#"{"on":true,"display":1,"token":42}"#,
    );
    pin(
        &LiveLensReply {
            token: 42,
            width: 3024,
            height: 1964,
        },
        r#"{"token":42,"width":3024,"height":1964}"#,
    );
}

#[test]
fn live_settings() {
    let base = settings();
    // An M5 settings file takes the M6 defaults.
    let tail = concat!(
        r#","live_draw_shortcut":"ctrl+alt+a","live_fade":false,"live_fade_hold_ms":2500,"#,
        r##""live_fade_out_ms":500,"live_color":"#ff3b30ff","live_width":6.0,"live_lens_zoom":2.0,"##,
        r#""live_lens_size":280,"live_spotlight_size":220,"live_keep_in_recording":true"#
    );
    let m5 = SETTINGS.replace(tail, "");
    assert_ne!(m5, SETTINGS);
    let read = base
        .patched(&serde_json::from_str(&m5).unwrap(), false)
        .unwrap();
    assert_eq!(read, base);
    let patched = base
        .patched(
            &serde_json::json!({"live_fade": true, "live_color": "#0a84ff",
                                "live_width": 3, "live_lens_zoom": 4}),
            true,
        )
        .unwrap();
    assert!(patched.live_fade);
    assert_eq!(patched.live_color, Color::BLUE);
    assert_eq!(patched.live_width, 3.0);
    for bad in [
        serde_json::json!({"live_draw_shortcut": ""}),
        serde_json::json!({"live_fade_hold_ms": 50}),
        serde_json::json!({"live_fade_out_ms": 10001}),
        serde_json::json!({"live_width": 0.5}),
        serde_json::json!({"live_lens_zoom": 1.0}),
        serde_json::json!({"live_lens_size": 10}),
        serde_json::json!({"live_spotlight_size": 2000}),
        serde_json::json!({"live_color": "red"}),
    ] {
        assert!(base.patched(&bad, true).is_err(), "{bad}");
    }
}
