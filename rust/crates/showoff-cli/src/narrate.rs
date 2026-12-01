//! `showoff import | storyboard | voice | narrate`: M4 from the terminal.
//!
//! # Narration scripts (`showoff narrate script ID SCRIPT`)
//!
//! A scripted pass, for tests without a person. JSON: an object
//! `{"countdown_s": 0, "steps": [...]}` or the steps array alone. Each step
//! waits until `at_ms` after the pass went live (or `wait_ms` after the
//! previous step), then does one thing:
//!
//! ```json
//! {"countdown_s": 0, "steps": [
//!   {"at_ms": 1000, "do": "annot", "command": {"kind": "add", "shape": {…}}, "gesture": 1},
//!   {"at_ms": 1500, "do": "next"},
//!   {"wait_ms": 500, "do": "clear"},
//!   {"wait_ms": 200, "do": "pause"}, {"wait_ms": 300, "do": "resume"},
//!   {"at_ms": 4000, "do": "prev"},
//!   {"at_ms": 5000, "do": "stop"}
//! ]}
//! ```
//!
//! `do` is `next`, `prev`, `annot` (with `command`, and `gesture`), `clear`,
//! `pause`, `resume`, `stop` or `cancel`. A script that ends without
//! ending the pass is stopped. Every reply is printed as its envelope;
//! `narrate.state` and `voice.state` events go to stderr.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use clap::Subcommand;
use serde_json::{Value, json};
use showoff_api::Session;
use showoff_types::{Envelope, Event, Op};

use crate::video::{quiet, session_of, step};

#[derive(Subcommand)]
pub enum StoryboardCommand {
    /// Make a storyboard of library items, in slide order.
    Create {
        /// Capture ids (stills and videos).
        #[arg(required = true)]
        ids: Vec<String>,
        /// Its title.
        #[arg(long)]
        title: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum VoiceCommand {
    /// Record a voiceover take on a recording or storyboard from the
    /// microphone, then place it (`voice.start`, wait, `voice.stop`).
    Record {
        /// The capture id.
        id: String,
        /// Seconds to record (after the pre-roll).
        #[arg(long, default_value_t = 2.0)]
        secs: f64,
        /// Where the take starts, in ms of timeline time; the playhead (0)
        /// when absent.
        #[arg(long)]
        at_ms: Option<i64>,
        /// Where it stops by itself, in ms of timeline time (punch-in).
        #[arg(long)]
        out_ms: Option<i64>,
        /// Pre-roll in ms; the setting when absent.
        #[arg(long)]
        preroll_ms: Option<u32>,
        /// Cancel instead of placing the take.
        #[arg(long)]
        cancel: bool,
    },
}

#[derive(Subcommand)]
pub enum NarrateCommand {
    /// Run a scripted narration pass over a storyboard (see the module
    /// docs): open, `narrate.start`, the steps, stop, close.
    Script {
        /// The storyboard's id.
        id: String,
        /// The script file; `-` reads standard input.
        script: PathBuf,
    },
}

/// The single-op subcommands, for `main`'s request table.
pub fn storyboard_request(command: &StoryboardCommand) -> (Op, Value) {
    match command {
        StoryboardCommand::Create { ids, title } => {
            let mut payload = json!({"ids": ids});
            if let Some(title) = title {
                payload["title"] = json!(title);
            }
            (Op::StoryboardCreate, payload)
        }
    }
}

/// The `library.import` payload for `showoff import FILE… [--open-in N]`.
pub fn import_request(files: &[PathBuf], open_in: Option<u64>) -> Result<(Op, Value), String> {
    let mut paths = Vec::new();
    for file in files {
        let path = std::path::absolute(file).map_err(|e| format!("{}: {e}", file.display()))?;
        paths.push(path.to_string_lossy().into_owned());
    }
    let mut payload = json!({"paths": paths});
    if let Some(session) = open_in {
        payload["open_in"] = json!(session);
    }
    Ok((Op::LibraryImport, payload))
}

/// Print M4's progress events to stderr until the task is dropped.
fn print_events(session: &Session) -> tokio::task::JoinHandle<()> {
    let mut events = session.subscribe();
    tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            if matches!(
                event,
                Event::VoiceState { .. }
                    | Event::NarrateState { .. }
                    | Event::LibraryImportProgress { .. }
            ) {
                let envelope = Envelope::Event { event };
                eprintln!("{}", String::from_utf8_lossy(&envelope.to_bytes()));
            }
        }
    })
}

/// `showoff voice record`.
pub async fn voice(session: &Session, command: VoiceCommand) -> Result<bool, String> {
    let VoiceCommand::Record {
        id,
        secs,
        at_ms,
        out_ms,
        preroll_ms,
        cancel,
    } = command;
    let printer = print_events(session);
    let mut ended = session.subscribe();
    let Some(state) = step(session, Op::VideoOpen, json!({"id": id})).await else {
        printer.abort();
        return Ok(false);
    };
    let s = session_of(&state)?;
    let mut payload = json!({"session": s});
    if let Some(at) = at_ms {
        payload["at_us"] = json!(at.saturating_mul(1000));
    }
    if let Some(out) = out_ms {
        payload["out_us"] = json!(out.saturating_mul(1000));
    }
    if let Some(preroll) = preroll_ms {
        payload["preroll_ms"] = json!(preroll);
    }
    let mut ok = false;
    if let Some(started) = step(session, Op::VoiceStart, payload).await {
        let preroll =
            started["at_us"].as_i64().unwrap_or(0) - started["playhead_us"].as_i64().unwrap_or(0);
        let wait = Duration::from_secs_f64(secs.max(0.0) + preroll.max(0) as f64 / 1e6);
        // A punch-in range ends the take by itself: `voice.state null`.
        let by_itself = tokio::time::timeout(wait, async {
            while let Ok(event) = ended.recv().await {
                if matches!(event, Event::VoiceState { state: None }) {
                    return;
                }
            }
        })
        .await
        .is_ok();
        ok = if by_itself {
            step(session, Op::VideoEndGesture, json!({"session": s}))
                .await
                .is_some()
        } else {
            let op = if cancel {
                Op::VoiceCancel
            } else {
                Op::VoiceStop
            };
            step(session, op, json!({"session": s})).await.is_some()
        };
    }
    let closed = step(session, Op::VideoClose, json!({"session": s})).await;
    printer.abort();
    Ok(ok && closed.is_some())
}

/// One step of a narration script.
struct ScriptStep {
    at_ms: Option<u64>,
    wait_ms: Option<u64>,
    action: String,
    command: Option<Value>,
    gesture: Option<Value>,
}

fn parse_script(text: &str) -> Result<(u32, Vec<ScriptStep>), String> {
    let value: Value = serde_json::from_str(text).map_err(|e| format!("the script: {e}"))?;
    let (countdown, steps) = match &value {
        Value::Array(steps) => (0, steps.clone()),
        Value::Object(map) => (
            map.get("countdown_s")
                .and_then(Value::as_u64)
                .and_then(|c| u32::try_from(c).ok())
                .unwrap_or(0),
            map.get("steps")
                .and_then(Value::as_array)
                .cloned()
                .ok_or("the script: no steps")?,
        ),
        _ => return Err("the script: expected an object or an array".into()),
    };
    let mut out = Vec::new();
    for item in steps {
        let action = item["do"]
            .as_str()
            .ok_or_else(|| format!("a step without \"do\": {item}"))?
            .to_owned();
        if !matches!(
            action.as_str(),
            "next" | "prev" | "annot" | "clear" | "pause" | "resume" | "stop" | "cancel"
        ) {
            return Err(format!("unknown step {action:?}"));
        }
        if action == "annot" && item.get("command").is_none() {
            return Err("an annot step needs a command".into());
        }
        out.push(ScriptStep {
            at_ms: item["at_ms"].as_u64(),
            wait_ms: item["wait_ms"].as_u64(),
            action,
            command: item.get("command").cloned(),
            gesture: item.get("gesture").cloned(),
        });
    }
    Ok((countdown, out))
}

/// `showoff narrate script`.
pub async fn narrate(session: &Session, command: NarrateCommand) -> Result<bool, String> {
    let NarrateCommand::Script { id, script: file } = command;
    let text = if file.as_os_str() == "-" {
        std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?
    } else {
        std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?
    };
    let (countdown, steps) = parse_script(&text)?;
    let printer = print_events(session);
    let Some(state) = step(session, Op::VideoOpen, json!({"id": id})).await else {
        printer.abort();
        return Ok(false);
    };
    let s = session_of(&state)?;
    let ok = run_pass(session, s, countdown, steps).await;
    let closed = step(session, Op::VideoClose, json!({"session": s})).await;
    printer.abort();
    Ok(ok && closed.is_some())
}

async fn run_pass(session: &Session, s: u64, countdown: u32, steps: Vec<ScriptStep>) -> bool {
    // No presenter here: texture 0 is never shown.
    let start = json!({"session": s, "texture": 0, "countdown_s": countdown});
    if step(session, Op::NarrateStart, start).await.is_none() {
        return false;
    }
    let live = Instant::now() + Duration::from_secs(u64::from(countdown));
    tokio::time::sleep_until(live.into()).await;
    let mut last = Instant::now();
    for item in steps {
        let due = match (item.at_ms, item.wait_ms) {
            (Some(at), _) => live + Duration::from_millis(at),
            (None, Some(wait)) => last + Duration::from_millis(wait),
            (None, None) => last,
        };
        tokio::time::sleep_until(due.into()).await;
        last = Instant::now();
        let base = json!({"session": s});
        let reply = match item.action.as_str() {
            "next" => step(session, Op::NarrateNext, base).await,
            "prev" => step(session, Op::NarratePrev, base).await,
            "clear" => step(session, Op::NarrateClear, base).await,
            "pause" => step(session, Op::NarratePause, base).await,
            "resume" => step(session, Op::NarrateResume, base).await,
            "annot" => {
                let mut payload = json!({"session": s, "command": item.command});
                if let Some(gesture) = item.gesture {
                    payload["gesture"] = gesture;
                }
                step(session, Op::NarrateAnnot, payload).await
            }
            "stop" => return step(session, Op::NarrateStop, base).await.is_some(),
            "cancel" => return step(session, Op::NarrateCancel, base).await.is_some(),
            _ => None,
        };
        let Some(reply) = reply else {
            let _ = quiet(session, Op::NarrateCancel, json!({"session": s})).await;
            return false;
        };
        // `next` on the last slide ends the pass.
        if item.action == "next" && reply["state"] == "stopping" {
            return step(session, Op::VideoEndGesture, json!({"session": s}))
                .await
                .is_some();
        }
    }
    step(session, Op::NarrateStop, json!({"session": s}))
        .await
        .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_parse() {
        let (countdown, steps) = parse_script(
            r#"{"countdown_s": 3, "steps": [{"at_ms": 10, "do": "next"},
                {"wait_ms": 5, "do": "annot", "command": {"kind": "clear"}, "gesture": 2}]}"#,
        )
        .unwrap();
        assert_eq!(countdown, 3);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0].at_ms, Some(10));
        assert_eq!(steps[1].wait_ms, Some(5));
        assert_eq!(steps[1].gesture, Some(json!(2)));
        let (countdown, steps) = parse_script(r#"[{"do": "stop"}]"#).unwrap();
        assert_eq!((countdown, steps.len()), (0, 1));
        assert!(parse_script(r#"[{"do": "dance"}]"#).is_err());
        assert!(parse_script(r#"[{"do": "annot"}]"#).is_err());
        assert!(parse_script(r#"{"steps": 1}"#).is_err());
    }

    #[test]
    fn single_op_payloads() {
        assert_eq!(
            storyboard_request(&StoryboardCommand::Create {
                ids: vec!["a".into(), "b".into()],
                title: Some("T".into()),
            }),
            (
                Op::StoryboardCreate,
                json!({"ids": ["a", "b"], "title": "T"})
            )
        );
        let (op, payload) = import_request(&[PathBuf::from("/tmp/a.png")], Some(3)).unwrap();
        assert_eq!(op, Op::LibraryImport);
        assert_eq!(payload, json!({"paths": ["/tmp/a.png"], "open_in": 3}));
    }
}
