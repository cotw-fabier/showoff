use super::*;

#[test]
fn op_codes_round_trip_and_are_unique() {
    for op in Op::ALL {
        assert_eq!(Op::from_code(*op as u32), Some(*op));
    }
    let mut codes: Vec<u32> = Op::ALL.iter().map(|op| *op as u32).collect();
    codes.dedup();
    assert_eq!(codes.len(), Op::ALL.len());
    assert_eq!(Op::from_code(0), None);
}

#[test]
fn event_envelope_shape_is_stable() {
    let env = Envelope::Event {
        event: Event::HotkeyPressed {
            id: "capture.overlay".into(),
            at_unix_us: 7,
        },
    };
    let json = String::from_utf8(env.to_bytes()).unwrap();
    assert_eq!(
        json,
        r#"{"k":"evt","t":"hotkey.pressed","v":{"id":"capture.overlay","at_unix_us":7}}"#
    );
    assert_eq!(serde_json::from_str::<Envelope>(&json).unwrap(), env);
}

#[test]
fn response_envelope_shape_is_stable() {
    let ok = Envelope::Response {
        id: 3,
        ok: Some(serde_json::json!({"a": 1})),
        err: None,
    };
    assert_eq!(
        String::from_utf8(ok.to_bytes()).unwrap(),
        r#"{"k":"res","id":3,"ok":{"a":1}}"#
    );
    let err = Envelope::Response {
        id: 4,
        ok: None,
        err: Some(CoreError::new(ErrorCode::NotFound, "nope")),
    };
    assert_eq!(
        String::from_utf8(err.to_bytes()).unwrap(),
        r#"{"k":"res","id":4,"err":{"code":"not_found","message":"nope"}}"#
    );
}

/// Serialises to exactly `json` and reads back equal.
#[track_caller]
fn pin<T>(value: &T, json: &str)
where
    T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
{
    assert_eq!(serde_json::to_string(value).unwrap(), json);
    assert_eq!(&serde_json::from_str::<T>(json).unwrap(), value);
}

/// An event's envelope serialises to exactly `json` and reads back equal.
#[track_caller]
fn pin_event(event: Event, json: &str) {
    pin(&Envelope::Event { event }, json);
}

fn rect() -> Rect {
    Rect {
        x: 1.0,
        y: 2.5,
        w: 300.0,
        h: 200.0,
    }
}

const RECT: &str = r#"{"x":1.0,"y":2.5,"w":300.0,"h":200.0}"#;

fn item() -> CaptureItem {
    CaptureItem {
        id: "01J".into(),
        kind: CaptureKind::Still,
        created_unix_ms: 1_796_053_507_000,
        width_px: 600,
        height_px: 400,
        scale: 2.0,
        title: "Safari".into(),
        source: CaptureSource {
            kind: SourceKind::Window,
            app: Some("Safari".into()),
            window_title: Some("Start Page".into()),
            display: Some(1),
            original_name: None,
        },
        bundle_path: "/d/Library/01J.showoff".into(),
        media_path: "/d/Library/01J.showoff/capture.png".into(),
        source_path: "/d/Library/01J.showoff/capture.png".into(),
        thumb_path: "/d/Library/01J.showoff/thumb.png".into(),
        edited: false,
        bytes: 12345,
        duration_ms: None,
        recovered: false,
        tracks: None,
        markers: None,
        edited_unix_ms: None,
        exported_path: None,
        exported_unix_ms: None,
        slides: None,
        scenes: None,
    }
}

const ITEM: &str = concat!(
    r#"{"id":"01J","kind":"still","created_unix_ms":1796053507000,"width_px":600,"#,
    r#""height_px":400,"scale":2.0,"title":"Safari","source":{"kind":"window","#,
    r#""app":"Safari","window_title":"Start Page","display":1},"#,
    r#""bundle_path":"/d/Library/01J.showoff","#,
    r#""media_path":"/d/Library/01J.showoff/capture.png","#,
    r#""source_path":"/d/Library/01J.showoff/capture.png","#,
    r#""thumb_path":"/d/Library/01J.showoff/thumb.png","edited":false,"bytes":12345,"#,
    r#""recovered":false}"#
);

fn settings() -> Settings {
    Settings::defaults("/d/Pictures", "/d/Pictures/Library")
}

const SETTINGS: &str = concat!(
    r#"{"primary_shortcut":"cmd+shift+2","copy_after_capture":true,"#,
    r#""save_after_capture":false,"show_thumbnail":true,"#,
    r#""open_editor_after_still":false,"open_editor_after_recording":false,"still_format":"png","#,
    r#""jpeg_quality":90,"still_delay_s":0,"still_cursor":false,"still_copy_text":false,"export_dir":"/d/Pictures","library_dir":"/d/Pictures/Library","#,
    r#""retention_days":null,"record_codec":"hevc","record_fps":60,"record_mic":false,"#,
    r#""record_mic_device":null,"record_system_audio":true,"record_countdown_s":0,"#,
    r#""record_clicks":true,"record_keys":false,"record_cursor":true,"#,
    r#""shortcut_record_stop":null,"shortcut_record_pause":null,"shortcut_record_marker":null,"#,
    r#""shortcut_screenshot_open":null,"shortcut_record_open":null,"shortcut_text_open":null,"#,
    r#""editor_cursor_size":1.0,"editor_cursor_smoothing":0.5,"editor_click_rings":true,"#,
    r#""editor_hide_idle_cursor":false,"export_preset":"mp4-source","#,
    r#""slide_image_ms":5000,"voice_preroll_ms":2000,"voice_mute_track":true,"#,
    r#""narrate_display":null,"show_stage_display":null,"show_source_fps":60,"#,
    r#""show_countdown_s":3,"show_hotkey_mods":"ctrl+alt","#,
    r#""live_draw_shortcut":"ctrl+alt+a","live_fade":false,"live_fade_hold_ms":2500,"#,
    r##""live_fade_out_ms":500,"live_color":"#ff3b30ff","live_width":6.0,"live_lens_zoom":2.0,"##,
    r#""live_lens_size":280,"live_spotlight_size":220,"live_keep_in_recording":true}"#
);

#[test]
fn the_op_table_is_the_contract() {
    let table: Vec<(u32, &str)> = Op::ALL.iter().map(|op| (*op as u32, op.name())).collect();
    assert_eq!(
        table,
        [
            (1, "core.ping"),
            (2, "core.info"),
            (10, "hotkey.register"),
            (11, "hotkey.unregister"),
            (20, "settings.get"),
            (21, "settings.set"),
            (30, "permission.status"),
            (31, "permission.request"),
            (40, "capture.content"),
            (41, "capture.snapshot"),
            (42, "capture.take"),
            (43, "capture.text"),
            (50, "library.list"),
            (51, "library.get"),
            (52, "library.delete"),
            (53, "library.reveal"),
            (54, "library.open"),
            (55, "library.ack_recovered"),
            (56, "library.import"),
            (60, "export.run"),
            (70, "edit.open"),
            (71, "edit.apply"),
            (72, "edit.end_gesture"),
            (73, "edit.undo"),
            (74, "edit.redo"),
            (75, "edit.attach_texture"),
            (76, "edit.close"),
            (77, "edit.hit_test"),
            (78, "edit.revert"),
            (80, "ui.request"),
            (90, "record.prepare"),
            (91, "record.start"),
            (92, "record.pause"),
            (93, "record.resume"),
            (94, "record.stop"),
            (95, "record.discard"),
            (96, "record.restart"),
            (97, "record.marker"),
            (98, "record.status"),
            (99, "record.set_mic"),
            (100, "audio.devices"),
            (101, "record.meter"),
            (110, "video.open"),
            (111, "video.apply"),
            (112, "video.end_gesture"),
            (113, "video.undo"),
            (114, "video.redo"),
            (115, "video.attach_texture"),
            (116, "video.close"),
            (117, "video.hit_test"),
            (118, "video.revert"),
            (119, "video.play"),
            (120, "video.pause"),
            (121, "video.seek"),
            (122, "video.step"),
            (123, "video.waveform"),
            (124, "video.filmstrip"),
            (125, "video.angles_attach"),
            (126, "video.angles_detach"),
            (130, "export.presets"),
            (131, "export.preset_save"),
            (132, "export.preset_delete"),
            (133, "export.enqueue"),
            (134, "export.jobs"),
            (135, "export.cancel"),
            (136, "export.retry"),
            (137, "export.remove"),
            (140, "storyboard.create"),
            (141, "video.add_media"),
            (145, "voice.start"),
            (146, "voice.stop"),
            (147, "voice.cancel"),
            (150, "narrate.start"),
            (151, "narrate.next"),
            (152, "narrate.prev"),
            (153, "narrate.annot"),
            (154, "narrate.clear"),
            (155, "narrate.pause"),
            (156, "narrate.resume"),
            (157, "narrate.stop"),
            (158, "narrate.cancel"),
            (159, "narrate.hit_test"),
            (160, "show.create"),
            (161, "show.get"),
            (162, "show.edit"),
            (163, "show.start"),
            (164, "show.switch"),
            (165, "show.next"),
            (166, "show.prev"),
            (167, "show.annot"),
            (168, "show.clear"),
            (169, "show.pause"),
            (170, "show.resume"),
            (171, "show.marker"),
            (172, "show.stop"),
            (173, "show.cancel"),
            (174, "show.hit_test"),
            (180, "live.start"),
            (181, "live.mode"),
            (182, "live.tool"),
            (183, "live.gesture"),
            (184, "live.annot"),
            (185, "live.clear"),
            (186, "live.undo"),
            (187, "live.redo"),
            (188, "live.hit_test"),
            (189, "live.pointer"),
            (190, "live.stop"),
            (191, "live.scene"),
            (192, "live.lens"),
        ]
    );
    assert_eq!(ABI_VERSION, 8);
    for op in Op::ALL {
        assert_eq!(Op::from_name(op.name()), Some(*op));
    }
}

#[test]
fn error_codes_are_snake_case() {
    let codes = [
        (ErrorCode::UnknownOp, "unknown_op"),
        (ErrorCode::InvalidArgument, "invalid_argument"),
        (ErrorCode::Unsupported, "unsupported"),
        (ErrorCode::AlreadyExists, "already_exists"),
        (ErrorCode::NotFound, "not_found"),
        (ErrorCode::Platform, "platform"),
        (ErrorCode::Internal, "internal"),
        (ErrorCode::PermissionDenied, "permission_denied"),
        (ErrorCode::Cancelled, "cancelled"),
        (ErrorCode::Io, "io"),
        (ErrorCode::Engine, "engine"),
        (ErrorCode::Busy, "busy"),
        (ErrorCode::DiskFull, "disk_full"),
        (ErrorCode::NotRecording, "not_recording"),
        (ErrorCode::WindowClosed, "window_closed"),
        (ErrorCode::DisplayRemoved, "display_removed"),
        (ErrorCode::DiskLow, "disk_low"),
        (ErrorCode::StreamFailed, "stream_failed"),
        (ErrorCode::JobNotFound, "job_not_found"),
        (ErrorCode::UnsupportedFormat, "unsupported_format"),
        (ErrorCode::TooLarge, "too_large"),
        (ErrorCode::NoMicrophone, "no_microphone"),
        (ErrorCode::SourceUnavailable, "source_unavailable"),
        (ErrorCode::TooManySources, "too_many_sources"),
    ];
    for (code, name) in codes {
        pin(&code, &format!("\"{name}\""));
    }
}

#[test]
fn rect_display_and_window_shapes() {
    pin(&rect(), RECT);
    pin(
        &Display {
            id: 1,
            name: "Built-in".into(),
            frame: rect(),
            scale: 2.0,
            main: true,
        },
        &format!(r#"{{"id":1,"name":"Built-in","frame":{RECT},"scale":2.0,"main":true}}"#),
    );
    pin(
        &Window {
            id: 77,
            title: "Start Page".into(),
            app: "Safari".into(),
            bundle_id: "com.apple.Safari".into(),
            pid: 501,
            frame: rect(),
            layer: 0,
            z: 0,
            display: 1,
        },
        &format!(
            r#"{{"id":77,"title":"Start Page","app":"Safari","bundle_id":"com.apple.Safari","pid":501,"frame":{RECT},"layer":0,"z":0,"display":1}}"#
        ),
    );
}

#[test]
fn target_is_tagged_on_kind() {
    pin(
        &Target::Display { display: 1 },
        r#"{"kind":"display","display":1}"#,
    );
    pin(
        &Target::Region {
            display: 1,
            rect: rect(),
        },
        &format!(r#"{{"kind":"region","display":1,"rect":{RECT}}}"#),
    );
    pin(
        &Target::Window { window: 77 },
        r#"{"kind":"window","window":77}"#,
    );
    pin(&Target::LastRegion, r#"{"kind":"last_region"}"#);
    assert!(serde_json::from_str::<Target>(r#"{"kind":"screen"}"#).is_err());
}

#[test]
fn capture_item_shape() {
    pin(&item(), ITEM);
    // The optional source fields are left out, not null.
    let mut bare = item();
    bare.kind = CaptureKind::Video;
    bare.source = CaptureSource {
        kind: SourceKind::Region,
        app: None,
        window_title: None,
        display: None,
        original_name: None,
    };
    let json = serde_json::to_string(&bare).unwrap();
    assert!(
        json.contains(r#""kind":"video""#) && json.contains(r#""source":{"kind":"region"}"#),
        "{json}"
    );
    assert_eq!(serde_json::from_str::<CaptureItem>(&json).unwrap(), bare);
    pin(&SourceKind::Display, r#""display""#);
}

#[test]
fn settings_shape_and_defaults() {
    pin(&settings(), SETTINGS);
    let mut full = settings();
    full.still_format = StillFormat::Webp;
    full.retention_days = Some(30);
    full.last_region = Some(DisplayRegion {
        display: 1,
        rect: rect(),
    });
    let json = serde_json::to_string(&full).unwrap();
    assert!(
        json.ends_with(&format!(
            r#""live_keep_in_recording":true,"last_region":{{"display":1,"rect":{RECT}}}}}"#
        )),
        "{json}"
    );
    assert!(json.contains(r#""retention_days":30,"#), "{json}");
    assert_eq!(serde_json::from_str::<Settings>(&json).unwrap(), full);
    pin(&StillFormat::Jpeg, r#""jpeg""#);
    // KEYS is what the struct serialises, in order.
    let serde_json::Value::Object(map) = serde_json::to_value(&full).unwrap() else {
        panic!("settings are an object");
    };
    assert_eq!(map.len(), Settings::KEYS.len());
    for key in Settings::KEYS {
        assert!(map.contains_key(*key), "{key}");
    }
}

#[test]
fn a_settings_patch_replaces_only_the_given_keys() {
    let base = settings();
    let patched = base
        .patched(
            &serde_json::json!({"copy_after_capture": false, "retention_days": 7}),
            true,
        )
        .unwrap();
    assert!(!patched.copy_after_capture);
    assert_eq!(patched.retention_days, Some(7));
    assert_eq!(patched.export_dir, base.export_dir);

    // null clears an optional key; null as the whole patch changes nothing.
    let cleared = patched
        .patched(&serde_json::json!({"retention_days": null}), true)
        .unwrap();
    assert_eq!(cleared.retention_days, None);
    assert_eq!(base.patched(&serde_json::Value::Null, true).unwrap(), base);

    for bad in [
        serde_json::json!({"nope": 1}),
        serde_json::json!({"jpeg_quality": 0}),
        serde_json::json!({"jpeg_quality": 101}),
        serde_json::json!({"still_format": "gif"}),
        serde_json::json!({"copy_after_capture": null}),
        serde_json::json!({"primary_shortcut": " "}),
        serde_json::json!([1]),
    ] {
        let err = base.patched(&bad, true).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{bad}");
    }
    // A lenient read skips what it does not know.
    assert_eq!(
        base.patched(&serde_json::json!({"nope": 1}), false)
            .unwrap(),
        base
    );
}

#[test]
fn permission_shapes() {
    pin(&Permission::Granted, r#""granted""#);
    pin(&Permission::Denied, r#""denied""#);
    pin(&Permission::Unknown, r#""unknown""#);
    pin(
        &PermissionRequest {
            kind: PermissionKind::ScreenRecording,
        },
        r#"{"kind":"screen_recording"}"#,
    );
    pin(
        &PermissionRequest {
            kind: PermissionKind::Microphone,
        },
        r#"{"kind":"microphone"}"#,
    );
    pin(
        &PermissionRequest {
            kind: PermissionKind::InputMonitoring,
        },
        r#"{"kind":"input_monitoring"}"#,
    );
    pin(
        &PermissionReply {
            screen_recording: Permission::Denied,
            microphone: Permission::Granted,
            input_monitoring: Permission::Unknown,
        },
        r#"{"screen_recording":"denied","microphone":"granted","input_monitoring":"unknown"}"#,
    );
}

#[test]
fn request_and_reply_shapes() {
    pin(
        &PingReply {
            version: "0.0.1".into(),
            abi: 4,
        },
        r#"{"version":"0.0.1","abi":4}"#,
    );
    pin(
        &CoreInfo {
            version: "0.0.1".into(),
            abi: 2,
            data_dir: "/d".into(),
            library_dir: "/d/Pictures/Library".into(),
        },
        r#"{"version":"0.0.1","abi":2,"data_dir":"/d","library_dir":"/d/Pictures/Library"}"#,
    );
    pin(
        &HotkeyBinding {
            id: "capture.overlay".into(),
            accelerator: "cmd+shift+2".into(),
        },
        r#"{"id":"capture.overlay","accelerator":"cmd+shift+2"}"#,
    );
    pin(
        &HotkeyId {
            id: "capture.overlay".into(),
        },
        r#"{"id":"capture.overlay"}"#,
    );
    pin(
        &ContentReply {
            displays: vec![],
            windows: vec![],
        },
        r#"{"displays":[],"windows":[]}"#,
    );
    pin(&SnapshotRequest { display: 1 }, r#"{"display":1}"#);
    pin(
        &SnapshotReply {
            surface_token: 9,
            width_px: 3024,
            height_px: 1964,
        },
        r#"{"surface_token":9,"width_px":3024,"height_px":1964}"#,
    );
    pin(
        &TakeRequest {
            target: Target::LastRegion,
            copy: None,
            save: None,
            cursor: None,
            edit: None,
            copy_text: None,
        },
        r#"{"target":{"kind":"last_region"}}"#,
    );
    pin(
        &TakeRequest {
            target: Target::Window { window: 77 },
            copy: Some(false),
            save: Some(true),
            cursor: Some(true),
            edit: Some(false),
            copy_text: Some(true),
        },
        r#"{"target":{"kind":"window","window":77},"copy":false,"save":true,"cursor":true,"edit":false,"copy_text":true}"#,
    );
    pin(
        &LibraryListRequest {
            query: None,
            kind: None,
            limit: 50,
            offset: 0,
        },
        r#"{"limit":50,"offset":0}"#,
    );
    pin(
        &LibraryListRequest {
            query: Some("safari".into()),
            kind: Some(CaptureKind::Still),
            limit: 50,
            offset: 100,
        },
        r#"{"query":"safari","kind":"still","limit":50,"offset":100}"#,
    );
    pin(
        &LibraryListReply {
            items: vec![item()],
            total: 1,
        },
        &format!(r#"{{"items":[{ITEM}],"total":1}}"#),
    );
    pin(&ItemId { id: "01J".into() }, r#"{"id":"01J"}"#);
    pin(
        &ExportRequest {
            id: "01J".into(),
            destination: ExportDestination::Clipboard,
            format: None,
            quality: None,
            path: None,
        },
        r#"{"id":"01J","destination":"clipboard"}"#,
    );
    pin(
        &ExportRequest {
            id: "01J".into(),
            destination: ExportDestination::File,
            format: Some(StillFormat::Jpeg),
            quality: Some(80),
            path: Some("/tmp/a.jpg".into()),
        },
        r#"{"id":"01J","destination":"file","format":"jpeg","quality":80,"path":"/tmp/a.jpg"}"#,
    );
    pin(&ExportReply { path: None }, "{}");
    pin(
        &ExportReply {
            path: Some("/tmp/a.jpg".into()),
        },
        r#"{"path":"/tmp/a.jpg"}"#,
    );
    pin(
        &UiRequest {
            action: "library.open".into(),
            args: None,
        },
        r#"{"action":"library.open"}"#,
    );
    pin(
        &UiRequest {
            action: "overlay.open".into(),
            args: Some(serde_json::json!({"mode": "window"})),
        },
        r#"{"action":"overlay.open","args":{"mode":"window"}}"#,
    );
    pin(&Empty {}, "{}");
}

#[test]
fn event_shapes() {
    pin_event(
        Event::CaptureFinished {
            item: item(),
            copied: true,
            opened_editor: false,
            text_lines: None,
            saved_path: None,
        },
        &format!(
            r#"{{"k":"evt","t":"capture.finished","v":{{"item":{ITEM},"copied":true,"opened_editor":false}}}}"#
        ),
    );
    pin_event(
        Event::CaptureFinished {
            item: item(),
            copied: false,
            opened_editor: true,
            text_lines: Some(4),
            saved_path: Some("/d/Pictures/a.png".into()),
        },
        &format!(
            r#"{{"k":"evt","t":"capture.finished","v":{{"item":{ITEM},"copied":false,"opened_editor":true,"text_lines":4,"saved_path":"/d/Pictures/a.png"}}}}"#
        ),
    );
    pin_event(
        Event::CaptureFailed {
            code: ErrorCode::PermissionDenied,
            message: "screen_recording".into(),
        },
        r#"{"k":"evt","t":"capture.failed","v":{"code":"permission_denied","message":"screen_recording"}}"#,
    );
    pin_event(
        Event::LibraryChanged {
            reason: LibraryChange::Added,
            id: Some("01J".into()),
        },
        r#"{"k":"evt","t":"library.changed","v":{"reason":"added","id":"01J"}}"#,
    );
    pin_event(
        Event::LibraryChanged {
            reason: LibraryChange::Rebuilt,
            id: None,
        },
        r#"{"k":"evt","t":"library.changed","v":{"reason":"rebuilt"}}"#,
    );
    pin_event(
        Event::LibraryChanged {
            reason: LibraryChange::Recovered,
            id: Some("01J".into()),
        },
        r#"{"k":"evt","t":"library.changed","v":{"reason":"recovered","id":"01J"}}"#,
    );
    pin(&LibraryChange::Removed, r#""removed""#);
    pin(&LibraryChange::Updated, r#""updated""#);
    pin_event(
        Event::SettingsChanged {
            settings: settings(),
        },
        &format!(r#"{{"k":"evt","t":"settings.changed","v":{{"settings":{SETTINGS}}}}}"#),
    );
    pin_event(
        Event::UiRequested {
            action: "editor.open".into(),
            args: serde_json::json!({"id": "01J"}),
        },
        r#"{"k":"evt","t":"ui.requested","v":{"action":"editor.open","args":{"id":"01J"}}}"#,
    );
}

/// A document with one step badge, built through the model so the JSON here
/// is what `showoff-annot` writes.
fn document() -> Document {
    let mut document = Document::new(800, 600, 2.0);
    let add: Command =
        serde_json::from_str(r#"{"kind":"add","shape":{"kind":"step","center":{"x":40,"y":40}}}"#)
            .unwrap();
    document.apply(&add).unwrap();
    document
}

#[test]
fn edit_state_shapes() {
    let document = document();
    let document_json = document.to_json();
    assert!(
        document_json.starts_with(
            r#"{"version":1,"base":{"width_px":800,"height_px":600,"scale":2.0},"crop":null,"objects":[{"id":1,"kind":"step","center":{"x":40.0,"y":40.0},"#
        ),
        "{document_json}"
    );
    assert!(
        document_json.ends_with(r#"],"next_id":2}"#),
        "{document_json}"
    );

    // A full reply: the document, with bounds and step numbers keyed by
    // object id (JSON object keys, so decimal strings).
    let full = EditState {
        session: 4,
        id: "01J".into(),
        revision: 9,
        document: Some(document),
        bounds: Some([(1, PixelRect::new(22.0, 22.0, 36.0, 36.0))].into()),
        step_numbers: Some([(1, 1)].into()),
        output_width_px: 800,
        output_height_px: 600,
        can_undo: true,
        can_redo: false,
        touched: None,
        touched_bounds: None,
    };
    pin(
        &full,
        &format!(
            concat!(
                r#"{{"session":4,"id":"01J","revision":9,"document":{},"#,
                r#""bounds":{{"1":{{"x":22.0,"y":22.0,"w":36.0,"h":36.0}}}},"#,
                r#""step_numbers":{{"1":1}},"output_width_px":800,"output_height_px":600,"#,
                r#""can_undo":true,"can_redo":false}}"#
            ),
            document_json
        ),
    );

    // A reply to a gesture call: no document, bounds or step numbers.
    let slim = EditState {
        document: None,
        bounds: None,
        step_numbers: None,
        touched: Some(1),
        touched_bounds: Some(PixelRect::new(22.0, 22.0, 36.0, 36.0)),
        ..full
    };
    pin(
        &slim,
        concat!(
            r#"{"session":4,"id":"01J","revision":9,"output_width_px":800,"#,
            r#""output_height_px":600,"can_undo":true,"can_redo":false,"touched":1,"#,
            r#""touched_bounds":{"x":22.0,"y":22.0,"w":36.0,"h":36.0}}"#
        ),
    );
}

#[test]
fn edit_request_and_reply_shapes() {
    pin(
        &EditApplyRequest {
            session: 4,
            command: Command::Move {
                id: showoff_annot::ObjectId(3),
                dx: 4.0,
                dy: -2.0,
            },
            gesture: Some(7),
        },
        r#"{"session":4,"command":{"kind":"move","id":3,"dx":4.0,"dy":-2.0},"gesture":7}"#,
    );
    pin(
        &EditApplyRequest {
            session: 4,
            command: Command::SetCrop { crop: None },
            gesture: None,
        },
        r#"{"session":4,"command":{"kind":"set_crop","crop":null}}"#,
    );
    // Integers are accepted where the model holds floats.
    let apply: EditApplyRequest = serde_json::from_str(
        r#"{"session":4,"command":{"kind":"set_crop","crop":{"x":0,"y":0,"w":100,"h":50}}}"#,
    )
    .unwrap();
    assert_eq!(
        apply.command,
        Command::SetCrop {
            crop: Some(PixelRect::new(0.0, 0.0, 100.0, 50.0))
        }
    );
    pin(&EditSessionRef { session: 4 }, r#"{"session":4}"#);
    pin(
        &EditAttachTextureRequest {
            session: 4,
            texture: 12,
        },
        r#"{"session":4,"texture":12}"#,
    );
    pin(
        &EditHitTestRequest {
            session: 4,
            point: PixelPoint::new(10.0, 20.5),
            tolerance: 4.0,
        },
        r#"{"session":4,"point":{"x":10.0,"y":20.5},"tolerance":4.0}"#,
    );
    pin(&EditHitTestReply { ids: vec![3, 1] }, r#"{"ids":[3,1]}"#);
}

#[test]
fn edit_event_shapes() {
    pin_event(
        Event::EditChanged {
            session: 4,
            revision: 9,
            can_undo: true,
            can_redo: false,
        },
        r#"{"k":"evt","t":"edit.changed","v":{"session":4,"revision":9,"can_undo":true,"can_redo":false}}"#,
    );
    pin_event(
        Event::EditClosed {
            session: 4,
            id: "01J".into(),
        },
        r#"{"k":"evt","t":"edit.closed","v":{"session":4,"id":"01J"}}"#,
    );
}

fn video_item() -> CaptureItem {
    CaptureItem {
        kind: CaptureKind::Video,
        media_path: "/d/Library/01J.showoff/recording.mp4".into(),
        source_path: "/d/Library/01J.showoff/recording.mp4".into(),
        duration_ms: Some(12_345),
        recovered: true,
        tracks: Some(RecordedTracks {
            system_audio: true,
            mic: false,
            input: true,
        }),
        markers: Some(vec![1_000, 4_500]),
        ..item()
    }
}

const VIDEO_ITEM: &str = concat!(
    r#"{"id":"01J","kind":"video","created_unix_ms":1796053507000,"width_px":600,"#,
    r#""height_px":400,"scale":2.0,"title":"Safari","source":{"kind":"window","#,
    r#""app":"Safari","window_title":"Start Page","display":1},"#,
    r#""bundle_path":"/d/Library/01J.showoff","#,
    r#""media_path":"/d/Library/01J.showoff/recording.mp4","#,
    r#""source_path":"/d/Library/01J.showoff/recording.mp4","#,
    r#""thumb_path":"/d/Library/01J.showoff/thumb.png","edited":false,"bytes":12345,"#,
    r#""duration_ms":12345,"recovered":true,"#,
    r#""tracks":{"system_audio":true,"mic":false,"input":true},"markers":[1000,4500]}"#
);

#[test]
fn video_capture_item_shape() {
    pin(&video_item(), VIDEO_ITEM);
    // An M1 item (no video keys, no `recovered`) still reads, as a still
    // that is not recovered.
    let m1 = ITEM.replace(r#","recovered":false"#, "");
    assert_eq!(serde_json::from_str::<CaptureItem>(&m1).unwrap(), item());
}

fn recording_state() -> RecordingState {
    RecordingState {
        id: "01J".into(),
        state: RecordingPhase::Recording,
        target: Target::Display { display: 1 },
        width_px: 3024,
        height_px: 1964,
        started_unix_ms: 1_796_053_507_000,
        elapsed_ms: 4_200,
        countdown_ms: None,
        mic: MicState {
            enabled: true,
            device: Some("BuiltInMicrophoneDevice".into()),
            device_name: Some("MacBook Pro Microphone".into()),
        },
        system_audio: true,
        clicks: true,
        keys: false,
        markers: vec![1_000],
        bytes: 1_048_576,
    }
}

const RECORDING_STATE: &str = concat!(
    r#"{"id":"01J","state":"recording","target":{"kind":"display","display":1},"#,
    r#""width_px":3024,"height_px":1964,"started_unix_ms":1796053507000,"#,
    r#""elapsed_ms":4200,"mic":{"enabled":true,"device":"BuiltInMicrophoneDevice","#,
    r#""device_name":"MacBook Pro Microphone"},"system_audio":true,"clicks":true,"#,
    r#""keys":false,"markers":[1000],"bytes":1048576}"#
);

fn audio_device() -> AudioDevice {
    AudioDevice {
        id: "BuiltInMicrophoneDevice".into(),
        name: "MacBook Pro Microphone".into(),
        default: true,
        channels: 1,
    }
}

const AUDIO_DEVICE: &str = r#"{"id":"BuiltInMicrophoneDevice","name":"MacBook Pro Microphone","default":true,"channels":1}"#;

#[test]
fn recording_dto_shapes() {
    pin(&recording_state(), RECORDING_STATE);
    // Counting down, mic off: the optional keys are left out, not null.
    let counting = RecordingState {
        state: RecordingPhase::Countdown,
        target: Target::Region {
            display: 1,
            rect: rect(),
        },
        elapsed_ms: 0,
        countdown_ms: Some(2_500),
        mic: MicState {
            enabled: false,
            device: None,
            device_name: None,
        },
        markers: vec![],
        bytes: 0,
        ..recording_state()
    };
    pin(
        &counting,
        &format!(
            concat!(
                r#"{{"id":"01J","state":"countdown","target":{{"kind":"region","display":1,"rect":{}}},"#,
                r#""width_px":3024,"height_px":1964,"started_unix_ms":1796053507000,"#,
                r#""elapsed_ms":0,"countdown_ms":2500,"mic":{{"enabled":false}},"#,
                r#""system_audio":true,"clicks":true,"keys":false,"markers":[],"bytes":0}}"#
            ),
            RECT
        ),
    );
    for (phase, name) in [
        (RecordingPhase::Countdown, "countdown"),
        (RecordingPhase::Recording, "recording"),
        (RecordingPhase::Paused, "paused"),
        (RecordingPhase::Stopping, "stopping"),
    ] {
        pin(&phase, &format!("\"{name}\""));
    }
    pin(&audio_device(), AUDIO_DEVICE);
    pin(
        &RecordedTracks {
            system_audio: false,
            mic: true,
            input: false,
        },
        r#"{"system_audio":false,"mic":true,"input":false}"#,
    );
    pin(&RecordCodec::Hevc, r#""hevc""#);
    pin(&RecordCodec::H264, r#""h264""#);
    for (reason, name) in [
        (RecordEndReason::Stopped, "stopped"),
        (RecordEndReason::WindowClosed, "window_closed"),
        (RecordEndReason::DisplayRemoved, "display_removed"),
        (RecordEndReason::DiskLow, "disk_low"),
        (RecordEndReason::StreamFailed, "stream_failed"),
    ] {
        pin(&reason, &format!("\"{name}\""));
    }
}

#[test]
fn recording_request_and_reply_shapes() {
    pin(&RecordPrepareRequest { target: None }, "{}");
    pin(
        &RecordPrepareRequest {
            target: Some(Target::Window { window: 77 }),
        },
        r#"{"target":{"kind":"window","window":77}}"#,
    );
    pin(
        &RecordStartRequest {
            target: Target::Display { display: 1 },
            mic: None,
            system_audio: None,
            countdown_s: None,
            cursor: None,
            edit: None,
        },
        r#"{"target":{"kind":"display","display":1}}"#,
    );
    pin(
        &RecordStartRequest {
            target: Target::LastRegion,
            mic: Some(true),
            system_audio: Some(false),
            countdown_s: Some(3),
            cursor: Some(false),
            edit: Some(true),
        },
        r#"{"target":{"kind":"last_region"},"mic":true,"system_audio":false,"countdown_s":3,"cursor":false,"edit":true}"#,
    );
    pin(&RecordMarkerRequest { label: None }, "{}");
    pin(
        &RecordMarkerRequest {
            label: Some("intro".into()),
        },
        r#"{"label":"intro"}"#,
    );
    pin(&RecordMarkerReply { at_ms: 4_200 }, r#"{"at_ms":4200}"#);
    pin(&RecordStatusReply { state: None }, r#"{"state":null}"#);
    pin(
        &RecordStatusReply {
            state: Some(recording_state()),
        },
        &format!(r#"{{"state":{RECORDING_STATE}}}"#),
    );
    // set_mic: an absent device leaves it, null means the system default.
    pin(&RecordSetMicRequest::default(), "{}");
    pin(
        &RecordSetMicRequest {
            enabled: Some(false),
            device: None,
        },
        r#"{"enabled":false}"#,
    );
    pin(
        &RecordSetMicRequest {
            enabled: None,
            device: Some(None),
        },
        r#"{"device":null}"#,
    );
    pin(
        &RecordSetMicRequest {
            enabled: Some(true),
            device: Some(Some("USB-Mic".into())),
        },
        r#"{"enabled":true,"device":"USB-Mic"}"#,
    );
    pin(
        &AudioDevicesReply {
            inputs: vec![audio_device()],
        },
        &format!(r#"{{"inputs":[{AUDIO_DEVICE}]}}"#),
    );
    pin(&AudioDevicesReply { inputs: vec![] }, r#"{"inputs":[]}"#);
}

#[test]
fn recording_event_shapes() {
    pin_event(
        Event::RecordState { state: None },
        r#"{"k":"evt","t":"record.state","v":{"state":null}}"#,
    );
    pin_event(
        Event::RecordState {
            state: Some(recording_state()),
        },
        &format!(r#"{{"k":"evt","t":"record.state","v":{{"state":{RECORDING_STATE}}}}}"#),
    );
    pin_event(
        Event::RecordLevels {
            mic_dbfs: Some(-12.5),
            system_dbfs: Some(-60.0),
        },
        r#"{"k":"evt","t":"record.levels","v":{"mic_dbfs":-12.5,"system_dbfs":-60.0}}"#,
    );
    pin_event(
        Event::RecordLevels {
            mic_dbfs: None,
            system_dbfs: Some(-3.25),
        },
        r#"{"k":"evt","t":"record.levels","v":{"system_dbfs":-3.25}}"#,
    );
    pin_event(
        Event::RecordFinished {
            item: video_item(),
            copied: true,
            opened_editor: false,
            saved_path: None,
            reason: RecordEndReason::Stopped,
        },
        &format!(
            r#"{{"k":"evt","t":"record.finished","v":{{"item":{VIDEO_ITEM},"copied":true,"opened_editor":false,"reason":"stopped"}}}}"#
        ),
    );
    pin_event(
        Event::RecordFinished {
            item: video_item(),
            copied: false,
            opened_editor: true,
            saved_path: Some("/d/Pictures/a.mp4".into()),
            reason: RecordEndReason::WindowClosed,
        },
        &format!(
            r#"{{"k":"evt","t":"record.finished","v":{{"item":{VIDEO_ITEM},"copied":false,"opened_editor":true,"saved_path":"/d/Pictures/a.mp4","reason":"window_closed"}}}}"#
        ),
    );
    pin_event(
        Event::RecordFailed {
            code: ErrorCode::DiskFull,
            message: "1.2 GB free".into(),
            id: None,
        },
        r#"{"k":"evt","t":"record.failed","v":{"code":"disk_full","message":"1.2 GB free"}}"#,
    );
    pin_event(
        Event::RecordFailed {
            code: ErrorCode::Platform,
            message: "stream failed".into(),
            id: Some("01J".into()),
        },
        r#"{"k":"evt","t":"record.failed","v":{"code":"platform","message":"stream failed","id":"01J"}}"#,
    );
    pin_event(
        Event::AudioDevices {
            inputs: vec![audio_device()],
        },
        &format!(r#"{{"k":"evt","t":"audio.devices","v":{{"inputs":[{AUDIO_DEVICE}]}}}}"#),
    );
}

#[test]
fn recording_settings_validate_and_patch() {
    let base = settings();
    assert_eq!(base.record_codec, RecordCodec::Hevc);
    assert_eq!(base.record_fps, 60);
    assert!(!base.record_mic && base.record_system_audio && base.record_clicks);
    assert!(!base.record_keys);
    assert_eq!(base.record_countdown_s, 0);
    assert_eq!(base.record_mic_device, None);
    assert_eq!(base.shortcut_record_stop, None);

    let patched = base
        .patched(
            &serde_json::json!({
                "record_codec": "h264", "record_fps": 30, "record_countdown_s": 5,
                "record_mic": true, "record_mic_device": "USB-Mic",
                "shortcut_record_stop": "cmd+shift+s",
            }),
            true,
        )
        .unwrap();
    assert_eq!(patched.record_codec, RecordCodec::H264);
    assert_eq!(patched.record_fps, 30);
    assert_eq!(patched.record_countdown_s, 5);
    assert_eq!(patched.record_mic_device.as_deref(), Some("USB-Mic"));
    assert_eq!(patched.shortcut_record_stop.as_deref(), Some("cmd+shift+s"));
    let cleared = patched
        .patched(
            &serde_json::json!({"record_mic_device": null, "shortcut_record_stop": null}),
            true,
        )
        .unwrap();
    assert_eq!(cleared.record_mic_device, None);
    assert_eq!(cleared.shortcut_record_stop, None);

    for bad in [
        serde_json::json!({"record_codec": "av1"}),
        serde_json::json!({"record_fps": 24}),
        serde_json::json!({"record_fps": null}),
        serde_json::json!({"record_countdown_s": 4}),
        serde_json::json!({"record_mic": null}),
        serde_json::json!({"record_mic_device": ""}),
        serde_json::json!({"shortcut_record_pause": " "}),
        serde_json::json!({"shortcut_record_marker": 3}),
    ] {
        let err = base.patched(&bad, true).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{bad}");
    }
}

#[test]
fn an_m1_settings_file_takes_the_recording_defaults() {
    // What an M1 build wrote: none of the recording keys.
    let m1 = serde_json::json!({
        "primary_shortcut": "cmd+shift+3", "copy_after_capture": false,
        "save_after_capture": true, "show_thumbnail": true, "still_format": "jpeg",
        "jpeg_quality": 80, "export_dir": "/e", "library_dir": "/e/Library",
        "retention_days": 30,
    });
    let read = settings().patched(&m1, false).unwrap();
    assert_eq!(read.primary_shortcut, "cmd+shift+3");
    assert_eq!(read.still_format, StillFormat::Jpeg);
    assert_eq!(read.retention_days, Some(30));
    let defaults = settings();
    assert_eq!(read.record_codec, defaults.record_codec);
    assert_eq!(read.record_fps, defaults.record_fps);
    assert_eq!(read.record_system_audio, defaults.record_system_audio);
    assert_eq!(read.record_clicks, defaults.record_clicks);
    assert_eq!(read.shortcut_record_marker, None);
}

#[cfg(test)]
mod capture_bar_tests;
mod copy_text_tests;
mod live_tests;
mod narrate_tests;
mod show_tests;
mod video_tests;
