//! `showoff record start` (which records until a time or Enter, then
//! stops), `showoff record bench` and `showoff input dump`.
//!
//! A recording lives as long as the process that started it, so the other
//! `record` commands (pause, marker, …) only find one when sent from the
//! same process, through `showoff call` in a script, or from the app.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use showoff_api::Session;
use showoff_types::{CaptureItem, ContentReply, Envelope, Event, Op};

/// Send one op; the `ok` value or the error as text.
async fn call(session: &Session, op: Op, payload: &Value) -> Result<Value, String> {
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

/// Print an envelope to stdout as the other commands do.
fn print_reply(reply: &Envelope) {
    println!("{}", String::from_utf8_lossy(&reply.to_bytes()));
}

/// `record start …`: start, wait `secs` (or for Enter), stop. Stops early
/// when the recording ends on its own. Prints the start and stop replies;
/// with `events`, every event but the levels to stderr (their count at the
/// end). Returns whether everything succeeded.
pub async fn start_and_stop(
    session: &Session,
    payload: Value,
    secs: Option<f64>,
    events: bool,
) -> bool {
    let mut bus = session.subscribe();
    let reply = session
        .call(1, Op::RecordStart as u32, payload.to_string().into_bytes())
        .await;
    print_reply(&reply);
    let started_ok = matches!(reply, Envelope::Response { err: None, .. });
    let mut levels = 0u64;
    let mut ended = false;
    if started_ok {
        let wait: std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>> = match secs {
            Some(secs) => Box::pin(tokio::time::sleep(Duration::from_secs_f64(secs.max(0.0)))),
            None => {
                eprintln!("recording; press Enter to stop");
                Box::pin(async {
                    let _ = tokio::task::spawn_blocking(|| {
                        let mut line = String::new();
                        std::io::stdin().read_line(&mut line)
                    })
                    .await;
                })
            }
        };
        tokio::pin!(wait);
        loop {
            tokio::select! {
                () = &mut wait => break,
                event = bus.recv() => match event {
                    Ok(event) => {
                        if matches!(event, Event::RecordLevels { .. }) {
                            levels += 1;
                            continue;
                        }
                        let done = matches!(event, Event::RecordState { state: None });
                        if events {
                            eprintln!("{}", String::from_utf8_lossy(&Envelope::Event { event }.to_bytes()));
                        }
                        if done {
                            ended = true;
                            break;
                        }
                    }
                    Err(_) => break,
                },
            }
        }
    }
    let mut ok = started_ok;
    if started_ok && !ended {
        let stop = session
            .call(1, Op::RecordStop as u32, b"null".to_vec())
            .await;
        print_reply(&stop);
        ok = matches!(stop, Envelope::Response { err: None, .. });
    }
    // The events the stop caused.
    let quiet = Duration::from_millis(300);
    while let Ok(Ok(event)) = tokio::time::timeout(quiet, bus.recv()).await {
        if matches!(event, Event::RecordLevels { .. }) {
            levels += 1;
            continue;
        }
        if events {
            eprintln!(
                "{}",
                String::from_utf8_lossy(&Envelope::Event { event }.to_bytes())
            );
        }
    }
    if events {
        eprintln!("record.levels events: {levels}");
    }
    ok
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

fn row(label: &str, samples: Vec<f64>) {
    if samples.is_empty() {
        return;
    }
    let max = samples.iter().copied().fold(f64::MIN, f64::max);
    let min = samples.iter().copied().fold(f64::MAX, f64::min);
    println!(
        "  {label:<28} median {:>8.1}  min {:>8.1}  max {:>8.1}  (n {})",
        median(samples.clone()),
        min,
        max,
        samples.len()
    );
}

/// `record bench`: `runs` recordings of the main display, `secs` each, no
/// mic, no countdown, nothing copied or saved; each deleted after. Prints
/// call-to-reply times for prepare, start and stop, and the recorded length.
pub async fn bench(session: &Session, runs: usize, secs: f64) -> Result<(), String> {
    let content: ContentReply =
        serde_json::from_value(call(session, Op::CaptureContent, &Value::Null).await?)
            .map_err(|e| e.to_string())?;
    let display = content
        .displays
        .iter()
        .find(|d| d.main)
        .or(content.displays.first())
        .ok_or("no display")?;
    let target = json!({"kind": "display", "display": display.id});
    let before = call(session, Op::SettingsGet, &Value::Null).await?;
    let restore = json!({
        "copy_after_capture": before["copy_after_capture"],
        "save_after_capture": before["save_after_capture"],
    });
    call(
        session,
        Op::SettingsSet,
        &json!({"copy_after_capture": false, "save_after_capture": false}),
    )
    .await?;
    println!(
        "{runs} recordings of display {} ({}), {secs} s each; times in ms",
        display.id, display.name
    );
    let (mut prepare, mut start, mut stop, mut lengths) = (vec![], vec![], vec![], vec![]);
    let mut outcome = Ok(());
    for _ in 0..runs {
        let t = Instant::now();
        if let Err(e) = call(session, Op::RecordPrepare, &json!({"target": target})).await {
            outcome = Err(e);
            break;
        }
        prepare.push(t.elapsed().as_secs_f64() * 1000.0);
        let t = Instant::now();
        let payload = json!({"target": target, "mic": false, "countdown_s": 0});
        if let Err(e) = call(session, Op::RecordStart, &payload).await {
            outcome = Err(e);
            break;
        }
        start.push(t.elapsed().as_secs_f64() * 1000.0);
        tokio::time::sleep(Duration::from_secs_f64(secs)).await;
        let t = Instant::now();
        let item = match call(session, Op::RecordStop, &Value::Null).await {
            Ok(item) => item,
            Err(e) => {
                outcome = Err(e);
                break;
            }
        };
        stop.push(t.elapsed().as_secs_f64() * 1000.0);
        let item: CaptureItem = serde_json::from_value(item).map_err(|e| e.to_string())?;
        lengths.push(item.duration_ms.unwrap_or(0) as f64);
        // Recordings are private: never kept.
        let _ = call(session, Op::LibraryDelete, &json!({"id": item.id})).await;
    }
    let _ = call(session, Op::SettingsSet, &restore).await;
    row("record.prepare (target)", prepare);
    row("record.start -> reply", start);
    row("record.stop -> reply", stop);
    row("recorded length", lengths);
    outcome
}

/// `input dump FILE`: the track as JSON Lines, key codes hidden.
pub fn dump(file: &Path) -> Result<(), String> {
    let track = showoff_input::read(file).map_err(|e| e.to_string())?;
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    showoff_input::dump_jsonl(&track, &mut out, &showoff_input::DumpOptions::default())
        .map_err(|e| e.to_string())
}
