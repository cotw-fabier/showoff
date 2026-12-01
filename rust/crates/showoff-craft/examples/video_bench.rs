//! Video project and preview timings, memory, and sample frames, on
//! generated recordings (a white square crossing a grey frame, a quiet
//! tone; nothing from the screen or the microphone).
//!
//! ```sh
//! cargo run --release -p showoff-craft --example video_bench -- bench  OUT_DIR [WxH ...]
//! cargo run --release -p showoff-craft --example video_bench -- memory OUT_DIR
//! cargo run --release -p showoff-craft --example video_bench -- frames OUT_DIR
//! ```
//!
//! OUT_DIR holds the generated recordings and frames; delete it after.
//! Sound goes to the null output except in `memory`, where `--device`
//! plays the tone (quietly) on the default output for the playing phase.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../tests/media/mod.rs"]
mod media;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use showoff_craft::{
    AudioMode, ClickMark, CursorImage, CursorTrack, FxLayers, Gpu, PreviewOptions, VideoPreview,
    VideoProject,
};
use showoff_timeline::{CursorSettings, Media, RecordingTracks, VideoCommand, VideoDocument};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mode = args.get(1).map(String::as_str).unwrap_or("bench");
    let out = Path::new(args.get(2).map(String::as_str).unwrap_or("video-bench-out"));
    std::fs::create_dir_all(out).unwrap();
    match mode {
        "bench" => {
            let sizes: Vec<(u32, u32)> = if args.len() > 3 {
                args[3..]
                    .iter()
                    .map(|s| {
                        let (w, h) = s.split_once('x').unwrap();
                        (w.parse().unwrap(), h.parse().unwrap())
                    })
                    .collect()
            } else {
                vec![(1920, 1080), (3440, 1440), (3840, 2160)]
            };
            for (w, h) in sizes {
                bench(out, w, h);
            }
        }
        "memory" => memory(out, args.iter().any(|a| a == "--device")),
        "frames" => frames(out),
        "streams" => streams(out),
        "profile" => {
            let (w, h) = args
                .get(3)
                .and_then(|s| s.split_once('x'))
                .map_or((3440, 1440), |(w, h)| {
                    (w.parse().unwrap(), h.parse().unwrap())
                });
            profile(out, w, h);
        }
        other => panic!("unknown mode {other}"),
    }
}

fn doc_for(rec: &media::Recording) -> VideoDocument {
    let name = rec.path.file_name().unwrap().to_str().unwrap();
    let m = Media::recording(name, rec.duration_us, rec.width, rec.height, true, false);
    VideoDocument::new_for_recording(m, RecordingTracks::default(), CursorSettings::default())
}

fn cmd(json: &str) -> VideoCommand {
    serde_json::from_str(json).unwrap()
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

/// A synthetic cursor: 60 s of positions at 120 Hz (7200 points), two
/// images switching every second, and a click every 2 s.
fn synthetic_fx(w: u32, h: u32, seconds: f64) -> FxLayers {
    let png = |rgb: [u8; 3]| {
        let mut px = Vec::new();
        for y in 0..32u32 {
            for x in 0..32u32 {
                let inside = x <= y && x + y < 40;
                px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], if inside { 255 } else { 0 }]);
            }
        }
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 32, 32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&px).unwrap();
        }
        Arc::new(out)
    };
    let n = (seconds * 120.0) as i64;
    let (fw, fh) = (f64::from(w), f64::from(h));
    let position = (0..=n)
        .map(|i| {
            let t = i as f64 / 120.0;
            (
                (t * 1e6) as i64,
                fw / 2.0 + fw * 0.35 * (t * 0.7).sin(),
                fh / 2.0 + fh * 0.35 * (t * 1.1).cos(),
            )
        })
        .collect();
    let image = (0..seconds as i64)
        .map(|s| (s * 1_000_000, Some(1 + (s % 2) as u32)))
        .collect();
    let clicks = (0..(seconds / 2.0) as i64)
        .map(|k| ClickMark {
            t_us: k * 2_000_000 + 500_000,
            x: fw / 3.0,
            y: fh / 3.0,
        })
        .collect();
    FxLayers {
        cursor: Some(CursorTrack {
            images: vec![
                CursorImage {
                    id: 1,
                    png: png([255, 255, 255]),
                    hotspot_px: (0.0, 0.0),
                    size_px: (32.0, 32.0),
                },
                CursorImage {
                    id: 2,
                    png: png([255, 200, 0]),
                    hotspot_px: (0.0, 0.0),
                    size_px: (32.0, 32.0),
                },
            ],
            position,
            image,
            scale: 1.5,
        }),
        clicks,
        keystrokes: Vec::new(),
    }
}

/// Ten annotations of mixed kinds, spread over the recording.
fn annotate(doc: &mut VideoDocument, w: u32, h: u32) {
    let (fw, fh) = (f64::from(w), f64::from(h));
    for i in 0..10 {
        let x = fw * (0.05 + 0.09 * f64::from(i));
        let y = fh * 0.1;
        let shape = match i % 3 {
            0 => format!(
                r##"{{"kind":"rectangle","rect":{{"x":{x},"y":{y},"w":{},"h":{}}},"stroke":{{"color":"#ff3b30ff","width":6}}}}"##,
                fw * 0.06,
                fh * 0.08
            ),
            1 => format!(
                r##"{{"kind":"arrow","from":{{"x":{x},"y":{}}},"to":{{"x":{},"y":{y}}},"stroke":{{"color":"#ff3b30ff","width":8}},"head":"triangle"}}"##,
                y + fh * 0.2,
                x + fw * 0.05
            ),
            _ => format!(
                r##"{{"kind":"text","origin":{{"x":{x},"y":{}}},"text":"Label {i}","font_size":{},"color":"#ffffffff","background":"#000000b3"}}"##,
                y + fh * 0.3,
                fh * 0.03
            ),
        };
        doc.apply(&cmd(&format!(
            r#"{{"op":"annot","command":{{"kind":"add","shape":{shape}}},"in_us":{},"keys":{{"opacity":[{{"t_us":{},"value":0,"ease":"ease_out"}},{{"t_us":{},"value":1,"ease":"linear"}}]}}}}"#,
            i * 400_000,
            i * 400_000,
            i * 400_000 + 300_000
        )))
        .unwrap();
    }
}

fn footprint() -> f64 {
    let out = std::process::Command::new("/usr/bin/footprint")
        .arg(std::process::id().to_string())
        .output()
        .expect("footprint");
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if let Some(rest) = line.split("Footprint:").nth(1) {
            let mut it = rest.split_whitespace();
            let n = it.next().unwrap_or("0").parse::<f64>().unwrap_or(0.0);
            return match it.next().unwrap_or("MB") {
                "KB" => n / 1024.0,
                "GB" => n * 1024.0,
                _ => n,
            };
        }
    }
    0.0
}

fn footprint_top(n: usize) -> Vec<String> {
    let out = std::process::Command::new("/usr/bin/footprint")
        .arg(std::process::id().to_string())
        .output()
        .expect("footprint");
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .skip_while(|l| !l.contains("Dirty"))
        .skip(2)
        .take(n)
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn recording(out: &Path, w: u32, h: u32, seconds: f64, gop: f64) -> media::Recording {
    let name = format!("rec_{w}x{h}_{seconds}s_gop{gop}.mp4");
    let path = out.join(&name);
    let t = Instant::now();
    if path.exists() {
        media::Recording {
            path,
            width: w,
            height: h,
            duration_us: (seconds * 1e6) as i64,
        }
    } else {
        // HEVC through VideoToolbox, as the recorder writes.
        let r = media::make_with_gop(out, &name, w, h, 60.0, seconds, "hevc", gop);
        println!("generated {name} in {:.1} s", t.elapsed().as_secs_f64());
        r
    }
}

fn bench(out: &Path, w: u32, h: u32) {
    println!("=== {w}x{h} ===");
    let gpu = Gpu::shared().unwrap();
    for gop in [1.0, 0.5] {
        let rec = recording(out, w, h, 20.0, gop);
        let doc = doc_for(&rec);
        // Open, cold for this file then warm.
        let t = Instant::now();
        let project = VideoProject::open(&doc, out, &FxLayers::default()).unwrap();
        let open_project = ms(t);
        let t = Instant::now();
        let preview = VideoPreview::open(
            &project,
            PreviewOptions {
                gpu: Some(Arc::clone(&gpu)),
                audio: AudioMode::Null,
                plan_whole: false,
            },
        )
        .unwrap();
        let open_preview = ms(t);
        println!(
            "gop {gop} s: open project {open_project:.1} ms, preview (first frame) {open_preview:.1} ms"
        );
        // Random seeks (deterministic order).
        let mut seek = Vec::new();
        let mut x: u64 = 12345;
        for _ in 0..30 {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let at = (x >> 33) as i64 % rec.duration_us;
            let t = Instant::now();
            preview.seek(at, false).unwrap();
            seek.push(ms(t));
        }
        println!(
            "  seek (random, frame on screen)        {}",
            stats(&mut seek)
        );
        // Scrub: a drag across 2 s in 50 ms steps, each waited for.
        let mut scrub = Vec::new();
        for i in 0..40 {
            let t = Instant::now();
            preview.seek(5_000_000 + i * 50_000, true).unwrap();
            scrub.push(ms(t));
        }
        println!(
            "  scrub (50 ms steps, sequential)       {}",
            stats(&mut scrub)
        );
        // Scrub backwards, the hard direction.
        let mut back = Vec::new();
        for i in 0..40 {
            let t = Instant::now();
            preview.seek(9_000_000 - i * 50_000, true).unwrap();
            back.push(ms(t));
        }
        println!(
            "  scrub backwards (50 ms steps)         {}",
            stats(&mut back)
        );
        let mut step = Vec::new();
        preview.seek(10_000_000, false).unwrap();
        for _ in 0..30 {
            let t = Instant::now();
            preview.step(1).unwrap();
            step.push(ms(t));
        }
        println!(
            "  step +1 frame                         {}",
            stats(&mut step)
        );
        let mut stepb = Vec::new();
        for _ in 0..30 {
            let t = Instant::now();
            preview.step(-1).unwrap();
            stepb.push(ms(t));
        }
        println!(
            "  step -1 frame                         {}",
            stats(&mut stepb)
        );
        // Playback, 5 s.
        preview.seek(2_000_000, false).unwrap();
        preview.reset_stats();
        preview.play(1.0).unwrap();
        std::thread::sleep(Duration::from_secs(5));
        preview.pause().unwrap();
        let s = preview.reset_stats();
        let mut f = s.frame_ms.clone();
        let mut pl = s.plan_ms.clone();
        println!(
            "  play 5 s: {} frames drawn, {} dropped ({:.2} %), {} late; frame {}",
            s.played,
            s.dropped,
            100.0 * s.dropped as f64 / (s.played + s.dropped).max(1) as f64,
            s.late,
            stats(&mut f)
        );
        println!(
            "            plan (decode included)       {}",
            stats(&mut pl)
        );
        drop(preview);
        drop(project);
    }
    // Edits: a document with ten annotations, the cursor and click rings.
    let rec = recording(out, w, h, 20.0, 1.0);
    let mut doc = doc_for(&rec);
    let fx = synthetic_fx(w, h, 20.0);
    let t = Instant::now();
    let mut project = VideoProject::open(&doc, out, &fx).unwrap();
    println!(
        "open with cursor (2400 points, 2 images) and 10 click rings: {:.1} ms ({:?})",
        ms(t),
        project.last_sync()
    );
    annotate(&mut doc, w, h);
    let t = Instant::now();
    let s = project.sync(&doc, &fx).unwrap();
    println!("add 10 annotations: {:.2} ms ({s:?})", ms(t));
    let preview = VideoPreview::open(
        &project,
        PreviewOptions {
            gpu: Some(Arc::clone(&gpu)),
            audio: AudioMode::Null,
            plan_whole: false,
        },
    )
    .unwrap();
    preview.seek(4_500_000, false).unwrap();
    // Drag one annotation: 60 moves, each synced and drawn while paused.
    let id = doc.annotations.objects[3].id.0;
    let mut drag = Vec::new();
    let mut sync_ms = Vec::new();
    for i in 0..60 {
        doc.apply(&cmd(&format!(
            r#"{{"op":"annot","command":{{"kind":"move","id":{id},"dx":{},"dy":1}}}}"#,
            if i % 2 == 0 { 3 } else { -2 }
        )))
        .unwrap();
        let t = Instant::now();
        let s = project.sync(&doc, &fx).unwrap();
        sync_ms.push(s.total_ms);
        preview.refresh().unwrap();
        drag.push(ms(t));
    }
    println!(
        "  drag an annotation, sync              {}",
        stats(&mut sync_ms)
    );
    println!(
        "  drag an annotation, sync + on screen  {}",
        stats(&mut drag)
    );
    // Timeline edits: split, then speed, each one sync.
    let mut edits = Vec::new();
    for (i, c) in [
        r#"{"op":"split","at_us":3000000}"#.to_string(),
        r#"{"op":"split","at_us":7000000}"#.to_string(),
        r#"{"op":"split","at_us":12000000}"#.to_string(),
    ]
    .iter()
    .enumerate()
    {
        doc.apply(&cmd(c)).unwrap();
        let t = Instant::now();
        let s = project.sync(&doc, &fx).unwrap();
        edits.push(ms(t));
        println!(
            "  split {}: {:.2} ms, {} tracks, {} clips written",
            i + 1,
            ms(t),
            s.tracks_written,
            s.clips_written
        );
    }
    let clip = doc.tracks[0].clips[1].id;
    doc.apply(&cmd(&format!(
        r#"{{"op":"speed","clips":[{clip}],"speed":2.0}}"#
    )))
    .unwrap();
    let t = Instant::now();
    let s = project.sync(&doc, &fx).unwrap();
    println!(
        "  speed 2x: {:.2} ms, {} tracks, {} clips",
        ms(t),
        s.tracks_written,
        s.clips_written
    );
    // Auto zoom style camera keys: 8 zooms.
    let mut keys = Vec::new();
    for k in 0..8i64 {
        let t0 = k * 2_400_000;
        let (cw, ch) = (f64::from(w) / 2.0, f64::from(h) / 2.0);
        keys.push(format!(r#"{{"t_us":{t0},"rect":{{"x":0,"y":0,"w":{w},"h":{h}}},"ease":"ease_in_out","auto":true}}"#));
        keys.push(format!(
            r#"{{"t_us":{},"rect":{{"x":{},"y":{},"w":{cw},"h":{ch}}},"ease":"hold","auto":true}}"#,
            t0 + 600_000,
            f64::from(w) / 4.0,
            f64::from(h) / 4.0
        ));
        keys.push(format!(r#"{{"t_us":{},"rect":{{"x":{},"y":{},"w":{cw},"h":{ch}}},"ease":"ease_in_out","auto":true}}"#, t0 + 1_500_000, f64::from(w) / 4.0, f64::from(h) / 4.0));
    }
    doc.apply(&cmd(&format!(
        r#"{{"op":"keys","target":"camera","keys":[{}]}}"#,
        keys.join(",")
    )))
    .unwrap();
    let t = Instant::now();
    let s = project.sync(&doc, &fx).unwrap();
    println!(
        "  camera, 24 keys (8 zooms): {:.2} ms, {} tracks",
        ms(t),
        s.tracks_written
    );
    // Play the full document.
    preview.seek(0, false).unwrap();
    preview.reset_stats();
    preview.play(1.0).unwrap();
    std::thread::sleep(Duration::from_secs(5));
    preview.pause().unwrap();
    let st = preview.reset_stats();
    let mut f = st.frame_ms.clone();
    println!(
        "  play 5 s with everything: {} frames, {} dropped ({:.2} %), {} late; frame {}",
        st.played,
        st.dropped,
        100.0 * st.dropped as f64 / (st.played + st.dropped).max(1) as f64,
        st.late,
        stats(&mut f)
    );
    let mut wave = Vec::new();
    let track = doc.tracks[1].id;
    for _ in 0..3 {
        let t = Instant::now();
        project.waveform(&doc, track, 2000).unwrap();
        wave.push(ms(t));
    }
    println!(
        "  waveform 2000 buckets (first decodes the track)  {:?}",
        wave.iter().map(|v| format!("{v:.1}")).collect::<Vec<_>>()
    );
    let t = Instant::now();
    project.filmstrip(&doc, 20, 90, &out.join("strip")).unwrap();
    println!("  filmstrip 20 x 90 px: {:.1} ms", ms(t));
}

fn memory(out: &Path, device: bool) {
    let mark = |label: &str| println!("{label:<60} {:>6.0} MB", footprint());
    let pause = || std::thread::sleep(Duration::from_millis(1500));
    mark("process start");
    let rec = recording(out, 3840, 2160, 20.0, 1.0);
    pause();
    mark("4K recording generated (engine export ran in this process)");
    let gpu = Gpu::shared().unwrap();
    mark("wgpu device created");
    let mut doc = doc_for(&rec);
    let fx = synthetic_fx(3840, 2160, 20.0);
    let mut project = VideoProject::open(&doc, out, &fx).unwrap();
    annotate(&mut doc, 3840, 2160);
    project.sync(&doc, &fx).unwrap();
    mark("project open (cursor, rings, 10 annotations)");
    let preview = VideoPreview::open(
        &project,
        PreviewOptions {
            gpu: Some(Arc::clone(&gpu)),
            audio: if device {
                AudioMode::Device
            } else {
                AudioMode::Null
            },
            plan_whole: false,
        },
    )
    .unwrap();
    mark("preview open, first frame drawn");
    println!("    top: {:?}", footprint_top(6));
    preview.play(1.0).unwrap();
    std::thread::sleep(Duration::from_secs(if device { 1 } else { 8 }));
    if device {
        // Audible playback is kept under a second; go on silently.
        preview.pause().unwrap();
        drop(preview);
        let preview = VideoPreview::open(
            &project,
            PreviewOptions {
                gpu: Some(Arc::clone(&gpu)),
                audio: AudioMode::Null,
                plan_whole: false,
            },
        )
        .unwrap();
        preview.play(1.0).unwrap();
        std::thread::sleep(Duration::from_secs(7));
        mark("after 8 s of 4K playback");
        println!("    top: {:?}", footprint_top(6));
        preview.pause().unwrap();
        drop(preview);
    } else {
        mark("after 8 s of 4K playback");
        println!("    top: {:?}", footprint_top(6));
        let s = preview.stats();
        println!(
            "    played {} dropped {} late {}",
            s.played, s.dropped, s.late
        );
        // Seeking around.
        for i in 0..30 {
            preview.seek((i * 637_000) % 19_000_000, false).unwrap();
        }
        mark("after 30 seeks");
        // Camera zoom on.
        doc.apply(&cmd(r#"{"op":"keys","target":"camera","keys":[{"t_us":0,"rect":{"x":0,"y":0,"w":3840,"h":2160},"ease":"ease_in_out","auto":true},{"t_us":1000000,"rect":{"x":960,"y":540,"w":1920,"h":1080},"ease":"hold","auto":true}]}"#)).unwrap();
        project.sync(&doc, &fx).unwrap();
        preview.seek(0, false).unwrap();
        preview.play(1.0).unwrap();
        std::thread::sleep(Duration::from_secs(4));
        preview.pause().unwrap();
        mark("after 4 s more with the camera zoomed (adjustment layer)");
        println!("    top: {:?}", footprint_top(6));
        drop(preview);
    }
    mark("preview closed");
    drop(project);
    pause();
    mark("project closed, 1.5 s later");
    drop(gpu);
    pause();
    mark("device released, 1.5 s later");
}

fn frames(out: &Path) {
    let rec = recording(out, 1280, 720, 4.0, 1.0);
    let mut doc = doc_for(&rec);
    annotate(&mut doc, 1280, 720);
    let mut fx = synthetic_fx(1280, 720, 4.0);
    fx.keystrokes = vec![showoff_craft::KeyCaption {
        t_us: 1_000_000,
        end_us: 3_000_000,
        text: "⌘⇧S".into(),
    }];
    doc.apply(&cmd(r#"{"op":"keys","target":"camera","keys":[{"t_us":0,"rect":{"x":0,"y":0,"w":1280,"h":720},"ease":"ease_in_out"},{"t_us":2000000,"rect":{"x":320,"y":90,"w":640,"h":360},"ease":"hold"}]}"#)).unwrap();
    let project = VideoProject::open(&doc, out, &fx).unwrap();
    let preview = VideoPreview::open(
        &project,
        PreviewOptions {
            gpu: None,
            audio: AudioMode::Null,
            plan_whole: false,
        },
    )
    .unwrap();
    for t in [600_000i64, 1_000_000, 2_500_000, 3_500_000] {
        preview.seek(t, false).unwrap();
        let img = preview.surface().unwrap().read_rgba().unwrap();
        let path = out.join(format!("frame_{t}.png"));
        let file = std::fs::File::create(&path).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), img.width_px, img.height_px);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&img.rgba)
            .unwrap();
        println!("wrote {}", path.display());
    }
}

/// Playback cost of each kind of overlay on its own.
fn profile(out: &Path, w: u32, h: u32) {
    let gpu = Gpu::shared().unwrap();
    let rec = recording(out, w, h, 20.0, 0.5);
    let zoom = format!(
        r#"{{"op":"keys","target":"camera","keys":[{{"t_us":0,"rect":{{"x":0,"y":0,"w":{w},"h":{h}}},"ease":"ease_in_out"}},{{"t_us":1000000,"rect":{{"x":{},"y":{},"w":{},"h":{}}},"ease":"hold"}}]}}"#,
        f64::from(w) / 4.0,
        f64::from(h) / 4.0,
        f64::from(w) / 2.0,
        f64::from(h) / 2.0
    );
    let cases: Vec<(&str, bool, bool, bool)> = vec![
        ("video only", false, false, false),
        ("10 annotations", true, false, false),
        ("cursor and rings", false, true, false),
        ("camera zoomed", false, false, true),
        ("everything", true, true, true),
    ];
    for (label, annots, cursor, camera) in cases {
        let mut doc = doc_for(&rec);
        if annots {
            annotate(&mut doc, w, h);
        }
        if camera {
            doc.apply(&cmd(&zoom)).unwrap();
        }
        let fx = if cursor {
            synthetic_fx(w, h, 20.0)
        } else {
            FxLayers::default()
        };
        let project = VideoProject::open(&doc, out, &fx).unwrap();
        let preview = VideoPreview::open(
            &project,
            PreviewOptions {
                gpu: Some(Arc::clone(&gpu)),
                audio: if std::env::var_os("BENCH_AUDIO_OFF").is_some() {
                    AudioMode::Off
                } else {
                    AudioMode::Null
                },
                plan_whole: std::env::var_os("BENCH_PLAN_WHOLE").is_some(),
            },
        )
        .unwrap();
        preview.seek(6_000_000, false).unwrap();
        preview.reset_stats();
        preview.play(1.0).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        preview.pause().unwrap();
        let s = preview.reset_stats();
        let (mut f, mut p) = (s.frame_ms.clone(), s.plan_ms.clone());
        println!(
            "{label:<18} {} drawn {} dropped ({:.2} %) {} late | frame {} | plan {}",
            s.played,
            s.dropped,
            100.0 * s.dropped as f64 / (s.played + s.dropped).max(1) as f64,
            s.late,
            stats(&mut f),
            stats(&mut p)
        );
    }
}

/// Two audio streams (system and mic) in one recording: needs `ffmpeg` on
/// PATH to add the second stream (a manual check, not a test).
fn streams(out: &Path) {
    let rec = media::make(out, "one.mp4", 320, 180, 60.0, 1.0, "h264");
    let two = out.join("two.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args(["-y", "-loglevel", "error", "-i"])
        .arg(&rec.path)
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=880:duration=1:sample_rate=48000",
        ])
        .args([
            "-map", "0:v", "-map", "0:a", "-map", "1:a", "-c:v", "copy", "-c:a", "aac", "-ac:a:1",
            "1",
        ])
        .arg(&two)
        .status()
        .expect("ffmpeg");
    assert!(status.success());
    let m = Media::recording("two.mp4", rec.duration_us, 320, 180, true, true);
    let mut doc =
        VideoDocument::new_for_recording(m, RecordingTracks::default(), CursorSettings::default());
    let mut project = VideoProject::open(&doc, out, &FxLayers::default()).unwrap();
    let peak = |p: &VideoProject| {
        p.mix(300_000, 4800)
            .iter()
            .fold(0f32, |m, x| m.max(x.abs()))
    };
    let (system, mic) = (doc.tracks[1].id, doc.tracks[2].id);
    println!("both: peak {:.3}", peak(&project));
    doc.apply(&cmd(&format!(
        r#"{{"op":"track","track":{mic},"muted":true}}"#
    )))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    println!("system only (440 Hz at 0.05): peak {:.3}", peak(&project));
    doc.apply(&cmd(&format!(
        r#"{{"op":"track","track":{mic},"muted":false}}"#
    )))
    .unwrap();
    doc.apply(&cmd(&format!(
        r#"{{"op":"track","track":{system},"muted":true}}"#
    )))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    println!(
        "mic only (880 Hz at 0.125, mono): peak {:.3}",
        peak(&project)
    );
    let w = project.waveform(&doc, mic, 10).unwrap();
    println!("mic waveform {w:?}");
    let w = project.waveform(&doc, system, 10).unwrap();
    println!("system waveform {w:?}");
}
