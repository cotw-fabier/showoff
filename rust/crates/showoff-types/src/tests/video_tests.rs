//! The M3 contract's shapes (`docs/notes/WAVE_20261130221546.md`).

use super::*;

fn state() -> VideoState {
    VideoState {
        session: 2,
        id: "01J".into(),
        revision: 3,
        document: Some(serde_json::json!({"version": 1, "kind": "video"})),
        duration_us: 12_345_000,
        playhead_us: 1_000_000,
        playing: false,
        rate: 1.0,
        output_width_px: 1920,
        output_height_px: 1080,
        bounds: Some([(4, PixelRect::new(1.0, 2.0, 30.0, 40.0))].into()),
        touched: None,
        cursor_available: true,
        cursor_note: None,
        can_undo: true,
        can_redo: false,
    }
}

#[test]
fn video_state_shapes() {
    pin(
        &state(),
        concat!(
            r#"{"session":2,"id":"01J","revision":3,"document":{"kind":"video","version":1},"#,
            r#""duration_us":12345000,"playhead_us":1000000,"playing":false,"rate":1.0,"#,
            r#""output_width_px":1920,"output_height_px":1080,"#,
            r#""bounds":{"4":{"x":1.0,"y":2.0,"w":30.0,"h":40.0}},"#,
            r#""cursor_available":true,"can_undo":true,"can_redo":false}"#
        ),
    );
    // A gesture reply: no document, no bounds; touched ids; a cursor note.
    let gesture = VideoState {
        document: None,
        bounds: None,
        touched: Some(vec![7, 8]),
        cursor_available: false,
        cursor_note: Some("no capture geometry".into()),
        ..state()
    };
    pin(
        &gesture,
        concat!(
            r#"{"session":2,"id":"01J","revision":3,"duration_us":12345000,"#,
            r#""playhead_us":1000000,"playing":false,"rate":1.0,"#,
            r#""output_width_px":1920,"output_height_px":1080,"touched":[7,8],"#,
            r#""cursor_available":false,"cursor_note":"no capture geometry","#,
            r#""can_undo":true,"can_redo":false}"#
        ),
    );
}

#[test]
fn video_request_shapes() {
    pin(
        &VideoApplyRequest {
            session: 2,
            command: serde_json::json!({"op": "split", "at_us": 1000}),
            gesture: None,
        },
        r#"{"session":2,"command":{"at_us":1000,"op":"split"}}"#,
    );
    pin(
        &VideoApplyRequest {
            session: 2,
            command: serde_json::json!({"op": "clear_auto_zoom"}),
            gesture: Some(9),
        },
        r#"{"session":2,"command":{"op":"clear_auto_zoom"},"gesture":9}"#,
    );
    pin(&VideoSessionRef { session: 2 }, r#"{"session":2}"#);
    pin(
        &VideoAttachTextureRequest {
            session: 2,
            texture: 77,
        },
        r#"{"session":2,"texture":77}"#,
    );
    pin(
        &VideoHitTestRequest {
            session: 2,
            point: PixelPoint::new(10.0, 20.0),
            tolerance: 4.0,
        },
        r#"{"session":2,"point":{"x":10.0,"y":20.0},"tolerance":4.0}"#,
    );
    pin(
        &VideoPlayRequest {
            session: 2,
            rate: None,
        },
        r#"{"session":2}"#,
    );
    pin(
        &VideoPlayRequest {
            session: 2,
            rate: Some(-2.0),
        },
        r#"{"session":2,"rate":-2.0}"#,
    );
    pin(
        &VideoSeekRequest {
            session: 2,
            at_us: 500,
            scrub: Some(true),
        },
        r#"{"session":2,"at_us":500,"scrub":true}"#,
    );
    pin(
        &VideoStepRequest {
            session: 2,
            frames: -1,
        },
        r#"{"session":2,"frames":-1}"#,
    );
    pin(
        &VideoWaveformRequest {
            session: 2,
            track: 3,
            buckets: 400,
        },
        r#"{"session":2,"track":3,"buckets":400}"#,
    );
    pin(
        &VideoWaveformReply {
            peaks: vec![0.0, 0.5, 1.0],
        },
        r#"{"peaks":[0.0,0.5,1.0]}"#,
    );
    pin(
        &VideoFilmstripRequest {
            session: 2,
            count: 10,
            height_px: 48,
        },
        r#"{"session":2,"count":10,"height_px":48}"#,
    );
    pin(
        &VideoFilmstripReply {
            frames: vec![FilmstripFrame {
                t_us: 0,
                path: "/c/0.png".into(),
            }],
        },
        r#"{"frames":[{"t_us":0,"path":"/c/0.png"}]}"#,
    );
}

#[test]
fn preset_shapes_and_builtins() {
    let builtins = ExportPreset::builtins();
    let ids: Vec<&str> = builtins.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "mp4-source",
            "mp4-1080p",
            "mp4-720p",
            "gif-720p",
            "gif-480p",
            "webp-720p",
            "audio-m4a"
        ]
    );
    assert_eq!(builtins[0].id, ExportPreset::DEFAULT_ID);
    for preset in &builtins {
        assert!(preset.builtin);
        preset.validate().unwrap();
    }
    pin(
        &builtins[0],
        r#"{"id":"mp4-source","name":"MP4 – source","builtin":true,"format":"mp4","codec":"hevc","audio":true}"#,
    );
    pin(
        &builtins[1],
        r#"{"id":"mp4-1080p","name":"MP4 – 1080p","builtin":true,"format":"mp4","codec":"h264","max_width_px":1920,"max_height_px":1080,"audio":true}"#,
    );
    pin(
        &builtins[3],
        r#"{"id":"gif-720p","name":"GIF – 720p 15 fps","builtin":true,"format":"gif","max_width_px":1280,"max_height_px":720,"fps":15.0,"audio":false}"#,
    );
    // A new preset from the export panel: no id, no builtin.
    let new: ExportPreset = serde_json::from_str(
        r#"{"name":"Mine","format":"webp","max_height_px":360,"fps":12,"quality":80,"audio":false}"#,
    )
    .unwrap();
    assert_eq!(new.id, "");
    assert!(!new.builtin);
    new.validate().unwrap();
    for bad in [
        r#"{"name":" ","format":"mp4","audio":true}"#,
        r#"{"name":"a","format":"mp4","max_width_px":0,"audio":true}"#,
        r#"{"name":"a","format":"gif","fps":0,"audio":false}"#,
        r#"{"name":"a","format":"gif","quality":101,"audio":false}"#,
        r#"{"name":"a","format":"gif","codec":"h264","audio":false}"#,
    ] {
        let preset: ExportPreset = serde_json::from_str(bad).unwrap();
        assert!(preset.validate().is_err(), "{bad}");
    }
    for (format, name) in [
        (ExportFormat::Mp4, "mp4"),
        (ExportFormat::Gif, "gif"),
        (ExportFormat::Webp, "webp"),
        (ExportFormat::M4a, "m4a"),
        (ExportFormat::Wav, "wav"),
    ] {
        pin(&format, &format!("\"{name}\""));
        assert_eq!(format.extension(), name);
    }
    pin(&PresetId { id: "p-1".into() }, r#"{"id":"p-1"}"#);
}

fn job() -> ExportJob {
    ExportJob {
        id: 1,
        item_id: "01J".into(),
        preset_id: "mp4-source".into(),
        label: "Display recording – MP4 – source".into(),
        path: Some("/d/Pictures/a.mp4".into()),
        destination: JobDestination::Both,
        state: JobState::Running,
        progress: 0.25,
        eta_s: Some(3.5),
        error: None,
        created_unix_ms: 1_796_053_507_000,
        finished_unix_ms: None,
    }
}

const JOB: &str = concat!(
    r#"{"id":1,"item_id":"01J","preset_id":"mp4-source","#,
    r#""label":"Display recording – MP4 – source","path":"/d/Pictures/a.mp4","#,
    r#""destination":"both","state":"running","progress":0.25,"eta_s":3.5,"#,
    r#""created_unix_ms":1796053507000}"#
);

#[test]
fn job_shapes() {
    pin(&job(), JOB);
    let failed = ExportJob {
        path: None,
        destination: JobDestination::File,
        state: JobState::Failed,
        eta_s: None,
        error: Some("engine: no frames".into()),
        finished_unix_ms: Some(1_796_053_508_000),
        ..job()
    };
    pin(
        &failed,
        concat!(
            r#"{"id":1,"item_id":"01J","preset_id":"mp4-source","#,
            r#""label":"Display recording – MP4 – source","#,
            r#""destination":"file","state":"failed","progress":0.25,"#,
            r#""error":"engine: no frames","created_unix_ms":1796053507000,"#,
            r#""finished_unix_ms":1796053508000}"#
        ),
    );
    for (state, name) in [
        (JobState::Queued, "queued"),
        (JobState::Running, "running"),
        (JobState::Done, "done"),
        (JobState::Failed, "failed"),
        (JobState::Cancelled, "cancelled"),
    ] {
        pin(&state, &format!("\"{name}\""));
    }
    pin(&JobDestination::Clipboard, r#""clipboard""#);
    pin(&JobRef { job: 4 }, r#"{"job":4}"#);
    pin(
        &ExportJobsReply { jobs: vec![job()] },
        &format!(r#"{{"jobs":[{JOB}]}}"#),
    );
    let request: ExportEnqueueRequest = serde_json::from_str(r#"{"id":"01J"}"#).unwrap();
    assert_eq!(
        request,
        ExportEnqueueRequest {
            id: "01J".into(),
            preset_id: None,
            preset: None,
            destination: None,
            path: None,
        }
    );
    pin(
        &ExportEnqueueRequest {
            id: "01J".into(),
            preset_id: Some("gif-480p".into()),
            preset: None,
            destination: Some(JobDestination::Clipboard),
            path: Some("/tmp/a.gif".into()),
        },
        r#"{"id":"01J","preset_id":"gif-480p","destination":"clipboard","path":"/tmp/a.gif"}"#,
    );
}

#[test]
fn video_event_shapes() {
    pin_event(
        Event::VideoChanged {
            session: 2,
            revision: 5,
            can_undo: true,
            can_redo: false,
        },
        r#"{"k":"evt","t":"video.changed","v":{"session":2,"revision":5,"can_undo":true,"can_redo":false}}"#,
    );
    pin_event(
        Event::VideoPlayhead {
            session: 2,
            at_us: 33_333,
            playing: true,
        },
        r#"{"k":"evt","t":"video.playhead","v":{"session":2,"at_us":33333,"playing":true}}"#,
    );
    pin_event(
        Event::VideoClosed {
            session: 2,
            id: "01J".into(),
        },
        r#"{"k":"evt","t":"video.closed","v":{"session":2,"id":"01J"}}"#,
    );
    pin_event(
        Event::ExportProgress { job: job() },
        &format!(r#"{{"k":"evt","t":"export.progress","v":{{"job":{JOB}}}}}"#),
    );
    pin_event(
        Event::LibraryChanged {
            reason: LibraryChange::Exported,
            id: Some("01J".into()),
        },
        r#"{"k":"evt","t":"library.changed","v":{"reason":"exported","id":"01J"}}"#,
    );
}

#[test]
fn an_edited_video_item_carries_its_latest_export() {
    let item = CaptureItem {
        kind: CaptureKind::Video,
        edited: true,
        edited_unix_ms: Some(1_796_053_508_000),
        exported_path: Some("/d/Pictures/a.mp4".into()),
        exported_unix_ms: Some(1_796_053_509_000),
        ..item()
    };
    let json = serde_json::to_string(&item).unwrap();
    assert!(
        json.ends_with(
            r#""recovered":false,"edited_unix_ms":1796053508000,"exported_path":"/d/Pictures/a.mp4","exported_unix_ms":1796053509000}"#
        ),
        "{json}"
    );
    assert_eq!(serde_json::from_str::<CaptureItem>(&json).unwrap(), item);
}

#[test]
fn editor_settings_validate_and_migrate() {
    let base = settings();
    assert_eq!(base.editor_cursor_size, 1.0);
    assert_eq!(base.editor_cursor_smoothing, 0.5);
    assert!(base.editor_click_rings && !base.editor_hide_idle_cursor);
    assert_eq!(base.export_preset, "mp4-source");
    let patched = base
        .patched(
            &serde_json::json!({"editor_cursor_size": 2.5, "editor_cursor_smoothing": 0,
                                "editor_hide_idle_cursor": true, "export_preset": "gif-480p"}),
            true,
        )
        .unwrap();
    assert_eq!(patched.editor_cursor_size, 2.5);
    assert_eq!(patched.editor_cursor_smoothing, 0.0);
    assert!(patched.editor_hide_idle_cursor);
    assert_eq!(patched.export_preset, "gif-480p");
    for bad in [
        serde_json::json!({"editor_cursor_size": 0.4}),
        serde_json::json!({"editor_cursor_size": 3.5}),
        serde_json::json!({"editor_cursor_smoothing": 1.5}),
        serde_json::json!({"editor_click_rings": null}),
        serde_json::json!({"export_preset": ""}),
    ] {
        let err = base.patched(&bad, true).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{bad}");
    }
    // An M2 file has none of the editor keys and takes the defaults.
    let m2 = serde_json::json!({"record_fps": 30, "export_dir": "/e", "library_dir": "/e/L"});
    let read = base.patched(&m2, false).unwrap();
    assert_eq!(read.record_fps, 30);
    assert_eq!(read.editor_cursor_size, 1.0);
    assert_eq!(read.export_preset, "mp4-source");
}
