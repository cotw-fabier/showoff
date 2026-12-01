//! Exercises `showoff-record` from a terminal.
//!
//! ```text
//! cargo run --release -p showoff-record --example record -- run [opts]
//! cargo run --release -p showoff-record --example record -- kill --at 3.1 [--at 5.8 ...] [opts]
//! cargo run --release -p showoff-record --example record -- bench [--runs 10] [--secs 2] [opts]
//! cargo run --release -p showoff-record --example record -- recover FILE
//! cargo run --release -p showoff-record --example record -- poster FILE [--at 1.0] [--max 320] [--png OUT]
//! cargo run --release -p showoff-record --example record -- exclusion     # own windows stay out
//! cargo run --release -p showoff-record --example record -- autostop      # recorded window closes
//! cargo run --release -p showoff-record --example record -- relocate      # move the file after prepare
//! cargo run --release -p showoff-record --example record -- geometry [--offset X,Y]   # capture_frame follows a moving window
//!
//! opts: [--display ID | --region X,Y,W,H (points, on --display or main) | --window ID]
//!       [--secs 5] [--fps 60] [--h264] [--no-system-audio] [--mic default|off|UID]
//!       [--countdown 3] [--pause-at 2 --pause-for 2] [--switch-mic-at S --switch-mic UID]
//!       [--out FILE] [--keep]
//! ```
//!
//! Recordings are private: they go to a temp directory unless `--out` is
//! given, and are deleted at the end unless `--keep` is given.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use showoff_capture::{Rect, Target};
use showoff_record::{
    Codec, EndReason, MicChoice, RecordEvents, RecordOptions, Recorder, host_time_ns,
};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, Clone)]
struct Opts {
    display: Option<u32>,
    region: Option<Rect>,
    window: Option<u32>,
    secs: f64,
    fps: u32,
    codec: Codec,
    system_audio: bool,
    mic: MicChoice,
    countdown: f64,
    pause_at: Option<f64>,
    pause_for: f64,
    switch_at: Option<f64>,
    switch_to: Option<String>,
    out: Option<PathBuf>,
    keep: bool,
    runs: usize,
    at: Vec<f64>,
    max: Option<u32>,
    png: Option<PathBuf>,
    file: Option<PathBuf>,
    animate: bool,
    moves: bool,
    offset: (f64, f64),
}

fn parse(args: &[String]) -> Res<Opts> {
    let mut o = Opts {
        display: None,
        region: None,
        window: None,
        secs: 5.0,
        fps: 60,
        codec: Codec::Hevc,
        system_audio: true,
        mic: MicChoice::Off,
        countdown: 0.0,
        pause_at: None,
        pause_for: 2.0,
        switch_at: None,
        switch_to: None,
        out: None,
        keep: false,
        runs: 10,
        at: Vec::new(),
        max: None,
        png: None,
        file: None,
        animate: false,
        moves: false,
        offset: (0.0, 0.0),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--display" => o.display = Some(val()?.parse()?),
            "--window" => o.window = Some(val()?.parse()?),
            "--region" => {
                let v: Vec<f64> = val()?
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()?;
                if v.len() != 4 {
                    return Err("--region X,Y,W,H".into());
                }
                o.region = Some(Rect::new(v[0], v[1], v[2], v[3]));
            }
            "--secs" => o.secs = val()?.parse()?,
            "--fps" => o.fps = val()?.parse()?,
            "--h264" => o.codec = Codec::H264,
            "--no-system-audio" => o.system_audio = false,
            "--mic" => {
                o.mic = match val()?.as_str() {
                    "off" => MicChoice::Off,
                    "default" => MicChoice::Default,
                    uid => MicChoice::Device(uid.to_owned()),
                }
            }
            "--countdown" => o.countdown = val()?.parse()?,
            "--pause-at" => o.pause_at = Some(val()?.parse()?),
            "--pause-for" => o.pause_for = val()?.parse()?,
            "--switch-mic-at" => o.switch_at = Some(val()?.parse()?),
            "--switch-mic" => o.switch_to = Some(val()?),
            "--out" => o.out = Some(PathBuf::from(val()?)),
            "--keep" => o.keep = true,
            "--animate" => o.animate = true,
            "--move" => o.moves = true,
            "--offset" => {
                let v: Vec<f64> = val()?
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()?;
                if v.len() != 2 {
                    return Err("--offset X,Y".into());
                }
                o.offset = (v[0], v[1]);
            }
            "--runs" => o.runs = val()?.parse()?,
            "--at" => o.at.push(val()?.parse()?),
            "--max" => o.max = Some(val()?.parse()?),
            "--png" => o.png = Some(PathBuf::from(val()?)),
            other if !other.starts_with("--") => o.file = Some(PathBuf::from(other)),
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    Ok(o)
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first().cloned() else {
        eprintln!("usage: record run|kill|bench|recover|poster [opts] (see the source header)");
        std::process::exit(2);
    };
    let o = parse(&args[1..])?;
    match cmd.as_str() {
        "run" => run(&o, false).map(|_| ()),
        "child" => run(&o, true).map(|_| ()),
        "kill" => kill(&o),
        "bench" => bench(&o),
        "recover" => recover_cmd(&o),
        "poster" => poster_cmd(&o),
        "window-child" => window_child(&o),
        "exclusion" => exclusion(),
        "exclusion-late" => exclusion_late(),
        "autostop" => autostop(),
        "relocate" => relocate(&o),
        "motion" => motion(&o),
        "geometry" => geometry_check(o.offset),
        other => Err(format!("unknown command {other}").into()),
    }
}

fn runtime() -> Res<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?)
}

fn target(o: &Opts) -> Res<Target> {
    let rt = runtime()?;
    let content = rt.block_on(showoff_capture::content())?;
    if let Some(window) = o.window {
        return Ok(Target::Window { window });
    }
    let display = match o.display {
        Some(d) => d,
        None => content.displays.first().map(|d| d.id).ok_or("no display")?,
    };
    Ok(match o.region {
        Some(rect) => Target::Region { display, rect },
        None => Target::Display { display },
    })
}

fn temp_dir() -> Res<PathBuf> {
    let dir = std::env::temp_dir().join(format!("showoff-record-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[derive(Default)]
struct Seen {
    first_host: AtomicU64,
    first_seen_host: AtomicU64,
    levels: AtomicU64,
    last_levels: Mutex<(Option<f32>, Option<f32>)>,
    ended: Mutex<Option<EndReason>>,
}

#[derive(Clone)]
struct Ev(Arc<Seen>);

impl RecordEvents for Ev {
    fn first_video_frame(&self, host_ns: u64) {
        self.0
            .first_seen_host
            .store(host_time_ns(), Ordering::Relaxed);
        self.0.first_host.store(host_ns, Ordering::Relaxed);
    }
    fn levels(&self, mic: Option<f32>, sys: Option<f32>) {
        self.0.levels.fetch_add(1, Ordering::Relaxed);
        *self.0.last_levels.lock() = (mic, sys);
    }
    fn ended(&self, reason: EndReason) {
        println!("EVENT ended: {reason:?}");
        *self.0.ended.lock() = Some(reason);
    }
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

struct RunResult {
    prepare_ms: f64,
    start_to_first_written_ms: f64,
    stop_ms: f64,
    frames: u64,
    dropped: u64,
    late: u64,
    delivered: u64,
}

/// One recording. As `child` it prints its progress every 50 ms so a parent
/// can kill it and know what had been appended.
fn run(o: &Opts, child: bool) -> Res<RunResult> {
    let tgt = target(o)?;
    let rt = runtime()?;
    let t_filter = Instant::now();
    let filter = rt.block_on(showoff_capture::stream_filter(&tgt))?;
    let filter_ms = t_filter.elapsed().as_secs_f64() * 1e3;
    println!(
        "target {:?} -> {}x{} px @{}x display {} excludes_own_app={} (stream_filter {filter_ms:.1} ms)",
        filter.target,
        filter.width_px,
        filter.height_px,
        filter.scale,
        filter.display,
        filter.excludes_own_app
    );
    let dir = temp_dir()?;
    let path = o.out.clone().unwrap_or_else(|| dir.join("rec.mp4"));
    let opts = RecordOptions {
        filter,
        codec: o.codec,
        fps: o.fps,
        system_audio: o.system_audio,
        mic: o.mic.clone(),
        path: path.clone(),
        countdown: Duration::from_secs_f64(o.countdown),
    };
    let prepared = Recorder::prepare(opts)?;
    let prepare_ms = prepared.prepare_time().as_secs_f64() * 1e3;
    println!("prepare {prepare_ms:.1} ms -> {}", path.display());
    let seen = Arc::new(Seen::default());
    let t_call = host_time_ns();
    let mut rec = prepared.start(Ev(Arc::clone(&seen)))?;
    let t_started = host_time_ns();
    println!("start returned after {:.1} ms", ms(t_started - t_call));
    if child {
        println!("STARTED");
    }
    let t0 = Instant::now();
    let total = o.secs + o.countdown + o.pause_at.map_or(0.0, |_| o.pause_for);
    let (mut paused, mut resumed, mut switched) = (false, false, false);
    while t0.elapsed().as_secs_f64() < total {
        std::thread::sleep(Duration::from_millis(if child { 50 } else { 100 }));
        let el = t0.elapsed().as_secs_f64();
        if let Some(at) = o.pause_at {
            if !paused && el >= o.countdown + at {
                paused = true;
                println!("pause at {el:.2}s -> elapsed {:?}", rec.pause()?);
            } else if paused && !resumed && el >= o.countdown + at + o.pause_for {
                resumed = true;
                println!("resume at {el:.2}s -> elapsed {:?}", rec.resume()?);
                println!("marker at {:?}", rec.marker());
            }
        }
        if let (Some(at), Some(uid), false) = (o.switch_at, &o.switch_to, switched)
            && el >= o.countdown + at
        {
            switched = true;
            let t = Instant::now();
            let choice = if uid == "off" {
                MicChoice::Off
            } else if uid == "default" {
                MicChoice::Default
            } else {
                MicChoice::Device(uid.clone())
            };
            let r = rec.set_mic(choice);
            println!(
                "set_mic at {el:.2}s: {r:?} in {:.1} ms",
                t.elapsed().as_secs_f64() * 1e3
            );
        }
        if child {
            let s = rec.status();
            println!(
                "PROGRESS elapsed_ms={} frames={} bytes={}",
                s.elapsed.as_millis(),
                s.frames,
                s.bytes
            );
        }
        if seen.ended.lock().is_some() {
            break;
        }
    }
    let c = rec.counters();
    let status = rec.status();
    println!(
        "status before stop: elapsed {:?} frames {} bytes {} markers {:?}; levels events {} last {:?}",
        status.elapsed,
        status.frames,
        status.bytes,
        status.markers,
        seen.levels.load(Ordering::Relaxed),
        *seen.last_levels.lock()
    );
    let t_stop = Instant::now();
    let fin = rec.stop()?;
    let stop_ms = t_stop.elapsed().as_secs_f64() * 1e3;
    let first_seen = seen.first_seen_host.load(Ordering::Relaxed);
    let start_to_first = if first_seen > 0 {
        ms(first_seen.saturating_sub(t_call)) - o.countdown * 1e3
    } else {
        f64::NAN
    };
    println!(
        "counters: delivered={} idle={} written={} dropped={} late={} paused_dropped={} sys_buffers={} mic_chunks={} audio_dropped={} silence_frames={} repeated={}",
        c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7], c[8], c[9], c[10]
    );
    println!(
        "finished: {:?} {}x{} frames={} dropped={} late={} tracks={:?} markers={:?} bytes={} start_latency(capture time of frame 0)={:?}",
        fin.duration,
        fin.width_px,
        fin.height_px,
        fin.frames,
        fin.dropped,
        fin.late,
        fin.tracks,
        fin.markers,
        fin.bytes,
        fin.start_latency
    );
    println!(
        "START call -> first frame written {start_to_first:.1} ms (countdown excluded); STOP call -> file closed {stop_ms:.1} ms"
    );
    let v = showoff_record::verify(&fin.path)?;
    println!(
        "verify: frames={} first={:?} video_end={:?} audio_ends={:?} {}x{} error={:?}",
        v.frames, v.first_frame, v.video_end, v.audio_ends, v.width_px, v.height_px, v.error
    );
    if let Ok(out) = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=index,codec_name,channels,width,height,duration,nb_frames,start_time",
            "-of",
            "csv=p=0",
        ])
        .arg(&fin.path)
        .output()
    {
        print!("ffprobe:\n{}", String::from_utf8_lossy(&out.stdout));
    }
    let p = showoff_record::poster_sized(&fin.path, Duration::from_millis(500), Some(320))?;
    println!(
        "poster at 0.5 s, max 320: {}x{} ({} bytes)",
        p.width,
        p.height,
        p.data.len()
    );
    if !o.keep {
        std::fs::remove_file(&fin.path)?;
        let _ = std::fs::remove_dir(&dir);
    }
    Ok(RunResult {
        prepare_ms,
        start_to_first_written_ms: start_to_first,
        stop_ms,
        frames: fin.frames,
        dropped: fin.dropped,
        late: fin.late,
        delivered: c[0],
    })
}

fn child_args(o: &Opts, out: &Path, secs: f64) -> Vec<String> {
    let mut a = vec![
        "child".to_owned(),
        "--out".into(),
        out.display().to_string(),
        "--secs".into(),
        secs.to_string(),
    ];
    if let Some(d) = o.display {
        a.extend(["--display".into(), d.to_string()]);
    }
    if let Some(w) = o.window {
        a.extend(["--window".into(), w.to_string()]);
    }
    if let Some(r) = o.region {
        a.extend([
            "--region".into(),
            format!("{},{},{},{}", r.x, r.y, r.w, r.h),
        ]);
    }
    if !o.system_audio {
        a.push("--no-system-audio".into());
    }
    match &o.mic {
        MicChoice::Off => {}
        MicChoice::Default => a.extend(["--mic".into(), "default".into()]),
        MicChoice::Device(u) => a.extend(["--mic".into(), u.clone()]),
    }
    if o.codec == Codec::H264 {
        a.push("--h264".into());
    }
    a
}

/// Records in a child process, `kill -9`s it at each `--at`, recovers the
/// file and checks it by decoding all of it.
fn kill(o: &Opts) -> Res<()> {
    let ats = if o.at.is_empty() {
        vec![3.1]
    } else {
        o.at.clone()
    };
    let dir = temp_dir()?;
    let exe = std::env::current_exe()?;
    println!(
        "| killed at | written before kill | recovered | lost | audio tracks | recover ms | decode errors |"
    );
    println!("|---|---|---|---|---|---|---|");
    for (i, at) in ats.iter().enumerate() {
        let out = dir.join(format!("kill{i}.mp4"));
        let mut child = Command::new(&exe)
            .args(child_args(o, &out, at + 30.0))
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let last = Arc::new(Mutex::new((0u64, 0u64)));
        let started = Arc::new(AtomicU64::new(0));
        let reader = {
            let last = Arc::clone(&last);
            let started = Arc::clone(&started);
            std::thread::spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if line == "STARTED" {
                        started.store(1, Ordering::Relaxed);
                    } else if let Some(rest) = line.strip_prefix("PROGRESS ") {
                        let get = |k: &str| {
                            rest.split_whitespace()
                                .find_map(|kv| kv.strip_prefix(k))
                                .and_then(|v| v.parse::<u64>().ok())
                                .unwrap_or(0)
                        };
                        *last.lock() = (get("elapsed_ms="), get("frames="));
                    }
                }
            })
        };
        let t_wait = Instant::now();
        while started.load(Ordering::Relaxed) == 0 && t_wait.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_secs_f64(*at));
        // SAFETY-free: `kill` is std's SIGKILL.
        child.kill()?;
        let _ = child.wait();
        let _ = reader.join();
        let (el_ms, frames) = *last.lock();
        let t = Instant::now();
        let r = showoff_record::recover(&out);
        let rec_ms = t.elapsed().as_secs_f64() * 1e3;
        match r {
            Ok(r) => {
                let verified = if r.frames > 0 {
                    showoff_record::verify(&out).ok()
                } else {
                    None
                };
                let ff = ffmpeg_errors(&out);
                println!(
                    "| {at:.2} s | {:.3} s / {frames} | {:.3} s / {} | {:.2} s | {} | {rec_ms:.0} | {} |",
                    el_ms as f64 / 1e3,
                    r.duration.as_secs_f64(),
                    r.frames,
                    el_ms as f64 / 1e3 - r.duration.as_secs_f64(),
                    r.audio_tracks,
                    ff
                );
                if let Some(v) = verified {
                    println!(
                        "    verify: frames={} first={:?} video_end={:?} audio_ends={:?} error={:?}; skipped={} read_error={:?}",
                        v.frames,
                        v.first_frame,
                        v.video_end,
                        v.audio_ends,
                        v.error,
                        r.skipped,
                        r.read_error
                    );
                } else {
                    println!("    nothing recoverable: {:?}", r.read_error);
                }
            }
            Err(e) => println!(
                "| {at:.2} s | {:.3} s / {frames} | recover failed: {e} | | | {rec_ms:.0} | |",
                el_ms as f64 / 1e3
            ),
        }
        if !o.keep {
            let _ = std::fs::remove_file(&out);
        }
        // Let ScreenCaptureKit settle before the next process opens it.
        std::thread::sleep(Duration::from_secs(1));
    }
    if !o.keep {
        let _ = std::fs::remove_dir(&dir);
    }
    Ok(())
}

/// Full ffmpeg decode of every stream; returns the error lines (count).
fn ffmpeg_errors(path: &Path) -> String {
    match Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-map", "0", "-fps_mode", "passthrough", "-f", "null", "-"])
        .output()
    {
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr);
            let n = err.lines().count();
            if n == 0 {
                "none (ffmpeg)".into()
            } else {
                format!("{n} lines: {}", err.lines().next().unwrap_or(""))
            }
        }
        Err(_) => "ffmpeg not run".into(),
    }
}

fn stats(label: &str, mut v: Vec<f64>) {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return;
    }
    v.sort_by(f64::total_cmp);
    let med = v[v.len() / 2];
    println!(
        "{label:<40} n={} min={:.1} median={med:.1} max={:.1}",
        v.len(),
        v[0],
        v[v.len() - 1]
    );
}

/// Sequential short recordings: start and stop latency, drops.
fn bench(o: &Opts) -> Res<()> {
    let mut results = Vec::new();
    for i in 0..o.runs {
        println!("--- run {}", i + 1);
        let mut oo = o.clone();
        oo.out = None;
        oo.keep = false;
        results.push(run(&oo, false)?);
        std::thread::sleep(Duration::from_millis(500));
    }
    println!("=== bench: {} runs of {} s", o.runs, o.secs);
    stats(
        "prepare (writer create) ms",
        results.iter().map(|r| r.prepare_ms).collect(),
    );
    stats(
        "start call -> first frame written ms",
        results
            .iter()
            .map(|r| r.start_to_first_written_ms)
            .collect(),
    );
    stats(
        "stop call -> file closed ms",
        results.iter().map(|r| r.stop_ms).collect(),
    );
    let frames: u64 = results.iter().map(|r| r.frames).sum();
    let delivered: u64 = results.iter().map(|r| r.delivered).sum();
    let dropped: u64 = results.iter().map(|r| r.dropped).sum();
    let late: u64 = results.iter().map(|r| r.late).sum();
    println!(
        "frames delivered={delivered} written={frames} dropped={dropped} ({:.3} %) late gaps={late} ({:.3} %)",
        dropped as f64 * 100.0 / delivered.max(1) as f64,
        late as f64 * 100.0 / delivered.max(1) as f64
    );
    Ok(())
}

fn recover_cmd(o: &Opts) -> Res<()> {
    let f = o.file.as_ref().ok_or("recover FILE")?;
    let t = Instant::now();
    let r = showoff_record::recover(f)?;
    println!("{r:?} in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    Ok(())
}

fn poster_cmd(o: &Opts) -> Res<()> {
    let f = o.file.as_ref().ok_or("poster FILE")?;
    let at = o.at.first().copied().unwrap_or(0.0);
    let t = Instant::now();
    let p = showoff_record::poster_sized(f, Duration::from_secs_f64(at), o.max)?;
    println!(
        "poster {}x{} in {:.1} ms",
        p.width,
        p.height,
        t.elapsed().as_secs_f64() * 1e3
    );
    if let Some(png_path) = &o.png {
        let file = std::fs::File::create(png_path)?;
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), p.width, p.height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()?.write_image_data(&p.data)?;
    }
    Ok(())
}

/// A magenta window, for the exclusion and auto-stop checks.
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

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after: u8) -> i32;
    }

    /// Runs the main run loop for `secs` (so AppKit draws).
    pub fn pump(secs: f64) {
        // SAFETY: plain run loop call on the main thread with a CF constant.
        unsafe {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, secs, 0);
        }
    }

    pub struct Shown {
        window: Retained<AnyObject>,
        pub window_id: u32,
    }

    impl Shown {
        /// Sets a grey level, so the content changes every call.
        pub fn shade(&self, level: f64) {
            // SAFETY: main thread; `colorWithWhite:alpha:` returns NSColor,
            // `setBackgroundColor:` and `display` exist on NSWindow.
            unsafe {
                let c: Option<Retained<AnyObject>> =
                    msg_send![class!(NSColor), colorWithWhite: level, alpha: 1.0f64];
                if let Some(c) = c {
                    let _: () = msg_send![&*self.window, setBackgroundColor: &*c];
                    let _: () = msg_send![&*self.window, display];
                }
            }
        }
    }

    impl Shown {
        /// Moves and resizes the window; `x`, `y` in points from the main
        /// display's top-left corner.
        pub fn set_frame(&self, x: f64, y: f64, w: f64, h: f64) {
            // SAFETY: main thread; `mainScreen`, `frame` and
            // `setFrame:display:` exist with these types.
            unsafe {
                let screen: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), mainScreen];
                let Some(screen) = screen else { return };
                let sf: NSRect = msg_send![&*screen, frame];
                let r = NSRect {
                    x,
                    y: sf.h - y - h,
                    w,
                    h,
                };
                let _: () = msg_send![&*self.window, setFrame: r, display: true];
            }
        }
    }

    impl Drop for Shown {
        fn drop(&mut self) {
            // SAFETY: `close` on a live window, main thread.
            unsafe {
                let _: () = msg_send![&*self.window, close];
            }
        }
    }

    /// A 240x160 pt magenta window at (120, 120) pt from the main display's
    /// top-left corner. Main thread only.
    pub fn show() -> Option<Shown> {
        let (x, y, w, h) = (120.0, 120.0, 240.0, 160.0);
        // SAFETY: main thread; each selector exists with these types (see
        // the same helper in showoff-capture's example).
        unsafe {
            let app: Option<Retained<AnyObject>> =
                msg_send![class!(NSApplication), sharedApplication];
            let app = app?;
            let _: bool = msg_send![&*app, setActivationPolicy: 1isize];
            let screen: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), mainScreen];
            let screen_frame: NSRect = msg_send![&*screen?, frame];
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
            let color: Option<Retained<AnyObject>> = msg_send![class!(NSColor), magentaColor];
            let _: () = msg_send![&*window, setBackgroundColor: &*color?];
            let _: () = msg_send![&*window, setReleasedWhenClosed: false];
            let _: () = msg_send![&*window, setIgnoresMouseEvents: true];
            let _: () = msg_send![&*window, setLevel: 3isize];
            let _: () = msg_send![&*window, orderFrontRegardless];
            let _: () = msg_send![&*window, display];
            pump(0.4);
            let number: isize = msg_send![&*window, windowNumber];
            Some(Shown {
                window,
                window_id: u32::try_from(number).ok()?,
            })
        }
    }
}

/// Region (points, main display) around the magenta window, and the pixel of
/// that region at the window's centre.
const AROUND: Rect = Rect::new(100.0, 100.0, 280.0, 200.0);

fn is_magenta(p: &[u8]) -> bool {
    p[0] > 190 && p[1] < 80 && p[2] > 190
}

/// Records `AROUND` for `secs`, pumping the run loop; `show_at` shows our own
/// window that many seconds in. Returns the RGBA of the region's centre at
/// `probe_at` seconds of the file.
fn record_around(secs: f64, show_at: Option<f64>, probe_at: f64) -> Res<[u8; 4]> {
    let rt = runtime()?;
    let content = rt.block_on(showoff_capture::content())?;
    let main = content
        .displays
        .iter()
        .find(|d| d.main)
        .ok_or("no main display")?;
    if (main.scale - 1.0).abs() > f64::EPSILON {
        println!("note: main display is @{}x", main.scale);
    }
    let filter = rt.block_on(showoff_capture::stream_filter(&Target::Region {
        display: main.id,
        rect: AROUND,
    }))?;
    println!("  filter excludes_own_app={}", filter.excludes_own_app);
    let dir = temp_dir()?;
    let path = dir.join("excl.mp4");
    let prepared = Recorder::prepare(RecordOptions {
        filter,
        codec: Codec::Hevc,
        fps: 60,
        system_audio: false,
        mic: MicChoice::Off,
        path: path.clone(),
        countdown: Duration::ZERO,
    })?;
    let rec = prepared.start(Ev(Arc::new(Seen::default())))?;
    let t0 = Instant::now();
    let mut shown = None;
    while t0.elapsed().as_secs_f64() < secs {
        if shown.is_none() && show_at.is_some_and(|at| t0.elapsed().as_secs_f64() >= at) {
            shown = own_window::show();
            println!(
                "  own window shown at {:.2} s: {:?}",
                t0.elapsed().as_secs_f64(),
                shown.as_ref().map(|s| s.window_id)
            );
        }
        own_window::pump(0.05);
    }
    let fin = rec.stop()?;
    drop(shown);
    let p = showoff_record::poster(&fin.path, Duration::from_secs_f64(probe_at))?;
    let (cx, cy) = (p.width / 2, p.height / 2);
    let i = ((cy * p.width + cx) * 4) as usize;
    let px = [p.data[i], p.data[i + 1], p.data[i + 2], p.data[i + 3]];
    std::fs::remove_file(&fin.path)?;
    let _ = std::fs::remove_dir(&dir);
    Ok(px)
}

/// Child process: shows the magenta window, prints its id, keeps it for
/// `--secs`, exits.
fn window_child(o: &Opts) -> Res<()> {
    let shown = own_window::show().ok_or("cannot show a window")?;
    let (dx, dy) = o.offset;
    if o.offset != (0.0, 0.0) {
        shown.set_frame(120.0 + dx, 120.0 + dy, 240.0, 160.0);
        own_window::pump(0.3);
    }
    println!("WINDOW {}", shown.window_id);
    let t0 = Instant::now();
    let mut n = 0u32;
    let mut step = 0usize;
    while t0.elapsed().as_secs_f64() < o.secs {
        if o.moves
            && let Some((at, f)) = MOVES.get(step)
            && t0.elapsed().as_secs_f64() >= *at
        {
            shown.set_frame(f.x + dx, f.y + dy, f.w, f.h);
            step += 1;
        }
        if o.animate {
            n = n.wrapping_add(1);
            shown.shade(f64::from(n % 64) / 63.0);
            own_window::pump(0.004);
        } else {
            own_window::pump(0.05);
        }
    }
    drop(shown);
    own_window::pump(0.1);
    Ok(())
}

fn spawn_window_child(secs: f64) -> Res<(std::process::Child, u32)> {
    let mut child = Command::new(std::env::current_exe()?)
        .args(["window-child", "--secs", &secs.to_string()])
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line)?;
    let id = line
        .trim()
        .strip_prefix("WINDOW ")
        .ok_or("child gave no window")?
        .parse()?;
    Ok((child, id))
}

fn exclusion() -> Res<()> {
    println!("control: another process's magenta window under the region");
    let (mut child, id) = spawn_window_child(3.0)?;
    println!("  child window {id}");
    let px = record_around(1.5, None, 1.0)?;
    let _ = child.wait();
    println!(
        "  centre pixel {px:?} magenta={} (must be true)",
        is_magenta(&px)
    );
    std::thread::sleep(Duration::from_millis(500));

    println!("ours, shown before the recording starts (filter built while it exists)");
    let shown = own_window::show();
    let px_before = record_around(1.5, None, 1.0)?;
    drop(shown);
    own_window::pump(0.2);
    println!(
        "  centre pixel {px_before:?} magenta={} (must be false)",
        is_magenta(&px_before)
    );
    std::thread::sleep(Duration::from_millis(500));

    println!("ours, shown 0.5 s into a recording whose filter predates it (refresh path)");
    let px_after = record_around(3.0, Some(0.5), 2.5)?;
    println!(
        "  centre pixel at 2.5 s {px_after:?} magenta={} (must be false)",
        is_magenta(&px_after)
    );
    let ok = is_magenta(&px) && !is_magenta(&px_before) && !is_magenta(&px_after);
    println!("{} exclusion", if ok { "PASS" } else { "FAIL" });
    Ok(())
}

/// In a fresh process (no window yet, so the filter cannot name this app):
/// our window appears mid-recording and must stay out.
fn exclusion_late() -> Res<()> {
    let px = record_around(3.0, Some(0.5), 2.5)?;
    println!(
        "  centre pixel at 2.5 s {px:?} magenta={} (must be false)",
        is_magenta(&px)
    );
    println!(
        "{} exclusion-late",
        if is_magenta(&px) { "FAIL" } else { "PASS" }
    );
    Ok(())
}

fn autostop() -> Res<()> {
    let (mut child, id) = spawn_window_child(2.0)?;
    println!("recording window {id} of a child that closes it after 2 s");
    let rt = runtime()?;
    let _ = rt.block_on(showoff_capture::content())?;
    let filter = rt.block_on(showoff_capture::stream_filter(&Target::Window {
        window: id,
    }))?;
    let dir = temp_dir()?;
    let prepared = Recorder::prepare(RecordOptions {
        filter,
        codec: Codec::Hevc,
        fps: 60,
        system_audio: true,
        mic: MicChoice::Off,
        path: dir.join("auto.mp4"),
        countdown: Duration::ZERO,
    })?;
    let seen = Arc::new(Seen::default());
    let rec = prepared.start(Ev(Arc::clone(&seen)))?;
    let t0 = Instant::now();
    while seen.ended.lock().is_none() && t0.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let at = t0.elapsed();
    let reason = seen.ended.lock().clone();
    let _ = child.wait();
    let fin = rec.stop()?;
    let p = showoff_record::poster(&fin.path, Duration::from_millis(1000))?;
    let i = (((p.height / 2) * p.width + p.width / 2) * 4) as usize;
    println!(
        "ended={reason:?} after {:.2} s; file {:?} {}x{} frames={}; frame at 1 s centre magenta={}",
        at.as_secs_f64(),
        fin.duration,
        fin.width_px,
        fin.height_px,
        fin.frames,
        is_magenta(&p.data[i..i + 4])
    );
    std::fs::remove_file(&fin.path)?;
    let _ = std::fs::remove_dir(&dir);
    println!(
        "{} autostop",
        if reason == Some(EndReason::WindowClosed) {
            "PASS"
        } else {
            "FAIL"
        }
    );
    Ok(())
}

/// Prepares into a staging name, renames the file into another directory
/// (as the core does into the capture bundle), records, and checks the file.
fn relocate(o: &Opts) -> Res<()> {
    let tgt = target(o)?;
    let rt = runtime()?;
    let filter = rt.block_on(showoff_capture::stream_filter(&tgt))?;
    let dir = temp_dir()?;
    let staging = dir.join(".staging.mp4");
    let bundle = dir.join("bundle");
    std::fs::create_dir_all(&bundle)?;
    let mut prepared = Recorder::prepare(RecordOptions {
        filter,
        codec: o.codec,
        fps: 60,
        system_audio: true,
        mic: MicChoice::Off,
        path: staging.clone(),
        countdown: Duration::ZERO,
    })?;
    let target_path = bundle.join("recording.mp4");
    prepared.relocate(&target_path)?;
    let rec = prepared.start(Ev(Arc::new(Seen::default())))?;
    std::thread::sleep(Duration::from_secs(2));
    let size_mid = rec.bytes_written();
    let fin = rec.stop()?;
    let v = showoff_record::verify(&fin.path)?;
    println!(
        "staging exists after stop: {}; recording.mp4 {} bytes (mid-take {size_mid}); verify frames={} end={:?} error={:?}",
        staging.exists(),
        fin.bytes,
        v.frames,
        v.video_end,
        v.error
    );
    let ok = !staging.exists() && v.frames > 0 && v.error.is_none() && size_mid > 0;
    std::fs::remove_dir_all(&dir)?;
    println!("{} relocate", if ok { "PASS" } else { "FAIL" });
    Ok(())
}

/// Records a region over an animated window of a child process (content
/// changes every refresh), for drop and late counts that mean something.
fn motion(o: &Opts) -> Res<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "window-child",
            "--animate",
            "--secs",
            &(o.secs + 4.0).to_string(),
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line)?;
    let mut oo = o.clone();
    oo.region = Some(AROUND);
    oo.display = None;
    let r = run(&oo, false);
    let _ = child.kill();
    let _ = child.wait();
    let r = r?;
    println!(
        "motion: delivered={} written={} dropped={} late gaps (>1.5 intervals)={} ({:.2} %)",
        r.delivered,
        r.frames,
        r.dropped,
        r.late,
        r.late as f64 * 100.0 / r.delivered.max(1) as f64
    );
    Ok(())
}

/// The window child's frames (points, top-left of the main display) and
/// when it switches to them, seconds after it shows the window. It starts
/// at (120, 120) 240x160.
const MOVES: [(f64, Rect); 3] = [
    (1.0, Rect::new(300.0, 210.0, 240.0, 160.0)),
    (2.0, Rect::new(300.0, 210.0, 480.0, 200.0)),
    (3.0, Rect::new(200.0, 150.0, 200.0, 300.0)),
];

/// Bounding box of the magenta pixels of an RGBA frame, in pixels.
fn magenta_box(p: &showoff_record::Rgba) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..p.height {
        for x in 0..p.width {
            let i = ((y * p.width + x) * 4) as usize;
            if is_magenta(&p.data[i..i + 4]) {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    (x1 > x0).then_some((x0, y0, x1, y1))
}

#[derive(Default)]
struct Frames {
    first: Mutex<Option<u64>>,
    frames: Mutex<Vec<(u64, showoff_record::CaptureFrame)>>,
}

#[derive(Clone)]
struct FrameEv(Arc<Frames>);

impl RecordEvents for FrameEv {
    fn first_video_frame(&self, host_ns: u64) {
        *self.0.first.lock() = Some(host_ns);
    }
    fn capture_frame(&self, host_ns: u64, frame: showoff_record::CaptureFrame) {
        self.0.frames.lock().push((host_ns, frame));
    }
}

/// Records our own magenta window (a child process) while it moves and is
/// resized, and checks that each `capture_frame` maps the window's known
/// frame onto where its pixels are in the video. Also records a region,
/// whose geometry is fixed.
fn geometry_check(offset: (f64, f64)) -> Res<()> {
    let (dx, dy) = offset;
    let shift = |r: Rect| Rect::new(r.x + dx, r.y + dy, r.w, r.h);
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "window-child",
            "--move",
            "--secs",
            "6",
            "--offset",
            &format!("{dx},{dy}"),
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line)?;
    let shown_at = Instant::now();
    let id: u32 = line
        .trim()
        .strip_prefix("WINDOW ")
        .ok_or("child gave no window")?
        .parse()?;
    let rt = runtime()?;
    let filter = rt.block_on(showoff_capture::stream_filter(&Target::Window {
        window: id,
    }))?;
    println!(
        "window {id}: {}x{} px, scale {}, screen_rect {:?}",
        filter.width_px, filter.height_px, filter.scale, filter.screen_rect
    );
    let dir = temp_dir()?;
    let path = dir.join("geom.mp4");
    let prepared = Recorder::prepare(RecordOptions {
        filter,
        codec: Codec::Hevc,
        fps: 60,
        system_audio: false,
        mic: MicChoice::Off,
        path: path.clone(),
        countdown: Duration::ZERO,
    })?;
    let seen = Arc::new(Frames::default());
    let rec = prepared.start(FrameEv(Arc::clone(&seen)))?;
    let started = shown_at.elapsed().as_secs_f64();
    while shown_at.elapsed().as_secs_f64() < 4.6 {
        std::thread::sleep(Duration::from_millis(20));
    }
    let fin = rec.stop()?;
    let _ = child.wait();
    let first = seen.first.lock().ok_or("no first frame")?;
    let frames = seen.frames.lock().clone();
    println!(
        "recording started {started:.2} s after the window showed; {} capture_frame events:",
        frames.len()
    );
    for (t, f) in &frames {
        println!(
            "  at {:7.1} ms: rect ({:.1}, {:.1}) {:.1}x{:.1} pt, scale {:.4}",
            (t.saturating_sub(first)) as f64 / 1e6,
            f.x,
            f.y,
            f.w,
            f.h,
            f.scale
        );
    }
    let mut worst = 0.0f64;
    // Probe half-way between the window's changes (child time).
    for (child_s, win) in [
        (0.6, Rect::new(120.0, 120.0, 240.0, 160.0)),
        (1.5, MOVES[0].1),
        (2.5, MOVES[1].1),
        (3.6, MOVES[2].1),
    ] {
        let win = shift(win);
        let file_s = child_s - started;
        if file_s < 0.05 {
            continue;
        }
        let host = first + (file_s * 1e9) as u64;
        let Some((_, f)) = frames.iter().rev().find(|(t, _)| *t <= host) else {
            println!("  {child_s} s: no capture_frame yet");
            continue;
        };
        let p = showoff_record::poster(&fin.path, Duration::from_secs_f64(file_s))?;
        let (kx, ky) = (f64::from(p.width) / f.w, f64::from(p.height) / f.h);
        let want = (
            (win.x - f.x) * kx,
            (win.y - f.y) * ky,
            (win.x + win.w - f.x) * kx,
            (win.y + win.h - f.y) * ky,
        );
        let got = magenta_box(&p);
        let err = got.map_or(f64::INFINITY, |g| {
            [
                (f64::from(g.0) - want.0).abs(),
                (f64::from(g.1) - want.1).abs(),
                (f64::from(g.2) - want.2).abs(),
                (f64::from(g.3) - want.3).abs(),
            ]
            .into_iter()
            .fold(0.0, f64::max)
        });
        worst = worst.max(err);
        println!(
            "  child {child_s:.1} s = file {file_s:.2} s: window {win:?}; magenta px {got:?}; predicted ({:.1}, {:.1}, {:.1}, {:.1}); worst edge error {err:.1} px",
            want.0, want.1, want.2, want.3
        );
    }
    std::fs::remove_file(&fin.path)?;

    // A region around a still window: fixed geometry, display origin plus
    // the region.
    let win = shift(Rect::new(120.0, 120.0, 240.0, 160.0));
    let mut child = Command::new(std::env::current_exe()?)
        .args([
            "window-child",
            "--secs",
            "3",
            "--offset",
            &format!("{dx},{dy}"),
        ])
        .stdout(Stdio::piped())
        .spawn()?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line)?;
    let content = rt.block_on(showoff_capture::content())?;
    let d = content
        .displays
        .iter()
        .find(|d| {
            win.x >= d.frame.x
                && win.x < d.frame.x + d.frame.w
                && win.y >= d.frame.y
                && win.y < d.frame.y + d.frame.h
        })
        .ok_or("no display under the window")?;
    let region = Rect::new(
        win.x - d.frame.x - 20.5,
        win.y - d.frame.y - 20.0,
        281.0,
        201.0,
    );
    let filter = rt.block_on(showoff_capture::stream_filter(&Target::Region {
        display: d.id,
        rect: region,
    }))?;
    println!(
        "  region filter excludes_own_app={}",
        filter.excludes_own_app
    );
    let path = dir.join("region.mp4");
    let prepared = Recorder::prepare(RecordOptions {
        filter,
        codec: Codec::Hevc,
        fps: 60,
        system_audio: false,
        mic: MicChoice::Off,
        path: path.clone(),
        countdown: Duration::ZERO,
    })?;
    let seen = Arc::new(Frames::default());
    let rec = prepared.start(FrameEv(Arc::clone(&seen)))?;
    std::thread::sleep(Duration::from_millis(1200));
    let fin = rec.stop()?;
    let _ = child.wait();
    let frames = seen.frames.lock().clone();
    println!(
        "region {region:?} on display {} (@{}x): {} capture_frame event(s): {:?}",
        d.id,
        d.scale,
        frames.len(),
        frames.iter().map(|(_, f)| f).collect::<Vec<_>>()
    );
    let (_, f) = frames.first().ok_or("no capture_frame for the region")?;
    let p = showoff_record::poster(&fin.path, Duration::from_millis(600))?;
    let (kx, ky) = (f64::from(p.width) / f.w, f64::from(p.height) / f.h);
    let want = (
        (win.x - f.x) * kx,
        (win.y - f.y) * ky,
        (win.x + win.w - f.x) * kx,
        (win.y + win.h - f.y) * ky,
    );
    let got = magenta_box(&p);
    let ci = (((p.height / 2) * p.width + p.width / 2) * 4) as usize;
    println!("  centre pixel {:?}", &p.data[ci..ci + 4]);
    let err = got.map_or(f64::INFINITY, |g| {
        [
            (f64::from(g.0) - want.0).abs(),
            (f64::from(g.1) - want.1).abs(),
            (f64::from(g.2) - want.2).abs(),
            (f64::from(g.3) - want.3).abs(),
        ]
        .into_iter()
        .fold(0.0, f64::max)
    });
    println!(
        "  video {}x{}; magenta px {got:?}; predicted ({:.1}, {:.1}, {:.1}, {:.1}); worst edge error {err:.1} px; events {}",
        p.width,
        p.height,
        want.0,
        want.1,
        want.2,
        want.3,
        frames.len()
    );
    std::fs::remove_file(&fin.path)?;
    let _ = std::fs::remove_dir(&dir);
    println!(
        "{} geometry, window (worst edge error {worst:.1} px)",
        if worst <= 3.0 { "PASS" } else { "FAIL" }
    );
    // A display or region stream shows the lock screen while the session
    // is locked; then the window is not in it and this cannot be checked.
    println!(
        "{} geometry, region (edge error {err:.1} px{})",
        if err <= 3.0 { "PASS" } else { "FAIL" },
        if got.is_none() {
            "; window not in the frame: is the screen locked?"
        } else {
            ""
        }
    );
    Ok(())
}
