//! Show timings on generated media: N live sources at 1080p60 (ffmpeg
//! `lavfi` test patterns, HEVC through VideoToolbox, a key frame a second
//! like the recorder), a slide, a mic and a system track. Nothing from the
//! screen or the microphone; sound goes to the null output.
//!
//! ```sh
//! cargo run --release -p showoff-craft --example show_bench -- OUT_DIR [N]
//! ```
//!
//! OUT_DIR holds the generated sources; delete it after.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use showoff_craft::{
    AngleGrid, AngleGridOptions, AudioMode, FxLayers, Gpu, PreviewOptions, VideoPreview,
    VideoProject,
};
use showoff_timeline::{AngleRef, CursorSettings, ShowTake, VideoCommand, VideoDocument};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn stats(v: &mut [f64]) -> String {
    if v.is_empty() {
        return "n=0".into();
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    format!(
        "n={} mean {:.2} p50 {:.2} p95 {:.2} max {:.2} ms",
        v.len(),
        mean,
        pct(0.5),
        pct(0.95),
        v[v.len() - 1]
    )
}

fn load() -> String {
    std::process::Command::new("sysctl")
        .args(["-n", "vm.loadavg"])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

const SECONDS: u32 = 20;

/// Source `i`: a 1080p60 test pattern of its own hue, 20 s; source 0 has a
/// mic (440 Hz) and a system (660 Hz) track.
fn make_source(out: &Path, i: usize) -> std::path::PathBuf {
    let path = out.join(format!("src{i}.mp4"));
    if path.exists() {
        return path;
    }
    let mut cmd = std::process::Command::new("ffmpeg");
    cmd.args(["-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "testsrc2=size=1920x1080:rate=60:duration={SECONDS},hue=h={}",
            i * 80
        ));
    if i == 0 {
        for f in [440, 660] {
            cmd.args(["-f", "lavfi", "-i"]).arg(format!(
                "sine=frequency={f}:duration={SECONDS}:sample_rate=48000"
            ));
        }
        cmd.args(["-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:a", "aac"]);
    }
    let ok = cmd
        .args([
            "-c:v",
            "hevc_videotoolbox",
            "-b:v",
            "8M",
            "-g",
            "60",
            "-tag:v",
            "hvc1",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&path)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg failed for source {i}");
    path
}

fn offset(i: usize) -> i64 {
    40_000 + i as i64 * 7_000
}

/// A show of `n` live sources and one slide, built by the take builder: a
/// switch every `every_us`, cycling through the sources with the slide
/// every fifth visit, for `len_us`. Sources are 20 s long; a longer show
/// holds their last frames (the layout and the sync cost are what count).
fn show_doc(out: &Path, n: usize, every_us: i64, len_us: i64) -> VideoDocument {
    let png = out.join("slide.png");
    if !png.exists() {
        let (w, h) = (1920u32, 1080u32);
        let px: Vec<u8> = (0..w * h).flat_map(|_| [30u8, 160, 60, 255]).collect();
        let file = std::fs::File::create(&png).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&px).unwrap();
    }
    let dur = i64::from(SECONDS) * 1_000_000;
    let mut scenes = vec![serde_json::json!({
        "id": "scene-slide", "label": "Slide", "fill": false,
        "source": {"kind": "slide", "media": {"id": "slide", "path": "slide.png",
            "kind": "image", "duration_us": 0, "width_px": 1920, "height_px": 1080}}
    })];
    let mut sources = Vec::new();
    for i in 0..n {
        scenes.push(serde_json::json!({
            "id": format!("scene-{i}"), "label": format!("Source {i}"), "fill": false,
            "source": {"kind": "display", "display": i + 1}
        }));
        let mut streams = vec![serde_json::json!({"index": 0, "kind": "video"})];
        if i == 0 {
            streams.push(
                serde_json::json!({"index": 1, "kind": "audio", "role": "mic", "channels": 1}),
            );
            streams.push(
                serde_json::json!({"index": 2, "kind": "audio", "role": "system", "channels": 1}),
            );
        }
        sources.push(serde_json::json!({
            "angle": format!("a{i}"), "scenes": [format!("scene-{i}")],
            "media": {"id": format!("m{i}"), "path": format!("src{i}.mp4"), "kind": "video",
                "duration_us": dur, "width_px": 1920, "height_px": 1080,
                "show_offset_us": offset(i), "streams": streams}
        }));
    }
    let mut switches = Vec::new();
    let mut t = 0i64;
    let mut k = 0usize;
    while t < len_us {
        let scene = if k % 5 == 4 {
            "scene-slide".to_string()
        } else {
            format!("scene-{}", k % n)
        };
        switches.push(serde_json::json!({"at_us": t, "scene": scene}));
        t += every_us;
        k += 1;
    }
    let take: ShowTake = serde_json::from_value(serde_json::json!({
        "duration_us": len_us,
        "plan": {"version": 1, "title": "Bench", "output": {"width": 1920, "height": 1080},
                 "background": "#101014ff", "scenes": scenes, "next_scene": n + 2},
        "sources": sources,
        "audio_from": "m0",
        "switches": switches,
        "pauses_removed": true
    }))
    .unwrap();
    VideoDocument::new_show(&take, CursorSettings::default()).unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = Path::new(args.get(1).expect("OUT_DIR"));
    let n: usize = args.get(2).map_or(4, |s| s.parse().unwrap());
    std::fs::create_dir_all(out).unwrap();
    println!("load at start: {}", load());
    let t = Instant::now();
    for i in 0..n {
        make_source(out, i);
    }
    println!(
        "{n} sources generated in {:.1} s",
        t.elapsed().as_secs_f64()
    );
    let gpu = Gpu::shared().unwrap();
    let dur = i64::from(SECONDS) * 1_000_000;

    // --- Sync of angle edits on a 30-minute show (a cut every 9 s).
    {
        let len = 30 * 60 * 1_000_000i64;
        let mut doc = show_doc(out, n, 9_000_000, len);
        let t = Instant::now();
        let mut project = VideoProject::open(&doc, out, &FxLayers::default()).unwrap();
        println!(
            "30-minute show, {} program clips: open {:.1} ms",
            doc.program().unwrap().clips.len(),
            ms(t)
        );
        let mut switch = Vec::new();
        let mut cut = Vec::new();
        let mut roll = Vec::new();
        let program = |doc: &VideoDocument| doc.program().unwrap().clips.clone();
        for k in 0..40usize {
            // switch_angle: a program clip to the next source.
            let c = program(&doc)[20 + k * 4].clone();
            let to = format!("a{}", (k + 1) % n);
            doc.apply(&VideoCommand::SwitchAngle {
                clip: c.id,
                to: AngleRef::Angle { angle: to.clone() },
            })
            .unwrap();
            switch.push(project.sync(&doc, &FxLayers::default()).unwrap().total_ms);
            // cut: the middle of the next clip to another source.
            let c = program(&doc)[21 + k * 4].clone();
            let to = format!("a{}", (k + 2) % n);
            doc.apply(&VideoCommand::Cut {
                at_us: c.start_us + c.len_us() / 2,
                to: AngleRef::Angle { angle: to },
            })
            .unwrap();
            cut.push(project.sync(&doc, &FxLayers::default()).unwrap().total_ms);
            // roll: the cut after the next clip, one frame later.
            let c = program(&doc)[23 + k * 4].clone();
            doc.apply(&VideoCommand::Roll {
                clip: c.id,
                edge_us: c.end_us() - 16_667,
            })
            .unwrap();
            roll.push(project.sync(&doc, &FxLayers::default()).unwrap().total_ms);
        }
        doc.check().unwrap();
        println!("  switch angle, sync       {}", stats(&mut switch));
        println!("  cut, sync                {}", stats(&mut cut));
        println!("  roll one frame, sync     {}", stats(&mut roll));
    }

    // --- The angle grid.
    let doc = show_doc(out, n, 1_500_000, dur - 2_000_000);
    let project = VideoProject::open(&doc, out, &FxLayers::default()).unwrap();
    let t = Instant::now();
    let grid = AngleGrid::open(
        &doc,
        out,
        960,
        AngleGridOptions {
            gpu: Some(Arc::clone(&gpu)),
            ..AngleGridOptions::default()
        },
    )
    .unwrap();
    let l = grid.layout();
    println!(
        "angle grid, {n} angles at 1080p into {}x{}: open {:.1} ms",
        l.width,
        l.height,
        ms(t)
    );
    let mut random = Vec::new();
    let mut seed = 12345u64;
    for _ in 0..30 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let at = ((seed >> 33) % (dur as u64 - 3_000_000)) as i64;
        let t = Instant::now();
        grid.render(at).unwrap();
        random.push(ms(t));
    }
    println!("  refresh, random times    {}", stats(&mut random));
    let mut seq = Vec::new();
    for k in 0..60 {
        let at = 2_000_000 + k * 66_667;
        let t = Instant::now();
        grid.render(at).unwrap();
        seq.push(ms(t));
    }
    println!("  refresh, every 66.7 ms   {}", stats(&mut seq));
    let mut scrub = Vec::new();
    for k in 0..40 {
        let at = 9_000_000 + k * 50_000;
        let t = Instant::now();
        grid.render(at).unwrap();
        scrub.push(ms(t));
    }
    println!("  refresh, 50 ms scrub     {}", stats(&mut scrub));

    // --- Playing the program at 60 fps, alone and with the grid at 15 fps.
    let preview = VideoPreview::open(
        &project,
        PreviewOptions {
            gpu: Some(Arc::clone(&gpu)),
            audio: AudioMode::Null,
            plan_whole: false,
        },
    )
    .unwrap();
    let play = |with_grid: bool, label: &str| {
        preview.seek(1_000_000, false).unwrap();
        preview.reset_stats();
        grid.reset_stats();
        preview.play(1.0).unwrap();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(8) {
            // The core calls `request` on every playhead event (about 30 a
            // second); the grid draws at most 15.
            if with_grid {
                grid.request(preview.state().playhead_us);
            }
            std::thread::sleep(Duration::from_millis(33));
        }
        preview.pause().unwrap();
        let s = preview.stats();
        let g = grid.stats();
        let mut f = s.frame_ms.clone();
        println!(
            "  {label}: program {} drawn, {} dropped ({:.2} %), {} late; frame {}",
            s.played,
            s.dropped,
            100.0 * s.dropped as f64 / (s.played + s.dropped).max(1) as f64,
            s.late,
            stats(&mut f)
        );
        if with_grid {
            let mut r = g.refresh_ms.clone();
            println!(
                "      grid {} refreshes ({:.1} a second), {} coalesced; refresh {}",
                g.refreshes,
                g.refreshes as f64 / 8.0,
                g.coalesced,
                stats(&mut r)
            );
        }
    };
    play(false, "play 8 s, program alone   ");
    play(true, "play 8 s, with the grid   ");
    play(false, "play 8 s, program alone   ");
    play(true, "play 8 s, with the grid   ");
    println!("load at end: {}", load());
}
