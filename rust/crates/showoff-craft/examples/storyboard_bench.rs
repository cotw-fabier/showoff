//! Storyboard and presenter timings on generated slides: screenshot-like
//! PNGs drawn in code and short videos made by the engine (a white square
//! crossing a grey frame, a quiet tone). Nothing from the screen or the
//! microphone; sound goes to the null output.
//!
//! ```sh
//! cargo run --release -p showoff-craft --example storyboard_bench -- OUT_DIR
//! ```
//!
//! OUT_DIR holds the generated slides; delete it after.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "../tests/media/mod.rs"]
mod media;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use showoff_craft::{
    AudioMode, FxLayers, Gpu, Presenter, PresenterOptions, PreviewOptions, VideoPreview,
    VideoProject,
};
use showoff_timeline::annot;
use showoff_timeline::{Media, StoryboardDefaults, VideoCommand, VideoDocument};

fn cmd(json: &str) -> VideoCommand {
    serde_json::from_str(json).unwrap()
}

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

/// 20 slides: 16 screenshot-like PNGs of mixed sizes and 4 videos of 3 s
/// at 1080p60, each slide with one annotation.
fn storyboard(out: &Path, tag: &str) -> VideoDocument {
    let sizes = [(2880, 1800), (3840, 2160), (1920, 1080), (1600, 1200)];
    let mut slides = Vec::new();
    for i in 0..20usize {
        if i % 5 == 4 {
            let name = format!("{tag}-v{i}.mp4");
            let rec = if out.join(&name).exists() {
                media::Recording {
                    path: out.join(&name),
                    width: 1920,
                    height: 1080,
                    duration_us: 3_000_000,
                }
            } else {
                media::make(out, &name, 1920, 1080, 60.0, 3.0, "h264")
            };
            slides.push(Media::video(
                &format!("s{i}"),
                &name,
                rec.duration_us,
                1920,
                1080,
                &[1],
            ));
        } else {
            let (w, h) = sizes[i % sizes.len()];
            let name = format!("{tag}-s{i}.png");
            if !out.join(&name).exists() {
                common::write_png(&out.join(&name), w, h, &common::fake_screenshot(w, h));
            }
            slides.push(Media::image(&format!("s{i}"), &name, w, h));
        }
    }
    let mut doc =
        VideoDocument::new_storyboard(slides, (3840, 2160), StoryboardDefaults::default());
    for i in 0..20 {
        doc.apply(&cmd(&format!(
            r##"{{"op":"annot","media":"s{i}","command":{{"kind":"add","shape":{{"kind":"arrow","from":{{"x":100,"y":100}},"to":{{"x":600,"y":400}},"stroke":{{"color":"#ff3b30ff","width":8}}}}}}}}"##
        )))
        .unwrap();
    }
    doc
}

fn stroke(id: u64, n: usize) -> annot::Object {
    let points: Vec<serde_json::Value> = (0..n.max(2))
        .map(|i| serde_json::json!({"x": 200.0 + i as f64 * 6.0, "y": 300.0 + ((i as f64) * 0.3).sin() * 80.0}))
        .collect();
    serde_json::from_value(serde_json::json!({
        "id": id, "kind": "freehand", "points": points,
        "stroke": {"color": "#ffcc00ff", "width": 10}
    }))
    .unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = Path::new(
        args.get(1)
            .map(String::as_str)
            .unwrap_or("storyboard-bench-out"),
    );
    std::fs::create_dir_all(out).unwrap();
    println!("load at start: {}", load());
    let gpu = Gpu::shared().unwrap();
    let opts = || PreviewOptions {
        gpu: Some(Arc::clone(&gpu)),
        audio: AudioMode::Null,
        plan_whole: false,
    };

    // 1. Open to first picture, cold (first engine use in the process) and
    //    warm (a second storyboard of new files).
    for (label, tag) in [("cold", "a"), ("warm", "b")] {
        let doc = storyboard(out, tag);
        let t = Instant::now();
        let mut project = VideoProject::open(&doc, out, &FxLayers::default()).unwrap();
        let open = ms(t);
        let p = VideoPreview::open(&project, opts()).unwrap();
        println!(
            "20-slide storyboard ({label}): project {open:.1} ms, first picture {:.1} ms (3840x2160 output)",
            ms(t)
        );
        // Every slide boundary, first visit (decode) and second.
        let starts: Vec<i64> = doc.slides().iter().map(|c| c.start_us).collect();
        for round in ["first visit", "second visit"] {
            let mut v = Vec::new();
            for s in &starts {
                let t = Instant::now();
                p.seek(*s + 10_000, false).unwrap();
                v.push(ms(t));
            }
            println!("  seek to each slide, {round}: {}", stats(&mut v));
        }
        if label == "warm" {
            let mut v = Vec::new();
            for k in 0..20 {
                let clip = doc.slides()[k % 20].id;
                let mut d = doc.clone();
                d.apply(&cmd(&format!(
                    r#"{{"op":"reorder","clip":{clip},"index":{}}}"#,
                    19 - k % 20
                )))
                .unwrap();
                let s = project.sync(&d, &FxLayers::default()).unwrap();
                v.push(s.total_ms);
            }
            println!("  sync after a reorder: {}", stats(&mut v));
        }
        drop(p);
    }

    // 2. The presenter: slide changes and live annotations.
    let doc = storyboard(out, "b");
    let t = Instant::now();
    let presenter = Presenter::open(
        &doc,
        out,
        PresenterOptions {
            gpu: Some(Arc::clone(&gpu)),
            audio: AudioMode::Null,
        },
    )
    .unwrap();
    println!(
        "presenter open (20 media imported, background drawn): {:.1} ms",
        ms(t)
    );
    let mut live = doc.annotations.clone();
    live.objects.clear();
    for round in ["first pass", "second pass"] {
        let (mut images, mut videos) = (Vec::new(), Vec::new());
        for c in doc.slides() {
            let video = doc.media(&c.media).is_some_and(|m| m.duration_us > 0);
            let t = Instant::now();
            presenter.show(&c.media, 0, &live).unwrap();
            if video {
                videos.push(ms(t));
            } else {
                images.push(ms(t));
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        println!(
            "presenter slide change, {round}: image {}",
            stats(&mut images)
        );
        println!(
            "presenter slide change, {round}: video {}",
            stats(&mut videos)
        );
    }
    for (label, media) in [
        ("image slide (3840x2160)", "s1"),
        ("playing video slide", "s4"),
    ] {
        presenter.show(media, 0, &live).unwrap();
        let mut v = Vec::new();
        let mut l = live.clone();
        for n in 1..=90 {
            l.objects = vec![stroke(1, n * 3)];
            let t = Instant::now();
            presenter.set_live_wait(&l).unwrap();
            v.push(ms(t));
            // Pointer events come about every 8 to 16 ms.
            std::thread::sleep(Duration::from_millis(8));
        }
        println!("live stroke to screen, {label}: {}", stats(&mut v));
    }
    drop(presenter);
    println!("load at end: {}", load());
}
