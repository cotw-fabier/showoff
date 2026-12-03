use serde_json::json;
use showoff_types::{ABI_VERSION, CoreInfo, PingReply, Settings};

use super::*;

struct Fixture {
    session: Session,
    dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    // Resolved without the environment, so a `SHOWOFF_DATA_DIR` set for the
    // whole run does not make the tests share one directory.
    let paths = showoff_core::DataPaths::resolve_with(Some(dir.path()), None, None).unwrap();
    let core = Core::open_at(paths, showoff_core::Services::unsupported());
    let session = Session::with_backend(Arc::new(core));
    Fixture { session, dir }
}

async fn call(session: &Session, op: Op, payload: Value) -> Result<Value, CoreError> {
    let bytes = serde_json::to_vec(&payload).unwrap();
    let Envelope::Response { id, ok, err } = session.call(9, op as u32, bytes).await else {
        panic!("expected a response");
    };
    assert_eq!(id, 9);
    match err {
        Some(err) => Err(err),
        None => Ok(ok.unwrap()),
    }
}

#[tokio::test]
async fn ping_and_info_round_trip_through_the_dispatcher() {
    let f = fixture();
    let reply: PingReply =
        serde_json::from_value(call(&f.session, Op::CorePing, Value::Null).await.unwrap()).unwrap();
    assert_eq!(reply.abi, ABI_VERSION);
    let info: CoreInfo =
        serde_json::from_value(call(&f.session, Op::CoreInfo, Value::Null).await.unwrap()).unwrap();
    assert_eq!(info.abi, 8);
    assert_eq!(std::path::Path::new(&info.data_dir), f.dir.path());
}

#[tokio::test]
async fn an_unknown_op_is_an_error_response() {
    let f = fixture();
    let Envelope::Response { err, .. } = f.session.call(1, 999_999, vec![]).await else {
        panic!("expected a response");
    };
    assert_eq!(err.unwrap().code, ErrorCode::UnknownOp);
    // 79 is the free code left in the edit range.
    let Envelope::Response { err, .. } = f.session.call(1, 79, vec![]).await else {
        panic!("expected a response");
    };
    assert_eq!(err.unwrap().code, ErrorCode::UnknownOp);
}

#[tokio::test]
async fn settings_get_set_and_the_changed_event() {
    let f = fixture();
    let mut events = f.session.subscribe();
    let before: Settings = serde_json::from_value(
        call(&f.session, Op::SettingsGet, Value::Null)
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(before.copy_after_capture);

    let after: Settings = serde_json::from_value(
        call(
            &f.session,
            Op::SettingsSet,
            json!({"copy_after_capture": false}),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(!after.copy_after_capture);
    assert_eq!(
        events.try_recv().unwrap(),
        Event::SettingsChanged {
            settings: after.clone()
        }
    );
    let read: Settings = serde_json::from_value(
        call(&f.session, Op::SettingsGet, Value::Null)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(read, after);

    let err = call(&f.session, Op::SettingsSet, json!({"jpeg_quality": 0}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn ui_request_replies_empty_and_is_rebroadcast() {
    let f = fixture();
    let mut events = f.session.subscribe();
    let reply = call(
        &f.session,
        Op::UiRequest,
        json!({"action": "editor.open", "args": {"id": "01J"}}),
    )
    .await
    .unwrap();
    assert_eq!(reply, json!({}));
    assert_eq!(
        events.try_recv().unwrap(),
        Event::UiRequested {
            action: "editor.open".into(),
            args: json!({"id": "01J"}),
        }
    );
}

/// What `export.preset_save` of a good preset answers: it is saved (the
/// presets file lives in the data directory, not behind a service).
const PRESET_SAVE: Option<ErrorCode> = None;

/// Every op is dispatched: a well-formed payload reaches the core (here over
/// stand-in services, which answer `unsupported`, so no screen is needed),
/// and a malformed one is `invalid_argument` for every op that takes a
/// payload.
#[tokio::test]
async fn every_op_decodes_its_payload_and_reaches_the_core() {
    // M6: before `live.start` the ops that act on the session find
    // nothing; reading, pointer samples and the lens off are fine.
    const LIVE_START: Option<ErrorCode> = None;
    const LIVE_NONE: Option<ErrorCode> = Some(ErrorCode::NotFound);
    const LIVE_IDLE: Option<ErrorCode> = None;
    let f = fixture();
    let unsupported = Some(ErrorCode::Unsupported);
    let not_found = Some(ErrorCode::NotFound);
    let not_recording = Some(ErrorCode::NotRecording);
    let job_not_found = Some(ErrorCode::JobNotFound);
    let region =
        json!({"kind": "region", "display": 1, "rect": {"x": 0, "y": 0, "w": 10, "h": 10}});
    // (op, a good payload, the error a good payload gets, takes a payload)
    let table = [
        (Op::CorePing, Value::Null, None, false),
        (Op::CoreInfo, Value::Null, None, false),
        (
            Op::HotkeyRegister,
            json!({"id": "t", "accelerator": "not a key"}),
            Some(ErrorCode::InvalidArgument),
            true,
        ),
        (Op::SettingsGet, Value::Null, None, false),
        (Op::SettingsSet, json!({}), None, false),
        (Op::PermissionStatus, Value::Null, unsupported, false),
        (
            Op::PermissionRequest,
            json!({"kind": "screen_recording"}),
            unsupported,
            true,
        ),
        (Op::CaptureContent, Value::Null, unsupported, false),
        (
            Op::CaptureSnapshot,
            json!({"display": 1}),
            unsupported,
            true,
        ),
        (
            Op::CaptureTake,
            json!({"target": region}),
            unsupported,
            true,
        ),
        // No text engine behind the stand-ins: refused before capturing.
        // `{"unexpected": []}` names neither a target nor an id.
        (
            Op::CaptureText,
            json!({"target": region, "copy": false}),
            unsupported,
            true,
        ),
        (
            Op::LibraryList,
            json!({"limit": 20, "offset": 0}),
            unsupported,
            true,
        ),
        (Op::LibraryGet, json!({"id": "a"}), unsupported, true),
        (Op::LibraryDelete, json!({"id": "a"}), unsupported, true),
        (Op::LibraryReveal, json!({"id": "a"}), unsupported, true),
        (
            Op::ExportRun,
            json!({"id": "a", "destination": "clipboard"}),
            unsupported,
            true,
        ),
        // `edit.open` asks the library first; the other edit ops name a
        // session, and there is none.
        (Op::EditOpen, json!({"id": "a"}), unsupported, true),
        (
            Op::EditApply,
            json!({"session": 1, "command": {"kind": "clear"}}),
            not_found,
            true,
        ),
        (Op::EditEndGesture, json!({"session": 1}), not_found, true),
        (Op::EditUndo, json!({"session": 1}), not_found, true),
        (Op::EditRedo, json!({"session": 1}), not_found, true),
        (
            Op::EditAttachTexture,
            json!({"session": 1, "texture": 7}),
            not_found,
            true,
        ),
        (Op::EditClose, json!({"session": 1}), not_found, true),
        (
            Op::EditHitTest,
            json!({"session": 1, "point": {"x": 1, "y": 2}, "tolerance": 4}),
            not_found,
            true,
        ),
        (Op::EditRevert, json!({"session": 1}), not_found, true),
        (Op::UiRequest, json!({"action": "library.open"}), None, true),
        (Op::LibraryOpen, json!({"id": "a"}), unsupported, true),
        (
            Op::LibraryAckRecovered,
            json!({"id": "a"}),
            unsupported,
            true,
        ),
        // Recording: no recorder yet (M2 phase A). Payloads of all-optional
        // keys ignore unknown ones, so they have no malformed case here.
        (
            Op::RecordPrepare,
            json!({"target": region}),
            unsupported,
            false,
        ),
        (
            Op::RecordStart,
            json!({"target": region, "mic": true}),
            unsupported,
            true,
        ),
        (Op::RecordPause, Value::Null, not_recording, false),
        (Op::RecordResume, Value::Null, not_recording, false),
        (Op::RecordStop, Value::Null, not_recording, false),
        (Op::RecordDiscard, Value::Null, not_recording, false),
        (Op::RecordRestart, Value::Null, not_recording, false),
        (
            Op::RecordMarker,
            json!({"label": "x"}),
            not_recording,
            false,
        ),
        (Op::RecordStatus, Value::Null, None, false),
        (
            Op::RecordSetMic,
            json!({"enabled": true, "device": null}),
            not_recording,
            false,
        ),
        // Without a recorder the permission is unknown: refused, nothing
        // opened.
        (
            Op::RecordMeter,
            json!({"on": true}),
            Some(ErrorCode::PermissionDenied),
            true,
        ),
        (Op::AudioDevices, Value::Null, unsupported, false),
        // The video editor: `video.open` asks the library first; the other
        // video ops name a session, and there is none.
        (Op::VideoOpen, json!({"id": "a"}), unsupported, true),
        (
            Op::VideoApply,
            json!({"session": 1, "command": {"op": "split", "at_us": 0}}),
            not_found,
            true,
        ),
        (Op::VideoEndGesture, json!({"session": 1}), not_found, true),
        (Op::VideoUndo, json!({"session": 1}), not_found, true),
        (Op::VideoRedo, json!({"session": 1}), not_found, true),
        (
            Op::VideoAttachTexture,
            json!({"session": 1, "texture": 7}),
            not_found,
            true,
        ),
        (Op::VideoClose, json!({"session": 1}), not_found, true),
        (
            Op::VideoHitTest,
            json!({"session": 1, "point": {"x": 1, "y": 2}, "tolerance": 4}),
            not_found,
            true,
        ),
        (Op::VideoRevert, json!({"session": 1}), not_found, true),
        (
            Op::VideoPlay,
            json!({"session": 1, "rate": 2}),
            not_found,
            true,
        ),
        (Op::VideoPause, json!({"session": 1}), not_found, true),
        (
            Op::VideoSeek,
            json!({"session": 1, "at_us": 0, "scrub": true}),
            not_found,
            true,
        ),
        (
            Op::VideoStep,
            json!({"session": 1, "frames": -1}),
            not_found,
            true,
        ),
        (
            Op::VideoWaveform,
            json!({"session": 1, "track": 2, "buckets": 100}),
            not_found,
            true,
        ),
        (
            Op::VideoFilmstrip,
            json!({"session": 1, "count": 10, "height_px": 48}),
            not_found,
            true,
        ),
        (Op::ExportPresets, Value::Null, None, false),
        (
            Op::ExportPresetSave,
            json!({"name": "Mine", "format": "gif", "fps": 10, "audio": false}),
            PRESET_SAVE,
            true,
        ),
        (
            Op::ExportPresetDelete,
            json!({"id": "nope"}),
            not_found,
            true,
        ),
        (
            Op::ExportEnqueue,
            json!({"id": "a", "preset_id": "mp4-720p"}),
            unsupported,
            true,
        ),
        (Op::ExportJobs, Value::Null, None, false),
        (Op::ExportCancel, json!({"job": 1}), job_not_found, true),
        (Op::ExportRetry, json!({"job": 1}), job_not_found, true),
        (Op::ExportRemove, json!({"job": 1}), job_not_found, true),
        // M4: an import reports each file in `failed`; the session ops name
        // a session, and there is none.
        (Op::LibraryImport, json!({"paths": ["/a.png"]}), None, true),
        (
            Op::StoryboardCreate,
            json!({"ids": ["a"]}),
            unsupported,
            true,
        ),
        (
            Op::VideoAddMedia,
            json!({"session": 1, "ids": ["a"]}),
            not_found,
            true,
        ),
        (Op::VoiceStart, json!({"session": 1}), not_found, true),
        (Op::VoiceStop, json!({"session": 1}), not_found, true),
        (Op::VoiceCancel, json!({"session": 1}), not_found, true),
        (
            Op::NarrateStart,
            json!({"session": 1, "texture": 3}),
            not_found,
            true,
        ),
        (Op::NarrateNext, json!({"session": 1}), not_found, true),
        (Op::NarratePrev, json!({"session": 1}), not_found, true),
        (
            Op::NarrateAnnot,
            json!({"session": 1, "command": {"kind": "clear"}}),
            not_found,
            true,
        ),
        (Op::NarrateClear, json!({"session": 1}), not_found, true),
        (Op::NarratePause, json!({"session": 1}), not_found, true),
        (Op::NarrateResume, json!({"session": 1}), not_found, true),
        (Op::NarrateStop, json!({"session": 1}), not_found, true),
        (Op::NarrateCancel, json!({"session": 1}), not_found, true),
        (
            Op::NarrateHitTest,
            json!({"session": 1, "point": {"x": 1, "y": 2}, "tolerance": 4}),
            not_found,
            true,
        ),
        // M5: show items ask the library first; the live ops name a show,
        // and none runs; the angle viewer names a session, and there is none.
        (
            Op::VideoAnglesAttach,
            json!({"session": 1, "texture": 7}),
            not_found,
            true,
        ),
        (
            Op::VideoAnglesDetach,
            json!({"session": 1}),
            not_found,
            true,
        ),
        (Op::ShowCreate, json!({"ids": []}), unsupported, true),
        (Op::ShowGet, json!({"id": "a"}), unsupported, true),
        (
            Op::ShowEdit,
            json!({"id": "a", "command": {"op": "remove", "scene": "scene-1"}}),
            unsupported,
            true,
        ),
        (
            Op::ShowStart,
            json!({"id": "a", "texture": 1}),
            unsupported,
            true,
        ),
        (
            Op::ShowSwitch,
            json!({"show": 1, "scene": "scene-1", "host_ns": 5}),
            not_found,
            true,
        ),
        (Op::ShowNext, json!({"show": 1}), not_found, true),
        (Op::ShowPrev, json!({"show": 1}), not_found, true),
        (
            Op::ShowAnnot,
            json!({"show": 1, "command": {"kind": "clear"}}),
            not_found,
            true,
        ),
        (Op::ShowClear, json!({"show": 1}), not_found, true),
        (Op::ShowPause, json!({"show": 1}), not_found, true),
        (Op::ShowResume, json!({"show": 1}), not_found, true),
        (
            Op::ShowMarker,
            json!({"show": 1, "label": "x"}),
            not_found,
            true,
        ),
        (Op::ShowStop, json!({"show": 1}), not_found, true),
        (Op::ShowCancel, json!({"show": 1}), not_found, true),
        (
            Op::ShowHitTest,
            json!({"show": 1, "point": {"x": 1, "y": 2}, "tolerance": 4}),
            not_found,
            true,
        ),
        // M6: live annotation runs with no other session; until it starts,
        // the ops that act on it find nothing.
        (Op::LiveMode, json!({"mode": "pointing"}), LIVE_NONE, true),
        (Op::LiveTool, json!({"tool": "arrow"}), LIVE_NONE, false),
        (
            Op::LiveGesture,
            json!({"phase": "begin", "point": {"x": 1, "y": 2}, "host_ns": 0}),
            LIVE_NONE,
            true,
        ),
        (
            Op::LiveAnnot,
            json!({"command": {"kind": "clear"}}),
            LIVE_NONE,
            true,
        ),
        (Op::LiveClear, Value::Null, LIVE_NONE, false),
        (Op::LiveUndo, Value::Null, LIVE_NONE, false),
        (Op::LiveRedo, Value::Null, LIVE_NONE, false),
        (
            Op::LiveHitTest,
            json!({"point": {"x": 1, "y": 2}, "tolerance": 4}),
            LIVE_IDLE,
            true,
        ),
        (
            Op::LivePointer,
            json!({"point": {"x": 1, "y": 2}, "host_ns": 0}),
            LIVE_IDLE,
            true,
        ),
        (Op::LiveSceneGet, Value::Null, LIVE_IDLE, false),
        (Op::LiveLens, json!({"on": false}), LIVE_IDLE, true),
        (Op::LiveStart, json!({}), LIVE_START, false),
        // Last: it ends the session `live.start` began.
        (Op::LiveStop, Value::Null, LIVE_IDLE, false),
    ];
    // `hotkey.unregister` needs a main run loop to answer; its decoding is
    // covered below with the malformed payload.
    let covered: Vec<Op> = table.iter().map(|row| row.0).collect();
    for op in Op::ALL {
        assert!(
            covered.contains(op) || *op == Op::HotkeyUnregister,
            "{} is not covered",
            op.name()
        );
    }
    for (op, payload, expected, takes_payload) in table {
        let got = call(&f.session, op, payload).await.err().map(|e| e.code);
        assert_eq!(got, expected, "{}", op.name());
        if takes_payload {
            let bad = call(&f.session, op, json!({"unexpected": []})).await;
            assert_eq!(
                bad.unwrap_err().code,
                ErrorCode::InvalidArgument,
                "{} with a malformed payload",
                op.name()
            );
        }
    }
    // The all-optional payloads: empty means `{}`, a wrong type is refused.
    for (op, bad, expected) in [
        (Op::RecordPrepare, json!({"target": 5}), unsupported),
        (Op::RecordMarker, json!({"label": 5}), not_recording),
        (Op::RecordSetMic, json!({"device": 5}), not_recording),
    ] {
        let err = call(&f.session, op, bad).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{}", op.name());
        for empty in [&b""[..], b" ", b"null", b"{}"] {
            let Envelope::Response { err, .. } = f.session.call(1, op as u32, empty.to_vec()).await
            else {
                panic!("expected a response");
            };
            assert_eq!(
                err.map(|e| e.code),
                expected,
                "{} with {empty:?}",
                op.name()
            );
        }
    }
    // The built-in presets, and they cannot be deleted.
    let presets = call(&f.session, Op::ExportPresets, Value::Null)
        .await
        .unwrap();
    assert_eq!(presets["presets"][0]["id"], "mp4-source");
    // The seven built-ins and the one the table saved.
    assert_eq!(presets["presets"].as_array().unwrap().len(), 8);
    assert_eq!(presets["presets"][7]["name"], "Mine");
    let err = call(
        &f.session,
        Op::ExportPresetDelete,
        json!({"id": "gif-480p"}),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let jobs = call(&f.session, Op::ExportJobs, Value::Null).await;
    assert_eq!(jobs.unwrap(), json!({"jobs": []}));
    let status = call(&f.session, Op::RecordStatus, Value::Null).await;
    assert_eq!(status.unwrap(), json!({"state": null}));
    let bad = call(&f.session, Op::HotkeyUnregister, json!({})).await;
    assert_eq!(bad.unwrap_err().code, ErrorCode::InvalidArgument);
    let Envelope::Response { err, .. } = f
        .session
        .call(1, Op::HotkeyRegister as u32, b"{".to_vec())
        .await
    else {
        panic!("expected a response");
    };
    assert_eq!(err.unwrap().code, ErrorCode::InvalidArgument);
}

#[tokio::test]
async fn an_unknown_surface_token_gives_nothing() {
    let f = fixture();
    assert!(f.session.take_surface(1).is_none());
}

/// The dispatcher over the real library: ids that name nothing are
/// `not_found` on every op that takes one, and an empty library lists empty.
#[tokio::test(flavor = "multi_thread")]
async fn the_real_library_answers_through_the_dispatcher() {
    let dir = tempfile::tempdir().unwrap();
    let paths = showoff_core::DataPaths::resolve_with(Some(dir.path()), None, None).unwrap();
    let (events, _) = broadcast::channel(8);
    let library_dir = paths.default_library_dir();
    let services = showoff_core::real::services(&paths, library_dir, false, events);
    let session = Session::with_backend(Arc::new(Core::open_at(paths, services)));

    let page = call(&session, Op::LibraryList, json!({"limit": 20, "offset": 0}))
        .await
        .unwrap();
    assert_eq!(page, json!({"items": [], "total": 0}));
    for (op, payload) in [
        (Op::LibraryGet, json!({"id": "nope"})),
        (Op::LibraryDelete, json!({"id": "nope"})),
        (Op::LibraryReveal, json!({"id": "nope"})),
        (Op::LibraryOpen, json!({"id": "nope"})),
        (Op::LibraryAckRecovered, json!({"id": "nope"})),
        (Op::ExportRun, json!({"id": "nope", "destination": "file"})),
    ] {
        let err = call(&session, op, payload).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound, "{}", op.name());
    }
    let err = call(
        &session,
        Op::SettingsSet,
        json!({"primary_shortcut": "not a key"}),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = call(
        &session,
        Op::CaptureTake,
        json!({"target": {"kind": "last_region"}}),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

/// A grey PNG to import.
fn grey_png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_image_data(&vec![200u8; (width * height * 3) as usize])
        .unwrap();
    drop(writer);
    bytes
}

/// An edit from open to close as a front-end sends it: JSON in, JSON out,
/// over the real library and engine.
#[tokio::test(flavor = "multi_thread")]
async fn an_edit_runs_through_the_dispatcher() {
    let dir = tempfile::tempdir().unwrap();
    let paths = showoff_core::DataPaths::resolve_with(Some(dir.path()), None, None).unwrap();
    let (events, _) = broadcast::channel(8);
    let library_dir = paths.default_library_dir();
    let services = showoff_core::real::services(&paths, library_dir, false, events);
    let core = Arc::new(Core::open_at(paths, services));
    let session = Session::with_backend(core.clone());
    let item = core.import_still(grey_png(320, 200), 2.0).await.unwrap();
    assert!(!core.engine_started());

    // The ops that name a session did not start the engine either.
    let err = call(&session, Op::EditUndo, json!({"session": 1}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert!(!core.engine_started());

    let opened = call(&session, Op::EditOpen, json!({"id": item.id}))
        .await
        .unwrap();
    let edit = opened["session"].as_u64().unwrap();
    assert_eq!(opened["id"], json!(item.id));
    assert_eq!(opened["revision"], json!(0));
    assert_eq!(
        opened["document"],
        json!({
            "version": 1,
            "base": {"width_px": 320, "height_px": 200, "scale": 2.0},
            "crop": null,
            "objects": [],
            "next_id": 1,
        })
    );
    assert_eq!(opened["bounds"], json!({}));
    assert_eq!(opened["step_numbers"], json!({}));
    assert_eq!(opened["output_width_px"], json!(320));
    assert_eq!(opened["can_undo"], json!(false));

    let added = call(
        &session,
        Op::EditApply,
        json!({"session": edit, "command": {"kind": "add", "shape": {
            "kind": "step", "center": {"x": 100, "y": 100}}}}),
    )
    .await
    .unwrap();
    assert_eq!(added["touched"], json!(1));
    assert_eq!(added["step_numbers"], json!({"1": 1}));
    assert_eq!(added["document"]["objects"][0]["kind"], json!("step"));
    assert!(added["bounds"]["1"]["w"].as_f64().unwrap() > 0.0);
    assert_eq!(added["touched_bounds"], added["bounds"]["1"]);

    let moved = call(
        &session,
        Op::EditApply,
        json!({"session": edit, "gesture": 3,
               "command": {"kind": "move", "id": 1, "dx": 5, "dy": 5}}),
    )
    .await
    .unwrap();
    let moved = moved.as_object().unwrap();
    assert!(!moved.contains_key("document"));
    assert!(!moved.contains_key("bounds"));
    assert!(!moved.contains_key("step_numbers"));
    assert_eq!(moved["touched"], json!(1));
    assert_eq!(moved["revision"], json!(2));

    let hit = call(
        &session,
        Op::EditHitTest,
        json!({"session": edit, "point": {"x": 105, "y": 105}, "tolerance": 2}),
    )
    .await
    .unwrap();
    assert_eq!(hit, json!({"ids": [1]}));

    for op in [Op::EditEndGesture, Op::EditUndo, Op::EditRedo] {
        let state = call(&session, op, json!({"session": edit})).await.unwrap();
        assert!(state["document"].is_object(), "{}", op.name());
    }
    let reverted = call(&session, Op::EditRevert, json!({"session": edit}))
        .await
        .unwrap();
    assert_eq!(reverted["document"]["objects"], json!([]));
    call(&session, Op::EditUndo, json!({"session": edit}))
        .await
        .unwrap();

    // A command the model refuses, and one that is not a command at all.
    let err = call(
        &session,
        Op::EditApply,
        json!({"session": edit, "command": {"kind": "remove", "id": 99}}),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = call(
        &session,
        Op::EditApply,
        json!({"session": edit, "command": {"kind": "explode"}}),
    )
    .await
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    let closed = call(&session, Op::EditClose, json!({"session": edit}))
        .await
        .unwrap();
    assert_eq!(closed["edited"], json!(true));
    assert_eq!(closed["source_path"], json!(item.media_path));
    assert!(
        closed["media_path"]
            .as_str()
            .unwrap()
            .ends_with("edited.png")
    );
    let got = call(&session, Op::LibraryGet, json!({"id": item.id}))
        .await
        .unwrap();
    assert_eq!(got, closed);
}
