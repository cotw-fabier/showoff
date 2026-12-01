//! Records an input track for a few seconds and dumps it; measures the
//! recorder's CPU while the pointer moves. Keys are never recorded here.
//!
//! ```text
//! cargo run --release -p showoff-input --example input_demo -- perm
//! cargo run --release -p showoff-input --example input_demo -- record [--secs 3] [--trace] [--no-tap] [--no-clicks] [--out x.soit]
//! cargo run --release -p showoff-input --example input_demo -- bench [--secs 5]
//! cargo run --release -p showoff-input --example input_demo -- dump x.soit [--pngs dir]
//! ```
//!
//! `--trace` and `bench` move the real pointer in a circle (posted mouse
//! moves, 120 a second) and put it back at the end.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use showoff_input::{
    DumpOptions, InputOptions, InputRecorder, Mark, dump_jsonl, host_ns, permission_status, read,
};

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn cpu_seconds() -> f64 {
    // SAFETY: getrusage fills the struct we pass.
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let t = |tv: libc::timeval| tv.tv_sec as f64 + tv.tv_usec as f64 / 1e6;
    t(ru.ru_utime) + t(ru.ru_stime)
}

/// Moves the pointer in a circle until `stop`, then puts it back.
fn trace_circle(stop: Arc<AtomicBool>) -> std::thread::JoinHandle<u64> {
    std::thread::spawn(move || {
        let (cx, cy) = showoff_input::cursor_position().unwrap_or((400.0, 400.0));
        let mut n = 0u64;
        let start = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let a = start.elapsed().as_secs_f64() * std::f64::consts::TAU / 2.0;
            showoff_input::post_mouse_move(cx + 120.0 * a.cos() - 120.0, cy + 120.0 * a.sin());
            n += 1;
            std::thread::sleep(Duration::from_micros(8_333));
        }
        showoff_input::post_mouse_move(cx, cy);
        n
    })
}

fn out_dir() -> PathBuf {
    let base = std::env::var_os("SHOWOFF_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join(format!("showoff-input-demo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn dump(path: &Path, pngs: Option<PathBuf>, max_lines: usize) {
    let track = read(path).unwrap();
    let mut out = Vec::new();
    dump_jsonl(
        &track,
        &mut out,
        &DumpOptions {
            keycodes: false,
            cursor_png_dir: pngs,
        },
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        print!("{text}");
    } else {
        for line in &lines[..max_lines - 1] {
            println!("{line}");
        }
        println!("... {} lines omitted ...", lines.len() - max_lines);
        println!("{}", lines[lines.len() - 1]);
    }
}

fn record(args: &[String]) {
    let secs: f64 = arg_value(args, "--secs").map_or(3.0, |s| s.parse().unwrap());
    let options = InputOptions {
        clicks: !args.iter().any(|a| a == "--no-clicks"),
        keys: false,
    };
    let (dir, path) = match arg_value(args, "--out") {
        Some(p) => (None, PathBuf::from(p)),
        None => {
            let dir = out_dir();
            let path = dir.join("input.soit");
            (Some(dir), path)
        }
    };
    let recorder = if args.iter().any(|a| a == "--no-tap") {
        InputRecorder::start_without_tap(&path, options).unwrap()
    } else {
        InputRecorder::start(&path, options).unwrap()
    };
    println!(
        "recording {} for {secs} s, tap={}, {options:?}",
        path.display(),
        recorder.has_tap()
    );
    let stop = Arc::new(AtomicBool::new(false));
    let tracer = args
        .iter()
        .any(|a| a == "--trace")
        .then(|| trace_circle(Arc::clone(&stop)));
    recorder.video_start(host_ns());
    std::thread::sleep(Duration::from_secs_f64(secs / 2.0));
    recorder.mark(Mark::Marker(Some("half way".into())));
    std::thread::sleep(Duration::from_secs_f64(secs / 2.0));
    stop.store(true, Ordering::Relaxed);
    if let Some(t) = tracer {
        println!("posted moves: {}", t.join().unwrap());
    }
    let t0 = Instant::now();
    let summary = recorder.stop().unwrap();
    println!("stop took {:.1} ms", t0.elapsed().as_secs_f64() * 1e3);
    println!("{summary:#?}");
    dump(&path, None, 14);
    if let Some(dir) = dir {
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// CPU of the process over `secs` while the pointer moves: once without the
/// recorder (the cost of posting the moves), once with it.
fn bench(args: &[String]) {
    let secs: f64 = arg_value(args, "--secs").map_or(5.0, |s| s.parse().unwrap());
    let dir = out_dir();
    let run = |with_recorder: bool, tap: bool| {
        let path = dir.join("bench.soit");
        let recorder = with_recorder.then(|| {
            let options = InputOptions {
                clicks: true,
                keys: false,
            };
            if tap {
                InputRecorder::start(&path, options).unwrap()
            } else {
                InputRecorder::start_without_tap(&path, options).unwrap()
            }
        });
        let stop = Arc::new(AtomicBool::new(false));
        let cpu0 = cpu_seconds();
        let wall0 = Instant::now();
        let tracer = trace_circle(Arc::clone(&stop));
        std::thread::sleep(Duration::from_secs_f64(secs));
        stop.store(true, Ordering::Relaxed);
        let posted = tracer.join().unwrap();
        let summary = recorder.map(|r| r.stop().unwrap());
        let cpu = cpu_seconds() - cpu0;
        let wall = wall0.elapsed().as_secs_f64();
        (cpu, wall, posted, summary)
    };
    let (cpu_base, wall_base, posted_base, _) = run(false, false);
    println!(
        "baseline (posting moves only): {cpu_base:.3} cpu-s over {wall_base:.2} s = {:.2} % of a core, {posted_base} moves posted",
        100.0 * cpu_base / wall_base
    );
    for tap in [true, false] {
        let (cpu, wall, posted, summary) = run(true, tap);
        let s = summary.unwrap();
        println!(
            "with recorder (tap={}): {cpu:.3} cpu-s over {wall:.2} s = {:.2} % of a core, {posted} moves posted; \
             recorder share = {:.2} % of a core; records={} moves={} cursor_changes={} bytes={} ({:.0} B/s)",
            s.tap,
            100.0 * cpu / wall,
            100.0 * (cpu / wall - cpu_base / wall_base),
            s.records,
            s.moves,
            s.cursor_changes,
            s.bytes,
            s.bytes as f64 / wall,
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("perm") => println!("input monitoring: {}", permission_status().as_str()),
        Some("record") => record(&args),
        Some("bench") => bench(&args),
        Some("dump") => {
            let path = PathBuf::from(args.get(1).expect("dump <file>"));
            dump(
                &path,
                arg_value(&args, "--pngs").map(PathBuf::from),
                usize::MAX,
            );
        }
        _ => eprintln!(
            "usage: input_demo perm | record [--secs N] [--trace] [--no-tap] [--no-clicks] [--out f] | bench [--secs N] | dump <file> [--pngs dir]"
        ),
    }
}
