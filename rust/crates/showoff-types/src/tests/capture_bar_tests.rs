//! Wave 20261202082141: the capture bar's settings, the editor after a
//! capture, the pointer, and the microphone meter.

use super::*;

#[test]
fn record_meter_shapes() {
    pin(&RecordMeterRequest { on: true }, r#"{"on":true}"#);
    pin(&RecordMeterRequest { on: false }, r#"{"on":false}"#);
    assert!(serde_json::from_str::<RecordMeterRequest>("{}").is_err());
    assert_eq!(Op::from_name("record.meter"), Some(Op::RecordMeter));
    assert_eq!(Op::RecordMeter as u32, 101);
}

#[test]
fn an_older_finished_event_reads_without_opened_editor() {
    let json = format!(r#"{{"item":{ITEM},"copied":true}}"#);
    let event: Event =
        serde_json::from_str(&format!(r#"{{"t":"capture.finished","v":{json}}}"#)).unwrap();
    assert!(matches!(
        event,
        Event::CaptureFinished {
            opened_editor: false,
            ..
        }
    ));
}

#[test]
fn capture_bar_settings() {
    let base = settings();
    // A settings file from before this wave takes the new defaults.
    let older = SETTINGS
        .replace(
            r#""open_editor_after_still":false,"open_editor_after_recording":false,"#,
            "",
        )
        .replace(r#""still_delay_s":0,"still_cursor":false,"#, "")
        .replace(r#""record_cursor":true,"#, "")
        .replace(
            r#""shortcut_screenshot_open":null,"shortcut_record_open":null,"#,
            "",
        )
        // And the keys of later waves.
        .replace(r#""still_copy_text":false,"#, "")
        .replace(r#""shortcut_text_open":null,"#, "");
    assert_eq!(older.matches("open_editor").count(), 0);
    assert!(!older.contains("still_delay_s"));
    assert!(!older.contains("record_cursor"));
    assert!(!older.contains("_open\""));
    let read = base
        .patched(&serde_json::from_str(&older).unwrap(), false)
        .unwrap();
    assert_eq!(read, base);
    assert!(read.record_cursor);
    assert!(!read.still_cursor);
    assert!(!read.open_editor_after_still);
    assert!(!read.open_editor_after_recording);
    assert_eq!(read.still_delay_s, 0);
    assert_eq!(read.shortcut_screenshot_open, None);
    assert_eq!(read.shortcut_record_open, None);
    // record_start_on_select was dropped (decision 11): an unknown key.
    assert!(
        base.patched(&serde_json::json!({"record_start_on_select": true}), true)
            .is_err()
    );

    let patched = base
        .patched(
            &serde_json::json!({
                "record_cursor": false, "still_cursor": true, "still_delay_s": 10,
                "record_countdown_s": 10,
                "open_editor_after_still": true, "open_editor_after_recording": true,
                "shortcut_screenshot_open": "cmd+shift+3", "shortcut_record_open": "cmd+shift+5",
            }),
            true,
        )
        .unwrap();
    assert!(!patched.record_cursor);
    assert!(patched.still_cursor);
    assert_eq!(patched.still_delay_s, 10);
    assert_eq!(patched.record_countdown_s, 10);
    assert!(patched.open_editor_after_still && patched.open_editor_after_recording);
    assert_eq!(
        patched.shortcut_screenshot_open.as_deref(),
        Some("cmd+shift+3")
    );
    assert_eq!(patched.shortcut_record_open.as_deref(), Some("cmd+shift+5"));
    let cleared = patched
        .patched(
            &serde_json::json!({"shortcut_screenshot_open": null, "shortcut_record_open": null}),
            true,
        )
        .unwrap();
    assert_eq!(cleared.shortcut_screenshot_open, None);
    assert_eq!(cleared.shortcut_record_open, None);
    for bad in [
        serde_json::json!({"still_delay_s": 2}),
        serde_json::json!({"still_delay_s": 11}),
        serde_json::json!({"record_countdown_s": 7}),
        serde_json::json!({"shortcut_screenshot_open": " "}),
        serde_json::json!({"shortcut_record_open": ""}),
        serde_json::json!({"record_cursor": "yes"}),
    ] {
        assert!(base.patched(&bad, true).is_err(), "{bad}");
    }
}
