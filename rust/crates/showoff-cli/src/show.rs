//! `showoff show …`: M5's live show from the terminal.
//!
//! # Show scripts (`showoff show record ID --script FILE`)
//!
//! A scripted show, for tests without a person. JSON: an object
//! `{"countdown_s": 0, "scene": "sc1", "steps": [...]}` or the steps array
//! alone. Each step waits until `at_ms` after the show went live (or
//! `wait_ms` after the previous step), then does one thing:
//!
//! ```json
//! {"countdown_s": 0, "steps": [
//!   {"at_ms": 1000, "do": "switch", "scene": "sc2"},
//!   {"wait_ms": 500, "do": "next"}, {"wait_ms": 500, "do": "prev"},
//!   {"wait_ms": 200, "do": "annot", "command": {"kind": "add", "shape": {…}}, "gesture": 1},
//!   {"wait_ms": 300, "do": "clear"},
//!   {"wait_ms": 200, "do": "pause"}, {"wait_ms": 300, "do": "resume"},
//!   {"wait_ms": 100, "do": "marker", "label": "here"},
//!   {"at_ms": 5000, "do": "stop"}
//! ]}
//! ```
//!
//! `do` is `switch` (with `scene`), `next`, `prev`, `annot` (with
//! `command`, and `gesture`), `clear`, `pause`, `resume`, `marker` (with
//! `label`), `live` (with `op`, any `live.*` op name, and its `payload`),
//! `stop` or `cancel`. Switches carry the host time the step ran
//! at as their key time. A script that ends without ending the show is
//! stopped. Every reply is printed as its envelope; `show.state` events go
//! to stderr.

use std::time::{Duration, Instant};

use clap::Subcommand;
use serde_json::{Map, Value, json};
use showoff_api::Session;
use showoff_types::{Envelope, Event, Op};

use crate::video::{quiet, step};

#[derive(Subcommand)]
pub enum ShowCommand {
    /// Make a show of library items (they become slide and clip scenes).
    Create {
        /// Capture ids (stills and videos); none makes an empty show.
        ids: Vec<String>,
        /// Its title.
        #[arg(long)]
        title: Option<String>,
    },
    /// A show's plan, with every scene's availability now.
    Get {
        /// The show's id.
        id: String,
    },
    /// Change a show's plan: one `PlanCommand` as JSON.
    Edit {
        /// The show's id.
        id: String,
        /// The command, for example `{"op":"set","scene":"sc1","key":2}`.
        command: String,
    },
    /// Run a scripted show (see the module docs): `show.start`, the steps,
    /// `show.stop`.
    Record {
        /// The show's id.
        id: String,
        /// The script file; `-` reads standard input.
        #[arg(long)]
        script: std::path::PathBuf,
    },
    /// Record a show for a few seconds, switching scenes on a timer, and
    /// print start latency, per-source frame rates and drops, and the time
    /// from `show.stop` to the built timeline.
    Bench {
        /// The show's id.
        id: String,
        /// Seconds live.
        #[arg(long, default_value_t = 5.0)]
        secs: f64,
        /// Switch to the next scene this often, in ms; 0 never switches.
        #[arg(long, default_value_t = 1000)]
        switch_ms: u64,
        /// Cancel at the end instead of building the timeline (keeps
        /// nothing).
        #[arg(long)]
        cancel: bool,
    },
}

/// The single-op subcommands, for `main`'s request table; `None` for the
/// ones that are more than one op.
pub fn request(command: &ShowCommand) -> Result<Option<(Op, Value)>, String> {
    Ok(Some(match command {
        ShowCommand::Create { ids, title } => {
            let mut payload = json!({"ids": ids});
            if let Some(title) = title {
                payload["title"] = json!(title);
            }
            (Op::ShowCreate, payload)
        }
        ShowCommand::Get { id } => (Op::ShowGet, json!({"id": id})),
        ShowCommand::Edit { id, command } => {
            let command: Value = serde_json::from_str(command)
                .map_err(|e| format!("the command is not JSON: {e}"))?;
            (Op::ShowEdit, json!({"id": id, "command": command}))
        }
        ShowCommand::Record { .. } | ShowCommand::Bench { .. } => return Ok(None),
    }))
}

/// Print `show.state` events to stderr until the task is dropped.
fn print_events(session: &Session) -> tokio::task::JoinHandle<()> {
    let mut events = session.subscribe();
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            if matches!(event, Event::ShowState { .. }) {
                let envelope = Envelope::Event { event };
                eprintln!("{}", String::from_utf8_lossy(&envelope.to_bytes()));
            }
        }
    })
}

/// One step of a show script.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ScriptStep {
    pub at_ms: Option<u64>,
    pub wait_ms: Option<u64>,
    pub action: String,
    pub args: Map<String, Value>,
}

/// A parsed show script.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Script {
    pub countdown_s: u32,
    pub scene: Option<String>,
    pub steps: Vec<ScriptStep>,
}

pub(crate) fn parse_script(text: &str) -> Result<Script, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("the script: {e}"))?;
    let (countdown_s, scene, steps) = match &value {
        Value::Array(steps) => (0, None, steps.clone()),
        Value::Object(map) => (
            map.get("countdown_s")
                .and_then(Value::as_u64)
                .and_then(|c| u32::try_from(c).ok())
                .unwrap_or(0),
            map.get("scene").and_then(Value::as_str).map(str::to_owned),
            map.get("steps")
                .and_then(Value::as_array)
                .cloned()
                .ok_or("the script: no steps")?,
        ),
        _ => return Err("the script: expected an object or an array".into()),
    };
    let mut out = Vec::new();
    for item in steps {
        let Value::Object(mut map) = item else {
            return Err(format!("a step is not an object: {item}"));
        };
        let action = map
            .remove("do")
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or_else(|| "a step without \"do\"".to_owned())?;
        let needs = match action.as_str() {
            "switch" => Some("scene"),
            "annot" => Some("command"),
            "live" => Some("op"),
            "next" | "prev" | "clear" | "pause" | "resume" | "marker" | "stop" | "cancel" => None,
            _ => return Err(format!("unknown step {action:?}")),
        };
        if let Some(key) = needs
            && !map.contains_key(key)
        {
            return Err(format!("a {action} step needs {key:?}"));
        }
        out.push(ScriptStep {
            at_ms: map.remove("at_ms").and_then(|v| v.as_u64()),
            wait_ms: map.remove("wait_ms").and_then(|v| v.as_u64()),
            action,
            args: map,
        });
    }
    Ok(Script {
        countdown_s,
        scene,
        steps: out,
    })
}

fn show_of(state: &Value) -> Result<u64, String> {
    state["show"]
        .as_u64()
        .ok_or_else(|| "show.start: no show in the reply".to_owned())
}

/// Run a `show` command that is more than one op. `Ok(true)` when every
/// step succeeded.
pub async fn run(session: &Session, command: ShowCommand) -> Result<bool, String> {
    match command {
        ShowCommand::Record { id, script } => {
            let text = if script.as_os_str() == "-" {
                std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?
            } else {
                std::fs::read_to_string(&script)
                    .map_err(|e| format!("{}: {e}", script.display()))?
            };
            let script = parse_script(&text)?;
            let printer = print_events(session);
            let ok = record(session, &id, script).await;
            printer.abort();
            ok
        }
        ShowCommand::Bench {
            id,
            secs,
            switch_ms,
            cancel,
        } => bench(session, &id, secs, switch_ms, cancel).await,
        other => {
            let Some((op, payload)) = request(&other)? else {
                return Ok(false);
            };
            Ok(step(session, op, payload).await.is_some())
        }
    }
}

async fn record(session: &Session, id: &str, script: Script) -> Result<bool, String> {
    // No stage here: texture 0 is never shown.
    let mut start = json!({"id": id, "texture": 0, "countdown_s": script.countdown_s});
    if let Some(scene) = &script.scene {
        start["scene"] = json!(scene);
    }
    let Some(state) = step(session, Op::ShowStart, start).await else {
        return Ok(false);
    };
    let s = show_of(&state)?;
    let live = Instant::now() + Duration::from_secs(u64::from(script.countdown_s));
    tokio::time::sleep_until(live.into()).await;
    let mut last = Instant::now();
    for item in script.steps {
        let due = match (item.at_ms, item.wait_ms) {
            (Some(at), _) => live + Duration::from_millis(at),
            (None, Some(wait)) => last + Duration::from_millis(wait),
            (None, None) => last,
        };
        tokio::time::sleep_until(due.into()).await;
        last = Instant::now();
        let mut payload = json!({"show": s});
        let op = match item.action.as_str() {
            "switch" => {
                payload["scene"] = item.args.get("scene").cloned().unwrap_or(Value::Null);
                Op::ShowSwitch
            }
            "next" => Op::ShowNext,
            "prev" => Op::ShowPrev,
            "clear" => Op::ShowClear,
            "pause" => Op::ShowPause,
            "resume" => Op::ShowResume,
            "marker" => {
                if let Some(label) = item.args.get("label") {
                    payload["label"] = label.clone();
                }
                Op::ShowMarker
            }
            "annot" => {
                payload["command"] = item.args.get("command").cloned().unwrap_or(Value::Null);
                if let Some(gesture) = item.args.get("gesture") {
                    payload["gesture"] = gesture.clone();
                }
                Op::ShowAnnot
            }
            "live" => {
                // Any `live.*` op, so a show and live annotation share one
                // core (M6 integration).
                let name = item.args.get("op").and_then(Value::as_str).unwrap_or("");
                let Some(op) = Op::from_name(name).filter(|_| name.starts_with("live.")) else {
                    return Err(format!("a live step needs a live.* op, not {name:?}"));
                };
                payload = item
                    .args
                    .get("payload")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                op
            }
            "stop" => return Ok(step(session, Op::ShowStop, payload).await.is_some()),
            "cancel" => return Ok(step(session, Op::ShowCancel, payload).await.is_some()),
            _ => return Ok(false),
        };
        if step(session, op, payload).await.is_none() {
            let _ = quiet(session, Op::ShowCancel, json!({"show": s})).await;
            return Ok(false);
        }
    }
    Ok(step(session, Op::ShowStop, json!({"show": s}))
        .await
        .is_some())
}

fn ms_since(at: Instant) -> f64 {
    at.elapsed().as_secs_f64() * 1000.0
}

async fn bench(
    session: &Session,
    id: &str,
    secs: f64,
    switch_ms: u64,
    cancel: bool,
) -> Result<bool, String> {
    let mut events = session.subscribe();
    let started = Instant::now();
    let state = quiet(
        session,
        Op::ShowStart,
        json!({"id": id, "texture": 0, "countdown_s": 0}),
    )
    .await?;
    let start_ms = ms_since(started);
    let s = show_of(&state)?;
    let live = Instant::now();
    let end = live + Duration::from_secs_f64(secs.max(0.1));
    let mut switches = Vec::new();
    let mut last_state = state;
    let mut next_switch = (switch_ms > 0).then(|| live + Duration::from_millis(switch_ms));
    loop {
        let wake = next_switch.map_or(end, |at| at.min(end));
        tokio::select! {
            () = tokio::time::sleep_until(wake.into()) => {}
            event = events.recv() => {
                if let Ok(Event::ShowState { state: Some(state) }) = event
                    && let Ok(value) = serde_json::to_value(&state)
                {
                    last_state = value;
                }
                continue;
            }
        }
        if Instant::now() >= end {
            break;
        }
        if let Some(at) = next_switch
            && Instant::now() >= at
        {
            let mark = Instant::now();
            last_state = quiet(session, Op::ShowNext, json!({"show": s})).await?;
            switches.push(ms_since(mark));
            next_switch = Some(at + Duration::from_millis(switch_ms));
        }
    }
    let stopping = Instant::now();
    let result = if cancel {
        quiet(session, Op::ShowCancel, json!({"show": s})).await?
    } else {
        quiet(session, Op::ShowStop, json!({"show": s})).await?
    };
    let stop_ms = ms_since(stopping);
    let worst_switch = switches.iter().copied().fold(0.0_f64, f64::max);
    let report = json!({
        "start_ms": start_ms,
        "live_s": secs,
        "switches": switches.len(),
        "switch_ms_worst": worst_switch,
        "sources": last_state["sources"],
        "stop_ms": stop_ms,
        "result": result,
    });
    println!("{report}");
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_parse() {
        let script = parse_script(
            r#"{"countdown_s": 2, "scene": "sc2", "steps": [
                {"at_ms": 10, "do": "switch", "scene": "sc1"},
                {"wait_ms": 5, "do": "annot", "command": {"kind": "clear"}, "gesture": 2},
                {"do": "marker", "label": "x"}]}"#,
        )
        .unwrap();
        assert_eq!(script.countdown_s, 2);
        assert_eq!(script.scene.as_deref(), Some("sc2"));
        assert_eq!(script.steps.len(), 3);
        assert_eq!(script.steps[0].at_ms, Some(10));
        assert_eq!(script.steps[0].args["scene"], json!("sc1"));
        assert_eq!(script.steps[1].wait_ms, Some(5));
        assert_eq!(script.steps[1].args["gesture"], json!(2));
        let script = parse_script(r#"[{"do": "stop"}]"#).unwrap();
        assert_eq!((script.countdown_s, script.steps.len()), (0, 1));
        assert!(parse_script(r#"[{"do": "dance"}]"#).is_err());
        assert!(parse_script(r#"[{"do": "switch"}]"#).is_err());
        assert!(parse_script(r#"[{"do": "annot"}]"#).is_err());
        assert!(parse_script(r#"{"steps": 1}"#).is_err());
    }

    #[test]
    fn single_op_payloads() {
        assert_eq!(
            request(&ShowCommand::Create {
                ids: vec!["a".into()],
                title: Some("T".into()),
            })
            .unwrap(),
            Some((Op::ShowCreate, json!({"ids": ["a"], "title": "T"})))
        );
        assert_eq!(
            request(&ShowCommand::Edit {
                id: "s".into(),
                command: r#"{"op":"remove","scene":"sc1"}"#.into(),
            })
            .unwrap(),
            Some((
                Op::ShowEdit,
                json!({"id": "s", "command": {"op": "remove", "scene": "sc1"}})
            ))
        );
        assert!(
            request(&ShowCommand::Edit {
                id: "s".into(),
                command: "nope".into(),
            })
            .is_err()
        );
    }
}
