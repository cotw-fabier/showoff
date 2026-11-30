//! Renders a sample document holding every object kind to a PNG, through
//! both the export path and the preview path, and prints timings.
//!
//! ```sh
//! cargo run --release -p showoff-craft --example render_sample -- [OUT_DIR] [WIDTHxHEIGHT]
//! cargo run --release -p showoff-craft --example render_sample -- bench
//! cargo run --release -p showoff-craft --example render_sample -- memory
//! ```
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::time::Instant;

use common::*;
use showoff_annot::*;
use showoff_craft::{Gpu, StillPreview, UpdateStats, hit_test, measured_bounds, render_still};

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn base_png(dir: &Path, w: u32, h: u32) -> PathBuf {
    let path = dir.join(format!("base_{w}x{h}.png"));
    if !path.exists() {
        write_png(&path, w, h, &fake_screenshot(w, h));
    }
    path
}

/// A window capture: the fake screenshot with transparent corners and a
/// soft shadow band around it.
fn window_png(dir: &Path, w: u32, h: u32) -> PathBuf {
    let path = dir.join(format!("window_{w}x{h}.png"));
    if !path.exists() {
        let mut rgba = fake_screenshot(w, h);
        let margin = 60;
        for y in 0..h {
            for x in 0..w {
                let edge = x.min(y).min(w - 1 - x).min(h - 1 - y);
                if edge < margin {
                    let i = ((y * w + x) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&[0, 0, 0, (edge * 2) as u8]);
                }
            }
        }
        write_png(&path, w, h, &rgba);
    }
    path
}

/// Timings of `measured_bounds` and `hit_test`, which need no device.
fn bench_bounds() {
    println!("=== measured_bounds and hit_test ===");
    let time = |f: &mut dyn FnMut()| {
        let mut v: Vec<f64> = (0..200)
            .map(|_| {
                let t = Instant::now();
                f();
                ms(t) * 1000.0
            })
            .collect();
        (q(&mut v, 0.5), q(&mut v, 0.95))
    };
    for n in [10usize, 50, 200] {
        let (doc, _) = grid_document(3440, 1440, n);
        let t = Instant::now();
        let first = measured_bounds(&doc);
        let first_us = ms(t) * 1000.0;
        assert_eq!(first.len(), n);
        let (b50, b95) = time(&mut || {
            std::hint::black_box(measured_bounds(&doc));
        });
        let at = Point::new(1700.0, 700.0);
        let (h50, h95) = time(&mut || {
            std::hint::black_box(hit_test(&doc, at, 6.0));
        });
        println!(
            "{n:>3} objects of mixed kinds: measured_bounds first call {first_us:7.1} us, then median {b50:6.1} p95 {b95:6.1} us | hit_test median {h50:6.1} p95 {h95:6.1} us"
        );
    }
    // The worst case: every object is text, and every text changes on every
    // call, so nothing comes from the engine's layout cache.
    let mut serial = 0u64;
    for n in [10usize, 50] {
        let (b50, b95) = time(&mut || {
            let mut doc = Document::new(3440, 1440, 2.0);
            for i in 0..n {
                serial += 1;
                let text = format!(
                    "Paragraph {serial} of text that is long enough to wrap twice in its box"
                );
                if i % 2 == 0 {
                    add(
                        &mut doc,
                        Text {
                            width: Some(300.0),
                            ..Text::new(Point::new(40.0, 40.0), text)
                        },
                    );
                } else {
                    add(
                        &mut doc,
                        Callout::new(
                            Rect::new(40.0, 40.0, 300.0, 60.0),
                            Point::new(0.0, 0.0),
                            text,
                        ),
                    );
                }
            }
            std::hint::black_box(measured_bounds(&doc));
        });
        println!(
            "{n:>3} wrapped texts and callouts, all new text every call (building the document included): median {b50:6.1} p95 {b95:6.1} us"
        );
    }
}

fn diff(a: &[u8], b: &[u8]) -> String {
    let n = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| x != y)
        .count();
    let max = a
        .iter()
        .zip(b)
        .map(|(x, y)| x.abs_diff(*y))
        .max()
        .unwrap_or(0);
    format!(
        "{n} of {} pixels differ, largest channel difference {max}",
        a.len() / 4
    )
}

fn sample(out: &Path, w: u32, h: u32) {
    std::fs::create_dir_all(out).unwrap();
    let base = base_png(out, w, h);
    let doc = sample_document(w, h, 2.0);
    println!(
        "sample document: {w}x{h}, {} objects: {}",
        doc.objects.len(),
        doc.objects
            .iter()
            .map(|o| o.shape.kind())
            .collect::<Vec<_>>()
            .join(" ")
    );

    let t = Instant::now();
    let image = render_still(&doc, &base).expect("render_still");
    println!("render_still (export, CPU reference): {:.1} ms", ms(t));
    write_png(
        &out.join("sample_export.png"),
        image.width_px,
        image.height_px,
        &image.rgba,
    );

    let t = Instant::now();
    let gpu = Gpu::shared().expect("gpu");
    println!("device `{}` created in {:.1} ms", gpu.name(), ms(t));
    let t = Instant::now();
    let mut preview = StillPreview::open(&doc, &base).expect("open");
    println!(
        "StillPreview::open (project build + first frame): {:.1} ms; {:?}",
        ms(t),
        preview.last_update()
    );
    let shown = preview.read_image().expect("read");
    write_png(
        &out.join("sample_preview.png"),
        shown.width_px,
        shown.height_px,
        &shown.rgba,
    );
    println!(
        "preview surface vs export: {}",
        diff(&shown.rgba, &image.rgba)
    );

    // move the first arrow a pixel at a time
    let arrow = doc
        .objects
        .iter()
        .find(|o| o.shape.kind() == "arrow")
        .unwrap()
        .id;
    let mut history = History::new(doc.clone());
    let mut times = Vec::new();
    for _ in 0..60 {
        history
            .apply_in_gesture(
                &Command::Move {
                    id: arrow,
                    dx: 1.0,
                    dy: 0.5,
                },
                Some(1),
            )
            .unwrap();
        let t = Instant::now();
        preview.update(history.document()).expect("update");
        times.push(ms(t));
    }
    times.sort_by(f64::total_cmp);
    println!(
        "update after moving one arrow: median {:.2} ms, p95 {:.2} ms; last {:?}",
        times[30],
        times[57],
        preview.last_update()
    );

    // crop
    history
        .apply(&Command::SetCrop {
            crop: Some(Rect::new(
                f64::from(w) * 0.08,
                f64::from(h) * 0.08,
                f64::from(w) * 0.6,
                f64::from(h) * 0.6,
            )),
        })
        .unwrap();
    let t = Instant::now();
    let surface = preview.update(history.document()).expect("crop");
    println!(
        "update after a crop: {:.1} ms -> surface {}x{} (id {})",
        ms(t),
        surface.width_px(),
        surface.height_px(),
        surface.id()
    );
    let cropped = preview.read_image().unwrap();
    write_png(
        &out.join("sample_preview_cropped.png"),
        cropped.width_px,
        cropped.height_px,
        &cropped.rgba,
    );
    println!("wrote {}", out.join("sample_export.png").display());
    println!("wrote {}", out.join("sample_preview.png").display());
    println!("wrote {}", out.join("sample_preview_cropped.png").display());
}

struct Run {
    total: Vec<f64>,
    sync: Vec<f64>,
    plan: Vec<f64>,
    comp: Vec<f64>,
    wait: Vec<f64>,
    last: UpdateStats,
}

fn q(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// Drag object `id` for `n` updates and collect the update timings.
fn drag(preview: &mut StillPreview, doc: &Document, id: ObjectId, n: usize) -> Run {
    let mut history = History::new(doc.clone());
    let mut run = Run {
        total: vec![],
        sync: vec![],
        plan: vec![],
        comp: vec![],
        wait: vec![],
        last: UpdateStats::default(),
    };
    for i in 0..n {
        let (dx, dy) = if (i / 30) % 2 == 0 {
            (1.5, 1.0)
        } else {
            (-1.5, -1.0)
        };
        history
            .apply_in_gesture(&Command::Move { id, dx, dy }, Some(1))
            .unwrap();
        let t = Instant::now();
        preview.update(history.document()).expect("update");
        let total = ms(t);
        let s = preview.last_update();
        if i >= 5 {
            run.total.push(total);
            run.sync.push(s.sync_ms);
            run.plan.push(s.plan_ms);
            run.comp.push(s.composite_ms);
            run.wait.push(s.gpu_wait_ms);
        }
        run.last = s;
    }
    run
}

fn report(label: &str, open_ms: f64, mut r: Run) {
    println!(
        "{label:<58} open {open_ms:>6.1} | update median {:>6.2} p95 {:>6.2} max {:>6.2} ms | sync {:.2} plan {:.2} composite {:.2} gpu wait {:.2} | layers {} uploaded {:.1} MB",
        q(&mut r.total, 0.5),
        q(&mut r.total, 0.95),
        q(&mut r.total, 1.0),
        q(&mut r.sync, 0.5),
        q(&mut r.plan, 0.5),
        q(&mut r.comp, 0.5),
        q(&mut r.wait, 0.5),
        r.last.layers,
        r.last.uploaded_bytes as f64 / 1e6,
    );
}

fn bench(out: &Path) {
    std::fs::create_dir_all(out).unwrap();
    bench_bounds();
    let _keep = Gpu::shared().expect("gpu");
    for (w, h) in [(3440u32, 1440u32), (3024, 1964)] {
        let base = base_png(out, w, h);
        println!("=== {w}x{h} ===");
        // warm the file cache and the pipelines
        drop(StillPreview::open(&Document::new(w, h, 2.0), &base).expect("warm"));
        for n in [1usize, 10, 50] {
            let (doc, ids) = grid_document(w, h, n);
            let t = Instant::now();
            let mut preview = StillPreview::open(&doc, &base).expect("open");
            let open_ms = ms(t);
            let r = drag(&mut preview, &doc, ids[0], 125);
            report(&format!("{n} objects, dragging one arrow"), open_ms, r);
        }
        // the costly kinds, in a 10-object document
        let (doc, ids) = grid_document(w, h, 10);
        let extra: Vec<(&str, Shape, bool)> = vec![
            (
                "+ 1 blur, dragging the arrow",
                Blur::new(Rect::new(300.0, 300.0, 400.0, 120.0)).into(),
                false,
            ),
            (
                "+ 1 blur, dragging the blur",
                Blur::new(Rect::new(300.0, 300.0, 400.0, 120.0)).into(),
                true,
            ),
            (
                "+ 1 pixelate, dragging the arrow",
                Pixelate::new(Rect::new(300.0, 300.0, 400.0, 120.0)).into(),
                false,
            ),
            (
                "+ 1 pixelate, dragging the pixelate",
                Pixelate::new(Rect::new(300.0, 300.0, 400.0, 120.0)).into(),
                true,
            ),
            (
                "+ 1 spotlight, dragging the arrow",
                Spotlight::new(Rect::new(300.0, 300.0, 600.0, 300.0)).into(),
                false,
            ),
            (
                "+ 1 spotlight, dragging the spotlight",
                Spotlight::new(Rect::new(300.0, 300.0, 600.0, 300.0)).into(),
                true,
            ),
            (
                "+ 1 corner-to-corner arrow, dragging it",
                Arrow::new(
                    Point::new(40.0, 40.0),
                    Point::new(f64::from(w) - 80.0, f64::from(h) - 80.0),
                )
                .into(),
                true,
            ),
            (
                "+ 1 corner-to-corner arrow, dragging a small arrow",
                Arrow::new(
                    Point::new(40.0, 40.0),
                    Point::new(f64::from(w) - 80.0, f64::from(h) - 80.0),
                )
                .into(),
                false,
            ),
        ];
        for (label, shape, drag_it) in extra {
            let mut d = doc.clone();
            let id = add(&mut d, shape);
            let t = Instant::now();
            let mut preview = StillPreview::open(&d, &base).expect("open");
            let open_ms = ms(t);
            let r = drag(&mut preview, &d, if drag_it { id } else { ids[0] }, 65);
            report(&format!("10 objects {label}"), open_ms, r);
        }
        // New in M1b: soft-edged blurs, text that wraps, a transparent base.
        let soft = || Blur {
            feather: 24.0,
            ..Blur::new(Rect::new(300.0, 300.0, 400.0, 120.0))
        };
        let wrapped = || Text {
            width: Some(260.0),
            ..Text::new(
                Point::new(300.0, 300.0),
                "A paragraph of text that wraps in its box, three lines or so",
            )
        };
        let grown = || {
            Callout::new(
                Rect::new(300.0, 300.0, 260.0, 40.0),
                Point::new(280.0, 520.0),
                "A callout that has outgrown the box it was drawn with",
            )
        };
        let more: Vec<(&str, Shape, bool)> = vec![
            ("+ 1 soft blur, dragging the arrow", soft().into(), false),
            ("+ 1 soft blur, dragging the blur", soft().into(), true),
            ("+ 1 wrapped text, dragging it", wrapped().into(), true),
            ("+ 1 grown callout, dragging it", grown().into(), true),
        ];
        for (label, shape, drag_it) in more {
            let mut d = doc.clone();
            let id = add(&mut d, shape);
            let t = Instant::now();
            let mut preview = StillPreview::open(&d, &base).expect("open");
            let open_ms = ms(t);
            let r = drag(&mut preview, &d, if drag_it { id } else { ids[0] }, 65);
            report(&format!("10 objects {label}"), open_ms, r);
        }
        {
            let window = window_png(out, w, h);
            drop(StillPreview::open(&Document::new(w, h, 2.0), &window).expect("warm"));
            let t = Instant::now();
            let mut preview = StillPreview::open(&doc, &window).expect("open");
            let open_ms = ms(t);
            let r = drag(&mut preview, &doc, ids[0], 125);
            report(
                "10 objects on a transparent window capture (checkerboard), dragging one arrow",
                open_ms,
                r,
            );
        }
        let (doc, _) = grid_document(w, h, 10);
        let mut times: Vec<f64> = (0..5)
            .map(|_| {
                let t = Instant::now();
                render_still(&doc, &base).expect("export");
                ms(t)
            })
            .collect();
        println!(
            "render_still, 10 objects: median {:.1} ms",
            q(&mut times, 0.5)
        );
    }
}

/// `phys_footprint` of this process in MB, from `/usr/bin/footprint`.
fn footprint() -> f64 {
    let out = std::process::Command::new("/usr/bin/footprint")
        .arg(std::process::id().to_string())
        .output()
        .expect("footprint");
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        // "showoff ... [123]: 64-bit    Footprint: 310 MB (16384 bytes per page)"
        if let Some(rest) = line.split("Footprint:").nth(1) {
            let mut it = rest.split_whitespace();
            let (n, unit) = (
                it.next().unwrap_or("0").parse::<f64>().unwrap_or(0.0),
                it.next().unwrap_or("MB"),
            );
            return match unit {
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

fn memory(out: &Path) {
    std::fs::create_dir_all(out).unwrap();
    let (w, h) = (3440u32, 1440u32);
    let base = base_png(out, w, h);
    let mark = |label: &str| println!("{:<66} {:>6.0} MB", label, footprint());
    let pause = || std::thread::sleep(std::time::Duration::from_millis(1200));
    mark("process start");
    let gpu = Gpu::shared().expect("gpu");
    mark("wgpu device created, nothing drawn");
    let empty = Document::new(w, h, 2.0);
    let preview = StillPreview::open(&empty, &base).expect("open");
    mark("preview open, no objects (3440x1440)");
    println!("    top: {:?}", footprint_top(5));
    drop(preview);
    mark("preview closed, device kept");
    pause();
    mark("... 1.2 s later");
    println!("    top: {:?}", footprint_top(5));

    let (doc, ids) = grid_document(w, h, 10);
    let mut preview = StillPreview::open(&doc, &base).expect("open");
    mark("preview open, 10 small objects");
    let mut history = History::new(doc);
    for _ in 0..200 {
        history
            .apply_in_gesture(
                &Command::Move {
                    id: ids[0],
                    dx: 1.0,
                    dy: 0.5,
                },
                Some(1),
            )
            .unwrap();
        preview.update(history.document()).unwrap();
    }
    mark("... after 200 updates dragging a small arrow");

    let mut d = history.document().clone();
    let big = add(
        &mut d,
        Arrow::new(Point::new(40.0, 40.0), Point::new(3300.0, 1380.0)),
    );
    let mut history = History::new(d);
    preview.update(history.document()).unwrap();
    mark("... + one corner-to-corner arrow");
    for _ in 0..120 {
        history
            .apply_in_gesture(
                &Command::Move {
                    id: big,
                    dx: 1.0,
                    dy: 0.5,
                },
                Some(2),
            )
            .unwrap();
        preview.update(history.document()).unwrap();
    }
    mark("... after 120 updates dragging the corner-to-corner arrow");
    println!("    top: {:?}", footprint_top(5));

    let mut d = history.document().clone();
    let pix = add(&mut d, Pixelate::new(Rect::new(300.0, 300.0, 400.0, 120.0)));
    add(&mut d, Blur::new(Rect::new(900.0, 300.0, 400.0, 120.0)));
    add(
        &mut d,
        Spotlight::new(Rect::new(1500.0, 300.0, 600.0, 300.0)),
    );
    let mut history = History::new(d);
    preview.update(history.document()).unwrap();
    for _ in 0..60 {
        history
            .apply_in_gesture(
                &Command::Move {
                    id: pix,
                    dx: 1.0,
                    dy: 0.5,
                },
                Some(3),
            )
            .unwrap();
        preview.update(history.document()).unwrap();
    }
    mark("... + pixelate, blur, spotlight; 60 updates dragging the pixelate");
    println!("    top: {:?}", footprint_top(5));
    drop(preview);
    mark("preview closed, device kept");
    pause();
    mark("... 1.2 s later");
    println!("    top: {:?}", footprint_top(5));
    drop(gpu);
    pause();
    mark("device released, 1.2 s later");

    let (doc, _) = grid_document(w, h, 50);
    let preview = StillPreview::open(&doc, &base).expect("open");
    mark("opened again with 50 objects (new device)");
    drop(preview);
    pause();
    mark("closed (device released with it), 1.2 s later");
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let default_out = std::env::temp_dir().join("showoff-craft-sample");
    match args.first().map(String::as_str) {
        Some("bench") => bench(&args.get(1).map(PathBuf::from).unwrap_or(default_out)),
        Some("memory") => memory(&args.get(1).map(PathBuf::from).unwrap_or(default_out)),
        first => {
            let out = first.map(PathBuf::from).unwrap_or(default_out);
            let (w, h) = args
                .get(1)
                .and_then(|s| s.split_once('x'))
                .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
                .unwrap_or((1600, 1000));
            sample(&out, w, h);
        }
    }
}
