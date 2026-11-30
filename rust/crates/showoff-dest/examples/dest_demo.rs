//! Exercises `showoff-dest` from a terminal and prints timings.
//!
//! ```text
//! cargo run --release -p showoff-dest --example dest_demo -- bench [--input shot.png]... [--runs 7]
//! cargo run --release -p showoff-dest --example dest_demo -- clipboard   # overwrites, then restores, the clipboard
//! cargo run --release -p showoff-dest --example dest_demo -- file <dir>
//! cargo run --release -p showoff-dest --example dest_demo -- types       # what is on the clipboard now
//! ```
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use showoff_dest::{
    AlphaMode, Clipboard, ColorProfile, Destinations, EncodeOptions, Export, FileDest, Format,
    Image, PixelFormat, PngDeflate, PngFilter, PngOptions, encode, encode_imageio, encode_with,
};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("bench") => bench(&args[1..]),
        Some("clipboard") => clipboard(),
        Some("file") => file(Path::new(args.get(1).expect("file <dir>"))),
        Some("types") => {
            for (ty, len) in Clipboard::new().types() {
                println!("{ty}  {len} bytes");
            }
        }
        _ => eprintln!(
            "usage: dest_demo bench [--input x.png]... [--runs N] | clipboard | file <dir> | types"
        ),
    }
}

/// A deterministic desktop-like picture: flat panels, a gradient wallpaper,
/// rows of text-like glyph noise and a photo-like noisy block.
fn synthetic(width: u32, height: u32) -> Image {
    let (w, h) = (width as usize, height as usize);
    let mut data = vec![0u8; w * h * 4];
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for y in 0..h {
        for x in 0..w {
            let px = &mut data[(y * w + x) * 4..][..4];
            let (r, g, b) = if x < w / 5 {
                (236, 236, 240) // sidebar
            } else if y < h / 12 {
                (250, 250, 250) // toolbar
            } else if x > w * 2 / 3 && y > h / 2 {
                let n = next();
                (
                    (60 + (x * 120 / w) as u64 + (n & 31)) as u8,
                    (90 + (y * 100 / h) as u64 + ((n >> 8) & 31)) as u8,
                    (120 + ((n >> 16) & 63)) as u8,
                ) // photo
            } else if x > w * 2 / 3 {
                ((x * 255 / w) as u8, (y * 255 / h) as u8, 180) // gradient
            } else if (y / 9) % 2 == 0 && (y % 18) > 3 && next() % 3 == 0 {
                (30, 30, 34) // text
            } else {
                (255, 255, 255)
            };
            px.copy_from_slice(&[b, g, r, 255]);
        }
    }
    Image::new(width, height, PixelFormat::Bgra8, AlphaMode::Opaque, data)
        .expect("synthetic image")
        .with_color(ColorProfile::DisplayP3)
}

/// Decodes a PNG file into the BGRA layout a capture delivers.
fn load_png(path: &Path) -> Image {
    let mut decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(path).expect("open input"),
    ));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().expect("png header");
    let mut buf = vec![0u8; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut buf).expect("png frame");
    let channels = info.color_type.samples();
    let mut data = Vec::with_capacity((info.width * info.height * 4) as usize);
    for px in buf[..info.buffer_size()].chunks_exact(channels) {
        match channels {
            1 => data.extend_from_slice(&[px[0], px[0], px[0], 255]),
            2 => data.extend_from_slice(&[px[0], px[0], px[0], px[1]]),
            3 => data.extend_from_slice(&[px[2], px[1], px[0], 255]),
            _ => data.extend_from_slice(&[px[2], px[1], px[0], px[3]]),
        }
    }
    Image::new(
        info.width,
        info.height,
        PixelFormat::Bgra8,
        AlphaMode::Opaque,
        data,
    )
    .expect("decoded image")
    .with_color(ColorProfile::DisplayP3)
}

fn time<T>(runs: usize, mut f: impl FnMut() -> T) -> (Duration, Duration, T) {
    let mut times = Vec::with_capacity(runs);
    let mut last = None;
    for _ in 0..runs {
        let start = Instant::now();
        let out = f();
        times.push(start.elapsed());
        last = Some(out);
    }
    times.sort();
    (
        times[times.len() / 2],
        times[0],
        last.expect("at least one run"),
    )
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn bench(args: &[String]) {
    let mut inputs: Vec<PathBuf> = Vec::new();
    let mut runs = 7usize;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--input" => inputs.push(PathBuf::from(it.next().expect("--input <png>"))),
            "--runs" => runs = it.next().and_then(|s| s.parse().ok()).expect("--runs <n>"),
            other => panic!("unknown argument {other}"),
        }
    }
    let mut images: Vec<(String, Image)> = Vec::new();
    if inputs.is_empty() {
        for (w, h) in [(3440, 1440), (3024, 1964), (5120, 2880)] {
            images.push((format!("synthetic {w}x{h}"), synthetic(w, h)));
        }
    } else {
        for path in &inputs {
            let image = load_png(path);
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            images.push((
                format!(
                    "{} {}x{}",
                    name.unwrap_or_default(),
                    image.width_px,
                    image.height_px
                ),
                image,
            ));
        }
    }
    println!("runs per row: {runs}; times are median and min in ms");
    for (name, image) in &images {
        println!("\n== {name} ({:.1} MB raw)", image.data.len() as f64 / 1e6);
        println!(
            "{:<44} {:>9} {:>9} {:>11}",
            "setting", "median", "min", "bytes"
        );
        let row = |label: &str, f: &dyn Fn() -> Vec<u8>| {
            let (median, min, out) = time(runs, f);
            println!(
                "{label:<44} {:>9.1} {:>9.1} {:>11}",
                ms(median),
                ms(min),
                out.len()
            );
        };
        let view = image.as_ref();
        use PngDeflate::{Level, UltraFast};
        for (label, deflate, filter) in [
            ("png rust ultrafast / none", UltraFast, PngFilter::None),
            ("png rust ultrafast / sub", UltraFast, PngFilter::Sub),
            ("png rust ultrafast / up", UltraFast, PngFilter::Up),
            (
                "png rust ultrafast / paeth  (default)",
                UltraFast,
                PngFilter::Paeth,
            ),
            (
                "png rust ultrafast / adaptive",
                UltraFast,
                PngFilter::Adaptive,
            ),
            ("png rust level 1 / up", Level(1), PngFilter::Up),
            ("png rust level 1 / adaptive", Level(1), PngFilter::Adaptive),
            (
                "png rust level 6 / adaptive (SMALL)",
                Level(6),
                PngFilter::Adaptive,
            ),
        ] {
            let options = EncodeOptions {
                png: PngOptions { deflate, filter },
                quality: 90,
            };
            row(label, &|| {
                encode_with(view, Format::Png, &options).expect("png")
            });
        }
        row("png ImageIO", &|| {
            encode_imageio(view, Format::Png, 0).expect("imageio png")
        });
        for quality in [80u8, 90] {
            row(&format!("jpeg rust (jpeg-encoder) q{quality}"), &|| {
                jpeg_rust(view, quality)
            });
            row(&format!("jpeg ImageIO q{quality}  (default)"), &|| {
                encode(view, Format::Jpeg, quality).expect("jpeg")
            });
        }
        row("webp rust lossless  (default)", &|| {
            encode(view, Format::WebP, 0).expect("webp")
        });
    }
}

/// The pure-Rust JPEG path that was measured and not chosen.
fn jpeg_rust(image: showoff_dest::ImageRef<'_>, quality: u8) -> Vec<u8> {
    let (w, h) = (image.width_px as usize, image.height_px as usize);
    let mut bgra = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        bgra.extend_from_slice(image.row(y));
    }
    let mut out = Vec::new();
    jpeg_encoder::Encoder::new(&mut out, quality)
        .encode(&bgra, w as u16, h as u16, jpeg_encoder::ColorType::Bgra)
        .expect("jpeg-encoder");
    out
}

fn clipboard() {
    let clipboard = Clipboard::new();
    let saved = clipboard.snapshot();
    println!(
        "saved the clipboard ({} item(s)); it is restored at the end",
        saved.len()
    );

    let mut png = Vec::new();
    for (w, h) in [(5120, 2880), (3440, 1440)] {
        let image = synthetic(w, h);
        let start = Instant::now();
        png = encode(image.as_ref(), Format::Png, 0).expect("encode");
        let encoded = start.elapsed();
        let start = Instant::now();
        clipboard
            .put_image(Format::Png, &png, None)
            .expect("put image");
        let put = start.elapsed();
        println!(
            "{w}x{h}: encode {:.1} ms + pasteboard write {:.1} ms = {:.1} ms ({} bytes)",
            ms(encoded),
            ms(put),
            ms(encoded + put),
            png.len()
        );
    }
    for (ty, len) in clipboard.types() {
        println!("  on pasteboard: {ty}  {len} bytes");
    }
    assert_eq!(
        clipboard.read("public.png").as_deref(),
        Some(&png[..]),
        "PNG read back differs"
    );

    let dir = tempfile::tempdir().expect("temp dir");
    let saved_file = FileDest::new(dir.path())
        .save(&png, Format::Png, now_ms())
        .expect("save");
    clipboard
        .put_image(Format::Png, &png, Some(&saved_file))
        .expect("put image + file");
    println!("with a file reference:");
    for (ty, len) in clipboard.types() {
        println!("  on pasteboard: {ty}  {len} bytes");
    }
    println!(
        "  file url: {}",
        String::from_utf8_lossy(&clipboard.read("public.file-url").unwrap_or_default())
    );

    // How other consumers see it: AppleScript lists the flavours the
    // pasteboard server offers (including ones it derives), and resolving
    // the item as a file is what a Finder paste relies on.
    for script in [
        "clipboard info",
        "POSIX path of (the clipboard as «class furl»)",
    ] {
        if let Ok(out) = std::process::Command::new("osascript")
            .args(["-e", script])
            .output()
        {
            println!(
                "  osascript '{script}': {}",
                String::from_utf8_lossy(&out.stdout).trim()
            );
        }
    }

    // What the system's own screenshot-to-clipboard writes, for comparison.
    if std::env::args().any(|a| a == "--system-reference") {
        let status = std::process::Command::new("screencapture")
            .args(["-c", "-x"])
            .status();
        println!("screencapture -c -x ({status:?}) left:");
        for (ty, len) in clipboard.types() {
            println!("  on pasteboard: {ty}  {len} bytes");
        }
    }

    clipboard.restore(&saved).expect("restore");
    println!(
        "clipboard restored ({} item(s))",
        clipboard.snapshot().len()
    );
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn file(dir: &Path) {
    let image = synthetic(1200, 800);
    let destinations = Destinations::with_defaults(dir);
    println!("destinations: {:?}", destinations.ids());
    let created = now_ms();
    for format in [Format::Png, Format::Png, Format::Jpeg, Format::WebP] {
        let start = Instant::now();
        let bytes = encode(image.as_ref(), format, 90).expect("encode");
        let encoded = start.elapsed();
        let export = Export::from_bytes(format, bytes, created);
        let start = Instant::now();
        let sent = block_on(destinations.send("file", &export, &|_| {})).expect("send");
        println!(
            "{:?}: encode {:.1} ms, write {:.2} ms -> {}",
            format,
            ms(encoded),
            ms(start.elapsed()),
            sent.path.expect("path").display()
        );
    }
}

/// The built-in destinations finish on first poll, so a bare poll loop is
/// all the example needs.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(out) = future.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::yield_now();
    }
}
