//! `screc`: the same display stream recorded by `SCRecordingOutput`
//! (macOS 15+), for comparison with the AVAssetWriter path.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use screencapturekit::prelude::*;
use screencapturekit::recording_output::{
    RecordingCallbacks, SCRecordingOutput, SCRecordingOutputCodec, SCRecordingOutputConfiguration,
    SCRecordingOutputFileType,
};

use crate::record::{arg, args_s, install_signals, pick_display, Args, STOP};
use crate::sys::{self, host_ns};

pub fn run(a: &Args) -> Result<(), String> {
    install_signals();
    let out = args_s(a, "out", "out/screc.mp4");
    let secs: f64 = arg(a, "secs", 10.0);
    let mov = args_s(a, "container", "mp4") == "mov";
    let want_audio = arg(a, "audio", 0) == 1;
    let want_mic = arg(a, "mic", 0) == 1;
    let _ = std::fs::remove_file(&out);

    let t_call = host_ns();
    let content = SCShareableContent::get().map_err(|e| e.to_string())?;
    let t_content = host_ns();
    let display = pick_display(&content, &args_s(a, "display", "main"))?;
    let di = sys::display_info(display.display_id());
    let filter = SCContentFilter::create()
        .with_display(&display)
        .with_excluding_windows(&[])
        .build()
        .map_err(|e| e.to_string())?;
    let mut cfg = SCStreamConfiguration::new()
        .with_width(di.px_w as u32)
        .with_height(di.px_h as u32)
        .with_pixel_format(PixelFormat::YCbCr_420v)
        .with_shows_cursor(false)
        .with_fps(60)
        .with_queue_depth(8);
    if want_audio || want_mic {
        cfg = cfg.with_captures_audio(want_audio).with_sample_rate(48000).with_channel_count(2).with_excludes_current_process_audio(true);
    }
    if want_mic {
        cfg = cfg.with_captures_microphone(true).map_err(|e| e.to_string())?;
    }

    let rc = SCRecordingOutputConfiguration::new()
        .map_err(|e| e.to_string())?
        .with_output_url(&PathBuf::from(&out))
        .map_err(|e| format!("{e:?}"))?
        .with_video_codec(SCRecordingOutputCodec::HEVC)
        .with_output_file_type(if mov { SCRecordingOutputFileType::MOV } else { SCRecordingOutputFileType::MP4 });
    println!(
        "available codecs: {:?}; available file types: {:?}",
        rc.available_video_codecs().iter().map(|c| c.identifier().to_string()).collect::<Vec<_>>(),
        rc.available_output_file_types().iter().map(|c| c.identifier().to_string()).collect::<Vec<_>>()
    );
    println!("configured codec={:?} file_type={:?}", rc.video_codec(), rc.output_file_type());

    let started = Arc::new(AtomicU64::new(0));
    let finished = Arc::new(AtomicU64::new(0));
    let (s2, f2) = (started.clone(), finished.clone());
    let cb = RecordingCallbacks::new()
        .on_start(move || {
            s2.store(host_ns(), Ordering::SeqCst);
        })
        .on_fail(|e| println!("recordingOutput didFail: {e}"))
        .on_finish(move || {
            f2.store(host_ns(), Ordering::SeqCst);
        });
    let ro = SCRecordingOutput::new_with_delegate(&rc, cb).ok_or("SCRecordingOutput::new failed")?;
    let stream = SCStream::new(&filter, &cfg).map_err(|e| e.to_string())?;
    let t_add = host_ns();
    stream.add_recording_output(&ro).map_err(|e| format!("add_recording_output: {e}"))?;
    stream.start_capture().map_err(|e| format!("start_capture: {e}"))?;
    let t_started = host_ns();
    let u0 = sys::usage();

    let wall0 = std::time::Instant::now();
    let mut next = 1.0;
    let mut announced = false;
    let mut max_fp = 0;
    while !STOP.load(Ordering::SeqCst) && wall0.elapsed().as_secs_f64() < secs {
        let s = started.load(Ordering::SeqCst);
        if s != 0 && !announced {
            announced = true;
            let unix_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as f64;
            println!("FIRST_FRAME_UNIX_MS {}", unix_ms - (host_ns() - s) as f64 / 1e6);
        }
        let el = wall0.elapsed().as_secs_f64();
        if el >= next {
            next += 1.0;
            let d = ro.recorded_duration();
            let u = sys::usage();
            max_fp = max_fp.max(u.footprint);
            println!(
                "t={el:5.1}s recordedDuration={:.3}s recordedFileSize={} file_bytes_on_disk={} footprint_mb={:.1}",
                if d.timescale != 0 { d.value as f64 / d.timescale as f64 } else { 0.0 },
                ro.recorded_file_size(),
                std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0),
                u.footprint as f64 / 1048576.0
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let u1 = sys::usage();
    let wall = wall0.elapsed().as_secs_f64();
    let t_stop = host_ns();
    let rm = stream.remove_recording_output(&ro);
    let t_removed = host_ns();
    let st = stream.stop_capture();
    // didFinish may arrive slightly after removal returns
    for _ in 0..200 {
        if finished.load(Ordering::SeqCst) != 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let ms = |a: u64, b: u64| (b as f64 - a as f64) / 1e6;
    println!("--- result");
    println!("remove_recording_output={rm:?} stop_capture={st:?}");
    println!("out={out} bytes={}", std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0));
    let s = started.load(Ordering::SeqCst);
    let f = finished.load(Ordering::SeqCst);
    println!(
        "START latency ms: shareable_content={:.1} add_output+start_capture={:.1} call->recordingOutputDidStartRecording={:.1} (excluding shareable_content {:.1})",
        ms(t_call, t_content),
        ms(t_add, t_started),
        if s != 0 { ms(t_call, s) } else { -1.0 },
        if s != 0 { ms(t_content, s) } else { -1.0 }
    );
    println!(
        "STOP latency ms: remove_recording_output returned={:.1} stop-call->recordingOutputDidFinishRecording={:.1}",
        ms(t_stop, t_removed),
        if f != 0 { ms(t_stop, f) } else { -1.0 }
    );
    println!(
        "CPU: {:.2} cpu-s over {:.2} wall-s = {:.1}% of one core; footprint_mb max={:.1}",
        u1.cpu_s - u0.cpu_s,
        wall,
        (u1.cpu_s - u0.cpu_s) * 100.0 / wall,
        max_fp as f64 / 1048576.0
    );
    Ok(())
}
