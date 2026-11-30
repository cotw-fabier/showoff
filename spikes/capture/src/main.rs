//! capture-spike: wave 20261130141126 package -3 (spikes 4 and 5).
//!
//!   capture-spike perm
//!   capture-spike displays
//!   capture-spike record out=out/a.mp4 secs=10 container=mp4|mov|seg audio=1 mic=1 input=out/a.soit
//!   capture-spike screc  out=out/b.mp4 secs=10 audio=1 mic=1
//!   capture-spike skew
//!   capture-spike cursor png=out/cursor.png
//!   capture-spike dump out/a.soit [pngs=out]

mod input;
mod mux;
mod record;
mod screc;
mod skew;
mod sys;

use record::Args;

fn main() {
    let mut argv = std::env::args().skip(1);
    let cmd = argv.next().unwrap_or_default();
    let mut args = Args::new();
    let mut pos = Vec::new();
    for a in argv {
        match a.split_once('=') {
            Some((k, v)) => {
                args.insert(k.to_string(), v.to_string());
            }
            None => pos.push(a),
        }
    }
    let r: Result<(), String> = match cmd.as_str() {
        "perm" => {
            unsafe {
                println!("CGPreflightScreenCaptureAccess = {}", sys::CGPreflightScreenCaptureAccess());
                println!("CGPreflightListenEventAccess   = {}", sys::CGPreflightListenEventAccess());
                println!("CGPreflightPostEventAccess     = {}", sys::CGPreflightPostEventAccess());
                println!("AXIsProcessTrusted             = {}", sys::AXIsProcessTrusted());
                if args.contains_key("request") {
                    println!("CGRequestScreenCaptureAccess   = {}", sys::CGRequestScreenCaptureAccess());
                }
                if args.contains_key("taps") {
                    for (name, m) in [("mouse-only", input::mouse_mask()), ("keyboard", input::key_mask())] {
                        let sh = input::Shared::new(None);
                        sh.keep_log.store(true, std::sync::atomic::Ordering::Relaxed);
                        let t = input::start_tap(sh.clone(), m);
                        let created = t.created;
                        std::thread::sleep(std::time::Duration::from_millis(record::arg(&args, "listen_ms", 1500)));
                        t.stop();
                        println!("listen-only CGEventTap ({name}): created={created} events_seen={}", sh.log.lock().unwrap().len());
                    }
                }
            }
            Ok(())
        }
        "displays" => {
            match screencapturekit::prelude::SCShareableContent::get() {
                Ok(c) => {
                    for (i, d) in c.displays().iter().enumerate() {
                        let di = sys::display_info(d.display_id());
                        println!(
                            "[{i}] id={} origin=({},{}) points={}x{} pixels={}x{} hz={} builtin={} main={}",
                            di.id, di.bounds.origin.x, di.bounds.origin.y, di.bounds.size.width, di.bounds.size.height, di.px_w, di.px_h, di.hz, di.builtin, di.main
                        );
                    }
                    Ok(())
                }
                Err(e) => Err(format!("SCShareableContent: {e}")),
            }
        }
        "record" => record::run(&args),
        "screc" => screc::run(&args),
        "skew" => skew::run(&args),
        "motion" => skew::motion(&args),
        "cursor" if args.contains_key("bench") => {
            input::bench_cursor();
            Ok(())
        }
        "cursor" => {
            match input::current_system_cursor() {
                Some(c) => {
                    println!("currentSystemCursor id={:016x} hot=({},{}) size_pt=({},{})", c.id, c.hot.0, c.hot.1, c.size.0, c.size.1);
                    if let (Some(p), Some(png)) = (args.get("png"), input::tiff_to_png(&c.tiff)) {
                        let _ = std::fs::write(p, &png);
                        println!("wrote {p} ({} bytes)", png.len());
                    }
                }
                None => println!("currentSystemCursor = nil"),
            }
            Ok(())
        }
        "dump" => {
            let path = pos.first().cloned().unwrap_or_default();
            let stdout = std::io::stdout();
            let mut lock = stdout.lock();
            match input::dump(&path, &mut lock, args.get("pngs").map(|s| s.as_str())) {
                Ok((n, tail)) => {
                    eprintln!("{n} records, {tail} trailing bytes ignored");
                    Ok(())
                }
                Err(e) => Err(e.to_string()),
            }
        }
        _ => Err("usage: capture-spike perm|displays|record|screc|skew|cursor|dump [key=value ...]".into()),
    };
    if let Err(e) = r {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
    }
}
