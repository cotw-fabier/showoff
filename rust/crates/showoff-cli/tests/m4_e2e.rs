//! M4 from the terminal, end to end: import, a storyboard, adding slides, a
//! scripted narration pass, a voiceover punch-in and a storyboard export,
//! through the `showoff` binary, the real library and engine, in a temporary
//! data root. All media is generated (images encoded here, a video from
//! `ffmpeg -f lavfi`); the microphone is the CLI's `--tone-mic`, so nothing
//! is recorded and nothing is heard. Skipped when `ffmpeg` is not installed.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use showoff_dest::{
    AlphaMode, ColorProfile, Format, Image, PixelFormat, encode, encode_imageio_type,
};

fn ffmpeg() -> Option<PathBuf> {
    ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

fn picture(w: u32, h: u32, rgb: [u8; 3]) -> Image {
    let mut data = Vec::new();
    for _ in 0..w * h {
        data.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    Image::new(w, h, PixelFormat::Rgba8, AlphaMode::Opaque, data)
        .unwrap()
        .with_color(ColorProfile::Srgb)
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

    fn run(&self, args: &[&str]) -> (Vec<Value>, bool) {
        let output = Command::new(env!("CARGO_BIN_EXE_showoff"))
            .arg("--tone-mic")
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
            .filter(|l| l.starts_with('{'))
            .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
            .collect();
        (lines, output.status.success())
    }

    fn file(&self, name: &str) -> String {
        self.work.join(name).to_string_lossy().into_owned()
    }
}

fn ok(line: &Value) -> &Value {
    line.get("ok").unwrap_or_else(|| panic!("not ok: {line}"))
}

/// The last full document in a script's output.
fn last_document(lines: &[Value]) -> Value {
    lines
        .iter()
        .rev()
        .find_map(|l| l.get("ok").and_then(|ok| ok.get("document")).cloned())
        .expect("a document")
}

fn clips(document: &Value, track: usize) -> Vec<(String, i64, i64)> {
    document["tracks"][track]["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["media"].as_str().unwrap().to_owned(),
                c["start_us"].as_i64().unwrap(),
                c["source_out_us"].as_i64().unwrap() - c["source_in_us"].as_i64().unwrap(),
            )
        })
        .collect()
}

fn voice_track(document: &Value) -> Option<&Value> {
    document["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["role"] == "voice")
}

#[test]
fn import_storyboard_narration_voiceover_and_export() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let root = Root::new();
    let png = root.work.join("red.png");
    std::fs::write(
        &png,
        encode(picture(800, 600, [220, 30, 30]).as_ref(), Format::Png, 0).unwrap(),
    )
    .unwrap();
    let tiff = root.work.join("blue.tiff");
    std::fs::write(
        &tiff,
        encode_imageio_type(
            picture(640, 480, [30, 30, 220]).as_ref(),
            "public.tiff",
            None,
        )
        .unwrap(),
    )
    .unwrap();
    let mov = root.work.join("clip.mov");
    let status = Command::new(&ffmpeg)
        .args([
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=30",
        ])
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
        .args([
            "-t", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac",
        ])
        .args(["-af", "volume=0.05", "-shortest"])
        .arg(&mov)
        .status()
        .unwrap();
    assert!(status.success());
    let pdf = root.work.join("notes.pdf");
    std::fs::write(&pdf, b"%PDF-1.4 not really").unwrap();

    // Import: three items, the PDF refused.
    let (lines, success) = root.run(&[
        "import",
        &root.file("red.png"),
        &root.file("blue.tiff"),
        &root.file("clip.mov"),
        &root.file("notes.pdf"),
    ]);
    assert!(success);
    let result = ok(&lines[0]);
    let items = result["items"].as_array().unwrap();
    assert_eq!(items.len(), 3, "{result}");
    assert_eq!(result["failed"][0]["code"], "unsupported_format");
    assert_eq!(items[0]["kind"], "still");
    assert_eq!(items[0]["source"]["kind"], "import");
    assert_eq!(items[0]["source"]["original_name"], "red.png");
    assert_eq!(
        (
            items[0]["width_px"].as_u64(),
            items[0]["height_px"].as_u64()
        ),
        (Some(800), Some(600))
    );
    let bundle = PathBuf::from(items[0]["bundle_path"].as_str().unwrap());
    assert!(bundle.join("original.png").is_file());
    assert_eq!(items[2]["kind"], "video");
    assert!(
        items[2]["source_path"]
            .as_str()
            .unwrap()
            .ends_with("recording.mov")
    );
    assert_eq!(
        std::fs::read(&mov).unwrap(),
        std::fs::read(items[2]["source_path"].as_str().unwrap()).unwrap()
    );
    let ids: Vec<String> = items
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect();

    // A storyboard of the red image and the clip.
    let (lines, success) = root.run(&["storyboard", "create", &ids[0], &ids[2], "--title", "Talk"]);
    assert!(success);
    let board = ok(&lines[0]);
    assert_eq!(board["kind"], "storyboard");
    assert_eq!(board["slides"], 2);
    assert_eq!(board["title"], "Talk");
    let sb = board["id"].as_str().unwrap().to_owned();
    let sb_bundle = PathBuf::from(board["bundle_path"].as_str().unwrap());
    assert_eq!(
        std::fs::read_dir(sb_bundle.join("media")).unwrap().count(),
        2
    );

    // Add the blue image between them, and the red one again at the end.
    let script = root.work.join("add.json");
    std::fs::write(
        &script,
        format!(r#"[{{"add_media": {{"ids": ["{}"], "at_index": 1}}}}, {{"add_media": {{"ids": ["{}"]}}}}]"#, ids[1], ids[0]),
    )
    .unwrap();
    let (lines, success) = root.run(&["video", "run", &sb, script.to_str().unwrap()]);
    assert!(success);
    let document = last_document(&lines);
    let slides: Vec<String> = clips(&document, 0).into_iter().map(|c| c.0).collect();
    assert_eq!(slides, ["s1", "s3", "s2", "s1#2"], "{document}");
    // Deleting the items afterwards never breaks the storyboard.
    for id in &ids {
        root.run(&["library", "delete", id]);
    }

    // A scripted pass: an annotation on slide 1, next, next, stop.
    let narration = root.work.join("pass.json");
    std::fs::write(
        &narration,
        r#"{"countdown_s": 0, "steps": [
            {"at_ms": 200, "do": "annot", "command": {"kind": "add", "shape": {"kind": "rectangle", "rect": {"x": 10, "y": 10, "w": 200, "h": 100}}}},
            {"at_ms": 800, "do": "next"},
            {"at_ms": 1300, "do": "next"},
            {"at_ms": 2000, "do": "stop"}
        ]}"#,
    )
    .unwrap();
    let (lines, success) = root.run(&["narrate", "script", &sb, narration.to_str().unwrap()]);
    assert!(success, "{lines:?}");
    let document = last_document(&lines);
    let shown = clips(&document, 0);
    assert_eq!(
        shown.iter().map(|c| c.0.as_str()).collect::<Vec<_>>(),
        ["s1", "s3", "s2"],
        "{document}"
    );
    // Each slide as long as it was shown (within scheduling slack).
    for ((_, _, len), want) in shown.iter().zip([800_000i64, 500_000, 700_000]) {
        assert!((len - want).abs() < 150_000, "{len} vs {want}: {shown:?}");
    }
    let objects = document["annotations"]["objects"].as_array().unwrap();
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0]["media"], "s1");
    let voice = voice_track(&document).expect("a voice track");
    assert_eq!(voice["clips"].as_array().unwrap().len(), 1);
    let take = voice["clips"][0]["media"].as_str().unwrap();
    assert!(take.starts_with("voice-"));
    assert!(
        sb_bundle
            .join("media")
            .join(format!("{take}.wav"))
            .is_file()
    );

    // Voiceover punch-in over the middle of the narration.
    let (lines, success) = root.run(&[
        "voice",
        "record",
        &sb,
        "--at-ms",
        "500",
        "--out-ms",
        "900",
        "--preroll-ms",
        "200",
        "--secs",
        "3",
    ]);
    assert!(success, "{lines:?}");
    let document = last_document(&lines);
    let voice = voice_track(&document).unwrap();
    let pieces: Vec<(String, i64)> = voice["clips"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["media"].as_str().unwrap().to_owned(),
                c["start_us"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        pieces.len(),
        3,
        "the narration is split around the take: {pieces:?}"
    );
    assert_eq!(pieces[1].1, 500_000);
    assert_ne!(pieces[1].0, pieces[0].0);

    // The storyboard exports.
    let out = root.work.join("talk.mp4");
    let (_, success) = root.run(&[
        "video",
        "export",
        &sb,
        "--preset",
        "mp4-720p",
        "--path",
        out.to_str().unwrap(),
    ]);
    assert!(success);
    assert!(std::fs::metadata(&out).unwrap().len() > 1000);
    let _ = Path::new(&out);
}
