//! `showoff live …`: M6's live annotation from the terminal.
//!
//! # Live scripts (`showoff live --script FILE`)
//!
//! Timed gestures for tests without a person. JSON: an object
//! `{"record": {…RecordStartRequest…}, "steps": [...]}` (`record` optional:
//! with it a recording runs around the steps and keeps the strokes) or the
//! steps array alone. Each step waits until `at_ms` after the script began
//! (or `wait_ms` after the previous step), then does one thing:
//!
//! ```json
//! {"record": {"target": {"kind": "display", "display": 1}}, "steps": [
//!   {"at_ms": 0, "do": "start", "mode": "drawing"},
//!   {"wait_ms": 50, "do": "tool", "tool": "arrow", "color": "#0a84ff", "width": 4, "fade": false},
//!   {"wait_ms": 50, "do": "stroke", "points": [[100, 100], [300, 220]], "step_ms": 16},
//!   {"wait_ms": 50, "do": "gesture", "phase": "begin", "x": 10, "y": 10, "shift": true},
//!   {"wait_ms": 50, "do": "pointer", "pointer": "laser", "points": [[0, 0], [50, 50]], "step_ms": 16},
//!   {"wait_ms": 50, "do": "annot", "command": {"kind": "remove", "id": 1}},
//!   {"wait_ms": 50, "do": "undo"}, {"do": "redo"}, {"do": "clear"},
//!   {"do": "mode", "mode": "pointing"}, {"do": "scene"}, {"do": "hit_test", "x": 5, "y": 5},
//!   {"at_ms": 3000, "do": "stop"}
//! ]}
//! ```
//!
//! `stroke` is `begin` at the first point, `move` through the rest every
//! `step_ms` (default 16), then `end`. `pointer` turns the pointer tool on
//! (when `pointer` is given), sends `live.pointer` samples, and turns it
//! off again unless `"keep": true`. Host times are left to the core (sent
//! as 0, which it takes as "now"). A script that does not stop live
//! annotation leaves it running until the process ends; a recording is
//! stopped after the last step. Replies are printed as envelopes; `live.*`
//! events (scene summaries only) go to stderr.

use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use showoff_api::Session;
use showoff_types::{Envelope, Event, Op};

use crate::video::step;

/// One timed step.
#[derive(Debug, Clone, PartialEq)]
struct Item {
    at_ms: Option<u64>,
    wait_ms: Option<u64>,
    action: String,
    args: Map<String, Value>,
}

/// A parsed script.
#[derive(Debug, Clone, PartialEq, Default)]
struct Script {
    record: Option<Value>,
    steps: Vec<Item>,
}

fn parse_script(text: &str) -> Result<Script, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("script: {e}"))?;
    let (record, steps) = match value {
        Value::Array(steps) => (None, steps),
        Value::Object(mut map) => {
            let steps = match map.remove("steps") {
                Some(Value::Array(steps)) => steps,
                _ => return Err("script: `steps` must be an array".into()),
            };
            (map.remove("record").filter(|r| !r.is_null()), steps)
        }
        _ => return Err("script: expected an object or an array".into()),
    };
    let mut out = Vec::new();
    for (i, s) in steps.into_iter().enumerate() {
        let Value::Object(mut args) = s else {
            return Err(format!("script: step {i} is not an object"));
        };
        let action = match args.remove("do") {
            Some(Value::String(a)) => a,
            _ => return Err(format!("script: step {i} has no `do`")),
        };
        const ACTIONS: &[&str] = &[
            "start", "mode", "tool", "stroke", "gesture", "pointer", "annot", "clear", "undo",
            "redo", "hit_test", "scene", "stop",
        ];
        if !ACTIONS.contains(&action.as_str()) {
            return Err(format!("script: step {i}: unknown action {action:?}"));
        }
        let at_ms = args.remove("at_ms").and_then(|v| v.as_u64());
        let wait_ms = args.remove("wait_ms").and_then(|v| v.as_u64());
        out.push(Item {
            at_ms,
            wait_ms,
            action,
            args,
        });
    }
    Ok(Script { record, steps: out })
}

/// `[[x, y], …]` from a step.
fn points(args: &Map<String, Value>) -> Result<Vec<(f64, f64)>, String> {
    let Some(Value::Array(list)) = args.get("points") else {
        return Err("script: `points` must be an array of [x, y]".into());
    };
    list.iter()
        .map(|p| match p.as_array().map(Vec::as_slice) {
            Some([x, y]) => match (x.as_f64(), y.as_f64()) {
                (Some(x), Some(y)) => Ok((x, y)),
                _ => Err("script: a point is not two numbers".to_owned()),
            },
            _ => Err("script: a point is not [x, y]".to_owned()),
        })
        .collect()
}

fn gesture(phase: &str, (x, y): (f64, f64), args: &Map<String, Value>) -> Value {
    let mut g = json!({"phase": phase, "point": {"x": x, "y": y}, "host_ns": 0});
    for key in ["shift", "alt"] {
        if let Some(v) = args.get(key) {
            g[key] = v.clone();
        }
    }
    g
}

fn print_events(session: &Session) -> tokio::task::JoinHandle<()> {
    let mut events = session.subscribe();
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            let line = match &event {
                // A scene can be large: a summary is enough on a terminal.
                Event::LiveScene(scene) => format!(
                    "live.scene: {} objects, ids {:?}",
                    scene.objects.len(),
                    scene.objects.iter().map(|o| o.id).collect::<Vec<_>>()
                ),
                Event::LiveState { .. }
                | Event::LiveGeometry(_)
                | Event::RecordFinished { .. }
                | Event::RecordFailed { .. } => {
                    String::from_utf8_lossy(&Envelope::Event { event }.to_bytes()).into_owned()
                }
                _ => continue,
            };
            eprintln!("{line}");
        }
    })
}

/// Run `showoff live …`.
pub async fn run(session: &Session, script: std::path::PathBuf) -> Result<bool, String> {
    let text = if script.as_os_str() == "-" {
        std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?
    } else {
        std::fs::read_to_string(&script).map_err(|e| format!("{}: {e}", script.display()))?
    };
    let script = parse_script(&text)?;
    let printer = print_events(session);
    let recording = script.record.is_some();
    if let Some(record) = &script.record
        && step(session, Op::RecordStart, record.clone())
            .await
            .is_none()
    {
        printer.abort();
        return Ok(false);
    }
    let ok = steps(session, script.steps).await;
    let stopped = !recording || step(session, Op::RecordStop, Value::Null).await.is_some();
    // Late events (the scene after the last change) get a moment.
    tokio::time::sleep(Duration::from_millis(100)).await;
    printer.abort();
    Ok(ok? && stopped)
}

async fn steps(session: &Session, items: Vec<Item>) -> Result<bool, String> {
    let began = Instant::now();
    let mut last = began;
    for item in items {
        let due = match (item.at_ms, item.wait_ms) {
            (Some(at), _) => began + Duration::from_millis(at),
            (None, Some(wait)) => last + Duration::from_millis(wait),
            (None, None) => last,
        };
        tokio::time::sleep_until(due.into()).await;
        last = Instant::now();
        let args = &item.args;
        let step_ms =
            Duration::from_millis(args.get("step_ms").and_then(Value::as_u64).unwrap_or(16));
        let ok = match item.action.as_str() {
            "start" => step(session, Op::LiveStart, Value::Object(args.clone()))
                .await
                .is_some(),
            "mode" => step(session, Op::LiveMode, Value::Object(args.clone()))
                .await
                .is_some(),
            "tool" => step(session, Op::LiveTool, Value::Object(args.clone()))
                .await
                .is_some(),
            "annot" => step(session, Op::LiveAnnot, Value::Object(args.clone()))
                .await
                .is_some(),
            "clear" => step(session, Op::LiveClear, json!({})).await.is_some(),
            "undo" => step(session, Op::LiveUndo, json!({})).await.is_some(),
            "redo" => step(session, Op::LiveRedo, json!({})).await.is_some(),
            "scene" => step(session, Op::LiveSceneGet, json!({})).await.is_some(),
            "stop" => step(session, Op::LiveStop, json!({})).await.is_some(),
            "hit_test" => {
                let x = args.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = args.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let tolerance = args.get("tolerance").and_then(Value::as_f64).unwrap_or(4.0);
                let payload = json!({"point": {"x": x, "y": y}, "tolerance": tolerance});
                step(session, Op::LiveHitTest, payload).await.is_some()
            }
            "gesture" => {
                let phase = args.get("phase").and_then(Value::as_str).unwrap_or("begin");
                let x = args.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = args.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                step(session, Op::LiveGesture, gesture(phase, (x, y), args))
                    .await
                    .is_some()
            }
            "stroke" => {
                let pts = points(args)?;
                let Some((first, rest)) = pts.split_first() else {
                    return Err("script: a stroke needs at least one point".into());
                };
                let mut ok = step(session, Op::LiveGesture, gesture("begin", *first, args))
                    .await
                    .is_some();
                let mut end = *first;
                for p in rest {
                    tokio::time::sleep(step_ms).await;
                    ok &= step(session, Op::LiveGesture, gesture("move", *p, args))
                        .await
                        .is_some();
                    end = *p;
                }
                ok && step(session, Op::LiveGesture, gesture("end", end, args))
                    .await
                    .is_some()
            }
            "pointer" => {
                let pts = points(args)?;
                let mut ok = true;
                if let Some(pointer) = args.get("pointer") {
                    ok &= step(session, Op::LiveTool, json!({"pointer": pointer}))
                        .await
                        .is_some();
                }
                for (i, (x, y)) in pts.iter().enumerate() {
                    if i > 0 {
                        tokio::time::sleep(step_ms).await;
                    }
                    let payload = json!({"point": {"x": x, "y": y}, "host_ns": 0});
                    ok &= step(session, Op::LivePointer, payload).await.is_some();
                }
                let keep = args.get("keep").and_then(Value::as_bool).unwrap_or(false);
                if args.contains_key("pointer") && !keep {
                    ok &= step(session, Op::LiveTool, json!({"pointer": "none"}))
                        .await
                        .is_some();
                }
                ok
            }
            _ => false,
        };
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_parse() {
        let s = parse_script(
            r#"{"record": {"target": {"kind": "display", "display": 1}}, "steps": [
                {"at_ms": 0, "do": "start"},
                {"wait_ms": 10, "do": "stroke", "points": [[1, 2], [3, 4]]},
                {"do": "stop"}]}"#,
        )
        .unwrap();
        assert!(s.record.is_some());
        assert_eq!(s.steps.len(), 3);
        assert_eq!(s.steps[1].wait_ms, Some(10));
        assert_eq!(
            points(&s.steps[1].args).unwrap(),
            vec![(1.0, 2.0), (3.0, 4.0)]
        );
        assert!(parse_script(r#"[{"do": "fly"}]"#).is_err());
        assert!(
            parse_script(r#"[{"do": "start"}]"#)
                .unwrap()
                .record
                .is_none()
        );
    }
}
