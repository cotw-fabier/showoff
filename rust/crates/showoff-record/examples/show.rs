//! Exercises `MultiRecorder` (several live sources at once) from a terminal.
//!
//! ```text
//! cargo build --release -p showoff-record --example show
//! S=~/.cargo-target/release/examples/show
//! $S bench --sources 4 [--kind window|region] [--secs 6] [--fps 60] [--size 1920x1080]
//!          [--uhd]          # add one display source scaled to 3840x2160 (the "4K display")
//!          [--h264] [--no-record]   # --no-record: the windows alone, for a CPU baseline
//! $S sync  [--secs 5]       # one pattern window, 3 sources over it: same picture at the same show time?
//! $S pause                  # pause 1 s mid-show: every file shorter by it, still in sync
//! $S fail                   # one window closes mid-show: that source ends, the other goes on
//! $S input                  # one input track per source with its own capture_frame
//! $S probe                  # exits 0 once the displays are awake
//! $S sessions [--max 12]    # how many 1080p HEVC writers (encoder sessions) can be created at once
//! $S pattern --rect X,Y,W,H --secs S [--close-at S]   # the child: a window of our own drawing
//! ```
//!
//! Everything recorded is a window of this example's own child process
//! drawing a test pattern (moving blocks plus a time code), or a region or
//! display while that window covers it. Files go to a temp directory, are
//! checked by code only (sizes, counts, timestamps, the time code) and are
//! deleted. No microphone is recorded; no key is recorded or posted.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use showoff_capture::{Rect, StreamFilter, Target};
use showoff_record::{
    AudioOptions, Codec, EndReason, InputOptions, MicChoice, MultiRecorder, ShowEvents,
    ShowFinished, ShowOptions, SourceOptions, host_time_ns,
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Time code: this many bits of host milliseconds, one block each.
const BITS: u32 = 20;
/// Block size in points.
const BLOCK: f64 = 20.0;
/// The time code repeats on this grid (points), so a region aligned to it
/// has a code at its top-left.
const CELL: (f64, f64) = (480.0, 270.0);
/// Code offset inside a cell.
const INSET: f64 = 8.0;

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map_or("bench", String::as_str);
    let rest = args.get(1..).unwrap_or(&[]);
    match cmd {
        "pattern" => pattern::child(rest),
        "bench" => bench(rest),
        "sync" => sync(rest),
        "pause" => pause(),
        "fail" => fail(),
        "input" => input(),
        "sessions" => sessions(rest),
        "probe" => {
            // Exit status 0 once a stream filter can be built (displays awake).
            filter(Target::Display {
                display: main_display()?.id,
            })?;
            println!("awake");
            Ok(())
        }
        other => Err(format!("unknown command {other}").into()),
    }
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn runtime() -> Res<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?)
}

fn temp_dir(tag: &str) -> Res<PathBuf> {
    let dir = std::env::temp_dir().join(format!("showoff-show-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// A pattern window in a child process.
struct PatternWindow {
    child: Child,
    id: u32,
}

impl Drop for PatternWindow {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn spawn_pattern(rect: Rect, secs: f64, close_at: Option<f64>) -> Res<PatternWindow> {
    let mut args = vec![
        "pattern".to_string(),
        "--rect".into(),
        format!("{},{},{},{}", rect.x, rect.y, rect.w, rect.h),
        "--secs".into(),
        secs.to_string(),
    ];
    if let Some(c) = close_at {
        args.push("--close-at".into());
        args.push(c.to_string());
    }
    let mut child = Command::new(std::env::current_exe()?)
        .args(&args)
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line)?;
    let id = line
        .trim()
        .strip_prefix("WINDOW ")
        .ok_or("pattern child gave no window")?
        .parse()?;
    Ok(PatternWindow { child, id })
}

fn main_display() -> Res<showoff_capture::Display> {
    let rt = runtime()?;
    let content = rt.block_on(showoff_capture::content())?;
    Ok(content
        .displays
        .into_iter()
        .find(|d| d.main)
        .ok_or("no main display")?)
}

fn filter(t: Target) -> Res<StreamFilter> {
    let rt = runtime()?;
    // A fresh content list, so a window shown a moment ago is in it.
    let _ = rt.block_on(showoff_capture::content())?;
    Ok(rt.block_on(showoff_capture::stream_filter(&t))?)
}

#[derive(Default)]
struct Seen {
    started: Mutex<Vec<(usize, u64)>>,
    ended: Mutex<Vec<(usize, EndReason, u64)>>,
    frames: Mutex<Vec<(usize, u64, showoff_record::CaptureFrame)>>,
    levels: AtomicU64,
}

#[derive(Clone)]
struct Ev(Arc<Seen>);

impl ShowEvents for Ev {
    fn source_started(&self, source: usize, host_ns: u64) {
        self.0.started.lock().push((source, host_ns));
    }
    fn capture_frame(&self, source: usize, host_ns: u64, frame: showoff_record::CaptureFrame) {
        self.0.frames.lock().push((source, host_ns, frame));
    }
    fn levels(&self, _mic: Option<f32>, _sys: Option<f32>) {
        self.0.levels.fetch_add(1, Ordering::Relaxed);
    }
    fn source_ended(&self, source: usize, reason: EndReason) {
        self.0.ended.lock().push((source, reason, host_time_ns()));
    }
}

/// CPU seconds (user + system) of this process.
fn self_cpu_s() -> f64 {
    // SAFETY: getrusage fills the struct it is given.
    let ru = unsafe {
        let mut ru: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut ru);
        ru
    };
    let tv = |t: libc::timeval| t.tv_sec as f64 + f64::from(t.tv_usec) / 1e6;
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

/// CPU seconds so far of the system processes that do capture and encode
/// work for a recording, by name.
fn system_cpu_s() -> Vec<(String, f64)> {
    let names = ["WindowServer", "replayd", "VTEncoderXPCService"];
    let Ok(out) = Command::new("ps")
        .args(["-A", "-o", "time=,comm="])
        .output()
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    names
        .iter()
        .map(|n| {
            let total: f64 = text
                .lines()
                .filter(|l| l.trim_end().ends_with(n))
                .filter_map(|l| l.split_whitespace().next())
                .map(parse_ps_time)
                .sum();
            ((*n).to_string(), total)
        })
        .collect()
}

/// `[[dd-]hh:]mm:ss.cc` to seconds.
fn parse_ps_time(t: &str) -> f64 {
    let (days, rest) = match t.split_once('-') {
        Some((d, r)) => (d.parse::<f64>().unwrap_or(0.0), r),
        None => (0.0, t),
    };
    let parts: Vec<f64> = rest.split(':').map(|p| p.parse().unwrap_or(0.0)).collect();
    let secs = parts.iter().fold(0.0, |acc, p| acc * 60.0 + p);
    days * 86_400.0 + secs
}

fn parse_size(s: &str) -> Res<(f64, f64)> {
    let (w, h) = s.split_once('x').ok_or("size WxH")?;
    Ok((w.parse()?, h.parse()?))
}

struct Run {
    finished: ShowFinished,
    wall_s: f64,
    cpu_self_s: f64,
    cpu_sys: Vec<(String, f64)>,
    statuses: Vec<showoff_record::ShowStatus>,
}

#[allow(clippy::too_many_arguments)]
fn record(
    filters: Vec<StreamFilter>,
    dir: &std::path::Path,
    secs: f64,
    fps: u32,
    codec: Codec,
    input: bool,
    pause: Option<(f64, f64)>,
    seen: &Arc<Seen>,
) -> Res<Run> {
    let sources = filters
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            let d = dir.join(format!("sources/{i}"));
            std::fs::create_dir_all(&d)?;
            Ok(SourceOptions {
                filter: f,
                path: d.join("recording.mp4"),
                input_path: Some(d.join("input.soit")),
            })
        })
        .collect::<Res<Vec<_>>>()?;
    let n = sources.len();
    let t = Instant::now();
    let prepared = MultiRecorder::prepare(ShowOptions {
        sources,
        audio: AudioOptions {
            system_audio: true,
            mic: MicChoice::Off,
        },
        codec,
        fps,
        countdown: Duration::from_millis(500),
        input: input.then_some(InputOptions {
            clicks: false,
            keys: false,
        }),
    })?;
    let prep_ms = t.elapsed().as_secs_f64() * 1e3;
    let cpu0 = self_cpu_s();
    let sys0 = system_cpu_s();
    let t = Instant::now();
    let rec = prepared
        .start(Ev(Arc::clone(seen)))
        .map_err(|e| format!("{e}"))?;
    let start_ms = t.elapsed().as_secs_f64() * 1e3;
    println!(
        "  {n} source(s): prepare {prep_ms:.1} ms, start (all streams, parallel) {start_ms:.1} ms"
    );
    let t0 = Instant::now();
    let mut statuses = Vec::new();
    let mut paused = false;
    let mut resumed = false;
    // Countdown 0.5 s, then `secs` of show.
    while t0.elapsed().as_secs_f64() < secs + 0.5 {
        std::thread::sleep(Duration::from_millis(250));
        let el = t0.elapsed().as_secs_f64() - 0.5;
        if let Some((at, len)) = pause {
            if !paused && el >= at {
                let h = rec.pause_at(host_time_ns())?;
                println!(
                    "  paused at host {h} (show {:.3} s)",
                    rec.show_time_us(h) as f64 / 1e6
                );
                paused = true;
            } else if paused && !resumed && el >= at + len {
                let h = rec.resume_at(host_time_ns())?;
                println!("  resumed (show {:.3} s)", rec.show_time_us(h) as f64 / 1e6);
                resumed = true;
            }
        }
        statuses.push(rec.status());
    }
    let wall_s = t0.elapsed().as_secs_f64() - 0.5;
    let cpu_self_s = self_cpu_s() - cpu0;
    let sys1 = system_cpu_s();
    let cpu_sys = sys1
        .iter()
        .zip(&sys0)
        .map(|((n, b), (_, a))| (n.clone(), b - a))
        .collect();
    let t = Instant::now();
    let finished = rec.stop()?;
    println!(
        "  stop (all sources, parallel) {:.1} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    Ok(Run {
        finished,
        wall_s,
        cpu_self_s,
        cpu_sys,
        statuses,
    })
}

fn report(run: &Run, fps: u32) -> bool {
    let mut ok = true;
    println!(
        "  show {:.3} s (wall {:.2} s), offsets {:?}",
        run.finished.duration.as_secs_f64(),
        run.wall_s,
        run.finished
            .sources
            .iter()
            .map(|s| s.offset_us)
            .collect::<Vec<_>>()
    );
    // The middle status calls: steady delivered fps per source.
    let mid: Vec<_> = run
        .statuses
        .iter()
        .skip(4)
        .take(run.statuses.len().saturating_sub(6))
        .collect();
    for s in &run.finished.sources {
        let fps_seen: Vec<f32> = mid
            .iter()
            .filter_map(|st| st.sources.get(s.index).map(|x| x.fps))
            .filter(|f| *f > 0.0)
            .collect();
        let mean = if fps_seen.is_empty() {
            0.0
        } else {
            fps_seen.iter().sum::<f32>() / fps_seen.len() as f32
        };
        let min = fps_seen.iter().copied().fold(f32::INFINITY, f32::min);
        match &s.result {
            Ok(f) => {
                let late_pct = f.late as f64 * 100.0 / f.frames.max(1) as f64;
                println!(
                    "  source {}: {}x{} frames={} dropped={} late={} ({late_pct:.2} %) delivered fps mean {mean:.1} min {:.1} of {fps}; {:.2} s, {:.1} Mbit/s, ended={:?}",
                    s.index,
                    f.width_px,
                    f.height_px,
                    f.frames,
                    f.dropped,
                    f.late,
                    if min.is_finite() { min } else { 0.0 },
                    f.duration.as_secs_f64(),
                    f.bytes as f64 * 8.0 / f.duration.as_secs_f64().max(0.001) / 1e6,
                    s.ended
                );
                if f.dropped > 0 {
                    ok = false;
                }
            }
            Err(e) => {
                println!("  source {}: FAILED {e}", s.index);
                ok = false;
            }
        }
    }
    println!(
        "  cpu: recorder process {:.1} % of a core; {}",
        run.cpu_self_s * 100.0 / run.wall_s,
        run.cpu_sys
            .iter()
            .map(|(n, s)| format!("{n} {:.1} %", s * 100.0 / run.wall_s))
            .collect::<Vec<_>>()
            .join(", ")
    );
    ok
}

fn cleanup(dir: &std::path::Path) {
    let _ = std::fs::remove_dir_all(dir);
}

/// N sources at 1080p (windows or regions of our pattern), optionally plus a
/// display source scaled to 3840x2160.
fn bench(args: &[String]) -> Res<()> {
    let n: usize = arg(args, "--sources").unwrap_or("4").parse()?;
    let secs: f64 = arg(args, "--secs").unwrap_or("6").parse()?;
    let fps: u32 = arg(args, "--fps").unwrap_or("60").parse()?;
    let (w, h) = parse_size(arg(args, "--size").unwrap_or("1920x1080"))?;
    let kind = arg(args, "--kind").unwrap_or("window");
    let uhd = flag(args, "--uhd");
    let codec = if flag(args, "--h264") {
        Codec::H264
    } else {
        Codec::Hevc
    };
    let main = main_display()?;
    println!(
        "bench: {n} x {kind} {w}x{h} pt @{fps} fps{} on display {} ({}x{} pt @{}x), {codec:?}",
        if uhd {
            " + one display at 3840x2160"
        } else {
            ""
        },
        main.id,
        main.frame.w,
        main.frame.h,
        main.scale
    );
    let life = secs + 8.0;
    let mut windows = Vec::new();
    let mut filters = Vec::new();
    match kind {
        "region" => {
            // One pattern window over the whole main display; regions of it.
            let win = spawn_pattern(Rect::new(0.0, 0.0, main.frame.w, main.frame.h), life, None)?;
            for i in 0..n {
                let k = i as f64;
                let x = ((k * CELL.0) % (main.frame.w - w).max(1.0)).floor();
                let y = ((k * CELL.1) % (main.frame.h - h).max(1.0)).floor();
                filters.push(filter(Target::Region {
                    display: main.id,
                    rect: Rect::new(x, y, w.min(main.frame.w), h.min(main.frame.h)),
                })?);
            }
            windows.push(win);
        }
        _ => {
            // One pattern window per source, cascaded (they overlap; a
            // window source records its own window whatever covers it).
            for i in 0..n {
                let k = i as f64;
                let r = Rect::new(20.0 + k * 60.0, 40.0 + k * 40.0, w, h);
                let win = spawn_pattern(r, life, None)?;
                filters.push(filter(Target::Window { window: win.id })?);
                windows.push(win);
            }
        }
    }
    if uhd {
        if kind != "region" {
            windows.push(spawn_pattern(
                Rect::new(0.0, 0.0, main.frame.w, main.frame.h),
                life,
                None,
            )?);
        }
        let mut f = filter(Target::Display { display: main.id })?;
        f.width_px = 3840;
        f.height_px = 2160;
        filters.push(f);
    }
    std::thread::sleep(Duration::from_millis(500));
    if flag(args, "--no-record") {
        // The same windows, nothing recorded: what the pattern alone costs.
        drop(filters);
        let sys0 = system_cpu_s();
        std::thread::sleep(Duration::from_secs_f64(secs));
        let sys1 = system_cpu_s();
        println!(
            "  baseline, nothing recorded: {}",
            sys1.iter()
                .zip(&sys0)
                .map(|((n, b), (_, a))| format!("{n} {:.1} %", (b - a) * 100.0 / secs))
                .collect::<Vec<_>>()
                .join(", ")
        );
        drop(windows);
        return Ok(());
    }
    let dir = temp_dir("bench")?;
    let seen = Arc::new(Seen::default());
    let run = record(filters, &dir, secs, fps, codec, false, None, &seen);
    drop(windows);
    let run = match run {
        Ok(r) => r,
        Err(e) => {
            cleanup(&dir);
            return Err(e);
        }
    };
    let ok = report(&run, fps);
    cleanup(&dir);
    println!("{} bench", if ok { "PASS" } else { "FAIL (drops)" });
    Ok(())
}

/// Reads the time code (host ms mod 2^BITS) at pixel `(x, y)` (top-left of
/// the code) of an RGBA frame at `scale` pixels per point.
fn read_code(p: &showoff_record::Rgba, x: f64, y: f64, scale: f64) -> Option<u32> {
    let mut v = 0u32;
    for bit in 0..BITS {
        let cx = ((x + (f64::from(bit) + 0.5) * BLOCK) * scale) as u32;
        let cy = ((y + 0.5 * BLOCK) * scale) as u32;
        if cx >= p.width || cy >= p.height {
            return None;
        }
        let i = ((cy * p.width + cx) * 4) as usize;
        let luma = (u32::from(p.data[i]) + u32::from(p.data[i + 1]) + u32::from(p.data[i + 2])) / 3;
        if luma > 128 {
            v |= 1 << bit;
        }
    }
    Some(v)
}

/// Difference of two time codes in ms, wrapping.
fn code_diff(a: u32, b: u32) -> i64 {
    let m = 1i64 << BITS;
    let d = (i64::from(a) - i64::from(b)).rem_euclid(m);
    if d > m / 2 { d - m } else { d }
}

/// Decodes each source at the same show times and compares time codes.
/// `code_at[i]` is where (points, in source i's frame) a code's top-left is.
fn compare(
    fin: &ShowFinished,
    code_at: &[(f64, f64)],
    show_times: &[f64],
) -> Res<(i64, Vec<String>)> {
    let mut worst = 0i64;
    let mut lines = Vec::new();
    for &t in show_times {
        let mut codes = Vec::new();
        for (s, at) in fin.sources.iter().zip(code_at) {
            let Ok(f) = &s.result else {
                codes.push(None);
                continue;
            };
            let off = s.offset_us.unwrap_or(0) as f64 / 1e6;
            let local = t - off;
            if local < 0.0 || local > f.duration.as_secs_f64() {
                codes.push(None);
                continue;
            }
            let p = showoff_record::poster(&f.path, Duration::from_secs_f64(local))?;
            let scale = f64::from(p.width) / f64::from(f.width_px);
            codes.push(read_code(&p, at.0, at.1, scale));
        }
        let base = codes.first().copied().flatten();
        let diffs: Vec<Option<i64>> = codes
            .iter()
            .map(|c| match (base, c) {
                (Some(b), Some(c)) => Some(code_diff(*c, b)),
                _ => None,
            })
            .collect();
        for d in diffs.iter().flatten() {
            worst = worst.max(d.abs());
        }
        lines.push(format!(
            "show {t:.2} s: codes {codes:?} diff vs source 0 (ms) {diffs:?}"
        ));
    }
    Ok((worst, lines))
}

/// One pattern window; source 0 the window, sources 1 and 2 regions over it
/// aligned to the code grid. The same picture should be at the same show
/// time in all three files, within a frame.
fn sync_run(secs: f64, pause: Option<(f64, f64)>) -> Res<(bool, ShowFinished)> {
    let main = main_display()?;
    let r = Rect::new(100.0, 100.0, 1440.0, 810.0);
    let win = spawn_pattern(r, secs + 8.0, None)?;
    let filters = vec![
        filter(Target::Window { window: win.id })?,
        filter(Target::Region {
            display: main.id,
            rect: Rect::new(r.x + CELL.0, r.y, 960.0, 540.0),
        })?,
        filter(Target::Region {
            display: main.id,
            rect: Rect::new(r.x, r.y + CELL.1, 960.0, 540.0),
        })?,
    ];
    std::thread::sleep(Duration::from_millis(300));
    let dir = temp_dir("sync")?;
    let seen = Arc::new(Seen::default());
    let run = record(filters, &dir, secs, 60, Codec::Hevc, false, pause, &seen);
    drop(win);
    let run = match run {
        Ok(r) => r,
        Err(e) => {
            cleanup(&dir);
            return Err(e);
        }
    };
    let ok = report(&run, 60);
    let code_at = [(INSET, INSET), (INSET, INSET), (INSET, INSET)];
    let times: Vec<f64> = (0..8)
        .map(|k| 0.4 + f64::from(k) * (run.finished.duration.as_secs_f64() - 0.8) / 7.0)
        .collect();
    let (worst, lines) = compare(&run.finished, &code_at, &times)?;
    for l in &lines {
        println!("  {l}");
    }
    println!(
        "  worst difference between sources at one show time: {worst} ms (a frame is 16.7 ms)"
    );
    let fin = run.finished.clone();
    cleanup(&dir);
    // Each stream samples the screen on its own: the frame on show at one
    // time can differ by a capture interval either way.
    Ok((ok && worst <= 34, fin))
}

fn sync(args: &[String]) -> Res<()> {
    let secs: f64 = arg(args, "--secs").unwrap_or("5").parse()?;
    let (ok, _) = sync_run(secs, None)?;
    println!("{} sync", if ok { "PASS" } else { "FAIL" });
    Ok(())
}

fn pause() -> Res<()> {
    let (ok, fin) = sync_run(4.0, Some((1.5, 1.0)))?;
    let durations: Vec<f64> = fin
        .sources
        .iter()
        .filter_map(|s| s.result.as_ref().ok())
        .map(|f| f.duration.as_secs_f64())
        .collect();
    let paused: f64 = fin.pauses.iter().map(|(a, b)| (b - a) as f64 / 1e9).sum();
    println!(
        "  pauses {:?} s total {paused:.3} s; show {:.3} s; file durations {durations:?}",
        fin.pauses.len(),
        fin.duration.as_secs_f64()
    );
    // Every file spans the show from its offset (all 0 here) to the end.
    let spans_ok = durations
        .iter()
        .all(|d| (d - fin.duration.as_secs_f64()).abs() < 0.05);
    println!(
        "{} pause",
        if ok && spans_ok && fin.pauses.len() == 1 {
            "PASS"
        } else {
            "FAIL"
        }
    );
    Ok(())
}

fn fail() -> Res<()> {
    let a = spawn_pattern(Rect::new(100.0, 100.0, 640.0, 360.0), 12.0, None)?;
    let b = spawn_pattern(Rect::new(800.0, 100.0, 640.0, 360.0), 12.0, Some(2.5))?;
    let filters = vec![
        filter(Target::Window { window: a.id })?,
        filter(Target::Window { window: b.id })?,
    ];
    let dir = temp_dir("fail")?;
    let seen = Arc::new(Seen::default());
    let run = record(filters, &dir, 5.0, 60, Codec::Hevc, true, None, &seen);
    drop((a, b));
    let run = match run {
        Ok(r) => r,
        Err(e) => {
            cleanup(&dir);
            return Err(e);
        }
    };
    report(&run, 60);
    let ended = seen.ended.lock().clone();
    println!("  ended events: {ended:?}");
    let mut ok = ended.len() == 1 && ended[0].0 == 1 && ended[0].1 == EndReason::WindowClosed;
    for s in &run.finished.sources {
        if let Ok(f) = &s.result {
            let v = showoff_record::verify(&f.path)?;
            println!(
                "  verify source {}: frames={} video_end={:?} audio_ends={:?} error={:?}; input {:?}",
                s.index,
                v.frames,
                v.video_end,
                v.audio_ends,
                v.error,
                s.input.as_ref().map(|i| (i.records, i.bytes))
            );
            ok &= v.error.is_none();
        } else {
            ok = false;
        }
    }
    let d: Vec<f64> = run
        .finished
        .sources
        .iter()
        .filter_map(|s| s.result.as_ref().ok().map(|f| f.duration.as_secs_f64()))
        .collect();
    // Source 1 ended near 2 s of show (2.5 s after the child showed it,
    // minus the countdown); source 0 went on to the end.
    ok &= d.len() == 2 && d[1] < 3.0 && d[0] > 4.8;
    cleanup(&dir);
    println!("{} fail", if ok { "PASS" } else { "FAIL" });
    Ok(())
}

fn input() -> Res<()> {
    let main = main_display()?;
    let r = Rect::new(200.0, 150.0, 960.0, 540.0);
    let win = spawn_pattern(r, 12.0, None)?;
    let filters = vec![
        filter(Target::Window { window: win.id })?,
        filter(Target::Region {
            display: main.id,
            rect: Rect::new(r.x + CELL.0, r.y + CELL.1, 480.0, 270.0),
        })?,
    ];
    let dir = temp_dir("input")?;
    let seen = Arc::new(Seen::default());
    let run = record(
        filters,
        &dir,
        3.0,
        60,
        Codec::Hevc,
        true,
        Some((1.0, 0.5)),
        &seen,
    );
    drop(win);
    let run = match run {
        Ok(r) => r,
        Err(e) => {
            cleanup(&dir);
            return Err(e);
        }
    };
    report(&run, 60);
    let mut ok = true;
    for s in &run.finished.sources {
        let Some(inp) = &s.input else {
            ok = false;
            continue;
        };
        let track = showoff_input::read(&inp.path)?;
        let frames = track.capture_frames();
        let marks: Vec<String> = track
            .records
            .iter()
            .filter_map(|r| match &r.event {
                showoff_input::Event::Mark(m) => Some(format!("{m:?}")),
                _ => None,
            })
            .collect();
        let keys = track
            .records
            .iter()
            .filter(|r| r.event.is_keyboard())
            .count();
        let started = seen
            .started
            .lock()
            .iter()
            .find(|(i, _)| *i == s.index)
            .map(|x| x.1);
        println!(
            "  source {} input: records={} video_start={:?} (event {:?}) capture_frames={:?} marks={marks:?} keys={keys}",
            s.index,
            track.records.len(),
            track.video_start(),
            started,
            frames
                .iter()
                .map(|(_, f)| (f.x, f.y, f.w, f.h, f.scale))
                .collect::<Vec<_>>()
        );
        ok &= track.video_start().is_some()
            && track.video_start() == started
            && !frames.is_empty()
            && marks.len() == 2
            && keys == 0;
        // Its own geometry: the window or the region.
        let want = if s.index == 0 {
            (r.x, r.y)
        } else {
            (r.x + CELL.0 + main.frame.x, r.y + CELL.1 + main.frame.y)
        };
        ok &= frames
            .first()
            .is_some_and(|(_, f)| (f.x - want.0).abs() < 1.0 && (f.y - want.1).abs() < 1.0);
    }
    cleanup(&dir);
    println!("{} input", if ok { "PASS" } else { "FAIL" });
    Ok(())
}

/// Creates 1080p HEVC writers (each an encoder session, `startWriting`
/// done) until one fails or `--max` is reached; no stream is started.
fn sessions(args: &[String]) -> Res<()> {
    let max: usize = arg(args, "--max").unwrap_or("12").parse()?;
    let main = main_display()?;
    let dir = temp_dir("sessions")?;
    let mut sources = Vec::new();
    for i in 0..max {
        let mut f = filter(Target::Display { display: main.id })?;
        f.width_px = 1920;
        f.height_px = 1080;
        sources.push(SourceOptions {
            filter: f,
            path: dir.join(format!("s{i}.mp4")),
            input_path: None,
        });
    }
    // MultiRecorder refuses more than MAX_SOURCES; past that, single
    // recorders show where the encoder itself stops.
    let t = Instant::now();
    let r = MultiRecorder::prepare(ShowOptions {
        sources,
        audio: AudioOptions::default(),
        codec: Codec::Hevc,
        fps: 60,
        countdown: Duration::ZERO,
        input: None,
    });
    println!(
        "MultiRecorder::prepare with {max} sources: {:?} in {:.1} ms",
        r.as_ref().map(|p| p.len()),
        t.elapsed().as_secs_f64() * 1e3
    );
    drop(r);
    let mut held = Vec::new();
    for i in 0..max {
        let mut f = filter(Target::Display { display: main.id })?;
        f.width_px = 1920;
        f.height_px = 1080;
        let t = Instant::now();
        let p = showoff_record::Recorder::prepare(showoff_record::RecordOptions {
            filter: f,
            codec: Codec::Hevc,
            fps: 60,
            system_audio: false,
            mic: MicChoice::Off,
            path: dir.join(format!("r{i}.mp4")),
            countdown: Duration::ZERO,
        });
        match p {
            Ok(p) => {
                println!(
                    "  writer {i}: ok in {:.1} ms",
                    t.elapsed().as_secs_f64() * 1e3
                );
                held.push(p);
            }
            Err(e) => {
                println!("  writer {i}: FAILED {e}");
                break;
            }
        }
    }
    println!("{} writers held at once", held.len());
    drop(held);
    cleanup(&dir);
    Ok(())
}

/// The child: a window of our own drawing moving 8 px blocks (so every
/// frame changes everywhere, like scrolling) and a time code (host ms) in
/// every cell of a 480x270 pt grid.
mod pattern {
    use std::ffi::c_void;
    use std::time::Instant;

    use objc2::encode::{Encode, Encoding};
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    use super::{BITS, BLOCK, CELL, INSET, Res, arg};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    // SAFETY: the layout and encoding are those of CGRect on 64-bit.
    unsafe impl Encode for NSRect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[
                Encoding::Struct("CGPoint", &[Encoding::Double, Encoding::Double]),
                Encoding::Struct("CGSize", &[Encoding::Double, Encoding::Double]),
            ],
        );
    }

    /// A `CGColorRef`, passed to `setBackgroundColor:`.
    #[repr(transparent)]
    #[derive(Clone, Copy)]
    struct CGColor(*mut c_void);

    // SAFETY: a pointer to the opaque CGColor struct, as CALayer declares it.
    unsafe impl Encode for CGColor {
        const ENCODING: Encoding = Encoding::Pointer(&Encoding::Struct("CGColor", &[]));
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after: u8) -> i32;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
        fn CGColorSpaceRelease(cs: *mut c_void);
        fn CGBitmapContextCreate(
            data: *mut c_void,
            width: usize,
            height: usize,
            bits_per_component: usize,
            bytes_per_row: usize,
            space: *mut c_void,
            bitmap_info: u32,
        ) -> *mut c_void;
        fn CGBitmapContextGetData(ctx: *mut c_void) -> *mut c_void;
        fn CGBitmapContextCreateImage(ctx: *mut c_void) -> *mut c_void;
        fn CGContextRelease(ctx: *mut c_void);
        fn CGColorCreateGenericGray(gray: f64, alpha: f64) -> *mut c_void;
    }

    #[link(name = "QuartzCore", kind = "framework")]
    unsafe extern "C" {}

    fn pump(secs: f64) {
        // SAFETY: plain run loop call on the main thread with a CF constant.
        unsafe {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, secs, 0);
        }
    }

    /// A blocky noise image (8 px blocks of random grey), as a CGImage.
    fn noise_image(w: usize, h: usize) -> *mut c_void {
        // SAFETY: a bitmap context we own, filled through its own buffer of
        // `bytes_per_row * h` bytes, then turned into an image; both the
        // colour space and the context are released once.
        unsafe {
            let cs = CGColorSpaceCreateDeviceRGB();
            // kCGImageAlphaNoneSkipLast = 5
            let ctx = CGBitmapContextCreate(std::ptr::null_mut(), w, h, 8, w * 4, cs, 5);
            CGColorSpaceRelease(cs);
            if ctx.is_null() {
                return std::ptr::null_mut();
            }
            let data = CGBitmapContextGetData(ctx).cast::<u8>();
            let buf = std::slice::from_raw_parts_mut(data, w * h * 4);
            let mut seed = 0x9e37_79b9_7f4a_7c15u64;
            let bw = w.div_ceil(8);
            let blocks: Vec<u8> = (0..bw * h.div_ceil(8))
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    (seed >> 56) as u8
                })
                .collect();
            for y in 0..h {
                for x in 0..w {
                    let g = blocks[(y / 8) * bw + x / 8];
                    let i = (y * w + x) * 4;
                    buf[i] = g;
                    buf[i + 1] = g / 2 + 64;
                    buf[i + 2] = 255 - g;
                    buf[i + 3] = 255;
                }
            }
            let img = CGBitmapContextCreateImage(ctx);
            CGContextRelease(ctx);
            img
        }
    }

    pub fn child(args: &[String]) -> Res<()> {
        let rect: Vec<f64> = arg(args, "--rect")
            .ok_or("--rect")?
            .split(',')
            .map(str::parse)
            .collect::<Result<_, _>>()?;
        let [x, y, w, h] = rect[..] else {
            return Err("--rect X,Y,W,H".into());
        };
        let secs: f64 = arg(args, "--secs").unwrap_or("10").parse()?;
        let close_at: Option<f64> = arg(args, "--close-at").map(str::parse).transpose()?;
        // SAFETY: main thread; every selector exists with these argument
        // and return types (NSApplication, NSScreen, NSWindow, NSView,
        // CALayer, CATransaction); CF objects made here are released or
        // handed to a layer that retains them.
        unsafe {
            let app: Option<Retained<AnyObject>> =
                msg_send![class!(NSApplication), sharedApplication];
            let app = app.ok_or("no app")?;
            let _: bool = msg_send![&*app, setActivationPolicy: 1isize];
            let screen: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), mainScreen];
            let sf: NSRect = msg_send![&*screen.ok_or("no screen")?, frame];
            let frame = NSRect {
                x,
                y: sf.h - y - h,
                w,
                h,
            };
            let alloc: Allocated<AnyObject> = msg_send![class!(NSWindow), alloc];
            let window: Option<Retained<AnyObject>> = msg_send![
                alloc,
                initWithContentRect: frame,
                styleMask: 0usize,
                backing: 2usize,
                defer: false
            ];
            let window = window.ok_or("no window")?;
            let _: () = msg_send![&*window, setReleasedWhenClosed: false];
            let _: () = msg_send![&*window, setIgnoresMouseEvents: true];
            // Above normal windows, below the menu bar's own level.
            let _: () = msg_send![&*window, setLevel: 3isize];
            let view: Option<Retained<AnyObject>> = msg_send![&*window, contentView];
            let view = view.ok_or("no view")?;
            let _: () = msg_send![&*view, setWantsLayer: true];
            let root: Option<Retained<AnyObject>> = msg_send![&*view, layer];
            let root = root.ok_or("no layer")?;
            let scale: f64 = msg_send![&*window, backingScaleFactor];
            let _: () = msg_send![&*root, setMasksToBounds: true];

            // The moving blocks: an image 64 pt larger than the window.
            let (iw, ih) = (((w + 64.0) * scale) as usize, ((h + 64.0) * scale) as usize);
            let img = noise_image(iw, ih);
            let alloc: Allocated<AnyObject> = msg_send![class!(CALayer), alloc];
            let noise: Retained<AnyObject> = msg_send![alloc, init];
            let _: () = msg_send![&*noise, setContents: img.cast::<AnyObject>()];
            let _: () = msg_send![&*noise, setContentsScale: scale];
            let _: () =
                msg_send![&*noise, setFrame: NSRect { x: 0.0, y: 0.0, w: w + 64.0, h: h + 64.0 }];
            let _: () = msg_send![&*root, addSublayer: &*noise];

            // Time code blocks, in every cell. Layer coordinates have y up.
            let white = CGColor(CGColorCreateGenericGray(1.0, 1.0));
            let black = CGColor(CGColorCreateGenericGray(0.0, 1.0));
            let mut bits: Vec<(u32, Retained<AnyObject>)> = Vec::new();
            let mut cy = 0.0;
            while cy + INSET + BLOCK <= h {
                let mut cx = 0.0;
                while cx + INSET + BLOCK * f64::from(BITS) <= w {
                    for b in 0..BITS {
                        let alloc: Allocated<AnyObject> = msg_send![class!(CALayer), alloc];
                        let l: Retained<AnyObject> = msg_send![alloc, init];
                        let r = NSRect {
                            x: cx + INSET + f64::from(b) * BLOCK,
                            y: h - (cy + INSET + BLOCK),
                            w: BLOCK,
                            h: BLOCK,
                        };
                        let _: () = msg_send![&*l, setFrame: r];
                        let _: () = msg_send![&*l, setBackgroundColor: black];
                        let _: () = msg_send![&*root, addSublayer: &*l];
                        bits.push((b, l));
                    }
                    cx += CELL.0;
                }
                cy += CELL.1;
            }

            let _: () = msg_send![&*window, orderFrontRegardless];
            let _: () = msg_send![&*window, display];
            pump(0.3);
            let number: isize = msg_send![&*window, windowNumber];
            println!("WINDOW {number}");
            use std::io::Write;
            let _ = std::io::stdout().flush();

            let t0 = Instant::now();
            let mut n = 0u64;
            let mut last_code = u32::MAX;
            let mut shown = true;
            while t0.elapsed().as_secs_f64() < secs {
                if shown && close_at.is_some_and(|c| t0.elapsed().as_secs_f64() >= c) {
                    let _: () = msg_send![&*window, close];
                    shown = false;
                }
                n = n.wrapping_add(1);
                let _: () = msg_send![class!(CATransaction), begin];
                let _: () = msg_send![class!(CATransaction), setDisableActions: true];
                let dx = (n % 64) as f64;
                let dy = ((n / 2) % 64) as f64;
                let _: () = msg_send![&*noise, setFrame: NSRect { x: -dx, y: -dy, w: w + 64.0, h: h + 64.0 }];
                let code =
                    ((showoff_record::host_time_ns() / 1_000_000) & ((1 << BITS) - 1)) as u32;
                if code != last_code {
                    for (b, l) in &bits {
                        let on = code & (1 << b) != 0;
                        let c = if on { white } else { black };
                        let _: () = msg_send![&**l, setBackgroundColor: c];
                    }
                    last_code = code;
                }
                let _: () = msg_send![class!(CATransaction), commit];
                pump(0.002);
            }
            drop(bits);
            let _: () = msg_send![&*window, close];
            pump(0.1);
        }
        Ok(())
    }
}
