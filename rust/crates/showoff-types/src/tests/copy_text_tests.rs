//! Wave 20261203081857: copy text from a capture (`capture.text`,
//! `copy_text`, `text_lines`, `still_copy_text`, `shortcut_text_open`).

use super::*;

#[test]
fn capture_text_is_op_43() {
    assert_eq!(Op::CaptureText as u32, 43);
    assert_eq!(Op::from_name("capture.text"), Some(Op::CaptureText));
    assert_eq!(Op::from_code(43), Some(Op::CaptureText));
}

#[test]
fn capture_text_request_shapes() {
    // A fresh capture; `copy` is always written and defaults to true.
    pin(
        &CaptureTextRequest {
            target: Some(Target::Region {
                display: 1,
                rect: rect(),
            }),
            id: None,
            copy: true,
        },
        &format!(r#"{{"target":{{"kind":"region","display":1,"rect":{RECT}}},"copy":true}}"#),
    );
    // A library still, not copied.
    pin(
        &CaptureTextRequest {
            target: None,
            id: Some("01J".into()),
            copy: false,
        },
        r#"{"id":"01J","copy":false}"#,
    );
    let read: CaptureTextRequest =
        serde_json::from_str(r#"{"target":{"kind":"last_region"}}"#).unwrap();
    assert_eq!(read.target, Some(Target::LastRegion));
    assert!(read.copy, "copy defaults to true");
    let read: CaptureTextRequest = serde_json::from_str(r#"{"id":"01J"}"#).unwrap();
    assert!(read.copy);
    // Neither, or both, decode; the core refuses them (invalid_argument).
    let read: CaptureTextRequest = serde_json::from_str("{}").unwrap();
    assert_eq!((read.target, read.id), (None, None));
}

#[test]
fn capture_text_reply_shapes() {
    pin(
        &CaptureTextReply {
            text: "Hello\nWorld".into(),
            lines: vec![
                TextLine {
                    text: "Hello".into(),
                    bounds: Rect {
                        x: 0.125,
                        y: 0.25,
                        w: 0.5,
                        h: 0.0625,
                    },
                    confidence: 1.0,
                },
                TextLine {
                    text: "World".into(),
                    bounds: Rect {
                        x: 0.125,
                        y: 0.5,
                        w: 0.25,
                        h: 0.0625,
                    },
                    confidence: 0.5,
                },
            ],
            copied: true,
        },
        concat!(
            r#"{"text":"Hello\nWorld","lines":["#,
            r#"{"text":"Hello","box":{"x":0.125,"y":0.25,"w":0.5,"h":0.0625},"confidence":1.0},"#,
            r#"{"text":"World","box":{"x":0.125,"y":0.5,"w":0.25,"h":0.0625},"confidence":0.5}"#,
            r#"],"copied":true}"#
        ),
    );
    pin(
        &CaptureTextReply {
            text: String::new(),
            lines: vec![],
            copied: false,
        },
        r#"{"text":"","lines":[],"copied":false}"#,
    );
}

#[test]
fn take_and_finished_carry_copy_text() {
    pin(
        &TakeRequest {
            target: Target::Display { display: 2 },
            copy: None,
            save: None,
            cursor: None,
            edit: None,
            copy_text: Some(false),
        },
        r#"{"target":{"kind":"display","display":2},"copy_text":false}"#,
    );
    // No text asked for: `text_lines` is absent, and an older event (or an
    // older core) reads as None.
    let json = format!(r#"{{"item":{ITEM},"copied":true,"opened_editor":false}}"#);
    let event: Event =
        serde_json::from_str(&format!(r#"{{"t":"capture.finished","v":{json}}}"#)).unwrap();
    assert!(matches!(
        event,
        Event::CaptureFinished {
            text_lines: None,
            ..
        }
    ));
    // Asked for and none found: 0 is written, and `copied` is the picture.
    pin_event(
        Event::CaptureFinished {
            item: item(),
            copied: true,
            opened_editor: false,
            text_lines: Some(0),
            saved_path: None,
        },
        &format!(
            r#"{{"k":"evt","t":"capture.finished","v":{{"item":{ITEM},"copied":true,"opened_editor":false,"text_lines":0}}}}"#
        ),
    );
}

#[test]
fn copy_text_settings() {
    let base = settings();
    assert!(!base.still_copy_text);
    assert_eq!(base.shortcut_text_open, None);
    // A settings file from before this wave takes the defaults.
    let older = SETTINGS
        .replace(r#""still_copy_text":false,"#, "")
        .replace(r#""shortcut_text_open":null,"#, "");
    assert!(!older.contains("still_copy_text"));
    assert!(!older.contains("shortcut_text_open"));
    let read = base
        .patched(&serde_json::from_str(&older).unwrap(), false)
        .unwrap();
    assert_eq!(read, base);

    let patched = base
        .patched(
            &serde_json::json!({"still_copy_text": true, "shortcut_text_open": "cmd+shift+6"}),
            true,
        )
        .unwrap();
    assert!(patched.still_copy_text);
    assert_eq!(patched.shortcut_text_open.as_deref(), Some("cmd+shift+6"));
    assert!(
        patched
            .record_shortcuts()
            .contains(&("shortcut_text_open", Some("cmd+shift+6")))
    );
    let cleared = patched
        .patched(&serde_json::json!({"shortcut_text_open": null}), true)
        .unwrap();
    assert_eq!(cleared.shortcut_text_open, None);
    for bad in [
        serde_json::json!({"shortcut_text_open": ""}),
        serde_json::json!({"shortcut_text_open": "  "}),
        serde_json::json!({"still_copy_text": "yes"}),
        serde_json::json!({"still_copy_text": null}),
    ] {
        assert!(base.patched(&bad, true).is_err(), "{bad}");
    }
}
