//! A video edit and export from the terminal, end to end: the `showoff`
//! binary, the real library, the real engine and the real export, in a
//! temporary data root. The "recording" is generated: an `ffmpeg` test
//! pattern with two quiet tones, and a synthetic input track (capture
//! geometry, cursor moves and two clicks; no keys). Skipped when `ffmpeg`
//! is not installed. Nothing looks at the screen, the clipboard or a
//! speaker (the CLI's preview is silent).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use showoff_input::{CaptureFrame, Event, Header, Record, Writer};

const W: u32 = 640;
const H: u32 = 360;

fn ffmpeg() -> Option<PathBuf> {
    ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

fn make_media(ffmpeg: &Path, out: &Path) {
    let status = Command::new(ffmpeg)
        .args(["-loglevel", "error", "-f", "lavfi", "-i"])
        .arg(format!("testsrc2=size={W}x{H}:rate=30"))
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args(["-f", "lavfi", "-i", "sine=frequency=660:sample_rate=48000"])
        .args(["-t", "4", "-map", "0:v", "-map", "1:a", "-map", "2:a"])
        .args(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"])
        .args(["-ac:a:0", "2", "-ac:a:1", "1", "-af", "volume=0.05"])
        .arg(out)
        .status()
        .unwrap();
    assert!(status.success());
}

/// An input track: the video covers 320x180 points at (100, 50), scale 2;
/// the cursor sweeps right and clicks twice.
fn make_track(out: &Path) {
    const T0: u64 = 1_000_000_000;
    let file = std::fs::File::create(out).unwrap();
    let mut writer = Writer::new(file, &Header::new(T0, (1, 1), 1_796_000_000_000)).unwrap();
    let ms = |t: u64| T0 + t * 1_000_000;
    writer
        .write(&Record::new(
            ms(0),
            Event::VideoStart {
                first_pts_host_ns: ms(0),
            },
        ))
        .unwrap();
    writer
        .write(&Record::new(
            ms(0),
            Event::CaptureFrame(CaptureFrame {
                x: 100.0,
                y: 50.0,
                w: 320.0,
                h: 180.0,
                scale: 2.0,
            }),
        ))
        .unwrap();
    for i in 0..=40u64 {
        let x = 120.0 + i as f32 * 6.0;
        writer
            .write(&Record::new(ms(i * 100), Event::Move { x, y: 140.0 }))
            .unwrap();
    }
    for (t, x) in [(1_000u64, 180.0f32), (1_200, 192.0)] {
        for down in [true, false] {
            writer
                .write(&Record::new(
                    ms(t + if down { 0 } else { 80 }),
                    Event::Button {
                        button: 0,
                        down,
                        clicks: 1,
                        x,
                        y: 140.0,
                    },
                ))
                .unwrap();
        }
    }
    writer.flush().unwrap();
}

struct Root {
    _dir: tempfile::TempDir,
    data: PathBuf,
    work: PathBuf,
}

impl Root {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        Self {
            data,
            work,
            _dir: dir,
        }
    }

    /// Run the CLI; every stdout line is JSON.
    fn run(&self, args: &[&str]) -> (Vec<Value>, bool) {
        let output = Command::new(env!("CARGO_BIN_EXE_showoff"))
            .args(args)
            .env("SHOWOFF_DATA_DIR", &self.data)
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        if !output.status.success() {
            eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        }
        let lines = stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
            .collect();
        (lines, output.status.success())
    }
}

fn ok(line: &Value) -> &Value {
    line.get("ok").unwrap_or_else(|| panic!("not ok: {line}"))
}

#[test]
fn a_recording_is_edited_and_exported_from_the_terminal() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let root = Root::new();
    let media = root.work.join("synth.mp4");
    let track = root.work.join("input.soit");
    make_media(&ffmpeg, &media);
    make_track(&track);

    let (lines, success) = root.run(&[
        "video",
        "import",
        media.to_str().unwrap(),
        "--scale",
        "2",
        "--input",
        track.to_str().unwrap(),
    ]);
    assert!(success);
    let item = &lines[0];
    let id = item["id"].as_str().unwrap().to_owned();
    assert_eq!(
        item["tracks"],
        json!({"system_audio": true, "mic": true, "input": true})
    );

    let recorded_poster =
        std::fs::read(PathBuf::from(item["bundle_path"].as_str().unwrap()).join("poster.png"))
            .unwrap();

    // A script: cut the first second away, add an annotation from 2 s,
    // generate auto zoom from the clicks, undo and redo it.
    let script = root.work.join("edit.json");
    std::fs::write(
        &script,
        json!([
            {"op": "trim", "clip": 4, "edge": "in", "to_us": 1_000_000, "ripple": true},
            {"op": "annot", "command": {"kind": "add", "shape": {"kind": "rectangle",
                "rect": {"x": 40, "y": 40, "w": 200, "h": 100}}}, "in_us": 2_000_000},
            {"op": "auto_zoom"},
            "undo",
            "redo",
            {"op": "cursor", "size": 2.0},
            {"waveform": {"track": 2, "buckets": 16}},
            {"filmstrip": {"count": 3, "height_px": 36}},
            {"seek": 1_500_000}
        ])
        .to_string(),
    )
    .unwrap();
    let (lines, success) = root.run(&["video", "run", &id, script.to_str().unwrap()]);
    assert!(success, "{lines:?}");
    let opened = ok(&lines[0]);
    assert_eq!(opened["cursor_available"], true, "{opened}");
    let trimmed = ok(&lines[1]);
    // The file is 4 s long as its container says (the header probe; the
    // last frame starts at 3.967 s and lasts 1/30 s); 1 s trimmed.
    assert_eq!(trimmed["duration_us"], 3_000_000, "{trimmed}");
    let zoomed = ok(&lines[3]);
    let keys = zoomed["document"]["camera"]["keys"].as_array().unwrap();
    assert!(!keys.is_empty(), "auto zoom made no keys: {zoomed}");
    assert!(keys.iter().all(|k| k["auto"] == true));
    let peaks = ok(&lines[7])["peaks"].as_array().unwrap();
    assert_eq!(peaks.len(), 16);
    assert!(peaks.iter().any(|p| p.as_f64().unwrap() > 0.0));
    let frames = ok(&lines[8])["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 3);
    let closed = ok(lines.last().unwrap());
    assert_eq!(closed["edited"], true);
    assert!(closed["edited_unix_ms"].is_u64());
    let bundle = PathBuf::from(closed["bundle_path"].as_str().unwrap());
    let project: Value =
        serde_json::from_str(&std::fs::read_to_string(bundle.join("project.json")).unwrap())
            .unwrap();
    assert_eq!(project["cursor"]["size"], 2.0);
    // The poster now shows the edited timeline (it starts 1 s later).
    assert_ne!(
        std::fs::read(bundle.join("poster.png")).unwrap(),
        recorded_poster
    );
    // The recording is never changed.
    assert_eq!(
        std::fs::read(bundle.join("recording.mp4")).unwrap(),
        std::fs::read(&media).unwrap()
    );

    // Export with a preset to a path; then a GIF to the export folder.
    let out = root.work.join("out.mp4");
    let (lines, success) = root.run(&[
        "video",
        "export",
        &id,
        "--preset",
        "mp4-720p",
        "--path",
        out.to_str().unwrap(),
    ]);
    assert!(success, "{lines:?}");
    assert_eq!(lines[0]["state"], "done");
    assert!(std::fs::metadata(&out).unwrap().len() > 1000);
    let (lines, success) = root.run(&["video", "export", &id, "--preset", "gif-480p"]);
    assert!(success, "{lines:?}");
    let gif = PathBuf::from(lines[0]["path"].as_str().unwrap());
    assert_eq!(gif.extension().unwrap(), "gif");
    assert!(gif.starts_with(&root.data));
    assert_eq!(&std::fs::read(&gif).unwrap()[..3], b"GIF");

    // The item knows its latest export.
    let (lines, _) = root.run(&["library", "get", &id]);
    assert_eq!(
        ok(&lines[0])["exported_path"].as_str(),
        Some(gif.to_str().unwrap())
    );

    // Revert: unedited again, the full length back.
    let (lines, success) = root.run(&["video", "revert", &id]);
    assert!(success);
    assert_eq!(ok(&lines[1])["duration_us"], 4_000_000);
}
