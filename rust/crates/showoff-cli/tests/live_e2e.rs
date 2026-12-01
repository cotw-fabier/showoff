//! Live annotation from the terminal, end to end: `showoff live --script`
//! in a temporary data root, without a recording. Nothing is captured;
//! the only screen access is the window list (which window is under a
//! stroke) and the display list.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

use serde_json::Value;

#[test]
fn a_scripted_live_session_draws_undoes_clears_and_stops() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("live.json");
    std::fs::write(
        &script,
        r##"{"steps": [
            {"do": "start"},
            {"do": "tool", "tool": "arrow", "color": "#0a84ff", "width": 4},
            {"do": "stroke", "points": [[100, 100], [160, 140], [220, 180]], "step_ms": 5},
            {"do": "tool", "tool": "pen"},
            {"do": "stroke", "points": [[300, 300], [310, 305], [330, 320]], "step_ms": 5},
            {"do": "scene"},
            {"do": "hit_test", "x": 160, "y": 140},
            {"do": "undo"},
            {"do": "redo"},
            {"do": "clear"},
            {"do": "mode", "mode": "pointing"},
            {"do": "scene"},
            {"do": "stop"}
        ]}"##,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_showoff"))
        .args(["live", "--script"])
        .arg(&script)
        .env("SHOWOFF_DATA_DIR", dir.path().join("data"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    let replies: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .filter(|l| l.starts_with('{'))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let ok: Vec<&Value> = replies.iter().map(|r| &r["ok"]).collect();
    assert!(
        replies.iter().all(|r| r.get("err").is_none()),
        "{replies:?}"
    );
    // start, tool, 4 gestures (begin, 2 moves, end), tool, 4 gestures, scene, …
    assert_eq!(ok[0]["state"], "drawing");
    assert_eq!(ok[1]["tool"], "arrow");
    assert_eq!(ok[1]["color"], "#0a84ffff");
    let scene = ok[11];
    let objects = scene["objects"].as_array().unwrap();
    assert_eq!(objects.len(), 2, "{scene}");
    assert!(
        objects
            .iter()
            .all(|o| !o["prims"].as_array().unwrap().is_empty())
    );
    assert_eq!(ok[12]["ids"].as_array().unwrap().len(), 1, "the arrow");
    assert_eq!(ok[13]["objects"], 1);
    assert_eq!(ok[14]["objects"], 2);
    assert_eq!(ok[15]["objects"], 0);
    // Empty and click-through: live annotation ended by itself, so the
    // scene is empty and the stop is a no-op.
    assert!(ok[17]["objects"].as_array().unwrap().is_empty());
    assert!(
        stderr.contains(r#""t":"live.state","v":{"state":null}"#),
        "{stderr}"
    );
}
