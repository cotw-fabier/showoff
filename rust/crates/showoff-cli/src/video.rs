//! `showoff video …`: the video editor and the export queue from the
//! terminal. A session lives as long as the process, so each command opens
//! the recording, works, and closes it (which saves `project.json`);
//! undo, redo and gestures are steps of a script (`showoff video run`).
//! Every step goes through the dispatcher as JSON and its response envelope
//! is printed on its own line. The preview plays without sound here.
//!
//! # Scripts
//!
//! A JSON array; each element is one step:
//!
//! ```json
//! [
//!   {"op": "split", "at_us": 2000000},
//!   {"apply": {"op": "cursor", "size": 2.0}, "gesture": 1},
//!   "end_gesture", "undo", "redo", "revert", "pause",
//!   {"seek": 1500000}, {"play": 1.0}, {"wait_ms": 500},
//!   {"waveform": {"track": 2, "buckets": 100}},
//!   {"filmstrip": {"count": 8, "height_px": 48}},
//!   {"add_media": {"ids": ["01J…"], "at_index": 1}}
//! ]
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use clap::{Subcommand, ValueEnum};
use serde_json::{Map, Value, json};
use showoff_api::Session;
use showoff_core::Core;
use showoff_types::{Envelope, Event, JobState, Op};

#[derive(Subcommand)]
pub enum VideoCommand {
    /// Add an MP4 file to the library as a finished recording, as if just
    /// recorded (first audio track = system audio, second = mic). For
    /// scripting and tests where there is no screen to record.
    Import {
        /// The MP4 file.
        file: PathBuf,
        /// Pixels per point to record for it.
        #[arg(long, default_value_t = 1.0)]
        scale: f64,
        /// An input track (`.soit`) to keep beside it.
        #[arg(long)]
        input: Option<PathBuf>,
    },
    /// Open a recording in the video editor, print its state, close.
    Open {
        /// The capture id.
        id: String,
    },
    /// Apply commands, each its own undo step, then close the session.
    Apply {
        /// The capture id.
        id: String,
        /// One or more commands as JSON, for example
        /// `'{"op":"split","at_us":2000000}'`.
        #[arg(required = true)]
        commands: Vec<String>,
    },
    /// Run a script of steps (see the module docs), then close.
    Run {
        /// The capture id.
        id: String,
        /// The script file; `-` reads standard input.
        script: PathBuf,
    },
    /// Back to the recording as it was (`video.revert`), then close.
    Revert {
        /// The capture id.
        id: String,
    },
    /// Export through the render queue and wait, printing progress.
    Export {
        /// The capture id.
        id: String,
        /// A preset id (`showoff video presets`); the default preset when
        /// absent.
        #[arg(long)]
        preset: Option<String>,
        /// A preset given in full, as JSON (not saved).
        #[arg(long, conflicts_with = "preset")]
        preset_json: Option<String>,
        /// The file to write; a new name in the export folder when absent.
        #[arg(long)]
        path: Option<String>,
        /// Where it goes when done.
        #[arg(long, value_enum, default_value = "file")]
        to: JobTo,
    },
    /// List the export presets.
    Presets,
    /// Save a user preset (JSON, without an id for a new one).
    PresetSave {
        /// The preset as JSON.
        preset: String,
    },
    /// Delete a user preset.
    PresetDelete {
        /// The preset's id.
        id: String,
    },
    /// List this process's export jobs.
    Jobs,
    /// Time the editor on a recording: open, first picture, seeks, steps
    /// and playback (frames presented to a counting presenter; no sound).
    Bench {
        /// The capture id.
        id: String,
        /// Seeks to time.
        #[arg(long, default_value_t = 20)]
        seeks: u32,
        /// Seconds of playback to time.
        #[arg(long, default_value_t = 5.0)]
        play_secs: f64,
    },
}

/// Where a finished job goes.
#[derive(Clone, Copy, ValueEnum)]
pub enum JobTo {
    /// A file.
    File,
    /// The file, on the clipboard.
    Clipboard,
    /// Both.
    Both,
}

/// The single-op subcommands, for `main`'s request table.
pub fn request(command: &VideoCommand) -> Option<(Op, Value)> {
    Some(match command {
        VideoCommand::Presets => (Op::ExportPresets, Value::Null),
        VideoCommand::Jobs => (Op::ExportJobs, Value::Null),
        VideoCommand::PresetDelete { id } => (Op::ExportPresetDelete, json!({"id": id})),
        _ => return None,
    })
}

pub(crate) async fn step(session: &Session, op: Op, payload: Value) -> Option<Value> {
    let reply = session
        .call(1, op as u32, payload.to_string().into_bytes())
        .await;
    println!("{}", String::from_utf8_lossy(&reply.to_bytes()));
    match reply {
        Envelope::Response {
            ok: Some(value),
            err: None,
            ..
        } => Some(value),
        _ => None,
    }
}

pub(crate) async fn quiet(session: &Session, op: Op, payload: Value) -> Result<Value, String> {
    match session
        .call(1, op as u32, payload.to_string().into_bytes())
        .await
    {
        Envelope::Response {
            ok: Some(value),
            err: None,
            ..
        } => Ok(value),
        Envelope::Response { err: Some(err), .. } => Err(format!("{}: {err}", op.name())),
        _ => Err(format!("{}: no response", op.name())),
    }
}

pub(crate) fn session_of(state: &Value) -> Result<u64, String> {
    state["session"]
        .as_u64()
        .ok_or_else(|| "video.open: no session in the reply".to_owned())
}

/// Run a `video` command that is more than one op. `Ok(true)` when every
/// step succeeded.
pub async fn run(
    core: &Arc<Core>,
    session: &Session,
    command: VideoCommand,
) -> Result<bool, String> {
    match command {
        VideoCommand::Import { file, scale, input } => {
            let file = std::path::absolute(&file).map_err(|e| e.to_string())?;
            let item = core
                .import_video(file, scale, input)
                .await
                .map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::to_string(&item).map_err(|e| e.to_string())?
            );
            Ok(true)
        }
        VideoCommand::Open { id } => {
            let Some(state) = step(session, Op::VideoOpen, json!({"id": id})).await else {
                return Ok(false);
            };
            let s = session_of(&state)?;
            quiet(session, Op::VideoClose, json!({"session": s})).await?;
            Ok(true)
        }
        VideoCommand::Apply { id, commands } => {
            let mut steps = Vec::new();
            for command in commands {
                let value: Value = serde_json::from_str(&command)
                    .map_err(|e| format!("not JSON: {command}: {e}"))?;
                steps.push(value);
            }
            script(session, &id, steps).await
        }
        VideoCommand::Run { id, script: file } => {
            let text = if file.as_os_str() == "-" {
                std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?
            } else {
                std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?
            };
            let steps: Vec<Value> =
                serde_json::from_str(&text).map_err(|e| format!("the script: {e}"))?;
            script(session, &id, steps).await
        }
        VideoCommand::Revert { id } => script(session, &id, vec![json!("revert")]).await,
        VideoCommand::Export {
            id,
            preset,
            preset_json,
            path,
            to,
        } => {
            let mut payload = Map::new();
            payload.insert("id".into(), id.into());
            if let Some(preset) = preset {
                payload.insert("preset_id".into(), preset.into());
            }
            if let Some(json) = preset_json {
                let preset: Value =
                    serde_json::from_str(&json).map_err(|e| format!("--preset-json: {e}"))?;
                payload.insert("preset".into(), preset);
            }
            if let Some(path) = path {
                payload.insert("path".into(), path.into());
            }
            let to = match to {
                JobTo::File => "file",
                JobTo::Clipboard => "clipboard",
                JobTo::Both => "both",
            };
            payload.insert("destination".into(), to.into());
            export(core, session, Value::Object(payload)).await
        }
        VideoCommand::PresetSave { preset } => {
            let preset: Value =
                serde_json::from_str(&preset).map_err(|e| format!("not JSON: {e}"))?;
            Ok(step(session, Op::ExportPresetSave, preset).await.is_some())
        }
        VideoCommand::Bench {
            id,
            seeks,
            play_secs,
        } => bench(core, session, &id, seeks, play_secs)
            .await
            .map(|()| true),
        VideoCommand::Presets | VideoCommand::Jobs | VideoCommand::PresetDelete { .. } => {
            Err("handled as a single op".into())
        }
    }
}

/// Open, run the steps, close. Stops at the first refused step.
async fn script(session: &Session, id: &str, steps: Vec<Value>) -> Result<bool, String> {
    let Some(state) = step(session, Op::VideoOpen, json!({"id": id})).await else {
        return Ok(false);
    };
    let s = session_of(&state)?;
    let mut ok = true;
    for item in steps {
        let done = match &item {
            Value::String(name) => {
                let op = match name.as_str() {
                    "end_gesture" => Op::VideoEndGesture,
                    "undo" => Op::VideoUndo,
                    "redo" => Op::VideoRedo,
                    "revert" => Op::VideoRevert,
                    "pause" => Op::VideoPause,
                    other => return Err(format!("unknown step {other:?}")),
                };
                step(session, op, json!({"session": s})).await.is_some()
            }
            Value::Object(map) if map.contains_key("op") => step(
                session,
                Op::VideoApply,
                json!({"session": s, "command": item}),
            )
            .await
            .is_some(),
            Value::Object(map) if map.contains_key("apply") => {
                let mut payload = json!({"session": s, "command": map["apply"]});
                if let Some(gesture) = map.get("gesture") {
                    payload["gesture"] = gesture.clone();
                }
                step(session, Op::VideoApply, payload).await.is_some()
            }
            Value::Object(map) if map.contains_key("seek") => step(
                session,
                Op::VideoSeek,
                json!({"session": s, "at_us": map["seek"]}),
            )
            .await
            .is_some(),
            Value::Object(map) if map.contains_key("play") => step(
                session,
                Op::VideoPlay,
                json!({"session": s, "rate": map["play"]}),
            )
            .await
            .is_some(),
            Value::Object(map) if map.contains_key("waveform") => {
                let mut payload = map["waveform"].clone();
                payload["session"] = json!(s);
                step(session, Op::VideoWaveform, payload).await.is_some()
            }
            Value::Object(map) if map.contains_key("filmstrip") => {
                let mut payload = map["filmstrip"].clone();
                payload["session"] = json!(s);
                step(session, Op::VideoFilmstrip, payload).await.is_some()
            }
            Value::Object(map) if map.contains_key("add_media") => {
                let mut payload = map["add_media"].clone();
                payload["session"] = json!(s);
                step(session, Op::VideoAddMedia, payload).await.is_some()
            }
            Value::Object(map) if map.contains_key("wait_ms") => {
                let ms = map["wait_ms"].as_u64().unwrap_or(0);
                tokio::time::sleep(Duration::from_millis(ms)).await;
                true
            }
            other => return Err(format!("not a step: {other}")),
        };
        if !done {
            ok = false;
            break;
        }
    }
    let closed = step(session, Op::VideoClose, json!({"session": s})).await;
    Ok(ok && closed.is_some())
}

/// Enqueue, print progress events to stderr, wait, print the final job.
async fn export(core: &Arc<Core>, session: &Session, payload: Value) -> Result<bool, String> {
    let mut events = session.subscribe();
    let job = quiet(session, Op::ExportEnqueue, payload).await?;
    let id = job["id"].as_u64().ok_or("export.enqueue: no job id")?;
    let started = Instant::now();
    let printer = tokio::spawn(async move {
        while let Ok(event) = events.recv().await {
            if let Event::ExportProgress { job } = &event
                && job.id == id
            {
                eprintln!(
                    "{:>6.1} s  {:?}  {:>5.1} %{}",
                    started.elapsed().as_secs_f64(),
                    job.state,
                    job.progress * 100.0,
                    job.eta_s
                        .map(|e| format!("  {e:.1} s left"))
                        .unwrap_or_default()
                );
                if job.state.is_finished() {
                    break;
                }
            }
        }
    });
    let ended = core.export_wait(id).await.map_err(|e| e.to_string())?;
    let _ = printer.await;
    eprintln!(
        "export: {:?} in {:.1} s",
        ended.state,
        started.elapsed().as_secs_f64()
    );
    println!(
        "{}",
        serde_json::to_string(&ended).map_err(|e| e.to_string())?
    );
    Ok(ended.state == JobState::Done)
}

fn row(label: &str, mut samples: Vec<f64>) {
    if samples.is_empty() {
        println!("  {label:<28} (none)");
        return;
    }
    samples.sort_by(f64::total_cmp);
    let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
    println!(
        "  {label:<28} median {:>7.1}  p95 {:>7.1}  max {:>7.1} ms  (n {})",
        at(0.5),
        at(0.95),
        at(1.0),
        samples.len()
    );
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

/// `showoff video bench`.
async fn bench(
    core: &Arc<Core>,
    session: &Session,
    id: &str,
    seeks: u32,
    play_secs: f64,
) -> Result<(), String> {
    let presented = Arc::new(AtomicU64::new(0));
    let counter = presented.clone();
    core.set_surface_presenter(Some(Arc::new(move |_texture, _surface| {
        counter.fetch_add(1, Ordering::Relaxed);
    })));
    let started = Instant::now();
    let state = quiet(session, Op::VideoOpen, json!({"id": id})).await?;
    let open_ms = ms(started);
    let s = session_of(&state)?;
    let duration = state["duration_us"].as_i64().unwrap_or(0);
    println!(
        "recording {id}: {:.2} s, output {}x{}",
        duration as f64 / 1e6,
        state["output_width_px"],
        state["output_height_px"]
    );
    println!(
        "  video.open                   {open_ms:.1} ms (includes the preview when a presenter is set)"
    );
    let started = Instant::now();
    quiet(
        session,
        Op::VideoAttachTexture,
        json!({"session": s, "texture": 1}),
    )
    .await?;
    println!("  video.attach_texture         {:.1} ms", ms(started));
    println!(
        "  open to first picture        {:.1} ms",
        open_ms + ms(started)
    );
    let _ = core.video_take_stats(s).await;

    let mut seek_ms = Vec::new();
    let mut scrub_ms = Vec::new();
    for i in 0..seeks {
        // Spread over the timeline, alternating halves (back and forth).
        let fraction = if i % 2 == 0 {
            f64::from(i) / f64::from(seeks.max(1))
        } else {
            1.0 - f64::from(i) / f64::from(seeks.max(1))
        };
        let at = (duration as f64 * fraction) as i64;
        let t = Instant::now();
        quiet(session, Op::VideoSeek, json!({"session": s, "at_us": at})).await?;
        seek_ms.push(ms(t));
        let t = Instant::now();
        quiet(
            session,
            Op::VideoSeek,
            json!({"session": s, "at_us": (at - 300_000).max(0), "scrub": true}),
        )
        .await?;
        scrub_ms.push(ms(t));
    }
    row("seek (exact)", seek_ms);
    row("seek 0.3 s back (scrub)", scrub_ms);
    let mut step_ms = Vec::new();
    for frames in [1, 1, 1, -1, -1, -1, 1, -1, 1, -1] {
        let t = Instant::now();
        quiet(
            session,
            Op::VideoStep,
            json!({"session": s, "frames": frames}),
        )
        .await?;
        step_ms.push(ms(t));
    }
    row("step one frame", step_ms);
    if let Ok(Some(stats)) = core.video_take_stats(s).await {
        println!("  render loop while seeking:   {stats}");
    }

    quiet(session, Op::VideoSeek, json!({"session": s, "at_us": 0})).await?;
    let before = presented.load(Ordering::Relaxed);
    let _ = core.video_take_stats(s).await;
    let t = Instant::now();
    quiet(session, Op::VideoPlay, json!({"session": s, "rate": 1.0})).await?;
    let play_reply_ms = ms(t);
    let wanted = Duration::from_secs_f64(play_secs.max(0.1));
    tokio::time::sleep(wanted).await;
    let state = quiet(session, Op::VideoPause, json!({"session": s})).await?;
    let elapsed = t.elapsed().as_secs_f64();
    let frames = presented.load(Ordering::Relaxed) - before;
    let advanced = state["playhead_us"].as_i64().unwrap_or(0) as f64 / 1e6;
    println!(
        "  play: reply {play_reply_ms:.1} ms; {frames} frames presented in {elapsed:.2} s ({:.1} fps); playhead moved {advanced:.2} s",
        frames as f64 / elapsed
    );
    if let Ok(Some(stats)) = core.video_take_stats(s).await {
        println!("  render loop while playing:   {stats}");
    }
    let t = Instant::now();
    quiet(session, Op::VideoClose, json!({"session": s})).await?;
    println!("  video.close                  {:.1} ms", ms(t));
    core.set_surface_presenter(None);
    Ok(())
}
