//! `showoff edit …` and `showoff import`: an edit session from the terminal.
//!
//! A session's undo history lasts for the session, and a session lasts for
//! the process, so there is no `showoff edit undo` to run on its own: undo,
//! redo and gestures are steps of a script (`showoff edit run`).
//!
//! Every step goes through the dispatcher as JSON, the way a front-end sends
//! it, and its response envelope is printed on its own line.
//!
//! # Scripts
//!
//! A script is a JSON array. Each element is one step:
//!
//! ```json
//! [
//!   {"kind": "add", "shape": {"kind": "arrow", "from": {"x": 10, "y": 10}, "to": {"x": 90, "y": 60}}},
//!   {"apply": {"kind": "move", "id": 1, "dx": 4, "dy": 0}, "gesture": 1},
//!   "end_gesture",
//!   "undo",
//!   "redo",
//!   {"hit_test": {"point": {"x": 50, "y": 35}, "tolerance": 4}},
//!   {"export": "/tmp/while-open.png"},
//!   "revert"
//! ]
//! ```
//!
//! An object with a `kind` is a command, applied as its own undo step.
//! `{"apply": command, "gesture": n}` applies it inside a gesture. The
//! strings are the ops of the same name. `{"export": path}` exports the
//! capture to a file while the session is still open.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use clap::Subcommand;
use serde_json::{Value, json};
use showoff_annot::{
    Arrow, Blur, Callout, Color, Command, Ellipse, Freehand, Highlight, Line, ObjectId, Pixelate,
    Point, Rect, Rectangle, Shape, Spotlight, Step, Text,
};
use showoff_api::Session;
use showoff_core::Core;
use showoff_types::{Envelope, Op};

#[derive(Subcommand)]
pub enum EditCommand {
    /// Print the capture's edit state (document, bounds, step numbers)
    /// without changing anything.
    Open {
        /// The capture id.
        id: String,
    },
    /// Apply commands, each its own undo step, then close the session.
    Apply {
        /// The capture id.
        id: String,
        /// One or more commands as JSON, for example
        /// `'{"kind":"set_crop","crop":{"x":0,"y":0,"w":200,"h":100}}'`.
        #[arg(required = true)]
        commands: Vec<String>,
        /// Export the result to this file after closing.
        #[arg(long, value_name = "FILE")]
        export: Option<PathBuf>,
    },
    /// Run a script of steps (see `showoff edit run --help`), then close.
    ///
    /// The script is a JSON array. A step is a command object (applied as
    /// its own undo step), `{"apply": command, "gesture": n}`, one of the
    /// strings "end_gesture", "undo", "redo", "revert",
    /// `{"hit_test": {"point": {"x","y"}, "tolerance": t}}`, or
    /// `{"export": "/absolute/file.png"}`.
    Run {
        /// The capture id.
        id: String,
        /// The script file; `-` reads standard input.
        script: PathBuf,
        /// Export the result to this file after closing.
        #[arg(long, value_name = "FILE")]
        export: Option<PathBuf>,
    },
    /// Remove every annotation and the crop, then close: the capture is
    /// unedited again.
    Revert {
        /// The capture id.
        id: String,
    },
    /// Print a JSON sample of every command and every object kind, as the
    /// model writes them.
    Samples,
    /// Time a drag: `edit.apply` sent at a steady rate, from the call to the
    /// frame being presented and to the reply. Needs a data root; uses a
    /// generated picture and removes it afterwards.
    Bench {
        /// Picture size in pixels.
        #[arg(long, default_value = "3440x1440")]
        size: String,
        /// Calls per scenario.
        #[arg(long, default_value_t = 360)]
        calls: u32,
        /// Calls per second.
        #[arg(long, default_value_t = 120)]
        hz: u32,
    },
}

/// One op through the dispatcher. Prints the response envelope and returns
/// its `ok` value, or `None` for an error response.
async fn step(session: &Session, op: Op, payload: Value) -> Option<Value> {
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

/// One op through the dispatcher, quietly.
async fn quiet(session: &Session, op: Op, payload: Value) -> Result<Value, String> {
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

fn absolute(path: &Path) -> Result<String, String> {
    std::path::absolute(path)
        .map(|p| p.to_string_lossy().into_owned())
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn export_payload(id: &str, path: &Path) -> Result<Value, String> {
    Ok(json!({"id": id, "destination": "file", "path": absolute(path)?}))
}

/// The op and payload of one script step.
fn script_step(session: u64, id: &str, step: &Value) -> Result<(Op, Value), String> {
    let on = json!({"session": session});
    match step {
        Value::String(name) => match name.as_str() {
            "end_gesture" => Ok((Op::EditEndGesture, on)),
            "undo" => Ok((Op::EditUndo, on)),
            "redo" => Ok((Op::EditRedo, on)),
            "revert" => Ok((Op::EditRevert, on)),
            other => Err(format!("unknown step {other:?}")),
        },
        Value::Object(map) if map.contains_key("kind") => {
            Ok((Op::EditApply, json!({"session": session, "command": step})))
        }
        Value::Object(map) if map.contains_key("apply") => {
            let mut payload = json!({"session": session, "command": map["apply"]});
            if let Some(gesture) = map.get("gesture") {
                payload["gesture"] = gesture.clone();
            }
            Ok((Op::EditApply, payload))
        }
        Value::Object(map) if map.contains_key("hit_test") => {
            let mut payload = map["hit_test"].clone();
            if !payload.is_object() {
                return Err("hit_test takes {\"point\": …, \"tolerance\": …}".into());
            }
            payload["session"] = json!(session);
            Ok((Op::EditHitTest, payload))
        }
        Value::Object(map) if map.contains_key("export") => {
            let path = map["export"].as_str().ok_or("export takes a file path")?;
            Ok((Op::ExportRun, export_payload(id, Path::new(path))?))
        }
        other => Err(format!("not a step: {other}")),
    }
}

/// Open `id`, run `steps`, close, and export if asked. `Ok(false)` when a
/// step was refused: the script stops there and the session is closed as it
/// stands, as an editor window would leave it.
async fn session_of_steps(
    session: &Session,
    id: &str,
    steps: &[Value],
    export: Option<&Path>,
) -> Result<bool, String> {
    let Some(opened) = step(session, Op::EditOpen, json!({"id": id})).await else {
        return Ok(false);
    };
    let edit = opened["session"]
        .as_u64()
        .ok_or("edit.open returned no session")?;
    let mut all_ok = true;
    for one in steps {
        let (op, payload) = match script_step(edit, id, one) {
            Ok(request) => request,
            Err(message) => {
                // Do not leave the session behind.
                let _ = quiet(session, Op::EditClose, json!({"session": edit})).await;
                return Err(message);
            }
        };
        if step(session, op, payload).await.is_none() {
            all_ok = false;
            break;
        }
    }
    all_ok &= step(session, Op::EditClose, json!({"session": edit}))
        .await
        .is_some();
    if let Some(path) = export
        && all_ok
    {
        all_ok &= step(session, Op::ExportRun, export_payload(id, path)?)
            .await
            .is_some();
    }
    Ok(all_ok)
}

/// `showoff import`.
pub async fn import(core: &Arc<Core>, file: &Path, scale: f64) -> Result<bool, String> {
    let png = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let reply = match core.import_still(png, scale).await {
        Ok(item) => Envelope::Response {
            id: 1,
            ok: Some(serde_json::to_value(item).map_err(|e| e.to_string())?),
            err: None,
        },
        Err(err) => Envelope::Response {
            id: 1,
            ok: None,
            err: Some(err),
        },
    };
    println!("{}", String::from_utf8_lossy(&reply.to_bytes()));
    Ok(matches!(reply, Envelope::Response { err: None, .. }))
}

/// `showoff edit …`.
pub async fn run(
    core: &Arc<Core>,
    session: &Session,
    command: EditCommand,
    events: bool,
) -> Result<bool, String> {
    let mut bus = session.subscribe();
    let outcome = match command {
        EditCommand::Open { id } => Ok(step(session, Op::EditOpen, json!({"id": id}))
            .await
            .is_some()),
        EditCommand::Apply {
            id,
            commands,
            export,
        } => {
            let steps = commands
                .iter()
                .map(|text| {
                    serde_json::from_str::<Value>(text)
                        .map_err(|e| format!("not JSON: {e}: {text}"))
                })
                .collect::<Result<Vec<Value>, String>>()?;
            session_of_steps(session, &id, &steps, export.as_deref()).await
        }
        EditCommand::Run { id, script, export } => {
            let text = if script == Path::new("-") {
                std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?
            } else {
                std::fs::read_to_string(&script)
                    .map_err(|e| format!("{}: {e}", script.display()))?
            };
            let steps: Vec<Value> = serde_json::from_str(&text)
                .map_err(|e| format!("the script is not a JSON array: {e}"))?;
            session_of_steps(session, &id, &steps, export.as_deref()).await
        }
        EditCommand::Revert { id } => {
            session_of_steps(session, &id, &[json!("revert")], None).await
        }
        EditCommand::Samples => {
            print_samples();
            Ok(true)
        }
        EditCommand::Bench { size, calls, hz } => {
            bench(core, session, &size, calls.max(1), hz.max(1))
                .await
                .map(|()| true)
        }
    };
    if events {
        let quiet = Duration::from_millis(300);
        while let Ok(Ok(event)) = tokio::time::timeout(quiet, bus.recv()).await {
            let envelope = Envelope::Event { event };
            eprintln!("{}", String::from_utf8_lossy(&envelope.to_bytes()));
        }
    }
    outcome
}

// ----------------------------------------------------------------- samples

/// One shape of every kind, with the model's default style.
fn sample_shapes() -> Vec<Shape> {
    let p = Point::new;
    vec![
        Shape::Arrow(Arrow::new(p(40.0, 40.0), p(200.0, 120.0))),
        Shape::Line(Line::new(p(40.0, 160.0), p(200.0, 160.0))),
        Shape::Rectangle(Rectangle::new(Rect::new(240.0, 40.0, 160.0, 100.0))),
        Shape::Ellipse(Ellipse::new(Rect::new(240.0, 160.0, 160.0, 100.0))),
        Shape::Freehand(Freehand::new(vec![
            p(40.0, 220.0),
            p(60.0, 200.0),
            p(90.0, 230.0),
            p(120.0, 205.0),
        ])),
        Shape::Text(Text::new(p(440.0, 60.0), "Look here")),
        Shape::Callout(Callout::new(
            Rect::new(440.0, 120.0, 180.0, 70.0),
            p(420.0, 230.0),
            "This is the\nimportant part",
        )),
        Shape::Step(Step::new(p(480.0, 260.0))),
        Shape::Highlight(Highlight::new(Rect::new(40.0, 280.0, 200.0, 24.0))),
        Shape::Spotlight(Spotlight::new(Rect::new(260.0, 280.0, 160.0, 90.0))),
        Shape::Blur(Blur::new(Rect::new(40.0, 330.0, 160.0, 40.0))),
        Shape::Pixelate(Pixelate::new(Rect::new(440.0, 310.0, 160.0, 60.0))),
    ]
}

/// One command of every kind.
fn sample_commands() -> Vec<Command> {
    let mut filled = Rectangle::new(Rect::new(10.0, 10.0, 80.0, 50.0));
    filled.fill = Some(Color::YELLOW.with_alpha(128));
    filled.corner_radius = 8.0;
    vec![
        Command::Add {
            shape: Shape::Arrow(Arrow::new(Point::new(0.0, 0.0), Point::new(9.0, 9.0))),
            index: None,
        },
        Command::Add {
            shape: Shape::Step(Step::new(Point::new(40.0, 40.0))),
            index: Some(0),
        },
        Command::Update {
            id: ObjectId(3),
            shape: Shape::Rectangle(filled),
        },
        Command::Move {
            id: ObjectId(3),
            dx: 4.0,
            dy: -2.0,
        },
        Command::Remove { id: ObjectId(3) },
        Command::Reorder {
            id: ObjectId(3),
            index: 0,
        },
        Command::SetCrop {
            crop: Some(Rect::new(0.0, 0.0, 100.0, 50.0)),
        },
        Command::SetCrop { crop: None },
        Command::Clear,
    ]
}

/// `showoff edit samples`: what the model writes, one JSON value per line.
pub fn print_samples() {
    println!("# Commands (the `command` of edit.apply)");
    for command in sample_commands() {
        println!("{}", serde_json::to_string(&command).unwrap_or_default());
    }
    println!("# Object kinds, as the `shape` of an add or update command");
    for shape in sample_shapes() {
        println!("{}", serde_json::to_string(&shape).unwrap_or_default());
    }
    println!("# The same objects inside a document (`id` beside `kind`), with a crop");
    let mut document = showoff_annot::Document::new(640, 400, 2.0);
    for shape in sample_shapes() {
        // The samples are valid shapes; a refusal would show as a missing
        // object in the output.
        let _ = document.apply(&Command::Add { shape, index: None });
    }
    let _ = document.apply(&Command::SetCrop {
        crop: Some(Rect::new(20.0, 20.0, 600.0, 360.0)),
    });
    println!("{}", document.to_json());
}

// ------------------------------------------------------------------- bench

/// A picture with detail in it (so blur and pixelate have work to do):
/// a gradient with darker bands like lines of text.
fn bench_png(width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let band = (y / 9).is_multiple_of(3) && !(x / 5 + y / 27).is_multiple_of(7);
            let (r, g, b) = if band {
                (40, 44, 52)
            } else {
                (
                    200 + (x * 40 / width.max(1)) as u8,
                    210 + (y * 30 / height.max(1)) as u8,
                    225,
                )
            };
            data.extend_from_slice(&[r, g, b, 255]);
        }
    }
    let image = showoff_dest::Image::new(
        width,
        height,
        showoff_dest::PixelFormat::Rgba8,
        showoff_dest::AlphaMode::Opaque,
        data,
    )
    .map_err(|e| e.to_string())?;
    showoff_dest::encode(image.as_ref(), showoff_dest::Format::Png, 0).map_err(|e| e.to_string())
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[((sorted.len() - 1) as f64 * q).round() as usize]
}

fn spread(label: &str, mut samples: Vec<f64>) {
    samples.sort_by(f64::total_cmp);
    println!(
        "    {label:<22} median {:>6.2}  p95 {:>6.2}  max {:>6.2} ms  (n {})",
        percentile(&samples, 0.5),
        percentile(&samples, 0.95),
        percentile(&samples, 1.0),
        samples.len()
    );
}

/// What every drag of a bench run shares.
struct Rig<'a> {
    core: &'a Arc<Core>,
    session: &'a Session,
    edit: u64,
    calls: u32,
    hz: u32,
    presents: &'a Arc<AtomicU64>,
}

/// Send `calls` moves of object `id`, `hz` a second, none waiting for the
/// one before; report call to present, call to reply and how many frames
/// were drawn.
async fn drag(rig: &Rig<'_>, name: &str, id: u64) -> Result<(), String> {
    let Rig {
        core,
        session,
        edit,
        calls,
        hz,
        presents,
    } = *rig;
    static GESTURE: AtomicU64 = AtomicU64::new(1);
    let gesture = GESTURE.fetch_add(1, Ordering::Relaxed);
    core.take_edit_latency();
    let before = presents.load(Ordering::SeqCst);
    let started = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_secs_f64(1.0 / f64::from(hz)));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);
    let mut pending = Vec::with_capacity(calls as usize);
    for n in 0..calls {
        tick.tick().await;
        // Back and forth, so the object stays in the picture.
        let dx = if (n / 60).is_multiple_of(2) {
            3.0
        } else {
            -3.0
        };
        let payload = json!({
            "session": edit,
            "gesture": gesture,
            "command": {"kind": "move", "id": id, "dx": dx, "dy": dx / 3.0},
        });
        let session = session.clone();
        pending.push(tokio::spawn(async move {
            let sent = Instant::now();
            let reply = quiet(&session, Op::EditApply, payload).await;
            reply.map(|_| sent.elapsed().as_secs_f64() * 1000.0)
        }));
    }
    let mut to_reply = Vec::with_capacity(pending.len());
    for call in pending {
        to_reply.push(call.await.map_err(|e| e.to_string())??);
    }
    let elapsed = started.elapsed().as_secs_f64();
    quiet(session, Op::EditEndGesture, json!({"session": edit})).await?;
    let latency = core.take_edit_latency();
    // The settle frame of `end_gesture` is not one of the drag's.
    let frames = presents.load(Ordering::SeqCst) - before - 1;
    println!(
        "  {name}: {calls} calls in {elapsed:.2} s ({:.0}/s), {frames} frames presented",
        f64::from(calls) / elapsed
    );
    spread("call -> presented", latency.apply_to_present_ms);
    spread("call -> reply (JSON)", to_reply);
    spread("preview update", latency.frame_ms);
    Ok(())
}

/// `showoff edit bench`.
async fn bench(
    core: &Arc<Core>,
    session: &Session,
    size: &str,
    calls: u32,
    hz: u32,
) -> Result<(), String> {
    if !core.paths().rooted {
        return Err("bench needs a data root: pass --data-dir or set SHOWOFF_DATA_DIR".into());
    }
    let (width, height) = size
        .split_once('x')
        .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        .filter(|(w, h)| *w >= 400 && *h >= 300)
        .ok_or("--size is WIDTHxHEIGHT, at least 400x300")?;
    let presents = Arc::new(AtomicU64::new(0));
    let counter = presents.clone();
    core.set_surface_presenter(Some(Arc::new(move |_texture, surface| {
        if !surface.is_null() {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    })));
    let item = core
        .import_still(bench_png(width, height)?, 1.0)
        .await
        .map_err(|e| e.to_string())?;
    let id = item.id.clone();
    let result = bench_session(core, session, &id, (width, height), calls, hz, &presents).await;
    core.set_surface_presenter(None);
    quiet(session, Op::LibraryDelete, json!({"id": id})).await?;
    result
}

async fn bench_session(
    core: &Arc<Core>,
    session: &Session,
    id: &str,
    (width, height): (u32, u32),
    calls: u32,
    hz: u32,
    presents: &Arc<AtomicU64>,
) -> Result<(), String> {
    let (w, h) = (f64::from(width), f64::from(height));
    println!("{width}x{height}, {calls} calls per drag at {hz} Hz; times in ms");

    let started = Instant::now();
    let opened = quiet(session, Op::EditOpen, json!({"id": id})).await?;
    let edit = opened["session"].as_u64().ok_or("no session")?;
    let open_ms = started.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    quiet(
        session,
        Op::EditAttachTexture,
        json!({"session": edit, "texture": 1}),
    )
    .await?;
    println!(
        "  edit.open {open_ms:.1} ms; edit.attach_texture to first frame presented {:.1} ms \
         (first preview in this process)",
        started.elapsed().as_secs_f64() * 1000.0
    );

    let rig = Rig {
        core,
        session,
        edit,
        calls,
        hz,
        presents,
    };
    let add = |shape: Value| {
        let session = session.clone();
        async move {
            let state = quiet(
                &session,
                Op::EditApply,
                json!({"session": edit, "command": {"kind": "add", "shape": shape}}),
            )
            .await?;
            state["touched"].as_u64().ok_or("no id".to_owned())
        }
    };
    // Ten small objects.
    let mut small = 0;
    for n in 0..10u32 {
        let x = 60.0 + f64::from(n % 5) * (w / 6.0);
        let y = 60.0 + f64::from(n / 5) * (h / 3.0);
        let shape = match n % 3 {
            0 => {
                json!({"kind": "arrow", "from": {"x": x, "y": y}, "to": {"x": x + 120.0, "y": y + 70.0}})
            }
            1 => json!({"kind": "rectangle", "rect": {"x": x, "y": y, "w": 140.0, "h": 90.0}}),
            _ => json!({"kind": "text", "origin": {"x": x, "y": y}, "text": "Look here"}),
        };
        small = add(shape).await?;
    }
    let arrow = add(
        json!({"kind": "arrow", "from": {"x": 80.0, "y": 80.0}, "to": {"x": 240.0, "y": 170.0}}),
    )
    .await?;
    drag(&rig, "10 objects, dragging a small arrow", arrow).await?;
    let _ = small;

    let blur =
        add(json!({"kind": "blur", "rect": {"x": w * 0.4, "y": h * 0.4, "w": 320.0, "h": 120.0}}))
            .await?;
    drag(&rig, "+ a blur, dragging the arrow", arrow).await?;
    drag(&rig, "dragging the blur", blur).await?;

    let long = add(json!({"kind": "arrow", "from": {"x": 20.0, "y": 20.0}, "to": {"x": w - 220.0, "y": h - 160.0}})).await?;
    drag(&rig, "dragging a corner-to-corner arrow", long).await?;

    for n in 0..40u32 {
        let x = 30.0 + f64::from(n % 10) * (w / 11.0);
        let y = 30.0 + f64::from(n / 10) * (h / 5.0);
        add(json!({"kind": "ellipse", "rect": {"x": x, "y": y, "w": 80.0, "h": 50.0}})).await?;
    }
    drag(&rig, "52 objects, dragging the small arrow", arrow).await?;

    // Everything at once: the queue must not grow into a backlog of frames.
    core.take_edit_latency();
    let before = presents.load(Ordering::SeqCst);
    let flood = 1000u32;
    let started = Instant::now();
    let pending: Vec<_> = (0..flood)
        .map(|n| {
            let session = session.clone();
            let dx = if n.is_multiple_of(2) { 2.0 } else { -2.0 };
            tokio::spawn(async move {
                quiet(
                    &session,
                    Op::EditApply,
                    json!({"session": edit, "gesture": 9999,
                           "command": {"kind": "move", "id": long, "dx": dx, "dy": 0.0}}),
                )
                .await
            })
        })
        .collect();
    for call in pending {
        call.await.map_err(|e| e.to_string())??;
    }
    let elapsed = started.elapsed().as_secs_f64() * 1000.0;
    let frames = presents.load(Ordering::SeqCst) - before;
    let latency = core.take_edit_latency();
    println!(
        "  {flood} calls sent at once (corner-to-corner arrow): all answered in {elapsed:.1} ms, {frames} frames presented"
    );
    spread("call -> presented", latency.apply_to_present_ms);
    quiet(session, Op::EditEndGesture, json!({"session": edit})).await?;

    let started = Instant::now();
    quiet(session, Op::EditClose, json!({"session": edit})).await?;
    println!(
        "  edit.close (render, PNG, thumbnail; {} objects): {:.1} ms",
        52,
        started.elapsed().as_secs_f64() * 1000.0
    );
    let started = Instant::now();
    let out = core.data_dir().join("bench-export.png");
    quiet(session, Op::ExportRun, export_payload(id, &out)?).await?;
    println!(
        "  export.run to a PNG file (edited, session closed): {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    let _ = std::fs::remove_file(out);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use showoff_types::{EditApplyRequest, EditHitTestRequest, EditSessionRef, ExportRequest};

    #[test]
    fn script_steps_become_the_ops_a_front_end_sends() {
        let command = json!({"kind": "move", "id": 3, "dx": 4, "dy": -2});
        let (op, payload) = script_step(7, "01J", &command).unwrap();
        assert_eq!(op, Op::EditApply);
        assert_eq!(payload, json!({"session": 7, "command": command}));
        serde_json::from_value::<EditApplyRequest>(payload).unwrap();

        let (op, payload) =
            script_step(7, "01J", &json!({"apply": command, "gesture": 2})).unwrap();
        assert_eq!(op, Op::EditApply);
        assert_eq!(
            payload,
            json!({"session": 7, "command": command, "gesture": 2})
        );
        serde_json::from_value::<EditApplyRequest>(payload).unwrap();

        for (name, op) in [
            ("end_gesture", Op::EditEndGesture),
            ("undo", Op::EditUndo),
            ("redo", Op::EditRedo),
            ("revert", Op::EditRevert),
        ] {
            let (got, payload) = script_step(7, "01J", &json!(name)).unwrap();
            assert_eq!(got, op);
            assert_eq!(payload, json!({"session": 7}));
            serde_json::from_value::<EditSessionRef>(payload).unwrap();
        }

        let (op, payload) = script_step(
            7,
            "01J",
            &json!({"hit_test": {"point": {"x": 1, "y": 2}, "tolerance": 4}}),
        )
        .unwrap();
        assert_eq!(op, Op::EditHitTest);
        serde_json::from_value::<EditHitTestRequest>(payload).unwrap();

        let (op, payload) = script_step(7, "01J", &json!({"export": "/tmp/o.png"})).unwrap();
        assert_eq!(op, Op::ExportRun);
        assert_eq!(
            payload,
            json!({"id": "01J", "destination": "file", "path": "/tmp/o.png"})
        );
        serde_json::from_value::<ExportRequest>(payload).unwrap();

        for bad in [
            json!("explode"),
            json!(3),
            json!({"nope": 1}),
            json!({"hit_test": 1}),
        ] {
            assert!(script_step(7, "01J", &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_samples_cover_every_kind_and_read_back() {
        let kinds: Vec<&str> = sample_shapes().iter().map(Shape::kind).collect();
        assert_eq!(kinds.len(), 12);
        let mut unique = kinds.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 12, "{kinds:?}");
        for command in sample_commands() {
            let text = serde_json::to_string(&command).unwrap();
            assert_eq!(serde_json::from_str::<Command>(&text).unwrap(), command);
        }
    }
}
