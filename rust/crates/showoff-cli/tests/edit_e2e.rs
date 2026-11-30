//! An edit from the terminal, end to end: the `showoff` binary, the real
//! library and the real engine, in a temporary data root. Nothing looks at
//! the screen or the clipboard.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 400;
/// The crop the script sets.
const CROP: (u32, u32, u32, u32) = (20, 20, 600, 360);

/// The picture to edit: light grey, a dark band for the blur to smear and
/// fine stripes for the pixelate to average.
fn source_pixel(x: u32, y: u32) -> u8 {
    if x < 220 && (330..350).contains(&y) {
        90
    } else if (440..600).contains(&x) && (310..370).contains(&y) {
        if (x / 2).is_multiple_of(2) { 60 } else { 240 }
    } else {
        230
    }
}

fn write_source(path: &Path) {
    let mut data = Vec::new();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let v = source_pixel(x, y);
            data.extend_from_slice(&[v, v, v]);
        }
    }
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), WIDTH, HEIGHT);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&data)
        .unwrap();
}

struct Picture {
    width: u32,
    height: u32,
    channels: usize,
    data: Vec<u8>,
}

impl Picture {
    fn read(path: &Path) -> Self {
        let mut decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().unwrap();
        let mut data = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut data).unwrap();
        data.truncate(frame.buffer_size());
        Self {
            width: frame.width,
            height: frame.height,
            channels: frame.color_type.samples(),
            data,
        }
    }

    /// The pixel at a position given in **source** coordinates, for a
    /// picture cropped to [`CROP`].
    fn at_source(&self, x: u32, y: u32) -> [u8; 3] {
        let (x, y) = (x - CROP.0, y - CROP.1);
        let i = (y * self.width + x) as usize * self.channels;
        [self.data[i], self.data[i + 1], self.data[i + 2]]
    }
}

fn is_red(px: [u8; 3]) -> bool {
    px[0] > 200 && px[1] < 110 && px[2] < 110
}

fn near(px: [u8; 3], grey: u8) -> bool {
    px.iter().all(|c| c.abs_diff(grey) <= 3)
}

struct Cli {
    data: PathBuf,
}

impl Cli {
    /// Run `showoff` with these arguments; the envelopes it printed, one per
    /// line, and whether it succeeded.
    fn run(&self, args: &[&str]) -> (Vec<Value>, bool) {
        let output = Command::new(env!("CARGO_BIN_EXE_showoff"))
            .args(args)
            .env("SHOWOFF_DATA_DIR", &self.data)
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let lines = stdout
            .lines()
            .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}")))
            .collect();
        if !output.status.success() {
            eprintln!("{}", String::from_utf8_lossy(&output.stderr));
        }
        (lines, output.status.success())
    }

    fn ok(&self, args: &[&str]) -> Vec<Value> {
        let (lines, success) = self.run(args);
        assert!(success, "{args:?} failed: {lines:?}");
        lines.into_iter().map(|line| line["ok"].clone()).collect()
    }
}

/// One object of every kind, then the crop.
fn script() -> Value {
    json!([
        {"kind": "add", "shape": {"kind": "arrow", "from": {"x": 40, "y": 40}, "to": {"x": 200, "y": 120}}},
        {"kind": "add", "shape": {"kind": "line", "from": {"x": 40, "y": 160}, "to": {"x": 200, "y": 160}}},
        {"kind": "add", "shape": {"kind": "rectangle", "rect": {"x": 240, "y": 40, "w": 160, "h": 100}}},
        {"kind": "add", "shape": {"kind": "ellipse", "rect": {"x": 240, "y": 160, "w": 160, "h": 100}}},
        {"kind": "add", "shape": {"kind": "freehand", "points": [
            {"x": 40, "y": 220}, {"x": 60, "y": 200}, {"x": 90, "y": 230}, {"x": 120, "y": 205}]}},
        {"kind": "add", "shape": {"kind": "text", "origin": {"x": 440, "y": 60}, "text": "Look here"}},
        {"kind": "add", "shape": {"kind": "callout", "rect": {"x": 440, "y": 120, "w": 180, "h": 70},
            "tip": {"x": 420, "y": 230}, "text": "Here"}},
        {"kind": "add", "shape": {"kind": "step", "center": {"x": 480, "y": 260}}},
        {"kind": "add", "shape": {"kind": "highlight", "rect": {"x": 40, "y": 280, "w": 200, "h": 24}}},
        {"kind": "add", "shape": {"kind": "spotlight", "rect": {"x": 260, "y": 280, "w": 160, "h": 90}}},
        {"kind": "add", "shape": {"kind": "blur", "rect": {"x": 40, "y": 330, "w": 160, "h": 40}}},
        {"kind": "add", "shape": {"kind": "pixelate", "rect": {"x": 440, "y": 310, "w": 160, "h": 60}}},
        // A drag, to exercise gestures: there and back in one undo step.
        {"apply": {"kind": "move", "id": 1, "dx": 30, "dy": 0}, "gesture": 1},
        {"apply": {"kind": "move", "id": 1, "dx": -30, "dy": 0}, "gesture": 1},
        "end_gesture",
        {"hit_test": {"point": {"x": 480, "y": 260}, "tolerance": 2}},
        {"kind": "set_crop", "crop": {"x": CROP.0, "y": CROP.1, "w": CROP.2, "h": CROP.3}},
    ])
}

#[test]
fn a_still_is_annotated_cropped_exported_reopened_and_reverted() {
    let dir = tempfile::tempdir().unwrap();
    let cli = Cli {
        data: dir.path().join("data"),
    };
    let source = dir.path().join("source.png");
    write_source(&source);

    // Into the library.
    let item = cli
        .ok(&["import", source.to_str().unwrap(), "--scale", "2"])
        .remove(0);
    let id = item["id"].as_str().unwrap().to_owned();
    assert_eq!(item["width_px"], json!(WIDTH));
    assert_eq!(item["edited"], json!(false));
    assert_eq!(item["media_path"], item["source_path"]);

    // Unedited, an export is the stored file.
    let plain = dir.path().join("plain.png");
    cli.ok(&["export", &id, "--path", plain.to_str().unwrap()]);
    assert_eq!(
        std::fs::read(&plain).unwrap(),
        std::fs::read(item["source_path"].as_str().unwrap()).unwrap()
    );

    // One of each kind and a crop; close; export.
    let script_file = dir.path().join("script.json");
    std::fs::write(&script_file, script().to_string()).unwrap();
    let first = dir.path().join("first.png");
    let replies = cli.ok(&[
        "edit",
        "run",
        &id,
        script_file.to_str().unwrap(),
        "--export",
        first.to_str().unwrap(),
    ]);
    // open, 17 steps, close, export.
    assert_eq!(replies.len(), 1 + 17 + 1 + 1, "{replies:?}");
    let opened = &replies[0];
    assert_eq!(opened["document"]["objects"], json!([]));
    let kinds: Vec<&str> = replies[12]["document"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "arrow",
            "line",
            "rectangle",
            "ellipse",
            "freehand",
            "text",
            "callout",
            "step",
            "highlight",
            "spotlight",
            "blur",
            "pixelate"
        ]
    );
    // Every object has bounds; the one step badge is number 1.
    assert_eq!(replies[12]["bounds"].as_object().unwrap().len(), 12);
    assert_eq!(replies[12]["step_numbers"], json!({"8": 1}));
    // Gesture replies are slim; the whole drag left the arrow where it was.
    assert!(replies[13].get("document").is_none());
    assert_eq!(replies[13]["touched"], json!(1));
    assert_eq!(replies[15]["document"], replies[12]["document"]);
    assert_eq!(replies[16], json!({"ids": [8]}));
    let cropped = &replies[17];
    assert_eq!(cropped["output_width_px"], json!(CROP.2));
    assert_eq!(cropped["output_height_px"], json!(CROP.3));
    let closed = &replies[18];
    assert_eq!(closed["edited"], json!(true));
    assert_eq!(
        (closed["width_px"].clone(), closed["height_px"].clone()),
        (json!(CROP.2), json!(CROP.3))
    );
    assert!(
        closed["media_path"]
            .as_str()
            .unwrap()
            .ends_with("edited.png")
    );
    assert_eq!(closed["source_path"], item["source_path"]);

    // The export is the crop, and the pixels changed where things were drawn.
    let picture = Picture::read(&first);
    assert_eq!((picture.width, picture.height), (CROP.2, CROP.3));
    // The spotlight dims everything outside it (230 at 0.6 dim is 92)...
    assert!(
        near(picture.at_source(30, 30), 92),
        "{:?}",
        picture.at_source(30, 30)
    );
    // ...and leaves what it lights exactly as it was.
    assert_eq!(picture.at_source(340, 325), [230, 230, 230]);
    assert!(is_red(picture.at_source(120, 80)), "arrow shaft");
    assert!(is_red(picture.at_source(120, 160)), "line");
    assert!(is_red(picture.at_source(240, 90)), "rectangle edge");
    assert!(is_red(picture.at_source(240, 210)), "ellipse edge");
    assert!(is_red(picture.at_source(60, 200)), "freehand");
    assert!(is_red(picture.at_source(612, 183)), "callout bubble");
    assert!(is_red(picture.at_source(465, 260)), "step badge");
    let text_pixels = (420..620)
        .flat_map(|x| (50..110).map(move |y| (x, y)))
        .filter(|(x, y)| is_red(picture.at_source(*x, *y)))
        .count();
    assert!(text_pixels > 100, "text: {text_pixels} red pixels");
    // The highlight multiplies: dimmed grey turns yellow, blue goes.
    let marker = picture.at_source(140, 292);
    assert!(
        marker[2] < 40 && marker[0] > marker[2] + 40,
        "highlight {marker:?}"
    );
    // The blur smears the band's edge: neither the band nor the background.
    let smeared = picture.at_source(120, 348);
    let (band, background) = (36, 92); // 90 and 230, dimmed
    assert!(
        smeared[0] > band + 4 && smeared[0] < background - 4,
        "blur {smeared:?}"
    );
    // The pixelate averages the stripes: two neighbours are now equal.
    let (a, b) = (picture.at_source(500, 340), picture.at_source(502, 340));
    assert_eq!(a, b, "pixelate");
    assert!(a[0] > 30 && a[0] < 90, "pixelate {a:?}");
    // The bundle's edited image is the same picture.
    let stored = Picture::read(Path::new(closed["media_path"].as_str().unwrap()));
    assert_eq!(stored.data, picture.data);

    // Reopen: the document is back, the history is not.
    let state = cli.ok(&["edit", "open", &id]).remove(0);
    assert_eq!(state["document"], cropped["document"]);
    assert_eq!(state["revision"], json!(0));
    assert_eq!(
        (state["can_undo"].clone(), state["can_redo"].clone()),
        (json!(false), json!(false))
    );
    // `edit open` on its own changed nothing.
    assert_eq!(cli.ok(&["library", "get", &id]).remove(0), *closed);

    // Undo does nothing in a new session (history is per session); removing
    // the badge changes the export.
    let again = dir.path().join("again.json");
    std::fs::write(
        &again,
        json!(["undo", {"kind": "remove", "id": 8}]).to_string(),
    )
    .unwrap();
    let second = dir.path().join("second.png");
    let replies = cli.ok(&[
        "edit",
        "run",
        &id,
        again.to_str().unwrap(),
        "--export",
        second.to_str().unwrap(),
    ]);
    assert_eq!(replies.len(), 1 + 2 + 1 + 1);
    let undone = &replies[1];
    assert_eq!(undone["document"], cropped["document"]);
    assert_eq!(undone["revision"], json!(0));
    let removed = &replies[2];
    assert_eq!(removed["document"]["objects"].as_array().unwrap().len(), 11);
    assert_eq!(removed["step_numbers"], json!({}));
    assert_eq!(removed["can_undo"], json!(true));
    let picture = Picture::read(&second);
    assert_eq!((picture.width, picture.height), (CROP.2, CROP.3));
    assert!(near(picture.at_source(465, 260), 92), "the badge is gone");
    assert!(is_red(picture.at_source(120, 80)), "the arrow is not");

    // A refused step stops the script with a failure, and says why.
    let bad = dir.path().join("bad.json");
    std::fs::write(
        &bad,
        json!([{"kind": "remove", "id": 999}, "revert"]).to_string(),
    )
    .unwrap();
    let (replies, success) = cli.run(&["edit", "run", &id, bad.to_str().unwrap()]);
    assert!(!success);
    assert_eq!(replies[1]["err"]["code"], json!("invalid_argument"));
    // open, the refused step, close: the revert after it never ran.
    assert_eq!(replies.len(), 3);
    assert_eq!(replies[2]["ok"]["edited"], json!(true));

    // Revert: unedited again, and the export is the stored file once more.
    let replies = cli.ok(&["edit", "revert", &id]);
    let reverted = replies.last().unwrap();
    assert_eq!(reverted["edited"], json!(false));
    assert_eq!(reverted["media_path"], item["source_path"]);
    assert_eq!(reverted["width_px"], json!(WIDTH));
    let third = dir.path().join("third.png");
    cli.ok(&["export", &id, "--path", third.to_str().unwrap()]);
    assert_eq!(
        std::fs::read(&third).unwrap(),
        std::fs::read(&plain).unwrap()
    );

    // Everything stayed under the data root.
    let top: Vec<String> = std::fs::read_dir(&cli.data)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(top.contains(&"Pictures".to_owned()), "{top:?}");
}
