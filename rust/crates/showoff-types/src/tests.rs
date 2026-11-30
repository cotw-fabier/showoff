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
        },
        bundle_path: "/d/Library/01J.showoff".into(),
        media_path: "/d/Library/01J.showoff/capture.png".into(),
        source_path: "/d/Library/01J.showoff/capture.png".into(),
        thumb_path: "/d/Library/01J.showoff/thumb.png".into(),
        edited: false,
        bytes: 12345,
    }
}

const ITEM: &str = concat!(
    r#"{"id":"01J","kind":"still","created_unix_ms":1796053507000,"width_px":600,"#,
    r#""height_px":400,"scale":2.0,"title":"Safari","source":{"kind":"window","#,
    r#""app":"Safari","window_title":"Start Page","display":1},"#,
    r#""bundle_path":"/d/Library/01J.showoff","#,
    r#""media_path":"/d/Library/01J.showoff/capture.png","#,
    r#""source_path":"/d/Library/01J.showoff/capture.png","#,
    r#""thumb_path":"/d/Library/01J.showoff/thumb.png","edited":false,"bytes":12345}"#
);

fn settings() -> Settings {
    Settings::defaults("/d/Pictures", "/d/Pictures/Library")
}

const SETTINGS: &str = concat!(
    r#"{"primary_shortcut":"cmd+shift+2","copy_after_capture":true,"#,
    r#""save_after_capture":false,"show_thumbnail":true,"still_format":"png","#,
    r#""jpeg_quality":90,"export_dir":"/d/Pictures","library_dir":"/d/Pictures/Library","#,
    r#""retention_days":null}"#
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
            (50, "library.list"),
            (51, "library.get"),
            (52, "library.delete"),
            (53, "library.reveal"),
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
        ]
    );
    assert_eq!(ABI_VERSION, 3);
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
            r#""retention_days":30,"last_region":{{"display":1,"rect":{RECT}}}}}"#
        )),
        "{json}"
    );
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
        &PermissionReply {
            screen_recording: Permission::Denied,
        },
        r#"{"screen_recording":"denied"}"#,
    );
}

#[test]
fn request_and_reply_shapes() {
    pin(
        &PingReply {
            version: "0.0.1".into(),
            abi: 3,
        },
        r#"{"version":"0.0.1","abi":3}"#,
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
        },
        r#"{"target":{"kind":"last_region"}}"#,
    );
    pin(
        &TakeRequest {
            target: Target::Window { window: 77 },
            copy: Some(false),
            save: Some(true),
        },
        r#"{"target":{"kind":"window","window":77},"copy":false,"save":true}"#,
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
            saved_path: None,
        },
        &format!(r#"{{"k":"evt","t":"capture.finished","v":{{"item":{ITEM},"copied":true}}}}"#),
    );
    pin_event(
        Event::CaptureFinished {
            item: item(),
            copied: false,
            saved_path: Some("/d/Pictures/a.png".into()),
        },
        &format!(
            r#"{{"k":"evt","t":"capture.finished","v":{{"item":{ITEM},"copied":false,"saved_path":"/d/Pictures/a.png"}}}}"#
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
