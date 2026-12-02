//! Exercises `showoff-capture` from a terminal and measures it.
//!
//! ```text
//! cargo run --release -p showoff-capture --example capture -- list
//! cargo run --release -p showoff-capture --example capture -- stills [--out DIR] [--p3]
//! cargo run --release -p showoff-capture --example capture -- bench [--runs N]
//! cargo run --release -p showoff-capture --example capture -- verify [--out DIR]
//! ```
//!
//! Captures are written to a fresh directory under the system temp directory
//! unless `--out` names one. Uses the terminal's Screen Recording grant.

// An example is a test tool: it may stop on the first failure.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::error::Error;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use showoff_capture::{
    CaptureBackend, ColorSpace, Content, MacBackend, Rect, Still, StillOptions, Target,
    snap_to_pixels,
};

type Res<T> = Result<T, Box<dyn Error>>;

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map_or("list", String::as_str);
    let flag = |name: &str| args.iter().any(|a| a == name);
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_time()
        .build()?;
    let backend = MacBackend::new();
    if cmd == "first-call" {
        // Nothing has touched CoreGraphics yet: the capture must cope.
        let display = value("--display").and_then(|v| v.parse().ok()).unwrap_or(1);
        let still =
            rt.block_on(backend.still(&sample_region(display), &StillOptions::default()))?;
        println!(
            "first call in the process: region {}x{} px",
            still.width_px, still.height_px
        );
        return Ok(());
    }
    println!("permission_status = {:?}", backend.permission_status());

    match cmd {
        "list" => rt.block_on(list(&backend)),
        "request" => {
            println!("request_permission = {:?}", backend.request_permission());
            Ok(())
        }
        "stills" => {
            let out = out_dir(value("--out"))?;
            let color = if flag("--p3") {
                ColorSpace::DisplayP3
            } else {
                ColorSpace::Srgb
            };
            rt.block_on(stills(&backend, &out, color))
        }
        "bench" => {
            let runs = value("--runs").and_then(|v| v.parse().ok()).unwrap_or(25);
            rt.block_on(bench(&backend, runs))
        }
        "verify" => {
            let out = out_dir(value("--out"))?;
            // Fetch before our own window exists, so the cache is stale in
            // exactly the way the own-window test needs.
            rt.block_on(backend.content())?;
            let own = own_window::show();
            let result = rt.block_on(verify(&backend, &out, own.as_ref()));
            drop(own);
            result
        }
        other => Err(format!("unknown command {other}; try list, stills, bench, verify").into()),
    }
}

fn out_dir(given: Option<&str>) -> Res<PathBuf> {
    let dir = given.map_or_else(
        || std::env::temp_dir().join(format!("showoff-capture-{}", std::process::id())),
        PathBuf::from,
    );
    std::fs::create_dir_all(&dir)?;
    println!("writing to {}", dir.display());
    Ok(dir)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// min / median / p90 / max of a set of durations, in milliseconds.
fn stats(label: &str, mut samples: Vec<Duration>) {
    samples.sort();
    let n = samples.len();
    if n == 0 {
        println!("{label:<58} no samples");
        return;
    }
    let median = if n % 2 == 1 {
        ms(samples[n / 2])
    } else {
        ms(samples[n / 2 - 1] + samples[n / 2]) / 2.0
    };
    println!(
        "{label:<58} n={n:<3} min={:>6.1} median={median:>6.1} p90={:>6.1} max={:>6.1} ms",
        ms(samples[0]),
        ms(samples[(n * 9 / 10).min(n - 1)]),
        ms(samples[n - 1]),
    );
}

fn save_png(still: &Still, path: &Path) -> Res<Duration> {
    let t = Instant::now();
    let rgba = still.to_rgba8()?;
    let mut info = png::Info::with_size(still.width_px, still.height_px);
    info.color_type = png::ColorType::Rgba;
    info.bit_depth = png::BitDepth::Eight;
    if still.color_space != ColorSpace::Srgb {
        // Wide-colour pixels are only right with their profile attached.
        info.icc_profile = still.color_space.icc_profile().map(Into::into);
    }
    let mut encoder = png::Encoder::with_info(BufWriter::new(File::create(path)?), info)?;
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgba)?;
    writer.finish()?;
    Ok(t.elapsed())
}

fn print_content(content: &Content) {
    for d in &content.displays {
        println!(
            "display {:>10} main={:<5} scale={} frame=({}, {}, {}x{}) name={:?}",
            d.id, d.main, d.scale, d.frame.x, d.frame.y, d.frame.w, d.frame.h, d.name
        );
    }
    for w in &content.windows {
        // Titles can be private; print their length, not their text.
        println!(
            "window z={:<3} id={:<7} display={:<10} pid={:<6} layer={} frame=({}, {}, {}x{}) app={:?} bundle={:?} title_chars={}",
            w.z,
            w.id,
            w.display,
            w.pid,
            w.layer,
            w.frame.x,
            w.frame.y,
            w.frame.w,
            w.frame.h,
            w.app,
            w.bundle_id,
            w.title.chars().count()
        );
    }
}

async fn list(backend: &MacBackend) -> Res<()> {
    let t = Instant::now();
    let content = backend.content().await?;
    println!("content() took {:.1} ms", ms(t.elapsed()));
    print_content(&content);
    Ok(())
}

/// A region well inside any display: 800x600 points at (100, 100).
fn sample_region(display: u32) -> Target {
    Target::Region {
        display,
        rect: Rect::new(100.0, 100.0, 800.0, 600.0),
    }
}

async fn stills(backend: &MacBackend, out: &Path, color: ColorSpace) -> Res<()> {
    let content = backend.content().await?;
    print_content(&content);
    let opts = StillOptions {
        shadow: true,
        color,
        ..StillOptions::default()
    };
    let mut jobs: Vec<(String, Target, StillOptions)> = Vec::new();
    for d in &content.displays {
        jobs.push((
            format!("display-{}", d.id),
            Target::Display { display: d.id },
            opts,
        ));
        jobs.push((format!("region-{}", d.id), sample_region(d.id), opts));
    }
    for w in content.windows.iter().take(3) {
        let target = Target::Window { window: w.id };
        jobs.push((format!("window-{}-shadow", w.id), target, opts));
        jobs.push((
            format!("window-{}-plain", w.id),
            target,
            StillOptions {
                shadow: false,
                ..opts
            },
        ));
    }
    for (name, target, opts) in jobs {
        let t = Instant::now();
        let still = match backend.still(&target, &opts).await {
            Ok(still) => still,
            Err(e) => {
                println!("{name:<28} FAILED after {:.1} ms: {e}", ms(t.elapsed()));
                continue;
            }
        };
        let took = t.elapsed();
        let path = out.join(format!("{name}.png"));
        let png = save_png(&still, &path)?;
        println!(
            "{name:<28} {}x{} px scale={} {:?} source={:?}/{:?} capture={:.1} ms png={:.1} ms -> {}",
            still.width_px,
            still.height_px,
            still.scale,
            still.color_space,
            still.source.kind,
            still.source.app,
            ms(took),
            ms(png),
            path.display()
        );
    }
    Ok(())
}

async fn bench(backend: &MacBackend, runs: usize) -> Res<()> {
    let mut samples = Vec::new();
    for _ in 0..runs {
        let t = Instant::now();
        backend.content().await?;
        samples.push(t.elapsed());
    }
    stats("content()", samples);

    let content = backend.content().await?;
    let opts = StillOptions::default();
    let mut targets: Vec<(String, Target)> = Vec::new();
    for d in &content.displays {
        let what = format!("{}x{} @{}x", d.frame.w, d.frame.h, d.scale);
        targets.push((
            format!("display {} ({what})", d.id),
            Target::Display { display: d.id },
        ));
        targets.push((
            format!("region 800x600pt on {} (@{}x)", d.id, d.scale),
            sample_region(d.id),
        ));
    }
    let mut targets: Vec<(String, Target, StillOptions)> = targets
        .into_iter()
        .map(|(label, target)| (label, target, opts))
        .collect();
    if let Some(w) = content.windows.first() {
        let what = format!("{}x{}pt, {}", w.frame.w, w.frame.h, w.app);
        let target = Target::Window { window: w.id };
        targets.push((format!("window {} ({what}) + shadow", w.id), target, opts));
        let plain = StillOptions {
            shadow: false,
            ..opts
        };
        targets.push((format!("window {} ({what}) no shadow", w.id), target, plain));
    }

    for (label, target, opts) in &targets {
        let mut warm = Vec::new();
        let mut rgba = Vec::new();
        let mut size = (0, 0);
        for _ in 0..runs {
            let t = Instant::now();
            let still = backend.still(target, opts).await?;
            warm.push(t.elapsed());
            let t = Instant::now();
            let bytes = still.to_rgba8()?;
            rgba.push(t.elapsed());
            size = (still.width_px, still.height_px);
            std::hint::black_box(bytes);
        }
        stats(
            &format!("still {label} [{}x{} px] cached", size.0, size.1),
            warm,
        );
        stats("    + to_rgba8()", rgba);

        let mut cold = Vec::new();
        for _ in 0..runs {
            backend.clear_cache();
            let t = Instant::now();
            backend.still(target, opts).await?;
            cold.push(t.elapsed());
        }
        stats("    same, no cache (fetches shareable content)", cold);
    }

    for d in &content.displays {
        let mut samples = Vec::new();
        for _ in 0..runs {
            let t = Instant::now();
            let s = backend.snapshot(d.id).await?;
            samples.push(t.elapsed());
            std::hint::black_box(s.id());
        }
        stats(&format!("snapshot({})", d.id), samples);
    }
    Ok(())
}

/// Number of pixels that differ between two equally sized RGBA buffers.
fn differing(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0.iter())
        .filter(|(x, y)| x != y)
        .count()
}

/// Number of pixels where some channel differs by more than 48 levels: a
/// cursor against its background, not video noise.
fn strongly_differing(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0.iter())
        .filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 48))
        .count()
}

/// Crops a tightly packed RGBA image.
fn crop(rgba: &[u8], width: u32, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let start = ((row * width + x) * 4) as usize;
        out.extend_from_slice(&rgba[start..start + (w * 4) as usize]);
    }
    out
}

async fn verify(backend: &MacBackend, out: &Path, own: Option<&own_window::Shown>) -> Res<()> {
    // First, while `backend`'s cache still predates our window.
    println!("\n== own window ==");
    let mut failures = match own {
        None => {
            println!("SKIP could not create a window in this process");
            0
        }
        Some(own) => own_window_test(backend, own).await?,
    };

    let content = backend.content().await?;
    print_content(&content);
    let opts = StillOptions::default();
    let mut check = |ok: bool, what: String| {
        println!("{} {what}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            failures += 1;
        }
    };

    println!("\n== region size and placement ==");
    for d in &content.displays {
        let full = backend
            .still(&Target::Display { display: d.id }, &opts)
            .await?;
        let full_rgba = full.to_rgba8()?;
        check(
            f64::from(full.width_px) == d.frame.w * d.scale
                && f64::from(full.height_px) == d.frame.h * d.scale,
            format!(
                "display {} @{}x: {}x{} pt -> {}x{} px",
                d.id, d.scale, d.frame.w, d.frame.h, full.width_px, full.height_px
            ),
        );
        let opaque = full_rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
        check(opaque, format!("display {} still is fully opaque", d.id));
        let raw_translucent = full.surface.with_bgra(|bytes, stride| {
            bytes
                .chunks(stride)
                .take(full.height_px as usize)
                .flat_map(|row| row[..full.width_px as usize * 4].as_chunks::<4>().0)
                .filter(|p| p[3] != 255)
                .count()
        })?;
        println!(
            "     (raw surface bytes of display {}: {raw_translucent} pixels with alpha below 255)",
            d.id
        );

        let rects = [
            Rect::new(100.0, 50.0, 333.0, 222.0),
            Rect::new(100.5, 50.5, 333.5, 222.0),
            Rect::new(100.0, 50.0, 333.5, 222.0),
            Rect::new(100.5, 50.0, 333.0, 222.0),
            Rect::new(100.0, 50.5, 333.0, 222.5),
            Rect::new(10.4, 7.0, 100.2, 10.0),
            Rect::new(d.frame.w - 40.0, d.frame.h - 30.0, 100.0, 100.0),
            Rect::new(0.0, 0.0, d.frame.w, d.frame.h),
        ];
        for rect in rects {
            let want = snap_to_pixels(&rect, d.scale, full.width_px, full.height_px)
                .ok_or("empty test rect")?;
            // The screen is live; take the region and a fresh full frame and
            // keep the attempt with the fewest differences.
            let mut best = (usize::MAX, usize::MAX, 0, 0);
            for _ in 0..3 {
                let region = backend
                    .still(
                        &Target::Region {
                            display: d.id,
                            rect,
                        },
                        &opts,
                    )
                    .await?;
                let full = backend
                    .still(&Target::Display { display: d.id }, &opts)
                    .await?;
                let full_rgba = full.to_rgba8()?;
                let region_rgba = region.to_rgba8()?;
                let same_size = region.width_px == want.w && region.height_px == want.h;
                let (diff, shifted) = if same_size {
                    let at = |dx: u32, dy: u32| {
                        if want.x + dx + want.w > full.width_px
                            || want.y + dy + want.h > full.height_px
                        {
                            return usize::MAX;
                        }
                        let c = crop(
                            &full_rgba,
                            full.width_px,
                            want.x + dx,
                            want.y + dy,
                            want.w,
                            want.h,
                        );
                        differing(&region_rgba, &c)
                    };
                    (at(0, 0), at(1, 0).min(at(0, 1)))
                } else {
                    (usize::MAX, usize::MAX)
                };
                if diff < best.0 {
                    best = (diff, shifted, region.width_px, region.height_px);
                }
                if diff == 0 {
                    break;
                }
            }
            let total = (want.w * want.h) as usize;
            // On a live screen a few pixels change between two captures;
            // placement is right when the unshifted crop matches far better
            // than the crop one pixel off. Where no shifted crop exists
            // (the rect touches the far edges) only the size is judged.
            let placed = if best.1 == usize::MAX {
                true
            } else {
                best.0 * 20 <= total && best.0 * 10 < best.1.max(1)
            };
            check(
                best.2 == want.w && best.3 == want.h && placed,
                format!(
                    "display {} @{}x region ({}, {}, {}x{}) pt -> {}x{} px (want {}x{} at px {},{}); \
                     pixels differing from the full-display crop: {} of {total} \
                     (crop shifted by one pixel: {})",
                    d.id,
                    d.scale,
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    best.2,
                    best.3,
                    want.w,
                    want.h,
                    want.x,
                    want.y,
                    best.0,
                    if best.1 == usize::MAX {
                        "n/a".to_owned()
                    } else {
                        best.1.to_string()
                    },
                ),
            );
        }
    }

    println!("\n== window stills ==");
    for w in content.windows.iter().take(3) {
        let scale = content
            .displays
            .iter()
            .find(|d| d.id == w.display)
            .map_or(1.0, |d| d.scale);
        for shadow in [false, true] {
            let o = StillOptions { shadow, ..opts };
            let still = backend.still(&Target::Window { window: w.id }, &o).await?;
            let rgba = still.surface.to_bgra8_premultiplied()?;
            let total = rgba.len() / 4;
            let clear = rgba.as_chunks::<4>().0.iter().filter(|p| p[3] == 0).count();
            let partial = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0 && p[3] != 255)
                .count();
            let over = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3])
                .count();
            // The anti-aliased top-left corner: the first partly transparent
            // pixels of the first rows that have any.
            let row_bytes = still.width_px as usize * 4;
            let samples: Vec<&[u8; 4]> = rgba
                .chunks_exact(row_bytes)
                .flat_map(|row| row.as_chunks::<4>().0.iter().take(40))
                .filter(|p| p[3] != 0 && p[3] != 255)
                .take(4)
                .collect();
            let corner = &rgba[0..4];
            let name = format!(
                "verify-window-{}-{}.png",
                w.id,
                if shadow { "shadow" } else { "plain" }
            );
            save_png(&still, &out.join(&name))?;
            println!(
                "window {} ({}) frame {}x{} pt @{}x shadow={shadow}: {}x{} px, still.scale={}, \
                 alpha 0: {clear}, partial: {partial}, of {total}; top-left pixel bgra={corner:?}; \
                 first partly transparent pixels near the left edge (bgra)={samples:?}; \
                 pixels with a colour channel above alpha: {over}; {name}",
                w.id,
                w.app,
                w.frame.w,
                w.frame.h,
                scale,
                still.width_px,
                still.height_px,
                still.scale
            );
            if !shadow {
                check(
                    f64::from(still.width_px) == (w.frame.w * scale).round()
                        && f64::from(still.height_px) == (w.frame.h * scale).round(),
                    format!(
                        "window {} without shadow is exactly its frame in pixels",
                        w.id
                    ),
                );
            }
            check(
                clear > 0 && corner[3] == 0,
                format!(
                    "window {} shadow={shadow} keeps transparency (corner pixel alpha 0)",
                    w.id
                ),
            );
        }
    }

    println!("\n== colour ==");
    for space in [ColorSpace::Srgb, ColorSpace::DisplayP3] {
        let icc = space.icc_profile().map_or(0, |p| p.len());
        check(icc > 0, format!("{space:?}: ICC profile of {icc} bytes"));
    }
    for d in &content.displays {
        // The same patch in both spaces; keep the attempt where two sRGB
        // captures agree best, so screen changes are not counted as colour.
        let target = Target::Region {
            display: d.id,
            rect: Rect::new(100.0, 50.0, 333.0, 222.0),
        };
        let p3_opts = StillOptions {
            color: ColorSpace::DisplayP3,
            ..opts
        };
        let mut best: Option<(usize, usize, [u8; 4], [u8; 4])> = None;
        for _ in 0..3 {
            let a = backend.still(&target, &opts).await?.to_rgba8()?;
            let p3 = backend.still(&target, &p3_opts).await?;
            let p3_tagged = p3.color_space == ColorSpace::DisplayP3;
            let p3 = p3.to_rgba8()?;
            let b = backend.still(&target, &opts).await?.to_rgba8()?;
            if !p3_tagged || a.len() != p3.len() {
                return Err("Display P3 still has the wrong tag or size".into());
            }
            let attempt = (
                differing(&a, &b),
                differing(&a, &p3),
                [a[0], a[1], a[2], a[3]],
                [p3[0], p3[1], p3[2], p3[3]],
            );
            if best.is_none_or(|x| attempt.0 < x.0) {
                best = Some(attempt);
            }
        }
        if let Some((drift, changed, srgb_px, p3_px)) = best {
            println!(
                "display {} ({}): sRGB vs sRGB again: {drift} px differ; sRGB vs Display P3: \
                 {changed} px differ of {}; first pixel sRGB rgba={srgb_px:?} Display P3 rgba={p3_px:?}",
                d.id,
                d.name,
                333 * 222 * (d.scale * d.scale) as usize
            );
            check(
                changed > drift,
                format!(
                    "display {}: asking for Display P3 changes the pixel values",
                    d.id
                ),
            );
        }
    }

    println!("\n== cursor ==");
    failures += cursor_test(backend, &content).await?;

    if failures == 0 {
        println!("\nverify: all checks passed");
        Ok(())
    } else {
        Err(format!("verify: {failures} check(s) failed").into())
    }
}

/// Captures a display region through ScreenCaptureKit directly, with nothing
/// excluded: the control for the cursor and own-window tests.
async fn control_capture(display: u32, rect: Rect, scale: f64, cursor: bool) -> Res<Vec<u8>> {
    use screencapturekit::async_api::{AsyncSCScreenshotManager, AsyncSCShareableContent};
    use screencapturekit::cg::CGRect;
    use screencapturekit::cm::CMSampleBufferExt;
    use screencapturekit::stream::configuration::SCStreamConfiguration;
    use screencapturekit::stream::content_filter::SCContentFilter;

    let content = AsyncSCShareableContent::get().await?;
    let sc_display = content
        .displays()
        .into_iter()
        .find(|d| d.display_id() == display)
        .ok_or("control: display not found")?;
    let filter = SCContentFilter::create()
        .with_display(&sc_display)
        .with_excluding_windows(&[])
        .build()?;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (w, h) = ((rect.w * scale) as u32, (rect.h * scale) as u32);
    let mut config = SCStreamConfiguration::new()
        .with_width(w)
        .with_height(h)
        .with_shows_cursor(cursor)
        .with_scales_to_fit(false);
    config.set_source_rect(CGRect::new(rect.x, rect.y, rect.w, rect.h));
    config.set_color_space_name("kCGColorSpaceSRGB")?;
    let sample = AsyncSCScreenshotManager::capture_sample_buffer(&filter, &config).await?;
    let surface = sample
        .pixel_buffer()
        .and_then(|p| p.io_surface())
        .ok_or("control: no surface")?;
    let guard = surface
        .lock_read_only()
        .map_err(|c| format!("control: lock {c}"))?;
    let stride = guard.bytes_per_row();
    // SAFETY: the surface is locked for reading until `guard` drops, and
    // nothing writes to a finished screenshot.
    let bytes = unsafe { guard.as_slice() }.ok_or("control: no base address")?;
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for row in bytes.chunks(stride).take(h as usize) {
        for p in row[..(w * 4) as usize].as_chunks::<4>().0.iter() {
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    Ok(out)
}

async fn cursor_test(backend: &MacBackend, content: &Content) -> Res<usize> {
    let Some((cx, cy)) = cursor::position() else {
        println!("SKIP cannot read the cursor position");
        return Ok(0);
    };
    let Some(d) = content.displays.iter().find(|d| {
        cx >= d.frame.x
            && cx < d.frame.x + d.frame.w
            && cy >= d.frame.y
            && cy < d.frame.y + d.frame.h
    }) else {
        println!("SKIP cursor is on no display");
        return Ok(0);
    };
    // 96x96 points around the cursor, kept inside the display.
    let x = (cx - d.frame.x - 48.0).clamp(0.0, d.frame.w - 96.0).floor();
    let y = (cy - d.frame.y - 48.0).clamp(0.0, d.frame.h - 96.0).floor();
    let rect = Rect::new(x, y, 96.0, 96.0);
    let target = Target::Region {
        display: d.id,
        rect,
    };
    let opts = StillOptions::default();

    // The screen under the cursor may be changing; repeat and keep the
    // cleanest attempt.
    let mut best: Option<(usize, usize, usize)> = None;
    for _ in 0..5 {
        let ours = backend.still(&target, &opts).await?.to_rgba8()?;
        let without = control_capture(d.id, rect, d.scale, false).await?;
        let with = control_capture(d.id, rect, d.scale, true).await?;
        let ours_again = backend.still(&target, &opts).await?.to_rgba8()?;
        let moved = cursor::position() != Some((cx, cy));
        let attempt = (
            strongly_differing(&ours, &without),
            strongly_differing(&ours, &with),
            strongly_differing(&ours, &ours_again),
        );
        if !moved && best.is_none_or(|b| attempt.2 < b.2) {
            best = Some(attempt);
        }
        if !moved && attempt.2 == 0 {
            break;
        }
    }
    let Some((vs_without, vs_with, drift)) = best else {
        println!("SKIP the cursor kept moving");
        return Ok(0);
    };
    println!(
        "cursor at ({cx:.0}, {cy:.0}) on display {} @{}x; 96x96 pt around it, pixels differing by \
         more than 48 levels: ours vs control(showsCursor=false): {vs_without}; \
         ours vs control(showsCursor=true): {vs_with}; \
         ours vs ours again (screen change): {drift}",
        d.id, d.scale
    );
    let ok = vs_without <= drift && vs_with > drift + 20;
    println!(
        "{} still() has no cursor where the control with the cursor has one",
        if ok {
            "PASS"
        } else if vs_with <= drift + 20 {
            "INCONCLUSIVE (the control shows no cursor there either)"
        } else {
            "FAIL"
        }
    );
    Ok(usize::from(!ok && vs_with > drift + 20))
}

/// `backend` arrives with a cache fetched before our window existed.
async fn own_window_test(backend: &MacBackend, own: &own_window::Shown) -> Res<usize> {
    let fresh = MacBackend::new();
    let main = fresh
        .content()
        .await?
        .displays
        .into_iter()
        .find(|d| d.main)
        .ok_or("no main display")?;
    fresh.clear_cache();
    // The centre 20x20 points of our magenta window, display-local.
    let rect = Rect::new(
        own.x + own.w / 2.0 - 10.0,
        own.y + own.h / 2.0 - 10.0,
        20.0,
        20.0,
    );
    let is_magenta = |rgba: &[u8]| {
        let px = rgba.as_chunks::<4>().0;
        px.iter()
            .filter(|p| p[0] > 200 && p[1] < 90 && p[2] > 200)
            .count()
            * 2
            > px.len()
    };
    let mut failures = 0;

    let control = control_capture(main.id, rect, main.scale, false).await?;
    println!(
        "control (ScreenCaptureKit, nothing excluded): centre pixel rgba={:?} magenta={}",
        &control[0..4],
        is_magenta(&control)
    );
    if !is_magenta(&control) {
        println!("SKIP our window is not visible to capture; cannot test exclusion");
        return Ok(0);
    }

    let target = Target::Region {
        display: main.id,
        rect,
    };
    let cases = [
        ("a cache fetched before our window existed", backend),
        ("no cache", &fresh),
        ("a cache that knows this process", backend),
    ];
    for (label, b) in cases {
        let t = Instant::now();
        let still = b.still(&target, &StillOptions::default()).await?;
        let took = ms(t.elapsed());
        let rgba = still.to_rgba8()?;
        let ok = !is_magenta(&rgba);
        println!(
            "{} still() with {label}: centre pixel rgba={:?} magenta={} ({took:.1} ms)",
            if ok { "PASS" } else { "FAIL" },
            &rgba[0..4],
            !ok
        );
        failures += usize::from(!ok);
    }
    let snap = backend.snapshot(main.id).await?;
    let (sw, sh) = (snap.width_px(), snap.height_px());
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (px, py) = (
        ((own.x + own.w / 2.0) * main.scale) as usize,
        ((own.y + own.h / 2.0) * main.scale) as usize,
    );
    let pixel = snap.with_bgra(|bytes, stride| {
        let o = py * stride + px * 4;
        [bytes[o + 2], bytes[o + 1], bytes[o], bytes[o + 3]]
    })?;
    let ok = !is_magenta(&pixel);
    println!(
        "{} snapshot() {sw}x{sh}: pixel under our window rgba={pixel:?}",
        if ok { "PASS" } else { "FAIL" }
    );
    failures += usize::from(!ok);

    let listed = backend
        .content()
        .await?
        .windows
        .iter()
        .any(|w| w.id == own.window_id);
    println!(
        "{} content() does not list our window {}",
        if listed { "FAIL" } else { "PASS" },
        own.window_id
    );
    failures += usize::from(listed);

    let direct = backend
        .still(
            &Target::Window {
                window: own.window_id,
            },
            &StillOptions::default(),
        )
        .await;
    let ok = matches!(direct, Err(showoff_capture::CaptureError::OwnWindow(_)));
    println!(
        "{} still(window = ours) is refused: {:?}",
        if ok { "PASS" } else { "FAIL" },
        direct.as_ref().map(|s| (s.width_px, s.height_px))
    );
    failures += usize::from(!ok);
    Ok(failures)
}

/// Reads the cursor position without moving it and without any permission.
mod cursor {
    use std::ffi::c_void;

    #[repr(C)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const c_void) -> *mut c_void;
        fn CGEventGetLocation(event: *mut c_void) -> CGPoint;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    /// Cursor position in global points (top-left origin).
    pub fn position() -> Option<(f64, f64)> {
        // SAFETY: `CGEventCreate(NULL)` returns an owned event or null; it is
        // null-checked, read once and released once.
        unsafe {
            let event = CGEventCreate(std::ptr::null());
            if event.is_null() {
                return None;
            }
            let p = CGEventGetLocation(event);
            CFRelease(event.cast_const());
            Some((p.x, p.y))
        }
    }
}

/// A magenta window owned by this process, to prove our windows are excluded.
mod own_window {
    use std::ffi::c_void;

    use objc2::encode::{Encode, Encoding};
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    // SAFETY: the layout and encoding are those of CGRect {CGPoint, CGSize}
    // on 64-bit: four doubles.
    unsafe impl Encode for NSRect {
        const ENCODING: Encoding = Encoding::Struct(
            "CGRect",
            &[
                Encoding::Struct("CGPoint", &[Encoding::Double, Encoding::Double]),
                Encoding::Struct("CGSize", &[Encoding::Double, Encoding::Double]),
            ],
        );
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, return_after: u8) -> i32;
    }

    /// The window and where it is, in points from the main display's
    /// top-left corner.
    pub struct Shown {
        window: Retained<AnyObject>,
        pub window_id: u32,
        pub x: f64,
        pub y: f64,
        pub w: f64,
        pub h: f64,
    }

    impl Drop for Shown {
        fn drop(&mut self) {
            // SAFETY: `close` takes no arguments and returns nothing; the
            // window is alive and we are on the main thread (see `show`).
            unsafe {
                let _: () = msg_send![&*self.window, close];
            }
        }
    }

    /// Shows a 240x160 magenta borderless window near the top-left of the
    /// main display. Must be called on the main thread.
    pub fn show() -> Option<Shown> {
        let (x, y, w, h) = (120.0, 120.0, 240.0, 160.0);
        // SAFETY: called from `main` on the main thread, as AppKit requires.
        // Each selector exists with the argument and return types used:
        // `sharedApplication`, `setActivationPolicy:` (NSInteger -> BOOL),
        // `mainScreen` / `frame` (NSRect), `initWithContentRect:styleMask:
        // backing:defer:` (NSRect, NSUInteger, NSUInteger, BOOL),
        // `magentaColor`, `setBackgroundColor:`, `setLevel:` (NSInteger),
        // `setIgnoresMouseEvents:`, `setReleasedWhenClosed:` (BOOL),
        // `orderFrontRegardless`, `display`, `windowNumber` (NSInteger).
        // The run loop mode constant is exported by CoreFoundation.
        unsafe {
            let app: Option<Retained<AnyObject>> =
                msg_send![class!(NSApplication), sharedApplication];
            let app = app?;
            // 1 = NSApplicationActivationPolicyAccessory: no Dock icon.
            let _: bool = msg_send![&*app, setActivationPolicy: 1isize];
            let screen: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), mainScreen];
            let screen_frame: NSRect = msg_send![&*screen?, frame];
            // AppKit's origin is bottom-left.
            let rect = NSRect {
                x,
                y: screen_frame.h - y - h,
                w,
                h,
            };
            let alloc: Allocated<AnyObject> = msg_send![class!(NSWindow), alloc];
            // styleMask 0 = borderless, backing 2 = buffered.
            let window: Option<Retained<AnyObject>> = msg_send![
                alloc,
                initWithContentRect: rect,
                styleMask: 0usize,
                backing: 2usize,
                defer: false
            ];
            let window = window?;
            let color: Option<Retained<AnyObject>> = msg_send![class!(NSColor), magentaColor];
            let _: () = msg_send![&*window, setBackgroundColor: &*color?];
            let _: () = msg_send![&*window, setReleasedWhenClosed: false];
            let _: () = msg_send![&*window, setIgnoresMouseEvents: true];
            // 3 = NSFloatingWindowLevel, above normal windows.
            let _: () = msg_send![&*window, setLevel: 3isize];
            let _: () = msg_send![&*window, orderFrontRegardless];
            let _: () = msg_send![&*window, display];
            CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.4, 0);
            let number: isize = msg_send![&*window, windowNumber];
            Some(Shown {
                window,
                window_id: u32::try_from(number).ok()?,
                x,
                y,
                w,
                h,
            })
        }
    }
}
