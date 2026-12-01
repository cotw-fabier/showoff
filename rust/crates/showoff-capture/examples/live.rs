//! Exercises and measures `window_at`, `WindowWatch` and `LiveStream` on
//! test-pattern windows of a child process (`live_pattern.swift`, compiled
//! with `swiftc` into a temp dir on first use).
//!
//! ```text
//! cargo build --release -p showoff-capture --example live
//! L=~/.cargo-target/release/examples/live
//! $L at          # window_at: front window, overlap, own pid excluded, menu bar, cost
//! $L watch       # WindowWatch: first report, clip, follow latency, minimise, close
//! $L cpu [--windows 4] [--secs 10] [--moving]   # WindowWatch cost (still, or one window moving)
//! $L lens [--secs 3]                  # LiveStream: size, fps, latency, exclusion, move, close
//! ```
//!
//! Nothing is saved. Frames are checked only by size, timestamps and pixels
//! inside this program's own windows. Needs the terminal's Screen Recording
//! grant for `lens` only.

// An example is a test tool: it may stop on the first failure.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    missing_docs,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::error::Error;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use showoff_capture::{
    CaptureBackend, Content, LiveStream, MacBackend, Point, Rect, WindowGeom, WindowWatch,
    host_time_ns, window_at,
};

type Res<T> = Result<T, Box<dyn Error>>;

const BLOCK: f64 = 12.0;
const INSET: f64 = 8.0;
const BITS: u32 = 16;

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let content = rt.block_on(MacBackend::new().content())?;
    match args.first().map(String::as_str) {
        Some("at") => at(&content),
        Some("watch") => watch(&content),
        Some("cpu") => cpu(
            &content,
            arg(&args, "--windows").map_or(4, |s| s.parse().unwrap()),
            arg(&args, "--secs").map_or(10.0, |s| s.parse().unwrap()),
            args.iter().any(|a| a == "--moving"),
        ),
        Some("lens") => lens(
            &content,
            arg(&args, "--secs").map_or(3.0, |s| s.parse().unwrap()),
        ),
        _ => {
            eprintln!("usage: live at | watch | cpu [--windows N] [--secs S] | lens [--secs S]");
            Ok(())
        }
    }
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

fn summary(label: &str, mut v: Vec<f64>) {
    if v.is_empty() {
        println!("{label}: no samples");
        return;
    }
    v.sort_by(f64::total_cmp);
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    println!(
        "{label}: n={} min={:.2} median={:.2} mean={:.2} p95={:.2} max={:.2}",
        v.len(),
        v[0],
        v[v.len() / 2],
        mean,
        v[(v.len() * 95 / 100).min(v.len() - 1)],
        v[v.len() - 1]
    );
}

fn check(ok: bool, what: &str) -> bool {
    println!("{} {what}", if ok { "PASS" } else { "FAIL" });
    ok
}

fn self_cpu_s() -> f64 {
    let u = nix_rusage();
    u.0 + u.1
}

fn nix_rusage() -> (f64, f64) {
    #[repr(C)]
    struct Timeval {
        sec: i64,
        usec: i32,
    }
    #[repr(C)]
    struct Rusage {
        utime: Timeval,
        stime: Timeval,
        rest: [i64; 14],
    }
    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut Rusage) -> i32;
    }
    let mut r: Rusage = unsafe { std::mem::zeroed() };
    // SAFETY: `r` is a valid out pointer of the C struct's layout.
    unsafe { getrusage(0, &raw mut r) };
    (
        r.utime.sec as f64 + f64::from(r.utime.usec) / 1e6,
        r.stime.sec as f64 + f64::from(r.stime.usec) / 1e6,
    )
}

/// CPU seconds of the WindowServer so far (for a before / after delta).
fn windowserver_cpu_s() -> Option<f64> {
    let out = Command::new("ps")
        .args(["-axo", "time=,comm="])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text
        .lines()
        .find(|l| l.trim_end().ends_with("/WindowServer"))?;
    let t = line.split_whitespace().next()?;
    // [[hh:]mm:]ss.ss
    let mut secs = 0.0;
    for part in t.split(':') {
        secs = secs * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(secs)
}

// ---------------------------------------------------------------------------
// The pattern child

struct Pattern {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    pid: i32,
}

struct Win {
    id: u32,
    titlebar: f64,
    /// The frame it really got (top-left global points).
    frame: Rect,
}

fn frame_of(a: &[String], from: usize) -> Res<Rect> {
    Ok(Rect::new(
        a[from].parse()?,
        a[from + 1].parse()?,
        a[from + 2].parse()?,
        a[from + 3].parse()?,
    ))
}

impl Pattern {
    fn spawn() -> Res<Self> {
        let bin = compile()?;
        let mut child = Command::new(&bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let pid = child.id().cast_signed();
        let mut p = Self {
            child,
            stdin,
            lines: rx,
            pid,
        };
        p.expect("READY")?;
        Ok(p)
    }

    fn expect(&mut self, prefix: &str) -> Res<Vec<String>> {
        loop {
            let line = self.lines.recv_timeout(Duration::from_secs(5))?;
            if line.starts_with(prefix) {
                return Ok(line.split(' ').map(str::to_owned).collect());
            }
        }
    }

    /// Sends a command and returns the host time the child stamped on its
    /// answer (after the change was made).
    fn cmd(&mut self, line: &str) -> Res<Vec<String>> {
        writeln!(self.stdin, "{line}")?;
        self.stdin.flush()?;
        let want = match line.split(' ').next().unwrap() {
            "open" => "WIN",
            "move" => "MOVED",
            "front" => "FRONT",
            "float" => "FLOAT",
            "mini" => "MINI",
            "demini" => "DEMINI",
            "close" => "CLOSED",
            other => return Err(format!("unknown command {other}").into()),
        };
        self.expect(want)
    }

    fn open(&mut self, k: u32, r: Rect) -> Res<Win> {
        let a = self.cmd(&format!("open {k} {} {} {} {}", r.x, r.y, r.w, r.h))?;
        // Floating (layer 3): above every normal window, so the checks do
        // not depend on the user raising their own windows meanwhile.
        self.cmd(&format!("float {k}"))?;
        std::thread::sleep(Duration::from_millis(100));
        Ok(Win {
            id: a[2].parse()?,
            titlebar: a[3].parse()?,
            frame: frame_of(&a, 5)?,
        })
    }

    /// Moves a window; returns the host time after the move and the frame
    /// it got.
    fn move_to(&mut self, k: u32, x: f64, y: f64) -> Res<(u64, Rect)> {
        let a = self.cmd(&format!("move {k} {x} {y}"))?;
        Ok((a[2].parse()?, frame_of(&a, 3)?))
    }
}

impl Drop for Pattern {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.stdin.flush();
        std::thread::sleep(Duration::from_millis(100));
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn compile() -> Res<PathBuf> {
    let dir = std::env::temp_dir().join("showoff-live-pattern");
    std::fs::create_dir_all(&dir)?;
    let src = dir.join("live_pattern.swift");
    let bin = dir.join("live_pattern");
    let code = include_str!("live_pattern.swift");
    let fresh = std::fs::read_to_string(&src).is_ok_and(|s| s == code) && bin.exists();
    if !fresh {
        std::fs::write(&src, code)?;
        let st = Command::new("swiftc")
            .args(["-O", "-o"])
            .arg(&bin)
            .arg(&src)
            .status()?;
        if !st.success() {
            return Err("swiftc failed".into());
        }
    }
    Ok(bin)
}

fn main_display(c: &Content) -> &showoff_capture::Display {
    c.displays.iter().find(|d| d.main).unwrap()
}

// ---------------------------------------------------------------------------
// at

fn at(content: &Content) -> Res<()> {
    let d = main_display(content).frame;
    let mut p = Pattern::spawn()?;
    let r1 = Rect::new(d.x + 100.0, d.y + 150.0, 500.0, 360.0);
    let r2 = Rect::new(d.x + 400.0, d.y + 300.0, 500.0, 360.0);
    let w1 = p.open(1, r1)?;
    let w2 = p.open(2, r2)?;
    let (r1, r2) = (w1.frame, w2.frame);
    println!("windows: 1 = {} at {r1:?}, 2 = {} at {r2:?}", w1.id, w2.id);
    let alone = Point::new(r1.x + 20.0, r1.y + 50.0);
    let both = r1.intersect(&r2).ok_or("the windows do not overlap")?;
    let both = Point::new(both.x + both.w / 2.0, both.y + both.h / 2.0);
    let me = std::process::id().cast_signed();
    let mut ok = true;
    let only1 = window_at(alone, me);
    println!("only 1: {only1:?}");
    ok &= check(
        only1.as_ref().map(|w| w.id) == Some(w1.id),
        "point over window 1 alone",
    );
    ok &= check(
        only1
            .as_ref()
            .is_some_and(|w| w.frame == r1 && w.pid == p.pid && w.layer == 3),
        "its frame, pid and layer",
    );
    let over = window_at(both, me).map(|w| w.id);
    ok &= check(over == Some(w2.id), "overlap gives the front window (2)");
    let excl = window_at(both, p.pid).map(|w| w.id);
    println!("overlap with the pattern's pid excluded: {excl:?}");
    ok &= check(
        excl != Some(w1.id) && excl != Some(w2.id),
        "excluded pid is looked through",
    );
    let _ = p.cmd("front 1")?;
    std::thread::sleep(Duration::from_millis(100));
    let over = window_at(both, me).map(|w| w.id);
    ok &= check(over == Some(w1.id), "after raising 1 the overlap gives 1");
    let menu = window_at(Point::new(d.x + d.w / 2.0, d.y + 5.0), me);
    println!("top centre of the main display (menu bar): {menu:?}");
    ok &= check(menu.is_none(), "menu bar belongs to the display");

    let mut t = Vec::new();
    for i in 0..1000 {
        let s = Instant::now();
        let _ = window_at(
            Point::new(d.x + 100.0 + f64::from(i % 700), d.y + 300.0),
            me,
        );
        t.push(s.elapsed().as_secs_f64() * 1e3);
    }
    summary("window_at ms", t);
    println!("{}", if ok { "ALL PASS at" } else { "SOME FAILED at" });
    Ok(())
}

// ---------------------------------------------------------------------------
// watch

type Log = Arc<Mutex<Vec<(u64, Vec<WindowGeom>)>>>;

fn start_watch(ids: &[u32]) -> (WindowWatch, Log) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let l = Arc::clone(&log);
    let w = WindowWatch::start(ids, move |g| l.lock().unwrap().push((host_time_ns(), g)));
    (w, log)
}

/// Waits until a report after `since` satisfies `pred`; returns its time.
fn wait_for(
    log: &Log,
    since: u64,
    ms_max: u64,
    pred: impl Fn(&[WindowGeom]) -> bool,
) -> Option<u64> {
    let end = Instant::now() + Duration::from_millis(ms_max);
    while Instant::now() < end {
        if let Some((t, _)) = log
            .lock()
            .unwrap()
            .iter()
            .find(|(t, g)| *t >= since && pred(g))
        {
            return Some(*t);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    None
}

fn geom(g: &[WindowGeom], id: u32) -> Option<&WindowGeom> {
    g.iter().find(|x| x.id == id)
}

fn area(rs: &[Rect]) -> f64 {
    rs.iter().map(|r| r.w * r.h).sum()
}

fn watch(content: &Content) -> Res<()> {
    let d = main_display(content).frame;
    let mut p = Pattern::spawn()?;
    let r1 = Rect::new(d.x + 100.0, d.y + 150.0, 500.0, 360.0);
    let r2 = Rect::new(d.x + 400.0, d.y + 300.0, 500.0, 360.0);
    let w1 = p.open(1, r1)?;
    let w2 = p.open(2, r2)?;
    let (r1, r2) = (w1.frame, w2.frame);
    println!(
        "windows: 1 = {} at {r1:?}, 2 = {} at {r2:?} (2 in front, overlapping 1)",
        w1.id, w2.id
    );
    let mut ok = true;

    let t0 = host_time_ns();
    let (watch, log) = start_watch(&[w1.id, w2.id]);
    let first = wait_for(&log, t0, 500, |g| g.len() == 2);
    ok &= check(first.is_some(), "first report has both windows");
    if let Some(t) = first {
        println!("first report {:.2} ms after start", ms(t - t0));
    }
    let g = log.lock().unwrap()[0].1.clone();
    let g1 = geom(&g, w1.id).unwrap();
    println!("window 1: {g1:?}");
    let covered = r1.intersection_area(&r2);
    let expect = r1.w * r1.h - covered;
    ok &= check(
        g1.frame == r1 && g1.on_screen && !g1.gone,
        "window 1 frame and on screen",
    );
    ok &= check(
        (area(&g1.clip) - expect).abs() < 1.0,
        &format!(
            "window 1 clip = frame minus window 2 ({:.0} of {:.0} pt²)",
            area(&g1.clip),
            r1.w * r1.h
        ),
    );
    let g2 = geom(&g, w2.id).unwrap();
    ok &= check(
        g2.clip.len() == 1 && (area(&g2.clip) - r2.w * r2.h).abs() < 1.0,
        "window 2 (front) clip is its whole frame",
    );

    // Our own windows covering the whole display (as the live overlay
    // panels do: clear, click-through), at the screen-saver level and at the
    // normal level: they must not count in any clip.
    let covers = [
        own_window::cover(d.x, d.y, d.w, d.h, 1000),
        own_window::cover(d.x, d.y, d.w, d.h, 0),
    ];
    own_window::pump(0.3);
    let me = std::process::id().cast_signed();
    let tc = host_time_ns();
    own_window::pump(0.3);
    let g = log.lock().unwrap().last().map(|(_, g)| g.clone()).unwrap();
    let late = log.lock().unwrap().iter().filter(|(t, _)| *t >= tc).count();
    ok &= check(
        covers.iter().all(Option::is_some),
        "own covering windows shown",
    );
    ok &= check(
        geom(&g, w2.id).is_some_and(|x| x.clip == vec![r2]),
        "with our own full-display windows in front, window 2 clip is still its whole frame",
    );
    ok &= check(
        geom(&g, w1.id).is_some_and(|x| (area(&x.clip) - expect).abs() < 1.0),
        "and window 1 still loses only window 2's part",
    );
    ok &= check(late == 0, "our own windows appearing cause no report");
    let at = window_at(Point::new(r2.x + 30.0, r2.y + 60.0), me).map(|w| w.id);
    ok &= check(
        at == Some(w2.id),
        "window_at looks through our own covering windows",
    );
    drop(covers);
    own_window::pump(0.2);

    // Still: no more reports.
    let n = log.lock().unwrap().len();
    std::thread::sleep(Duration::from_millis(500));
    let still = log.lock().unwrap().len() - n;
    ok &= check(
        still == 0,
        &format!("no report while nothing moves ({still} in 0.5 s)"),
    );

    // Move 2 off window 1: 1's clip is its whole frame again.
    let (tm, _) = p.move_to(2, r1.x + r1.w + 100.0, r1.y + r1.h + 100.0)?;
    let t = wait_for(&log, tm, 500, |g| {
        geom(g, w1.id).is_some_and(|x| (area(&x.clip) - r1.w * r1.h).abs() < 1.0)
    });
    ok &= check(t.is_some(), "window 2 moved away: window 1 fully visible");

    // Follow latency: move window 1 thirty times.
    let mut lat = Vec::new();
    for i in 0..30 {
        let (x, y) = (r1.x + f64::from(i * 7), r1.y + f64::from(i * 3));
        let (tm, got) = p.move_to(1, x, y)?;
        let (x, y) = (got.x, got.y);
        let t = wait_for(&log, tm.saturating_sub(20_000_000), 300, |g| {
            geom(g, w1.id)
                .is_some_and(|w| (w.frame.x - x).abs() < 0.5 && (w.frame.y - y).abs() < 0.5)
        });
        match t {
            Some(t) => lat.push(ms(t.saturating_sub(tm))),
            None => println!("move {i}: no report"),
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    ok &= check(lat.len() == 30, "every move reported");
    summary(
        "move (child's setFrameTopLeftPoint returned) -> report, ms",
        lat,
    );

    // Minimise and back.
    let tm = p.cmd("mini 1")?[2].parse::<u64>()?;
    let t = wait_for(&log, tm, 3000, |g| {
        geom(g, w1.id).is_some_and(|w| !w.on_screen && w.clip.is_empty() && !w.gone)
    });
    ok &= check(t.is_some(), "minimised: on_screen false, clip empty");
    if let Some(t) = t {
        println!("  {:.0} ms after miniaturize (the animation)", ms(t - tm));
    }
    let tm = p.cmd("demini 1")?[2].parse::<u64>()?;
    let t = wait_for(&log, tm, 3000, |g| {
        geom(g, w1.id).is_some_and(|w| w.on_screen && !w.clip.is_empty())
    });
    ok &= check(t.is_some(), "restored: on screen again");

    // Close 2: gone, once, then dropped.
    let tm = p.cmd("close 2")?[2].parse::<u64>()?;
    let t = wait_for(&log, tm, 1000, |g| geom(g, w2.id).is_some_and(|w| w.gone));
    ok &= check(t.is_some(), "closed: gone");
    if let Some(t) = t {
        println!("  {:.1} ms after close", ms(t.saturating_sub(tm)));
    }
    std::thread::sleep(Duration::from_millis(200));
    let gone_reports = log
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, g)| geom(g, w2.id).is_some_and(|w| w.gone))
        .count();
    ok &= check(gone_reports == 1, "gone reported once");
    ok &= check(watch.ids() == vec![w1.id], "gone id dropped from the watch");

    // No ids: nothing runs.
    watch.set_ids(&[]);
    std::thread::sleep(Duration::from_millis(100));
    let c0 = self_cpu_s();
    let n = log.lock().unwrap().len();
    std::thread::sleep(Duration::from_secs(2));
    let idle = (self_cpu_s() - c0) / 2.0 * 100.0;
    ok &= check(log.lock().unwrap().len() == n, "no ids: no reports");
    println!("process CPU with no ids: {idle:.3} % of a core");
    watch.stop();
    println!(
        "{}",
        if ok {
            "ALL PASS watch"
        } else {
            "SOME FAILED watch"
        }
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// cpu

/// Waits `secs`; with `moving`, moves window 0 every 30 ms meanwhile (the
/// watcher then stays at its active rate).
fn run_for(p: &mut Pattern, d: Rect, secs: f64, moving: bool) -> Res<()> {
    let t0 = Instant::now();
    if moving {
        let mut i = 0u32;
        while t0.elapsed().as_secs_f64() < secs {
            let _ = p.move_to(0, d.x + 80.0 + f64::from(i % 200), d.y + 120.0)?;
            i += 1;
            std::thread::sleep(Duration::from_millis(30));
        }
    } else {
        std::thread::sleep(Duration::from_secs_f64(secs));
    }
    Ok(())
}

fn cpu(content: &Content, n: u32, secs: f64, moving: bool) -> Res<()> {
    let d = main_display(content).frame;
    let mut p = Pattern::spawn()?;
    let mut ids = Vec::new();
    for k in 0..n {
        let r = Rect::new(
            d.x + 80.0 + f64::from(k) * 120.0,
            d.y + 120.0 + f64::from(k) * 60.0,
            420.0,
            300.0,
        );
        ids.push(p.open(k, r)?.id);
    }
    println!("{n} pattern windows, overlapping: {ids:?}");
    std::thread::sleep(Duration::from_millis(500));

    // Baseline: the same windows, nothing watched.
    let (c0, ws0, t0) = (self_cpu_s(), windowserver_cpu_s(), Instant::now());
    run_for(&mut p, d, secs, moving)?;
    let base = (self_cpu_s() - c0) / t0.elapsed().as_secs_f64() * 100.0;
    let ws_base = ws0
        .zip(windowserver_cpu_s())
        .map(|(a, b)| (b - a) / t0.elapsed().as_secs_f64() * 100.0);

    let (watch, log) = start_watch(&ids);
    std::thread::sleep(Duration::from_millis(800));
    let (c0, ws0, t0) = (self_cpu_s(), windowserver_cpu_s(), Instant::now());
    run_for(&mut p, d, secs, moving)?;
    let el = t0.elapsed().as_secs_f64();
    let used = (self_cpu_s() - c0) / el * 100.0;
    let ws = ws0
        .zip(windowserver_cpu_s())
        .map(|(a, b)| (b - a) / el * 100.0);
    let reports = log.lock().unwrap().len();
    watch.stop();
    println!(
        "process CPU, nothing watched{}: {base:.3} % of a core over {secs} s",
        if moving { " (same moves)" } else { "" }
    );
    let what = if moving { "one moving" } else { "all still" };
    println!(
        "process CPU, {n} windows watched ({what}): {used:.3} % of a core over {el:.1} s ({reports} reports)"
    );
    println!(
        "WindowServer CPU: {} unwatched, {} watched (pattern windows redraw at 120 Hz in both)",
        ws_base.map_or("n/a".into(), |v| format!("{v:.1} %")),
        ws.map_or("n/a".into(), |v| format!("{v:.1} %"))
    );
    check(used - base < 1.0, "WindowWatch under 1 % of a core");
    Ok(())
}

// ---------------------------------------------------------------------------
// lens

struct Seen {
    frames: Vec<(u64, u64, Option<u64>, u32, u32, u32)>, // callback, pts, shown, w, h, display
    codes: Vec<f64>,                                     // callback ms - time code ms
    magenta: u32,
    probed: u32,
}

fn read_code(bytes: &[u8], stride: usize, w: u32, h: u32, x: f64, y: f64) -> Option<u32> {
    let mut v = 0;
    for b in 0..BITS {
        let (px, py) = (
            (x + (f64::from(b) + 0.5) * BLOCK) as u32,
            (y + 0.5 * BLOCK) as u32,
        );
        if px >= w || py >= h {
            return None;
        }
        let i = py as usize * stride + px as usize * 4;
        let luma = (u32::from(bytes[i]) + u32::from(bytes[i + 1]) + u32::from(bytes[i + 2])) / 3;
        if luma > 128 {
            v |= 1 << b;
        }
    }
    Some(v)
}

fn lens(content: &Content, secs: f64) -> Res<()> {
    let main = main_display(content);
    let d = main.frame;
    let mut p = Pattern::spawn()?;
    let r1 = Rect::new(d.x + 200.0, d.y + 200.0, 520.0, 360.0);
    let w1 = p.open(1, r1)?;
    let r1 = w1.frame;
    // Our own window over the pattern's lower half: must not be in frames.
    let own_rect = Rect::new(r1.x + 100.0, r1.y + r1.h - 150.0, 200.0, 100.0);
    let own = own_window::show(own_rect.x, own_rect.y, own_rect.w, own_rect.h);
    let mut ok = true;
    let me = std::process::id().cast_signed();
    if let Some(o) = &own {
        let hit = window_at(Point::new(own_rect.x + 50.0, own_rect.y + 30.0), me).map(|w| w.id);
        ok &= check(hit == Some(w1.id), "window_at looks through our own window");
        println!("own window {} at ({}, {})", o.window_id, o.x, o.y);
    }

    // Where the time code is, in frame pixels of the main display.
    let scale = main.scale;
    let code_at = (
        (r1.x - d.x + INSET) * scale,
        (r1.y - d.y + w1.titlebar + INSET) * scale,
    );
    // A pixel inside our own window (display-local).
    let own_px = (
        (own_rect.x + 100.0 - d.x) * scale,
        (own_rect.y + 50.0 - d.y) * scale,
    );

    let seen = Arc::new(Mutex::new(Seen {
        frames: Vec::new(),
        codes: Vec::new(),
        magenta: 0,
        probed: 0,
    }));
    let s = Arc::clone(&seen);
    let main_id = main.id;
    let t_open = Instant::now();
    let stream = LiveStream::open(main.id, true, move |f| {
        let now = host_time_ns();
        let mut s = s.lock().unwrap();
        let n = s.frames.len();
        s.frames.push((
            now,
            f.host_ns,
            f.display_time_ns,
            f.surface.width_px(),
            f.surface.height_px(),
            f.display,
        ));
        if f.display == main_id && n.is_multiple_of(6) {
            let (w, h) = (f.surface.width_px(), f.surface.height_px());
            let r = f.surface.with_bgra(|bytes, stride| {
                let code = read_code(bytes, stride, w, h, code_at.0, code_at.1);
                let i = own_px.1 as usize * stride + own_px.0 as usize * 4;
                // Magenta in BGRA: blue and red high, green low.
                let magenta = bytes[i] > 200 && bytes[i + 1] < 60 && bytes[i + 2] > 200;
                (code, magenta)
            });
            if let Ok((code, magenta)) = r {
                s.probed += 1;
                if magenta {
                    s.magenta += 1;
                }
                if let Some(c) = code {
                    let now_code = (now / 1_000_000) & ((1 << BITS) - 1);
                    let m = 1i64 << BITS;
                    let diff = (now_code as i64 - i64::from(c)).rem_euclid(m);
                    s.codes.push(if diff > m / 2 {
                        (diff - m) as f64
                    } else {
                        diff as f64
                    });
                }
            }
        }
    })?;
    let open_ms = t_open.elapsed().as_secs_f64() * 1e3;
    let (w, h) = stream.size_px();
    println!(
        "open {open_ms:.1} ms; display {} {:?} -> {w}x{h} px (scale {scale})",
        stream.display(),
        stream.frame()
    );
    let native = ((d.w * scale).round() as u32, (d.h * scale).round() as u32);
    ok &= check((w, h) == native, &format!("native size {native:?}"));
    own_window::pump(secs);
    let stats = stream.stats();
    println!("stats: {stats:?}");
    {
        let s = seen.lock().unwrap();
        let frames: Vec<_> = s.frames.iter().filter(|f| f.5 == main.id).collect();
        ok &= check(
            frames.iter().all(|f| (f.3, f.4) == native),
            "every frame at native size",
        );
        let pts: Vec<u64> = frames.iter().map(|f| f.1).collect();
        ok &= check(pts.windows(2).all(|p| p[1] > p[0]), "timestamps increase");
        let span = (pts.last().unwrap() - pts[0]) as f64 / 1e9;
        let fps = (pts.len() - 1) as f64 / span;
        let gaps: Vec<f64> = pts.windows(2).map(|p| ms(p[1] - p[0])).collect();
        println!("frames {} over {span:.2} s by PTS: {fps:.1} fps", pts.len());
        summary("frame interval ms (PTS)", gaps);
        summary(
            "callback - PTS ms",
            frames.iter().map(|f| ms(f.0.saturating_sub(f.1))).collect(),
        );
        summary(
            "callback - display time ms",
            frames
                .iter()
                .filter_map(|f| f.2.map(|s| ms(f.0.saturating_sub(s))))
                .collect(),
        );
        summary(
            "callback - time code drawn ms (end to end)",
            s.codes.clone(),
        );
        ok &= check(
            fps >= 55.0,
            "about 60 fps while the pattern changes every refresh",
        );
        ok &= check(
            s.probed > 0 && s.magenta == 0,
            &format!(
                "own window never in a frame ({} of {} probes)",
                s.magenta, s.probed
            ),
        );
    }

    // Move to the other display, if there is one.
    if let Some(other) = content.displays.iter().find(|x| !x.main) {
        let o = other.frame;
        let _ = p.move_to(1, o.x + 100.0, o.y + 100.0)?;
        let t = Instant::now();
        stream.move_to(other.id)?;
        println!(
            "move_to {} took {:.1} ms -> {:?}",
            other.id,
            t.elapsed().as_secs_f64() * 1e3,
            stream.size_px()
        );
        let n0 = seen.lock().unwrap().frames.len();
        own_window::pump(1.0);
        let s = seen.lock().unwrap();
        let after: Vec<_> = s.frames[n0..].iter().filter(|f| f.5 == other.id).collect();
        let native = (
            (o.w * other.scale).round() as u32,
            (o.h * other.scale).round() as u32,
        );
        println!("{} frames of display {} in 1 s", after.len(), other.id);
        ok &= check(
            !after.is_empty() && after.iter().all(|f| (f.3, f.4) == native),
            &format!("frames of the new display at its native size {native:?}"),
        );
    }

    let t = Instant::now();
    stream.close();
    let close_ms = t.elapsed().as_secs_f64() * 1e3;
    let n = seen.lock().unwrap().frames.len();
    own_window::pump(0.5);
    let late = seen.lock().unwrap().frames.len() - n;
    println!("close {close_ms:.1} ms");
    ok &= check(late == 0, "no frame after close");
    drop(own);
    println!(
        "{}",
        if ok {
            "ALL PASS lens"
        } else {
            "SOME FAILED lens"
        }
    );
    Ok(())
}

/// A magenta window owned by this process, to prove our windows are excluded.
mod own_window {
    use std::ffi::c_void;

    use objc2::encode::{Encode, Encoding};
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    // SAFETY: the layout and encoding are those of CGRect {CGPoint, CGSize}
    // on 64-bit: four doubles.
    unsafe impl Encode for NSRect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[
                Encoding::Struct("CGPoint", &[Encoding::Double, Encoding::Double]),
                Encoding::Struct("CGSize", &[Encoding::Double, Encoding::Double]),
            ],
        );
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after: u8) -> i32;
    }

    pub struct Shown {
        window: Retained<AnyObject>,
        pub window_id: u32,
        pub x: f64,
        pub y: f64,
    }

    impl Drop for Shown {
        fn drop(&mut self) {
            // SAFETY: `close` takes no arguments; main thread (see `show`).
            unsafe {
                let _: () = msg_send![&*self.window, close];
            }
        }
    }

    /// Runs the main run loop for `secs`.
    pub fn pump(secs: f64) {
        // SAFETY: the mode constant is exported by CoreFoundation.
        unsafe {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, secs, 0);
        }
    }

    /// Shows a magenta borderless floating window at global top-left
    /// `(x, y)` (main display origin). Main thread only.
    pub fn show(x: f64, y: f64, w: f64, h: f64) -> Option<Shown> {
        show_with(x, y, w, h, 3, false)
    }

    /// A clear (fully see-through content, window alpha 1) borderless
    /// click-through window covering `(x, y, w, h)` at `level`, like the
    /// live overlay panels. Main thread only.
    pub fn cover(x: f64, y: f64, w: f64, h: f64, level: isize) -> Option<Shown> {
        show_with(x, y, w, h, level, true)
    }

    fn show_with(x: f64, y: f64, w: f64, h: f64, level: isize, clear: bool) -> Option<Shown> {
        // SAFETY: main thread, as AppKit requires. Each selector exists with
        // the argument and return types used (see capture.rs's twin).
        unsafe {
            let app: Option<Retained<AnyObject>> =
                msg_send![class!(NSApplication), sharedApplication];
            let app = app?;
            let _: bool = msg_send![&*app, setActivationPolicy: 1isize];
            let screens: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), screens];
            let primary: Option<Retained<AnyObject>> = msg_send![&*screens?, objectAtIndex: 0usize];
            let screen_frame: NSRect = msg_send![&*primary?, frame];
            let rect = NSRect {
                x,
                y: screen_frame.h - y - h,
                w,
                h,
            };
            let alloc: Allocated<AnyObject> = msg_send![class!(NSWindow), alloc];
            let window: Option<Retained<AnyObject>> = msg_send![
                alloc,
                initWithContentRect: rect,
                styleMask: 0usize,
                backing: 2usize,
                defer: false
            ];
            let window = window?;
            let color: Option<Retained<AnyObject>> = if clear {
                msg_send![class!(NSColor), clearColor]
            } else {
                msg_send![class!(NSColor), magentaColor]
            };
            let _: () = msg_send![&*window, setBackgroundColor: &*color?];
            if clear {
                let _: () = msg_send![&*window, setOpaque: false];
            }
            let _: () = msg_send![&*window, setReleasedWhenClosed: false];
            let _: () = msg_send![&*window, setIgnoresMouseEvents: true];
            let _: () = msg_send![&*window, setLevel: level];
            let _: () = msg_send![&*window, orderFrontRegardless];
            let _: () = msg_send![&*window, display];
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.4, 0);
            let number: isize = msg_send![&*window, windowNumber];
            Some(Shown {
                window,
                window_id: u32::try_from(number).ok()?,
                x,
                y,
            })
        }
    }
}
