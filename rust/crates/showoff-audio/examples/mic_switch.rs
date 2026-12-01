//! Decision 5 experiment: can ScreenCaptureKit's microphone output switch
//! device mid-stream, and is it on the host clock?
//!
//! ```text
//! cargo run -p showoff-audio --example mic_switch -- list
//! cargo run -p showoff-audio --example mic_switch -- switch <uid-a> <uid-b> [<uid-c> ...] [--secs 3]
//! cargo run -p showoff-audio --example mic_switch -- follow [--secs 30]
//! ```
//!
//! `switch` starts an `SCStream` (tiny display video + microphone) on the
//! first device, then calls `updateConfiguration` with each next device
//! after `--secs`. `follow` sets no device and prints whenever the system
//! default input changes, so a person can change it in System Settings and
//! watch whether the samples follow.
//!
//! Privacy: no audio is stored or written anywhere. Each buffer is reduced to
//! a timestamp, a frame count, a format and a peak level, then dropped.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use screencapturekit::audio_devices::AudioInputDevice;
use screencapturekit::cm::CMSampleBuffer;
use screencapturekit::prelude::*;

fn host_ns() -> u64 {
    showoff_audio::host_time_ns()
}

fn cm_ns(value: i64, timescale: i32) -> Option<u64> {
    if timescale <= 0 || value < 0 {
        return None;
    }
    Some((value as i128 * 1_000_000_000 / timescale as i128) as u64)
}

#[derive(Default)]
struct Stats {
    t0: u64,
    mic_buffers: u64,
    mic_frames: u64,
    mic_last_pts_end: Option<u64>,
    mic_last_fmt: Option<(u32, u32, bool, u32)>,
    mic_lat_min: i64,
    mic_lat_max: i64,
    mic_peak_db: f32,
    video_frames: u64,
    video_last_pts: Option<u64>,
    video_last_arrival: Option<u64>,
    mic_last_pts: Option<u64>,
    mic_last_arrival: Option<u64>,
    events: Vec<String>,
    norm: showoff_audio::MicNormalizer,
    norm_first: Option<u64>,
    norm_frames: u64,
    norm_silence: u64,
    norm_breaks: u64,
}

fn lock(s: &Mutex<Stats>) -> MutexGuard<'_, Stats> {
    s.lock().unwrap_or_else(|e| e.into_inner())
}

fn on_mic(st: &Mutex<Stats>, sb: CMSampleBuffer) {
    let arrival = host_ns();
    let pts = sb.presentation_timestamp();
    let n = sb.num_samples().max(0) as u64;
    let fd = sb.format_description();
    let rate = fd
        .as_ref()
        .and_then(|f| f.audio_sample_rate())
        .unwrap_or(0.0);
    let ch = fd
        .as_ref()
        .and_then(|f| f.audio_channel_count())
        .unwrap_or(0);
    let float = fd.as_ref().map(|f| f.audio_is_float()).unwrap_or(false);
    let bits = fd
        .as_ref()
        .and_then(|f| f.audio_bits_per_channel())
        .unwrap_or(0);
    let pk = showoff_audio::buffer_level_dbfs(&sb).unwrap_or(showoff_audio::SILENCE_DBFS);
    let layout = showoff_audio::buffer_info(&sb).map(|i| i.format);
    let mut s = lock(st);
    let t0 = s.t0;
    let rel = |t: u64, t0: u64| (t as i64 - t0 as i64) as f64 / 1e6;
    let Some(pts_ns) = cm_ns(pts.value, pts.timescale) else {
        s.events.push(format!(
            "t={:8.1}ms mic buffer with invalid pts value={} scale={}",
            rel(arrival, t0),
            pts.value,
            pts.timescale
        ));
        return;
    };
    if s.mic_buffers == 0 {
        s.events.push(format!(
            "t={:8.1}ms first mic buffer: pts={} ns (timescale {}), arrival host_ns={}, arrival-pts={:.2} ms",
            rel(arrival, t0),
            pts_ns,
            pts.timescale,
            arrival,
            (arrival as i64 - pts_ns as i64) as f64 / 1e6
        ));
    }
    let fmt = (rate as u32, ch, float, bits);
    if s.mic_last_fmt != Some(fmt) {
        s.events.push(format!(
            "t={:8.1}ms mic format: {} Hz, {} ch, {}, {} bit, {} frames/buffer",
            rel(arrival, t0),
            fmt.0,
            fmt.1,
            if float { "float" } else { "int" },
            fmt.3,
            n
        ));
        s.events.push(format!("            layout {layout:?}"));
        s.mic_last_fmt = Some(fmt);
    }
    if let Some(prev_end) = s.mic_last_pts_end {
        let gap = pts_ns as i64 - prev_end as i64;
        if gap.abs() > 5_000_000 {
            s.events.push(format!(
                "t={:8.1}ms mic pts gap {:+.1} ms (prev end {} -> pts {})",
                rel(arrival, t0),
                gap as f64 / 1e6,
                prev_end,
                pts_ns
            ));
        }
    }
    let dur = if rate > 0.0 {
        (n as f64 * 1e9 / rate) as u64
    } else {
        0
    };
    s.mic_last_pts_end = Some(pts_ns + dur);
    if let Some(prev) = s.mic_last_arrival {
        let d = arrival as i64 - prev as i64;
        if d > 100_000_000 {
            s.events.push(format!(
                "t={:8.1}ms mic delivery stall {:.1} ms",
                rel(arrival, t0),
                d as f64 / 1e6
            ));
        }
    }
    let lat = arrival as i64 - pts_ns as i64;
    if s.mic_buffers == 0 {
        s.mic_lat_min = lat;
        s.mic_lat_max = lat;
    }
    s.mic_lat_min = s.mic_lat_min.min(lat);
    s.mic_lat_max = s.mic_lat_max.max(lat);
    s.mic_peak_db = s.mic_peak_db.max(pk);
    s.mic_buffers += 1;
    s.mic_frames += n;
    s.mic_last_pts = Some(pts_ns);
    s.mic_last_arrival = Some(arrival);
    let expect = s.norm.next_host_ns();
    match s.norm.push_sample_buffer(&sb) {
        Ok(Some(c)) => {
            if s.norm_first.is_none() {
                s.norm_first = Some(c.host_ns);
            }
            if expect.is_some_and(|e| e != c.host_ns) {
                s.norm_breaks += 1;
            }
            if c.silence_frames > 0 || c.dropped_frames > 0 || c.format_changed {
                s.events.push(format!(
                    "t={:8.1}ms normaliser: +{} silence frames ({:.1} ms), -{} dropped, format_changed={}",
                    rel(arrival, t0),
                    c.silence_frames,
                    c.silence_frames as f64 / 48.0,
                    c.dropped_frames,
                    c.format_changed
                ));
            }
            s.norm_frames += c.samples.len() as u64;
            s.norm_silence += c.silence_frames as u64;
        }
        Ok(None) => {}
        Err(e) => s.events.push(format!("normaliser error: {e}")),
    }
}

fn on_screen(st: &Mutex<Stats>, sb: CMSampleBuffer) {
    let arrival = host_ns();
    let pts = sb.presentation_timestamp();
    let mut s = lock(st);
    if let Some(p) = cm_ns(pts.value, pts.timescale) {
        if s.video_frames == 0 {
            let t0 = s.t0;
            s.events.push(format!(
                "t={:8.1}ms first video frame: pts={} ns (timescale {}), arrival-pts={:.2} ms",
                (arrival as i64 - t0 as i64) as f64 / 1e6,
                p,
                pts.timescale,
                (arrival as i64 - p as i64) as f64 / 1e6
            ));
        }
        s.video_frames += 1;
        s.video_last_pts = Some(p);
        s.video_last_arrival = Some(arrival);
    }
}

fn print_devices() -> Vec<AudioInputDevice> {
    let devs = AudioInputDevice::list();
    println!("AVFoundation audio inputs (SCK microphoneCaptureDeviceID values):");
    for d in &devs {
        println!(
            "  {}{} | {}",
            if d.is_default { "* " } else { "  " },
            d.id,
            d.name
        );
    }
    devs
}

fn report(st: &Mutex<Stats>, label: &str, since: &mut (u64, u64)) {
    let mut s = lock(st);
    for e in s.events.drain(..) {
        println!("  {e}");
    }
    let (b0, f0) = *since;
    let skew = match (
        s.video_last_pts,
        s.video_last_arrival,
        s.mic_last_pts,
        s.mic_last_arrival,
    ) {
        (Some(vp), Some(va), Some(mp), Some(ma)) => {
            // Both offsets are arrival - pts on the same host clock; if the
            // pts are on the host clock the two lags are small and similar.
            format!(
                "video lag {:.1} ms, mic lag {:.1} ms",
                (va as i64 - vp as i64) as f64 / 1e6,
                (ma as i64 - mp as i64) as f64 / 1e6
            )
        }
        _ => "n/a".into(),
    };
    println!(
        "  [{label}] mic buffers +{} frames +{} (total {} / {}), lag min/max {:.1}/{:.1} ms, peak {:.1} dBFS, video frames {}, {}",
        s.mic_buffers - b0,
        s.mic_frames - f0,
        s.mic_buffers,
        s.mic_frames,
        s.mic_lat_min as f64 / 1e6,
        s.mic_lat_max as f64 / 1e6,
        s.mic_peak_db,
        s.video_frames,
        skew
    );
    if let (Some(first), Some(next)) = (s.norm_first, s.norm.next_host_ns()) {
        println!(
            "  [{label}] normalised 48k mono: {} frames = {:.1} ms, timeline {:.1} ms, silence {:.1} ms, breaks {}",
            s.norm_frames,
            s.norm_frames as f64 / 48.0,
            (next - first) as f64 / 1e6,
            s.norm_silence as f64 / 48.0,
            s.norm_breaks
        );
    }
    s.mic_peak_db = f32::NEG_INFINITY;
    *since = (s.mic_buffers, s.mic_frames);
}

fn base_config(device: Option<&str>) -> Result<SCStreamConfiguration, String> {
    let mut cfg = SCStreamConfiguration::new()
        .with_width(320)
        .with_height(180)
        .with_shows_cursor(false)
        .with_fps(10)
        .with_queue_depth(5)
        .with_sample_rate(48000)
        .with_channel_count(1)
        .with_captures_microphone(true)
        .map_err(|e| e.to_string())?;
    if let Some(d) = device {
        cfg = cfg
            .with_microphone_capture_device_id(d)
            .map_err(|e| e.to_string())?;
    }
    Ok(cfg)
}

fn start(device: Option<&str>) -> Result<(SCStream, Arc<Mutex<Stats>>), String> {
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
    let cfg = base_config(device)?;
    let st = Arc::new(Mutex::new(Stats {
        t0: host_ns(),
        mic_peak_db: f32::NEG_INFINITY,
        ..Default::default()
    }));
    let queue = DispatchQueue::new("showoff.audio.mic_switch", DispatchQoS::UserInteractive);
    let mut stream = SCStream::new(&filter, &cfg).map_err(|e| format!("SCStream::new: {e}"))?;
    let s1 = st.clone();
    stream
        .add_output_handler_with_queue(
            move |sb: CMSampleBuffer, _t: SCStreamOutputType| on_mic(&s1, sb),
            SCStreamOutputType::Microphone,
            Some(&queue),
        )
        .map_err(|e| format!("add mic handler: {e}"))?;
    let s2 = st.clone();
    stream
        .add_output_handler_with_queue(
            move |sb: CMSampleBuffer, _t: SCStreamOutputType| on_screen(&s2, sb),
            SCStreamOutputType::Screen,
            Some(&queue),
        )
        .map_err(|e| format!("add screen handler: {e}"))?;
    let t = Instant::now();
    stream
        .start_capture()
        .map_err(|e| format!("start_capture: {e}"))?;
    println!(
        "start_capture returned in {:.1} ms (device {:?})",
        t.elapsed().as_secs_f64() * 1e3,
        device
    );
    Ok((stream, st))
}

fn run_phase(st: &Mutex<Stats>, label: &str, secs: f64, since: &mut (u64, u64)) {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(500));
        report(st, label, since);
    }
}

fn switch(devices: &[String], secs: f64) -> Result<(), String> {
    let first = devices.first().ok_or("need at least one device uid")?;
    let (stream, st) = start(Some(first))?;
    let mut since = (0, 0);
    run_phase(&st, first, secs, &mut since);
    for d in &devices[1..] {
        let cfg = base_config(Some(d))?;
        let t_call = host_ns();
        {
            lock(&st)
                .events
                .push(format!("--- updateConfiguration -> {d}"));
        }
        let r = stream.update_configuration(&cfg);
        let took = (host_ns() - t_call) as f64 / 1e6;
        let rel = (t_call as i64 - lock(&st).t0 as i64) as f64 / 1e6;
        println!("updateConfiguration({d}) at t={rel:.1}ms returned {r:?} after {took:.1} ms");
        run_phase(&st, d, secs, &mut since);
    }
    let r = stream.stop_capture();
    println!("stop_capture: {r:?}");
    report(&st, "end", &mut since);
    Ok(())
}

fn follow(secs: f64) -> Result<(), String> {
    let (stream, st) = start(None)?;
    let mut since = (0, 0);
    let mut last_default = AudioInputDevice::default_device().map(|d| d.id);
    println!("system default input at start: {last_default:?}");
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(500));
        let now = AudioInputDevice::default_device().map(|d| d.id);
        if now != last_default {
            lock(&st)
                .events
                .push(format!("--- system default input changed to {now:?}"));
            last_default = now;
        }
        report(&st, "follow", &mut since);
    }
    let r = stream.stop_capture();
    println!("stop_capture: {r:?}");
    report(&st, "end", &mut since);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut secs = None;
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--secs" {
            secs = it.next().and_then(|s| s.parse::<f64>().ok());
        } else {
            rest.push(a.clone());
        }
    }
    let r = match rest.first().map(String::as_str) {
        Some("list") | None => {
            print_devices();
            Ok(())
        }
        Some("switch") => {
            print_devices();
            switch(&rest[1..], secs.unwrap_or(3.0))
        }
        Some("follow") => {
            print_devices();
            follow(secs.unwrap_or(30.0))
        }
        Some(other) => Err(format!("unknown command {other}")),
    };
    if let Err(e) = r {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
