//! Headless front-end for tests and scripting. Speaks the same ops as the app.
//!
//! Every command sends one op and prints the response envelope as JSON; the
//! exit status is 0 for an `ok` response and 1 for an `err`. Events the op
//! caused are printed to stderr with `--events`.
//!
//! `showoff edit …` drives an edit session, which lives only as long as the
//! process: each of its commands opens the capture, does its work, closes
//! the session (which saves the document and renders the edited image) and
//! prints one envelope per step. See [`edit`].

mod edit;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{Map, Value, json};
use showoff_api::Session;
use showoff_core::{Core, CoreConfig, TakeTimings};
use showoff_types::{ContentReply, Envelope, Op, Settings};

#[derive(Parser)]
#[command(name = "showoff", version, about = "ShowOff core, headless")]
struct Cli {
    /// Keep settings, the index and the library under this directory.
    /// `SHOWOFF_DATA_DIR` in the environment overrides it.
    #[arg(long, global = true, value_name = "DIR")]
    data_dir: Option<PathBuf>,
    /// Print the events the op caused to stderr, one envelope per line.
    /// Waits a moment for late ones (a thumbnail landing).
    #[arg(long, global = true)]
    events: bool,
    /// Print how long the op took to stderr; for `take`, by stage.
    #[arg(long, global = true)]
    time: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Ask the core for its version.
    Ping,
    /// Version, ABI and the directories in use.
    Info,
    /// List the op table.
    Ops,
    /// Send one op by name with a JSON payload and print the reply.
    Call {
        /// Op name, for example `core.ping`.
        op: String,
        /// JSON payload.
        #[arg(default_value = "null")]
        payload: String,
    },
    /// Read or change the settings.
    Settings {
        #[command(subcommand)]
        command: SettingsCommand,
    },
    /// Screen Recording permission.
    Permission {
        #[command(subcommand)]
        command: PermissionCommand,
    },
    /// List displays and capturable windows.
    Content,
    /// Take a screenshot into the library.
    Take {
        #[command(subcommand)]
        target: TakeTarget,
    },
    /// Browse the library.
    Library {
        #[command(subcommand)]
        command: LibraryCommand,
    },
    /// Export a capture to the clipboard or a file.
    Export(ExportArgs),
    /// Time `capture.take` on every display: the whole display and an
    /// 800x600 pt region, copied to the clipboard, from call to reply.
    ///
    /// Needs a data root (`--data-dir` or `SHOWOFF_DATA_DIR`): the captures
    /// go into its library. The clipboard is saved first and restored after.
    Bench {
        /// Captures per target.
        #[arg(long, default_value_t = 15)]
        runs: usize,
        /// Leave the clipboard alone (and so measure without the copy).
        #[arg(long)]
        no_copy: bool,
    },
    /// Add a PNG file to the library as a still, as if just captured.
    /// For scripting and tests where there is no screen to capture.
    Import {
        /// The PNG file.
        file: PathBuf,
        /// Pixels per point to record for it.
        #[arg(long, default_value_t = 1.0)]
        scale: f64,
    },
    /// Edit a capture: annotate, crop, revert. Headless.
    Edit {
        #[command(subcommand)]
        command: edit::EditCommand,
    },
    /// Ask a front-end to do something, for example `overlay.open`.
    Ui {
        /// The action: `overlay.open`, `library.open`, `settings.open`,
        /// `editor.open`.
        action: String,
        /// The action's arguments, a JSON object.
        args: Option<String>,
    },
}

#[derive(Subcommand)]
enum SettingsCommand {
    /// Print the settings.
    Get,
    /// Change settings: `key=value` pairs, or one JSON object.
    ///
    /// A value is read as JSON when it parses (`true`, `80`, `null`) and as
    /// a string otherwise (`still_format=jpeg`).
    Set {
        /// `key=value` …, or `{"key": value, …}`.
        #[arg(required = true)]
        changes: Vec<String>,
    },
}

#[derive(Subcommand)]
enum PermissionCommand {
    /// Read the permission without prompting.
    Status,
    /// Ask macOS for the permission.
    Request,
}

/// Whether to copy and save, overriding the settings.
#[derive(Args, Clone, Copy)]
struct After {
    /// Copy to the clipboard, whatever the settings say.
    #[arg(long, overrides_with = "no_copy")]
    copy: bool,
    /// Do not copy to the clipboard, whatever the settings say.
    #[arg(long)]
    no_copy: bool,
    /// Save as a file, whatever the settings say.
    #[arg(long, overrides_with = "no_save")]
    save: bool,
    /// Do not save as a file, whatever the settings say.
    #[arg(long)]
    no_save: bool,
}

#[derive(Subcommand)]
enum TakeTarget {
    /// A whole display.
    Display {
        /// The display id, from `showoff content`.
        display: u32,
        #[command(flatten)]
        after: After,
    },
    /// Part of a display, in display-local points.
    Region {
        /// The display id.
        display: u32,
        /// Left edge.
        #[arg(allow_negative_numbers = true)]
        x: f64,
        /// Top edge.
        #[arg(allow_negative_numbers = true)]
        y: f64,
        /// Width.
        w: f64,
        /// Height.
        h: f64,
        #[command(flatten)]
        after: After,
    },
    /// One window.
    Window {
        /// The window id, from `showoff content`.
        window: u32,
        #[command(flatten)]
        after: After,
    },
    /// The region captured last time.
    LastRegion {
        #[command(flatten)]
        after: After,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Still,
    Video,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Png,
    Jpeg,
    Webp,
}

#[derive(Clone, Copy, ValueEnum)]
enum Destination {
    Clipboard,
    File,
}

#[derive(Subcommand)]
enum LibraryCommand {
    /// A page of captures, newest first.
    List {
        /// Free-text filter.
        #[arg(long, short)]
        query: Option<String>,
        /// Only stills or only videos.
        #[arg(long, value_enum)]
        kind: Option<Kind>,
        /// Page size.
        #[arg(long, default_value_t = 50)]
        limit: u32,
        /// Items to skip.
        #[arg(long, default_value_t = 0)]
        offset: u32,
    },
    /// One capture.
    Get {
        /// The capture id.
        id: String,
    },
    /// Delete a capture.
    Delete {
        /// The capture id.
        id: String,
    },
    /// Show a capture in Finder.
    Reveal {
        /// The capture id.
        id: String,
    },
}

#[derive(Args)]
struct ExportArgs {
    /// The capture id.
    id: String,
    /// Where to. Defaults to `file` when `--path` is given, else `clipboard`.
    #[arg(long, value_enum)]
    to: Option<Destination>,
    /// The image format; the settings' format when absent.
    #[arg(long, value_enum)]
    format: Option<Format>,
    /// Lossy quality, 1 to 100; the settings' quality when absent.
    #[arg(long)]
    quality: Option<u8>,
    /// The file to write; a generated name in the export directory when
    /// absent.
    #[arg(long)]
    path: Option<String>,
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Still => "still",
        Kind::Video => "video",
    }
}

fn format_name(format: Format) -> &'static str {
    match format {
        Format::Png => "png",
        Format::Jpeg => "jpeg",
        Format::Webp => "webp",
    }
}

/// Insert `value` under `key` unless it is `None`.
fn put(map: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        map.insert(key.to_owned(), value.into());
    }
}

fn take_payload(target: Value, after: After) -> Value {
    let mut payload = Map::new();
    payload.insert("target".to_owned(), target);
    let tri = |yes: bool, no: bool| match (yes, no) {
        (true, _) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
    };
    put(&mut payload, "copy", tri(after.copy, after.no_copy));
    put(&mut payload, "save", tri(after.save, after.no_save));
    Value::Object(payload)
}

/// Turn `settings set` arguments into a patch object.
fn settings_patch(changes: &[String]) -> Result<Value, String> {
    if let [only] = changes
        && only.trim_start().starts_with('{')
    {
        return serde_json::from_str(only).map_err(|e| format!("not a JSON object: {e}"));
    }
    let mut patch = Map::new();
    for change in changes {
        let Some((key, value)) = change.split_once('=') else {
            return Err(format!("expected key=value, got {change:?}"));
        };
        if !Settings::KEYS.contains(&key) {
            return Err(format!(
                "unknown setting {key:?}; the settings are: {}",
                Settings::KEYS.join(", ")
            ));
        }
        let value = serde_json::from_str(value).unwrap_or_else(|_| Value::String(value.to_owned()));
        patch.insert(key.to_owned(), value);
    }
    Ok(Value::Object(patch))
}

/// The op and payload a command stands for.
fn request(command: Command) -> Result<(Op, Value), String> {
    Ok(match command {
        Command::Ops | Command::Bench { .. } | Command::Import { .. } | Command::Edit { .. } => {
            handled_earlier()
        }
        Command::Ping => (Op::CorePing, Value::Null),
        Command::Info => (Op::CoreInfo, Value::Null),
        Command::Call { op, payload } => {
            let found = Op::from_name(&op)
                .ok_or_else(|| format!("unknown op {op:?}; see `showoff ops`"))?;
            let payload = serde_json::from_str(&payload)
                .map_err(|e| format!("the payload is not JSON: {e}"))?;
            (found, payload)
        }
        Command::Settings { command } => match command {
            SettingsCommand::Get => (Op::SettingsGet, Value::Null),
            SettingsCommand::Set { changes } => (Op::SettingsSet, settings_patch(&changes)?),
        },
        Command::Permission { command } => match command {
            PermissionCommand::Status => (Op::PermissionStatus, Value::Null),
            PermissionCommand::Request => {
                (Op::PermissionRequest, json!({"kind": "screen_recording"}))
            }
        },
        Command::Content => (Op::CaptureContent, Value::Null),
        Command::Take { target } => {
            let (target, after) = match target {
                TakeTarget::Display { display, after } => {
                    (json!({"kind": "display", "display": display}), after)
                }
                TakeTarget::Region {
                    display,
                    x,
                    y,
                    w,
                    h,
                    after,
                } => (
                    json!({
                        "kind": "region",
                        "display": display,
                        "rect": {"x": x, "y": y, "w": w, "h": h},
                    }),
                    after,
                ),
                TakeTarget::Window { window, after } => {
                    (json!({"kind": "window", "window": window}), after)
                }
                TakeTarget::LastRegion { after } => (json!({"kind": "last_region"}), after),
            };
            (Op::CaptureTake, take_payload(target, after))
        }
        Command::Library { command } => match command {
            LibraryCommand::List {
                query,
                kind,
                limit,
                offset,
            } => {
                let mut payload = Map::new();
                put(&mut payload, "query", query);
                put(&mut payload, "kind", kind.map(kind_name));
                payload.insert("limit".to_owned(), limit.into());
                payload.insert("offset".to_owned(), offset.into());
                (Op::LibraryList, Value::Object(payload))
            }
            LibraryCommand::Get { id } => (Op::LibraryGet, json!({"id": id})),
            LibraryCommand::Delete { id } => (Op::LibraryDelete, json!({"id": id})),
            LibraryCommand::Reveal { id } => (Op::LibraryReveal, json!({"id": id})),
        },
        Command::Export(args) => {
            let destination = match args.to {
                Some(Destination::Clipboard) => "clipboard",
                Some(Destination::File) => "file",
                None if args.path.is_some() => "file",
                None => "clipboard",
            };
            let mut payload = Map::new();
            payload.insert("id".to_owned(), args.id.into());
            payload.insert("destination".to_owned(), destination.into());
            put(&mut payload, "format", args.format.map(format_name));
            put(&mut payload, "quality", args.quality);
            put(&mut payload, "path", args.path);
            (Op::ExportRun, Value::Object(payload))
        }
        Command::Ui { action, args } => {
            let mut payload = Map::new();
            payload.insert("action".to_owned(), action.into());
            if let Some(args) = args {
                let args: Value =
                    serde_json::from_str(&args).map_err(|e| format!("args are not JSON: {e}"))?;
                payload.insert("args".to_owned(), args);
            }
            (Op::UiRequest, Value::Object(payload))
        }
    })
}

/// `ops`, `bench`, `import` and `edit` are answered before a request is
/// built; this keeps the match total without a panic.
fn handled_earlier() -> (Op, Value) {
    (Op::CorePing, Value::Null)
}

fn print_timings(t: &TakeTimings) {
    eprintln!(
        "capture {:.1} ms, encode {:.1} ms, save {:.1} ms, clipboard {:.1} ms \
         (on the clipboard at {:.1} ms), library {:.1} ms, total {:.1} ms",
        t.capture_ms,
        t.encode_ms,
        t.save_ms,
        t.copy_ms,
        t.to_clipboard_ms,
        t.library_ms,
        t.total_ms
    );
}

/// One op through the dispatcher, as a front-end sends it.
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

fn row(label: &str, mut samples: Vec<f64>) {
    samples.sort_by(f64::total_cmp);
    let at = |q: f64| samples[((samples.len() - 1) as f64 * q).round() as usize];
    println!(
        "  {label:<26} min {:>6.1}  median {:>6.1}  p90 {:>6.1}  max {:>6.1}",
        at(0.0),
        at(0.5),
        at(0.9),
        at(1.0)
    );
}

/// `showoff bench`: see [`Command::Bench`].
async fn bench(core: &Arc<Core>, session: &Session, runs: usize, copy: bool) -> Result<(), String> {
    if !core.paths().rooted {
        return Err("bench needs a data root: pass --data-dir or set SHOWOFF_DATA_DIR".into());
    }
    let runs = runs.max(1);
    let clipboard = showoff_dest::Clipboard::new();
    let before = copy.then(|| clipboard.snapshot());
    let result = bench_targets(core, session, runs, copy).await;
    if let Some(before) = before {
        clipboard
            .restore(&before)
            .map_err(|e| format!("could not restore the clipboard: {e}"))?;
        println!("clipboard restored ({} item(s))", before.len());
    }
    result
}

async fn bench_targets(
    core: &Arc<Core>,
    session: &Session,
    runs: usize,
    copy: bool,
) -> Result<(), String> {
    let take = |target: Value| json!({"target": target, "copy": copy, "save": false});
    let started = Instant::now();
    let content = call(session, Op::CaptureContent, &Value::Null).await?;
    println!(
        "capture.content (first call; also opens the library): {:.1} ms",
        started.elapsed().as_secs_f64() * 1000.0
    );
    let content: ContentReply = serde_json::from_value(content).map_err(|e| e.to_string())?;
    println!("times in ms; {runs} runs per target; copy to clipboard: {copy}");
    for display in &content.displays {
        let whole = json!({"kind": "display", "display": display.id});
        let region = json!({
            "kind": "region",
            "display": display.id,
            "rect": {"x": 100.0, "y": 100.0, "w": 800.0, "h": 600.0},
        });
        for (name, target) in [("display", whole), ("region 800x600 pt", region)] {
            let payload = take(target);
            let mut wall = Vec::new();
            let mut stages: Vec<TakeTimings> = Vec::new();
            let mut size = (0, 0, 0);
            for _ in 0..runs {
                let started = Instant::now();
                let item = call(session, Op::CaptureTake, &payload).await?;
                wall.push(started.elapsed().as_secs_f64() * 1000.0);
                stages.extend(core.last_take_timings());
                if copy && wall.len() == 1 {
                    // Once per target: what is on the clipboard is the
                    // capture's PNG, byte for byte, and nothing else.
                    let media = item["media_path"].as_str().unwrap_or_default();
                    let stored = std::fs::read(media).map_err(|e| format!("{media}: {e}"))?;
                    let clipboard = showoff_dest::Clipboard::new();
                    if clipboard.read("public.png").as_deref() != Some(stored.as_slice()) {
                        return Err("the clipboard does not hold the capture's PNG".into());
                    }
                    let types: Vec<String> =
                        clipboard.types().into_iter().map(|(uti, _)| uti).collect();
                    println!("  clipboard holds the capture's PNG; types: {types:?}");
                }
                size = (
                    item["width_px"].as_u64().unwrap_or(0),
                    item["height_px"].as_u64().unwrap_or(0),
                    item["bytes"].as_u64().unwrap_or(0),
                );
            }
            println!(
                "{name} on display {} ({}, {}x{} pt @{}x): {}x{} px, PNG {} bytes",
                display.id,
                display.name,
                display.frame.w,
                display.frame.h,
                display.scale,
                size.0,
                size.1,
                size.2
            );
            let stage = |f: fn(&TakeTimings) -> f64| stages.iter().map(f).collect::<Vec<f64>>();
            row("capture", stage(|t| t.capture_ms));
            row("encode PNG", stage(|t| t.encode_ms));
            if copy {
                row("clipboard write", stage(|t| t.copy_ms));
                row("call -> on clipboard", stage(|t| t.to_clipboard_ms));
            }
            row("library add", stage(|t| t.library_ms));
            row("call -> reply (in core)", stage(|t| t.total_ms));
            row("call -> reply (dispatch)", wall);
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    if matches!(cli.command, Command::Ops) {
        for op in Op::ALL {
            println!("{:>6}  {}", *op as u32, op.name());
        }
        return ExitCode::SUCCESS;
    }
    if let Command::Edit {
        command: edit::EditCommand::Samples,
    } = cli.command
    {
        // Needs no core: the samples come straight from the model.
        edit::print_samples();
        return ExitCode::SUCCESS;
    }
    let bench_args = match cli.command {
        Command::Bench { runs, no_copy } => Some((runs, !no_copy)),
        _ => None,
    };
    let core = match Core::open(CoreConfig {
        data_dir: cli.data_dir,
        trash: None,
    }) {
        Ok(core) => Arc::new(core),
        Err(err) => {
            eprintln!("showoff: {err}");
            return ExitCode::FAILURE;
        }
    };
    let session = Session::over(core.clone());
    let (own, command) = match cli.command {
        Command::Import { file, scale } => (Some(edit::import(&core, &file, scale).await), None),
        Command::Edit { command } => (
            Some(edit::run(&core, &session, command, cli.events).await),
            None,
        ),
        other => (None, Some(other)),
    };
    if let Some(outcome) = own {
        return match outcome {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(message) => {
                eprintln!("showoff: {message}");
                ExitCode::from(2)
            }
        };
    }
    let Some(command) = command else {
        return ExitCode::FAILURE;
    };
    if let Some((runs, copy)) = bench_args {
        return match bench(&core, &session, runs, copy).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("showoff: {message}");
                ExitCode::FAILURE
            }
        };
    }
    let (op, payload) = match request(command) {
        Ok(request) => request,
        Err(message) => {
            eprintln!("showoff: {message}");
            return ExitCode::from(2);
        }
    };
    let mut events = session.subscribe();
    let started = Instant::now();
    let reply = session
        .call(1, op as u32, payload.to_string().into_bytes())
        .await;
    let elapsed = started.elapsed();
    if cli.events {
        // Late events (a thumbnail landing) get a moment to arrive.
        let quiet = std::time::Duration::from_millis(300);
        while let Ok(Ok(event)) = tokio::time::timeout(quiet, events.recv()).await {
            let envelope = Envelope::Event { event };
            eprintln!("{}", String::from_utf8_lossy(&envelope.to_bytes()));
        }
    }
    if cli.time {
        eprintln!("{}: {:.1} ms", op.name(), elapsed.as_secs_f64() * 1000.0);
        if op == Op::CaptureTake
            && let Some(timings) = core.last_take_timings()
        {
            print_timings(&timings);
        }
        eprintln!(
            "editing engine: {}",
            if core.engine_started() {
                "started"
            } else {
                "never started"
            }
        );
    }
    println!("{}", String::from_utf8_lossy(&reply.to_bytes()));
    match reply {
        Envelope::Response { err: None, .. } => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use showoff_types::{
        ExportRequest, LibraryListRequest, PermissionRequest, TakeRequest, UiRequest,
    };
    use std::path::Path;

    /// The op and payload for a command line.
    fn parse(line: &[&str]) -> (Op, Value) {
        let cli = Cli::try_parse_from(std::iter::once("showoff").chain(line.iter().copied()))
            .unwrap_or_else(|e| panic!("{e}"));
        request(cli.command).unwrap()
    }

    #[test]
    fn the_simple_commands_map_to_their_ops() {
        assert_eq!(parse(&["ping"]), (Op::CorePing, Value::Null));
        assert_eq!(parse(&["info"]), (Op::CoreInfo, Value::Null));
        assert_eq!(parse(&["content"]), (Op::CaptureContent, Value::Null));
        assert_eq!(parse(&["settings", "get"]), (Op::SettingsGet, Value::Null));
        assert_eq!(
            parse(&["permission", "status"]),
            (Op::PermissionStatus, Value::Null)
        );
        let (op, payload) = parse(&["permission", "request"]);
        assert_eq!(op, Op::PermissionRequest);
        serde_json::from_value::<PermissionRequest>(payload).unwrap();
        assert_eq!(
            parse(&["call", "library.get", r#"{"id":"a"}"#]),
            (Op::LibraryGet, json!({"id": "a"}))
        );
    }

    #[test]
    fn settings_set_takes_pairs_or_an_object() {
        assert_eq!(
            parse(&[
                "settings",
                "set",
                "copy_after_capture=false",
                "still_format=jpeg",
                "jpeg_quality=80",
                "retention_days=null",
                "export_dir=/tmp/My Shots",
            ]),
            (
                Op::SettingsSet,
                json!({
                    "copy_after_capture": false,
                    "still_format": "jpeg",
                    "jpeg_quality": 80,
                    "retention_days": null,
                    "export_dir": "/tmp/My Shots",
                })
            )
        );
        assert_eq!(
            parse(&["settings", "set", r#"{"show_thumbnail": false}"#]),
            (Op::SettingsSet, json!({"show_thumbnail": false}))
        );
        assert!(settings_patch(&["nope=1".into()]).is_err());
        assert!(settings_patch(&["show_thumbnail".into()]).is_err());
    }

    #[test]
    fn take_builds_every_target() {
        let cases: [(&[&str], Value); 5] = [
            (
                &["take", "display", "1"],
                json!({"target": {"kind": "display", "display": 1}}),
            ),
            (
                &[
                    "take",
                    "region",
                    "1",
                    "10",
                    "-20.5",
                    "300",
                    "200",
                    "--no-copy",
                ],
                json!({
                    "target": {
                        "kind": "region",
                        "display": 1,
                        "rect": {"x": 10.0, "y": -20.5, "w": 300.0, "h": 200.0},
                    },
                    "copy": false,
                }),
            ),
            (
                &["take", "window", "77", "--save"],
                json!({"target": {"kind": "window", "window": 77}, "save": true}),
            ),
            (
                &["take", "last-region", "--copy", "--no-save"],
                json!({"target": {"kind": "last_region"}, "copy": true, "save": false}),
            ),
            (
                &["take", "last-region"],
                json!({"target": {"kind": "last_region"}}),
            ),
        ];
        for (line, expected) in cases {
            let (op, payload) = parse(line);
            assert_eq!(op, Op::CaptureTake);
            assert_eq!(payload, expected, "{line:?}");
            // And the core's own type reads it.
            serde_json::from_value::<TakeRequest>(payload).unwrap();
        }
    }

    #[test]
    fn library_commands_build_their_payloads() {
        let (op, payload) = parse(&["library", "list"]);
        assert_eq!(op, Op::LibraryList);
        assert_eq!(payload, json!({"limit": 50, "offset": 0}));
        let (_, payload) = parse(&[
            "library", "list", "-q", "safari", "--kind", "still", "--limit", "5", "--offset", "10",
        ]);
        assert_eq!(
            payload,
            json!({"query": "safari", "kind": "still", "limit": 5, "offset": 10})
        );
        serde_json::from_value::<LibraryListRequest>(payload).unwrap();
        assert_eq!(
            parse(&["library", "get", "a"]),
            (Op::LibraryGet, json!({"id": "a"}))
        );
        assert_eq!(
            parse(&["library", "delete", "a"]),
            (Op::LibraryDelete, json!({"id": "a"}))
        );
        assert_eq!(
            parse(&["library", "reveal", "a"]),
            (Op::LibraryReveal, json!({"id": "a"}))
        );
    }

    #[test]
    fn export_picks_the_destination() {
        let (op, payload) = parse(&["export", "a"]);
        assert_eq!(op, Op::ExportRun);
        assert_eq!(payload, json!({"id": "a", "destination": "clipboard"}));
        let (_, payload) = parse(&[
            "export",
            "a",
            "--path",
            "/tmp/a.jpg",
            "--format",
            "jpeg",
            "--quality",
            "80",
        ]);
        assert_eq!(
            payload,
            json!({
                "id": "a",
                "destination": "file",
                "format": "jpeg",
                "quality": 80,
                "path": "/tmp/a.jpg",
            })
        );
        serde_json::from_value::<ExportRequest>(payload).unwrap();
        let (_, payload) = parse(&["export", "a", "--to", "file", "--format", "webp"]);
        assert_eq!(
            payload,
            json!({"id": "a", "destination": "file", "format": "webp"})
        );
    }

    #[test]
    fn ui_passes_the_action_and_args() {
        let (op, payload) = parse(&["ui", "overlay.open", r#"{"mode":"window"}"#]);
        assert_eq!(op, Op::UiRequest);
        assert_eq!(
            payload,
            json!({"action": "overlay.open", "args": {"mode": "window"}})
        );
        serde_json::from_value::<UiRequest>(payload).unwrap();
        assert_eq!(
            parse(&["ui", "library.open"]).1,
            json!({"action": "library.open"})
        );
    }

    #[test]
    fn edit_and_import_parse() {
        let cli = Cli::try_parse_from(["showoff", "import", "/tmp/a.png", "--scale", "2"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Import { ref file, scale } if file == Path::new("/tmp/a.png") && scale == 2.0
        ));
        let cli = Cli::try_parse_from([
            "showoff",
            "edit",
            "run",
            "01J",
            "s.json",
            "--export",
            "/tmp/o.png",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Command::Edit {
                command: edit::EditCommand::Run { ref id, ref export, .. }
            } if id == "01J" && export.as_deref() == Some(Path::new("/tmp/o.png"))
        ));
        for line in [
            &["showoff", "edit", "open", "01J"][..],
            &["showoff", "edit", "apply", "01J", r#"{"kind":"clear"}"#],
            &["showoff", "edit", "revert", "01J"],
            &["showoff", "edit", "samples"],
            &[
                "showoff", "edit", "bench", "--size", "800x600", "--calls", "10",
            ],
        ] {
            assert!(
                Cli::try_parse_from(line.iter().copied()).is_ok(),
                "{line:?}"
            );
        }
        // `apply` needs at least one command.
        assert!(Cli::try_parse_from(["showoff", "edit", "apply", "01J"]).is_err());
    }

    #[test]
    fn data_dir_and_events_are_global_flags() {
        let cli = Cli::try_parse_from([
            "showoff",
            "settings",
            "get",
            "--data-dir",
            "/tmp/x",
            "--events",
        ])
        .unwrap();
        assert_eq!(cli.data_dir, Some(PathBuf::from("/tmp/x")));
        assert!(cli.events);
    }
}
