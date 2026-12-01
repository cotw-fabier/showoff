//! M5 from the terminal: a show of slides made, edited and recorded with
//! `showoff show record --script`, through the `showoff` binary, the real
//! library, presenter and engine, in a temporary data root. Images are
//! drawn here; the microphone is the CLI's `--tone-mic`, so nothing is
//! recorded and nothing is heard. No live source: nothing on screen is
//! captured (the integration package records live sources).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;
use showoff_dest::{AlphaMode, ColorProfile, Format, Image, PixelFormat, encode};

fn picture(w: u32, h: u32, rgb: [u8; 3]) -> Image {
    let mut data = Vec::new();
    for _ in 0..w * h {
        data.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    Image::new(w, h, PixelFormat::Rgba8, AlphaMode::Opaque, data)
        .unwrap()
        .with_color(ColorProfile::Srgb)
}

fn run(data: &PathBuf, args: &[&str]) -> (Vec<Value>, bool) {
    let output = Command::new(env!("CARGO_BIN_EXE_showoff"))
        .arg("--tone-mic")
        .args(args)
        .env("SHOWOFF_DATA_DIR", data)
        .output()
        .unwrap();
    if !output.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&output.stderr));
    }
    let lines = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with('{'))
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
        .collect();
    (lines, output.status.success())
}

fn ok(line: &Value) -> &Value {
    line.get("ok").unwrap_or_else(|| panic!("not ok: {line}"))
}

#[test]
fn a_scripted_show_of_slides_becomes_a_timeline() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let png = dir.path().join("slide.png");
    let blue = dir.path().join("blue.png");
    std::fs::write(
        &png,
        encode(picture(320, 180, [200, 40, 40]).as_ref(), Format::Png, 0).unwrap(),
    )
    .unwrap();
    std::fs::write(
        &blue,
        encode(picture(320, 180, [40, 40, 200]).as_ref(), Format::Png, 0).unwrap(),
    )
    .unwrap();
    let (lines, success) = run(
        &data,
        &["import", png.to_str().unwrap(), blue.to_str().unwrap()],
    );
    assert!(success);
    let items: Vec<String> = ok(&lines[0])["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(items.len(), 2);
    run(&data, &["settings", "set", "record_mic=true"]);

    let (lines, success) = run(&data, &["show", "create", &items[0], "--title", "Demo"]);
    assert!(success);
    let show = ok(&lines[0])["id"].as_str().unwrap().to_owned();
    assert_eq!(ok(&lines[0])["kind"], "show");
    let add = format!(r#"{{"op":"add_scenes","ids":["{}"]}}"#, items[1]);
    let (lines, success) = run(&data, &["show", "edit", &show, &add]);
    assert!(success);
    let scenes = ok(&lines[0])["plan"]["scenes"].as_array().unwrap().clone();
    assert_eq!(scenes.len(), 2);
    assert_eq!(scenes[1]["key"], 2);
    let (lines, _) = run(&data, &["show", "get", &show]);
    assert_eq!(ok(&lines[0])["recorded"], false);

    let script = dir.path().join("script.json");
    std::fs::write(
        &script,
        r#"{"countdown_s": 0, "steps": [
            {"at_ms": 300, "do": "annot", "command": {"kind": "add", "shape": {"kind": "rectangle",
             "rect": {"x": 10, "y": 10, "w": 100, "h": 50}}}},
            {"at_ms": 700, "do": "switch", "scene": "scene-2"},
            {"at_ms": 900, "do": "pause"}, {"at_ms": 1100, "do": "resume"},
            {"at_ms": 1300, "do": "marker", "label": "here"},
            {"at_ms": 1500, "do": "prev"},
            {"at_ms": 2000, "do": "stop"}
        ]}"#,
    )
    .unwrap();
    let (lines, success) = run(
        &data,
        &[
            "show",
            "record",
            &show,
            "--script",
            script.to_str().unwrap(),
        ],
    );
    assert!(success, "{lines:?}");
    let result = ok(lines.last().unwrap());
    assert_eq!(result["sources"], 0);
    let duration = result["duration_us"].as_i64().unwrap();
    assert!((1_500_000..3_000_000).contains(&duration), "{duration}");

    let bundle = PathBuf::from(result["item"]["bundle_path"].as_str().unwrap());
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(bundle.join("project.json")).unwrap())
            .unwrap();
    assert_eq!(doc["kind"], "show");
    let program = doc["tracks"][0]["clips"].as_array().unwrap();
    let shown: Vec<&str> = program
        .iter()
        .map(|c| c["scene"].as_str().unwrap())
        .collect();
    assert_eq!(shown, ["scene-1", "scene-2", "scene-1"]);
    assert_eq!(doc["annotations"]["objects"].as_array().unwrap().len(), 1);
    assert_eq!(doc["markers"].as_array().unwrap().len(), 1);
    assert!(
        doc["tracks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["role"] == "mic")
    );
    let (lines, _) = run(&data, &["show", "get", &show]);
    assert_eq!(ok(&lines[0])["recorded"], true);
    // The recorded show opens in the video editor.
    let (lines, success) = run(&data, &["video", "open", &show]);
    assert!(success, "{lines:?}");
}
