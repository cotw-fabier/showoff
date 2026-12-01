//! Key frame interval: what a shorter GOP costs in bitrate and saves in
//! seek time (wave 20261130221546 decision 9).
//!
//! ```text
//! cargo build --release -p showoff-record --example gop
//! ~/.cargo-target/release/examples/gop [--display ID] [--secs 10] [--runs 2] [--intervals 1,0.5] [--seeks 40]
//! ```
//!
//! A child process fills a display with a window of its own: a text editor
//! (an `NSTextView` with generated code) that sits still, scrolls, gets
//! typed into and scrolls fast. The parent records that window with one
//! stream per key frame interval, at the same time, so every file sees the
//! same frames. Then it reports each file's bitrate and times decoding a
//! frame at random positions (seek) and stepping backwards (scrub), through
//! AVFoundation's hardware decoder.
//!
//! Only our own window is captured. Files go to a temp directory and are
//! deleted at the end.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use showoff_capture::Target;
use showoff_record::{Codec, MicChoice, NoEvents, RecordOptions, Recorder, Tuning};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

struct Opts {
    display: Option<u32>,
    secs: f64,
    runs: usize,
    intervals: Vec<f64>,
    seeks: usize,
    codec: Codec,
}

fn parse() -> Res<(String, Opts)> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut o = Opts {
        display: None,
        secs: 10.0,
        runs: 2,
        intervals: vec![1.0, 0.5],
        seeks: 40,
        codec: Codec::Hevc,
    };
    let mut cmd = "run".to_owned();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--display" => o.display = Some(val()?.parse()?),
            "--secs" => o.secs = val()?.parse()?,
            "--runs" => o.runs = val()?.parse()?,
            "--seeks" => o.seeks = val()?.parse()?,
            "--h264" => o.codec = Codec::H264,
            "--intervals" => {
                o.intervals = val()?
                    .split(',')
                    .map(str::parse)
                    .collect::<Result<_, _>>()?;
            }
            "child" => cmd = "child".into(),
            other => return Err(format!("unknown option {other}").into()),
        }
    }
    Ok((cmd, o))
}

fn main() -> Res<()> {
    let (cmd, o) = parse()?;
    if cmd == "child" {
        return editor::run(o.display, o.secs + 3.0);
    }
    run(&o)
}

/// The child's window: a borderless editor filling one display.
mod editor {
    use std::ffi::c_void;
    use std::time::Instant;

    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after: u8) -> i32;
    }

    fn pump(secs: f64) {
        // SAFETY: plain run loop call on the main thread with a CF constant.
        unsafe {
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, secs, 0);
        }
    }

    /// Generated source code, deterministic.
    fn text(lines: usize) -> String {
        let words = [
            "let", "fn", "match", "Some", "None", "self", "frame", "track", "keys", "camera",
            "cursor", "render", "export", "value", "return", "impl", "for", "in", "if", "else",
            "width", "height", "scale", "offset", "Result", "Vec", "String", "clip", "time",
        ];
        let mut out = String::new();
        let mut r: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = |n: usize| {
            r ^= r << 13;
            r ^= r >> 7;
            r ^= r << 17;
            (r % n as u64) as usize
        };
        for i in 0..lines {
            let indent = next(4) * 4;
            out.push_str(&format!("{:5}  ", i + 1));
            out.push_str(&" ".repeat(indent));
            for _ in 0..(2 + next(9)) {
                out.push_str(words[next(words.len())]);
                out.push_str([" ", "(", ".", " = ", ", "][next(5)]);
            }
            out.push_str(&format!("{};\n", next(100_000)));
        }
        out
    }

    pub fn run(display: Option<u32>, secs: f64) -> super::Res<()> {
        // SAFETY: main thread; every selector exists on its receiver with
        // the argument and return types written here.
        unsafe {
            let app: Option<Retained<AnyObject>> =
                msg_send![class!(NSApplication), sharedApplication];
            let app = app.ok_or("no NSApplication")?;
            let _: bool = msg_send![&*app, setActivationPolicy: 1isize];
            let screens: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), screens];
            let screens = screens.ok_or("no screens")?;
            let count: usize = msg_send![&*screens, count];
            let mut screen: Option<Retained<AnyObject>> = None;
            for i in 0..count {
                let s: Option<Retained<AnyObject>> = msg_send![&*screens, objectAtIndex: i];
                let Some(s) = s else { continue };
                let desc: Option<Retained<AnyObject>> = msg_send![&*s, deviceDescription];
                let key = NSString::from_str("NSScreenNumber");
                let num: Option<Retained<AnyObject>> =
                    msg_send![&*desc.ok_or("no description")?, objectForKey: &*key];
                let id: u32 = match num {
                    Some(n) => msg_send![&*n, unsignedIntValue],
                    None => 0,
                };
                if display.is_none_or(|d| d == id) {
                    screen = Some(s);
                    break;
                }
            }
            let screen = screen.ok_or("display not found")?;
            let frame: NSRect = msg_send![&*screen, frame];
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
            let _: () = msg_send![&*window, setLevel: 3isize];
            let local = NSRect::new(NSPoint::new(0.0, 0.0), frame.size);
            let alloc: Allocated<AnyObject> = msg_send![class!(NSScrollView), alloc];
            let scroll: Option<Retained<AnyObject>> = msg_send![alloc, initWithFrame: local];
            let scroll = scroll.ok_or("no scroll view")?;
            let _: () = msg_send![&*scroll, setHasVerticalScroller: true];
            let alloc: Allocated<AnyObject> = msg_send![class!(NSTextView), alloc];
            let tv: Option<Retained<AnyObject>> = msg_send![alloc, initWithFrame: local];
            let tv = tv.ok_or("no text view")?;
            let _: () = msg_send![&*tv, setVerticallyResizable: true];
            let _: () = msg_send![&*tv, setMinSize: frame.size];
            let _: () = msg_send![&*tv, setMaxSize: NSSize::new(frame.size.width, 1.0e7)];
            let font: Option<Retained<AnyObject>> =
                msg_send![class!(NSFont), monospacedSystemFontOfSize: 13.0f64, weight: 0.0f64];
            let body = NSString::from_str(&text(3000));
            let _: () = msg_send![&*tv, setString: &*body];
            if let Some(font) = font {
                let _: () = msg_send![&*tv, setFont: &*font];
            }
            let _: () = msg_send![&*scroll, setDocumentView: &*tv];
            let _: () = msg_send![&*window, setContentView: &*scroll];
            let _: () = msg_send![&*window, orderFrontRegardless];
            let _: () = msg_send![&*window, display];
            pump(0.5);
            let number: isize = msg_send![&*window, windowNumber];
            println!("WINDOW {number}");

            let clip: Option<Retained<AnyObject>> = msg_send![&*scroll, contentView];
            let clip = clip.ok_or("no clip view")?;
            let typed = NSString::from_str("x");
            let t0 = Instant::now();
            let mut y = 0.0f64;
            let mut last = 0.0f64;
            let mut last_type = 0.0f64;
            while t0.elapsed().as_secs_f64() < secs {
                let t = t0.elapsed().as_secs_f64();
                let dt = t - last;
                last = t;
                // 0-2 s still, 2-4 s scroll, 4-6 s still, 6-8 s typing,
                // 8-10 s fast scroll, then still.
                let phase = (t as u32) / 2;
                let speed = match phase {
                    1 => 500.0,
                    4 => 2000.0,
                    _ => 0.0,
                };
                if speed > 0.0 {
                    y += speed * dt;
                    let _: () = msg_send![&*clip, scrollToPoint: NSPoint::new(0.0, y)];
                    let _: () = msg_send![&*scroll, reflectScrolledClipView: &*clip];
                }
                if phase == 3 && t - last_type > 1.0 / 15.0 {
                    last_type = t;
                    let _: () = msg_send![&*tv, insertText: &*typed];
                }
                pump(0.004);
            }
            let _: () = msg_send![&*window, close];
            pump(0.1);
        }
        Ok(())
    }
}

/// Per interval: interval, bytes, seconds, random seek ms, scrub ms,
/// on-key-frame ms.
type Totals = (f64, u64, f64, Vec<f64>, Vec<f64>, Vec<f64>);

fn stats(v: &mut [f64]) -> String {
    v.sort_by(f64::total_cmp);
    if v.is_empty() {
        return "n=0".into();
    }
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let pick = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    format!(
        "n={} mean={mean:.1} p50={:.1} p95={:.1} max={:.1} ms",
        v.len(),
        pick(0.5),
        pick(0.95),
        pick(1.0)
    )
}

fn decode_ms(path: &std::path::Path, at: f64) -> Res<f64> {
    let t = Instant::now();
    let _ = showoff_record::poster(path, Duration::from_secs_f64(at))?;
    Ok(t.elapsed().as_secs_f64() * 1e3)
}

fn run(o: &Opts) -> Res<()> {
    let dir = std::env::temp_dir().join(format!("showoff-gop-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut totals: Vec<Totals> = o
        .intervals
        .iter()
        .map(|i| (*i, 0u64, 0.0f64, Vec::new(), Vec::new(), Vec::new()))
        .collect();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()?;
    for run in 0..o.runs {
        let mut args = vec!["child".to_owned(), "--secs".into(), o.secs.to_string()];
        if let Some(d) = o.display {
            args.extend(["--display".into(), d.to_string()]);
        }
        let mut child = Command::new(std::env::current_exe()?)
            .args(&args)
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().ok_or("no stdout")?;
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line)?;
        let id: u32 = line
            .trim()
            .strip_prefix("WINDOW ")
            .ok_or("child gave no window")?
            .parse()?;
        let mut recs = Vec::new();
        let mut paths: Vec<PathBuf> = Vec::new();
        for (k, interval) in o.intervals.iter().enumerate() {
            let filter = rt.block_on(showoff_capture::stream_filter(&Target::Window {
                window: id,
            }))?;
            if k == 0 {
                println!(
                    "run {run}: window {id} {}x{} px @{}x",
                    filter.width_px, filter.height_px, filter.scale
                );
            }
            let path = dir.join(format!("run{run}-gop{interval}.mp4"));
            let prepared = Recorder::prepare_tuned(
                RecordOptions {
                    filter,
                    codec: o.codec,
                    fps: 60,
                    system_audio: false,
                    mic: MicChoice::Off,
                    path: path.clone(),
                    countdown: Duration::ZERO,
                },
                Tuning {
                    key_frame_interval: Duration::from_secs_f64(*interval),
                },
            )?;
            paths.push(path);
            recs.push(prepared);
        }
        // Start them back to back; the child is still for its first 2 s.
        let started: Vec<_> = recs
            .into_iter()
            .map(|p| p.start(NoEvents))
            .collect::<Result<_, _>>()?;
        std::thread::sleep(Duration::from_secs_f64(o.secs));
        let finished: Vec<_> = started
            .into_iter()
            .map(|r| r.stop())
            .collect::<Result<_, _>>()?;
        let _ = child.wait();
        for ((interval, fin), slot) in o.intervals.iter().zip(&finished).zip(totals.iter_mut()) {
            let secs = fin.duration.as_secs_f64();
            let mbit = fin.bytes as f64 * 8.0 / secs / 1e6;
            println!(
                "  gop {interval:.2} s: {} frames, {:.2} s, {} bytes, {mbit:.2} Mbit/s, dropped {}",
                fin.frames, secs, fin.bytes, fin.dropped
            );
            slot.1 += fin.bytes;
            slot.2 += secs;
        }
        // Seeks: the same pseudo-random positions in every file.
        let dur = finished
            .iter()
            .map(|f| f.duration.as_secs_f64())
            .fold(f64::INFINITY, f64::min);
        let mut r: u64 = 0x9E37_79B9_7F4A_7C15 ^ run as u64;
        let positions: Vec<f64> = (0..o.seeks)
            .map(|_| {
                r ^= r << 13;
                r ^= r >> 7;
                r ^= r << 17;
                (r % 1_000_000) as f64 / 1e6 * (dur - 0.2)
            })
            .collect();
        for (path, slot) in paths.iter().zip(totals.iter_mut()) {
            let _ = decode_ms(path, 0.0)?; // warm the decoder and the file cache
            for at in &positions {
                slot.3.push(decode_ms(path, *at)?);
            }
            // Right on a key frame: the fixed cost of a decode.
            for k in 0..(dur.floor() as usize).min(8) {
                slot.5.push(decode_ms(path, k as f64)?);
            }
            // Scrub backwards from 1 s before the end, one 30 fps step at a time.
            let mut at = dur - 1.0;
            for _ in 0..30 {
                slot.4.push(decode_ms(path, at)?);
                at -= 1.0 / 30.0;
            }
        }
        for p in &paths {
            let _ = std::fs::remove_file(p);
        }
    }
    let _ = std::fs::remove_dir(&dir);
    println!("totals over {} run(s):", o.runs);
    let base_rate = totals.first().map(|t| t.1 as f64 / t.2).unwrap_or(1.0);
    for (interval, bytes, secs, seeks, scrub, on_key) in &mut totals {
        let rate = *bytes as f64 / *secs;
        println!(
            "  gop {interval:.2} s: {:.2} Mbit/s ({:+.1} % vs first)\n    seek random  {}\n    scrub back   {}\n    on key frame {}",
            rate * 8.0 / 1e6,
            (rate / base_rate - 1.0) * 100.0,
            stats(seeks),
            stats(scrub),
            stats(on_key)
        );
    }
    Ok(())
}
