//! Spike 1 end to end, real recordings: import each file given on the command line (package -3's
//! ScreenCaptureKit + AVAssetWriter HEVC files), report what the engine sees, decode every frame,
//! read every audio stream, and place the clip on a timeline to see how audio is exposed.
use craft_spike::*;
use filmcraft_media::FrameRequest;
use filmcraft_project::ItemId;
use filmcraft_time::{TICKS_PER_SECOND, Tick};
use serde_json::json;
use std::time::Instant;

fn main() {
    filmcraft_codecs::hw::set_hardware_decoding(true);
    for path in std::env::args().skip(1) {
        println!("\n=== {} ===", path.rsplit('/').next().unwrap_or(&path));
        let mut s = session();
        let t = Instant::now();
        let r = match s.execute("file.import", json!({"paths": [path]})) {
            Ok(r) => r,
            Err(e) => {
                println!("file.import FAILED: {e}");
                continue;
            }
        };
        let Some(id) = r["items"].get(0).and_then(|v| v.as_u64()) else {
            println!("file.import returned no item: {r}");
            continue;
        };
        let item = ItemId(id);
        let info = s.project.item(item).unwrap().as_media().unwrap().info.clone();
        let dur_s = info.duration.0 as f64 / TICKS_PER_SECOND as f64;
        println!("file.import ok in {:.1} ms: container={:?} duration={dur_s:.4} s", ms(t), info.container);
        match &info.video {
            Some(v) => println!("video: {}x{} codec={:?} frame_rate={:?} pixel_format={:?} bitrate={:?}", v.width, v.height, v.codec, v.frame_rate, v.pixel_format, v.bitrate),
            None => println!("video: none"),
        }
        println!("audio_streams ({}): {:?}", info.audio_streams.len(), info.audio_streams);

        // Every source frame: ask at 480 Hz and note each time the returned frame changes
        // (`VideoFrame::pts` is always 0 here, so identity of the cached Arc is used instead).
        let src = s.source(item).expect("source");
        let steps = (dur_s * 480.0).ceil() as i64;
        let (mut changes, mut ok, mut errs, mut first_err, mut last_ok) = (Vec::<f64>::new(), 0u32, 0u32, None, -1.0f64);
        let mut prev: Option<std::sync::Arc<filmcraft_frame::VideoFrame>> = None;
        let t = Instant::now();
        for i in 0..steps {
            let at = i as f64 / 480.0;
            match src.video_frame(FrameRequest::full(Tick(i * TICKS_PER_SECOND / 480))) {
                Ok(f) => {
                    ok += 1;
                    last_ok = at;
                    if prev.as_ref().is_none_or(|p| !std::sync::Arc::ptr_eq(p, &f)) {
                        changes.push(at);
                    }
                    prev = Some(f);
                }
                Err(e) => {
                    errs += 1;
                    if first_err.is_none() {
                        first_err = Some((at, e.to_string()));
                    }
                }
            }
        }
        let el = t.elapsed().as_secs_f64();
        let gaps: Vec<f64> = changes.windows(2).map(|w| (w[1] - w[0]) * 1000.0).collect();
        let (gmin, gmax) = (gaps.iter().cloned().fold(f64::MAX, f64::min), gaps.iter().cloned().fold(0.0, f64::max));
        println!("decode: {ok}/{steps} requests ok, {errs} failed; frame changes seen = {}; {:.0} frames/s decoded; gap between changes min/max = {gmin:.2}/{gmax:.2} ms; last change at {:.4} s; last ok request at {last_ok:.4} s", changes.len(), changes.len() as f64 / el, changes.last().copied().unwrap_or(-1.0));
        let name = path.rsplit('/').next().unwrap_or("x");
        std::fs::write(out(&format!("realmedia_{name}.changes.txt")), changes.iter().map(|c| format!("{c:.5}\n")).collect::<String>()).expect("write");
        println!("first error: {first_err:?}");
        println!("decode hardware stats: {}", exec(&mut s, "perf.stats", json!({}))["decode"]["hardware"]);

        // Audio: one second from the middle of each stream.
        for i in 0..info.audio_streams.len() {
            match src.audio_stream(i, 48000, 48000, 48000) {
                Ok(b) => {
                    let rms: Vec<String> = b.channels.iter().map(|c| format!("{:.5}", (c.iter().map(|x| x * x).sum::<f32>() / c.len().max(1) as f32).sqrt())).collect();
                    println!("audio stream {i}: read ok, {} channels x {} frames, rms per channel {rms:?}", b.channels.len(), b.frames());
                }
                Err(e) => println!("audio stream {i}: read FAILED: {e}"),
            }
        }

        // On a timeline: what does placing the clip with audio create?
        let (w, h) = info.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((1920, 1080));
        exec(&mut s, "file.newSequence", json!({"name": "real", "width": w, "height": h, "fps": 60.0, "video": 1, "audio": 3}));
        match s.execute("timeline.place", json!({"item": id, "track": "V1", "seconds": 0.0, "audio": true})) {
            Ok(r) => println!("timeline.place (audio: true) -> {}", serde_json::to_string(&r).unwrap().chars().take(700).collect::<String>()),
            Err(e) => println!("timeline.place FAILED: {e}"),
        }
        if let Some(seq) = s.active_sequence() {
            let a: Vec<usize> = seq.audio_tracks.iter().map(|t| t.items.len()).collect();
            println!("sequence after place: video track clips {:?}, audio track clips {a:?}", seq.video_tracks.iter().map(|t| t.items.len()).collect::<Vec<_>>());
        }
    }
}
