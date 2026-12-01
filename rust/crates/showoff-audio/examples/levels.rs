//! Live mic and system audio levels from a ScreenCaptureKit stream, about 15
//! a second, the way the recorder feeds `record.levels`.
//!
//! ```text
//! cargo run -p showoff-audio --example levels [-- --secs 5] [--device <uid>] [--no-system]
//! ```
//! Privacy: nothing is stored or written; each buffer is reduced to a peak.

use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use screencapturekit::cm::CMSampleBuffer;
use screencapturekit::prelude::*;
use showoff_audio::PeakMeter;

#[derive(Default)]
struct Meters {
    mic: PeakMeter,
    system: PeakMeter,
    errors: u64,
}

fn bar(db: Option<f32>) -> String {
    match db {
        None => format!("{:>7} {:<30}", "--", ""),
        Some(v) => {
            let n = ((v + 60.0) / 2.0).clamp(0.0, 30.0) as usize;
            format!("{v:>7.1} {:<30}", "#".repeat(n))
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let get = |k: &str| {
        args.iter()
            .position(|a| a == k)
            .and_then(|i| args.get(i + 1))
    };
    let secs = get("--secs")
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(5.0);
    let device = get("--device").cloned();
    let system = !args.iter().any(|a| a == "--no-system");
    println!(
        "mic permission: {}",
        showoff_audio::mic_permission().as_str()
    );

    let content = SCShareableContent::get().map_err(|e| format!("shareable content: {e}"))?;
    // A display if one is awake; with every display asleep SCK lists none,
    // and any window will do (only the audio matters here).
    let filter = match content.displays().into_iter().next() {
        Some(display) => SCContentFilter::create()
            .with_display(&display)
            .with_excluding_windows(&[])
            .build(),
        None => {
            let window = content
                .windows()
                .into_iter()
                .next()
                .ok_or("no display and no window")?;
            println!("no display listed (asleep?); using a window filter");
            // A window filter needs CoreGraphics' connection initialised,
            // which a plain CLI has not done yet.
            #[link(name = "CoreGraphics", kind = "framework")]
            unsafe extern "C" {
                fn CGMainDisplayID() -> u32;
            }
            // SAFETY: no preconditions; called for its side effect.
            let _ = unsafe { CGMainDisplayID() };
            SCContentFilter::create().with_window(&window).build()
        }
    }
    .map_err(|e| format!("filter: {e}"))?;
    let mut cfg = SCStreamConfiguration::new()
        .with_width(320)
        .with_height(180)
        .with_fps(5)
        .with_captures_audio(system)
        .with_excludes_current_process_audio(true)
        .with_sample_rate(48000)
        .with_channel_count(2)
        .with_captures_microphone(true)
        .map_err(|e| e.to_string())?;
    if let Some(d) = &device {
        cfg = cfg
            .with_microphone_capture_device_id(d)
            .map_err(|e| e.to_string())?;
    }
    let meters = Arc::new(Mutex::new(Meters::default()));
    let queue = DispatchQueue::new("showoff.audio.levels", DispatchQoS::UserInteractive);
    let mut stream = SCStream::new(&filter, &cfg).map_err(|e| format!("SCStream::new: {e}"))?;
    let mut kinds = vec![SCStreamOutputType::Microphone];
    if system {
        kinds.push(SCStreamOutputType::Audio);
    }
    for kind in kinds {
        let m = meters.clone();
        stream
            .add_output_handler_with_queue(
                move |sb: CMSampleBuffer, t: SCStreamOutputType| {
                    let r = showoff_audio::with_pcm(&sb, |info, bufs| info.format.peak(bufs));
                    let mut m = m.lock();
                    match r {
                        Ok(a) if t == SCStreamOutputType::Microphone => m.mic.push_amplitude(a),
                        Ok(a) => m.system.push_amplitude(a),
                        Err(_) => m.errors += 1,
                    }
                },
                kind,
                Some(&queue),
            )
            .map_err(|e| format!("add handler: {e}"))?;
    }
    stream
        .start_capture()
        .map_err(|e| format!("start_capture: {e}"))?;
    println!("{:>6}  {:<38}  {:<38}", "t", "mic dBFS", "system dBFS");
    let t0 = Instant::now();
    let mut lines = 0;
    while t0.elapsed().as_secs_f64() < secs {
        std::thread::sleep(Duration::from_millis(66));
        let (mic, sys) = {
            let mut m = meters.lock();
            (m.mic.take_dbfs(), m.system.take_dbfs())
        };
        lines += 1;
        // Print every 3rd reading (5 a second) to keep the output short.
        if lines % 3 == 0 {
            println!(
                "{:>6.2}  {}  {}",
                t0.elapsed().as_secs_f64(),
                bar(mic),
                bar(sys)
            );
        }
    }
    stream
        .stop_capture()
        .map_err(|e| format!("stop_capture: {e}"))?;
    println!("decode errors: {}", meters.lock().errors);
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
