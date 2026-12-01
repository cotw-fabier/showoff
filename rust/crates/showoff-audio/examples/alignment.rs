//! Decision 8's alignment check: plays quiet chirps through the default
//! output with [`Output`] while [`MicRecorder`] records the default input,
//! the way a voiceover does (mic paused at once, `resume_at` the host time
//! the speaker hears frame `F0`). If the timing is right, a chirp played at
//! source frame `F` sits at file frame `F - F0` (plus the air gap from
//! speaker to mic, about 0.3 to 0.6 ms on a laptop). The error is what a
//! voiceover take would be off by.
//!
//! The recording goes to a temp dir, is searched for the chirps in code
//! (never played) and deleted. Nothing leaves the machine.
//!
//! ```text
//! cargo run -p showoff-audio --example alignment -- [--amp 0.05] [--chirps 5] [--input <uid>]
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use showoff_audio::{MicRecorder, Output, OutputConfig, decode_mono_48k, probe};

const RATE: f64 = 48_000.0;
const CHIRP_FRAMES: usize = 4_800; // 100 ms
const FIRST: u64 = 48_000; // first chirp at 1 s
const SPACING: u64 = 33_600; // 0.7 s apart
const LEAD: u64 = 24_000; // the take starts 0.5 s before the first chirp

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let amp: f32 = arg(&args, "--amp").map_or(Ok(0.05), |s| s.parse())?;
    let n: u64 = arg(&args, "--chirps").map_or(Ok(5), |s| s.parse())?;
    let input = arg(&args, "--input");
    println!(
        "output: {:?}, input: {:?}, chirp peak {:.1} dBFS, {n} chirps",
        showoff_audio::default_output_device(),
        input.clone().or_else(showoff_audio::default_input_device),
        showoff_audio::amplitude_to_dbfs(amp)
    );
    let chirp = probe::chirp(RATE, CHIRP_FRAMES, 500.0, 4_000.0, amp);
    let starts: Vec<u64> = (0..n).map(|k| FIRST + k * SPACING).collect();
    let end = starts.last().copied().unwrap_or(FIRST) + CHIRP_FRAMES as u64 + 24_000;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("loopback.m4a");
    let rec = MicRecorder::start_paused(input.as_deref(), &path, |_| {})?;

    let src_chirp = chirp.clone();
    let src_starts = starts.clone();
    let cursor = Arc::new(AtomicU64::new(0));
    let c = cursor.clone();
    let out = Output::start_with(OutputConfig::default(), move |buf: &mut [f32], ch| {
        for f in buf.chunks_mut(ch as usize) {
            let i = c.fetch_add(1, Ordering::Relaxed);
            let v = src_starts
                .iter()
                .find(|&&s| i >= s && i < s + CHIRP_FRAMES as u64)
                .map_or(0.0, |&s| src_chirp[(i - s) as usize]);
            f.fill(v);
        }
    })?;
    println!(
        "output latency {:.2} ms, input latency {:.2} ms",
        out.output_latency_ns() as f64 / 1e6,
        rec.input_latency_ns() as f64 / 1e6
    );

    // Gate the take at the moment the speaker plays frame F0, as `-1` does.
    let f0 = FIRST - LEAD;
    let t0 = Instant::now();
    let gate = loop {
        if let Some(h) = out.host_ns_of_frame(f0) {
            break h;
        }
        if t0.elapsed() > Duration::from_secs(2) {
            return Err("the output clock never started".into());
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    rec.resume_at(gate);

    // While each chirp plays, note when the output says it is heard (for
    // the second, host-time based estimate) and watch for underruns.
    let mut heard = vec![None; starts.len()];
    while out.played_frames() < end {
        let p = out.played_frames();
        for (k, &s) in starts.iter().enumerate() {
            if heard[k].is_none() && p + 2_400 >= s {
                heard[k] = out.host_ns_of_frame(s);
            }
        }
        if t0.elapsed() > Duration::from_secs(20) {
            return Err("playback stalled".into());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let underruns = out.underruns();
    drop(out);
    let take = rec.stop()?;
    let gate_err_us = take
        .first_sample_host_ns
        .map(|h| (h as f64 - take.input_latency_ns as f64 - gate as f64) / 1e3);
    println!(
        "take: {} us, {} segment(s), first sample's sound vs gate {:?} us, output underruns {underruns}",
        take.duration_us,
        take.segments.len(),
        gate_err_us
    );

    let rec_audio = decode_mono_48k(&path)?;
    drop(dir); // the recording is gone from here on

    let mut errs = Vec::new();
    println!(" chirp  expected@  found@      score  error(file)  error(host)");
    for (k, &s) in starts.iter().enumerate() {
        let want = (s - f0) as f64;
        let from = (want as usize).saturating_sub(9_600);
        let to = want as usize + 9_600;
        let Some(f) = probe::find(&rec_audio, &chirp, from, to) else {
            println!("{k:>6}  {want:>9.0}  not found (silent?)");
            continue;
        };
        let err_file_ms = (f.index - want) / RATE * 1e3;
        let err_host_ms = heard[k].and_then(|h| {
            let i = f.index.floor() as u64;
            take.sound_host_ns(i)
                .map(|c| (c as f64 + (f.index - i as f64) / RATE * 1e9 - h as f64) / 1e6)
        });
        println!(
            "{k:>6}  {want:>9.0}  {:>9.2}  {:>6.3}  {err_file_ms:>+8.2} ms  {}",
            f.index,
            f.score,
            err_host_ms.map_or("-".into(), |e| format!("{e:>+8.2} ms"))
        );
        if f.score >= 0.05 {
            errs.push(err_file_ms);
        }
    }
    if errs.is_empty() {
        println!("no chirp found: no acoustic path (muted, headphones?)");
        return Ok(());
    }
    if errs.len() < starts.len() {
        println!("only {} of {} chirps found", errs.len(), starts.len());
    }
    let mean = errs.iter().sum::<f64>() / errs.len() as f64;
    let (lo, hi) = errs
        .iter()
        .fold((f64::MAX, f64::MIN), |(a, b), &e| (a.min(e), b.max(e)));
    println!(
        "alignment error over {} chirps: mean {mean:+.2} ms, range {lo:+.2} .. {hi:+.2} ms \
         (positive = the take lands late; includes ~0.5 ms of air)",
        errs.len()
    );
    Ok(())
}
