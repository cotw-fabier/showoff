//! Exercises `showoff-library` from a terminal and prints timings.
//!
//! ```text
//! cargo run --release -p showoff-library --example library_demo -- [--input shot.png] [--count 2000] [--root <dir>] [--trash]
//! ```
//!
//! Everything happens under a fresh temporary directory unless `--root` is
//! given. `--trash` moves one small bundle to the real Trash, to show that
//! path works without a prompt; nothing else leaves the directory.
#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use showoff_dest::{AlphaMode, ColorProfile, Format, Image, PixelFormat, encode};
use showoff_library::{
    DeleteMode, Kind, Library, LibraryEvent, LibraryOptions, NewStill, NewVideo, Query, Source,
    SourceKind, THUMB_MAX_PX, Tracks, VIDEO_FILE, VideoMeta, thumbnail_png,
};

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let out = f();
    (out, start.elapsed())
}

/// Median of `runs` timings of `f`.
fn median(runs: usize, mut f: impl FnMut()) -> Duration {
    let mut times: Vec<Duration> = (0..runs).map(|_| timed(&mut f).1).collect();
    times.sort();
    times[times.len() / 2]
}

fn synthetic(width: u32, height: u32) -> Image {
    let (w, h) = (width as usize, height as usize);
    let mut data = vec![0u8; w * h * 4];
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    for y in 0..h {
        for x in 0..w {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let (r, g, b) = if x < w / 5 {
                (236, 236, 240)
            } else if x > w * 2 / 3 {
                (
                    (x * 255 / w) as u8,
                    (y * 255 / h) as u8,
                    (160 + (seed & 31)) as u8,
                )
            } else if (y / 9) % 2 == 0 && seed.is_multiple_of(3) {
                (30, 30, 34)
            } else {
                (255, 255, 255)
            };
            data[(y * w + x) * 4..][..4].copy_from_slice(&[b, g, r, 255]);
        }
    }
    Image::new(width, height, PixelFormat::Bgra8, AlphaMode::Opaque, data)
        .expect("image")
        .with_color(ColorProfile::DisplayP3)
}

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
            3 => data.extend_from_slice(&[px[2], px[1], px[0], 255]),
            4 => data.extend_from_slice(&[px[2], px[1], px[0], px[3]]),
            _ => data.extend_from_slice(&[px[0], px[0], px[0], 255]),
        }
    }
    Image::new(
        info.width,
        info.height,
        PixelFormat::Bgra8,
        AlphaMode::Opaque,
        data,
    )
    .expect("image")
    .with_color(ColorProfile::DisplayP3)
}

fn window(app: &str, title: &str) -> Source {
    Source {
        kind: SourceKind::Window,
        app: Some(app.into()),
        window_title: Some(title.into()),
        display: Some(1),
        original_name: None,
    }
}

fn main() {
    let mut input: Option<PathBuf> = None;
    let mut root: Option<PathBuf> = None;
    let mut count = 2000usize;
    let mut use_trash = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--input" => input = args.next().map(PathBuf::from),
            "--root" => root = args.next().map(PathBuf::from),
            "--count" => {
                count = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .expect("--count <n>")
            }
            "--trash" => use_trash = true,
            other => panic!("unknown argument {other}"),
        }
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let root = root.unwrap_or_else(|| temp.path().to_path_buf());
    println!("data root: {}", root.display());

    let image = input
        .as_deref()
        .map(load_png)
        .unwrap_or_else(|| synthetic(3440, 1440));
    let (w, h) = (image.width_px, image.height_px);
    let png: Arc<[u8]> = Arc::from(encode(image.as_ref(), Format::Png, 0).expect("encode"));
    println!("capture: {w}x{h}, PNG {} bytes", png.len());

    // What a thumbnail costs, to decide inline or background.
    let from_pixels = median(9, || {
        thumbnail_png(image.as_ref(), THUMB_MAX_PX).expect("thumbnail");
    });
    println!(
        "thumbnail from pixels (scale + encode): {:.1} ms",
        ms(from_pixels)
    );

    let (ready_tx, ready_rx) = mpsc::channel::<(String, Instant)>();
    let ready_tx = Mutex::new(ready_tx);
    let options = LibraryOptions::under(&root)
        .delete_mode(DeleteMode::Unlink)
        .listener(Arc::new(move |event| {
            if let LibraryEvent::ThumbnailReady { id } = event {
                let _ = ready_tx.lock().expect("lock").send((id, Instant::now()));
            }
        }));
    let (library, opened) = timed(|| Library::open_with(options.clone()).expect("open"));
    println!("open (empty): {:.2} ms", ms(opened));

    // add_still, each of the three ways a caller can hand the capture over.
    type MakeStill<'a> = Box<dyn Fn() -> NewStill + 'a>;
    let cases: [(&str, MakeStill<'_>); 3] = [
        (
            "PNG + pixels (the capture path)",
            Box::new(|| {
                NewStill::from_pixels(image.clone(), 2.0, window("Safari", "ShowOff spec"))
                    .with_png(Arc::clone(&png))
            }),
        ),
        (
            "pixels only (library encodes)",
            Box::new(|| NewStill::from_pixels(image.clone(), 2.0, window("Xcode", "main.swift"))),
        ),
        (
            "PNG only (thumbnail decodes it)",
            Box::new(|| NewStill::from_png(Arc::clone(&png), 2.0, window("Notes", "Shopping"))),
        ),
    ];
    for (label, make) in &cases {
        let mut returned = Vec::new();
        let mut thumb = Vec::new();
        for _ in 0..5 {
            let still = make();
            let start = Instant::now();
            let item = library.add_still(still).expect("add_still");
            returned.push(start.elapsed());
            assert!(item.media_path.is_file());
            let (id, at) = ready_rx
                .recv_timeout(Duration::from_secs(10))
                .expect("thumbnail");
            assert_eq!(id, item.id);
            thumb.push(at - start);
            assert!(library.get(&item.id).expect("get").thumb_ready);
        }
        returned.sort();
        thumb.sort();
        println!(
            "add_still, {label}: returns in {:.1} ms, thumbnail ready at {:.1} ms (medians of 5)",
            ms(returned[2]),
            ms(thumb[2])
        );
    }

    // A library of `count` small captures, for list / search / open / rebuild.
    let small = synthetic(320, 200);
    let small_png: Arc<[u8]> = Arc::from(encode(small.as_ref(), Format::Png, 0).expect("encode"));
    let apps = [
        "Safari", "Xcode", "Terminal", "Finder", "Slack", "Preview", "Mail",
    ];
    let now = showoff_library::now_unix_ms();
    let ((), filled) = timed(|| {
        for i in 0..count {
            let source = window(apps[i % apps.len()], &format!("Document {i}"));
            let still = NewStill::from_png(Arc::clone(&small_png), 2.0, source)
                .created_at(now - (count - i) as i64 * 60_000);
            library.add_still(still).expect("add_still");
        }
    });
    library.wait_for_thumbnails();
    while ready_rx.try_recv().is_ok() {}
    println!(
        "added {count} small captures: {:.0} ms ({:.2} ms each)",
        ms(filled),
        ms(filled) / count as f64
    );

    let page_query = Query {
        limit: 60,
        ..Query::default()
    };
    let (page, _) = timed(|| library.list(&page_query).expect("list"));
    println!("total {} captures", page.total);
    let listed = median(21, || {
        library.list(&page_query).expect("list");
    });
    println!("list newest 60: {:.2} ms", ms(listed));
    let search = Query {
        text: Some("slack document 12".into()),
        limit: 60,
        ..Query::default()
    };
    let found = library.list(&search).expect("search");
    let searched = median(21, || {
        library.list(&search).expect("search");
    });
    println!(
        "search \"slack document 12\": {} matches, {:.2} ms",
        found.total,
        ms(searched)
    );
    let stills = Query {
        kind: Some(Kind::Still),
        limit: 60,
        offset: 600,
        ..Query::default()
    };
    let filtered = median(21, || {
        library.list(&stills).expect("filter");
    });
    println!("kind filter, offset 600: {:.2} ms", ms(filtered));
    let id = page.items[0].id.clone();
    let got = median(21, || {
        library.get(&id).expect("get");
    });
    println!("get: {:.3} ms", ms(got));

    let (report, synced) = timed(|| library.sync().expect("sync"));
    println!(
        "sync, nothing changed: {:.1} ms (unchanged: {})",
        ms(synced),
        report.is_unchanged()
    );
    let (report, rebuilt) = timed(|| library.rebuild().expect("rebuild"));
    println!(
        "rebuild from {} bundles: {:.0} ms",
        report.added.len(),
        ms(rebuilt)
    );

    drop(library);
    let (library, reopened) = timed(|| Library::open_with(options.clone()).expect("reopen"));
    println!("reopen, index intact: {:.1} ms", ms(reopened));
    drop(library);
    std::fs::write(
        root.join(showoff_library::INDEX_FILE_NAME),
        b"this is not a database",
    )
    .expect("corrupt the index");
    let (library, recovered) = timed(|| Library::open_with(options.clone()).expect("reopen"));
    let total = library.list(&page_query).expect("list").total;
    println!(
        "reopen, index corrupt: {:.0} ms, {total} captures recovered",
        ms(recovered)
    );

    let (_, edited) = timed(|| library.mark_edited(&id, true).expect("mark_edited"));
    println!("mark_edited: {:.2} ms", ms(edited));
    let (removed, pruned) = timed(|| library.prune_at(1, now + 86_400_000).expect("prune"));
    let left = library.list(&page_query).expect("list");
    println!(
        "prune (1 day, clock set a day ahead): removed {} in {:.0} ms ({:.2} ms each); {} left, the edited one among them: {}",
        removed.len(),
        ms(pruned),
        ms(pruned) / removed.len().max(1) as f64,
        left.total,
        left.items.iter().any(|item| item.id == id)
    );
    drop(library);

    video_demo(&root.join("video-demo"), &image);

    if use_trash {
        let trash_root = root.join("trash-demo");
        let library = Library::open(&trash_root).expect("open");
        let item = library
            .add_still(NewStill::from_png(
                small_png,
                2.0,
                Source::new(SourceKind::Region),
            ))
            .expect("add_still");
        library.wait_for_thumbnails();
        let (result, took) = timed(|| library.delete(&item.id));
        let disposal = result.expect("delete to Trash");
        println!(
            "delete with DeleteMode::Trash: {disposal:?} in {:.1} ms; bundle gone from the library: {}; look for {}.showoff in the Trash",
            ms(took),
            !item.bundle_path.exists(),
            item.id
        );
    }
}

/// The video bundle life cycle with stand-in media (no recording is made):
/// begin, finish, a crash and its recovery, discard.
fn video_demo(root: &Path, poster: &Image) {
    let options = LibraryOptions::under(root).delete_mode(DeleteMode::Unlink);
    let library = Library::open_with(options.clone()).expect("open");
    let tracks = Tracks {
        system_audio: true,
        mic: true,
        input: true,
    };
    let new = || {
        NewVideo::new(
            poster.width_px,
            poster.height_px,
            1.0,
            Source::new(SourceKind::Display),
        )
    };
    let ((item, bundle), began) = timed(|| library.begin_video(new()).expect("begin_video"));
    std::fs::write(bundle.join(VIDEO_FILE), vec![0u8; 1 << 20]).expect("media");
    let (finished, took) = timed(|| {
        library
            .finish_video(
                &item.id,
                VideoMeta::new(10_000, tracks)
                    .with_markers(vec![2_500])
                    .with_poster(poster.clone()),
            )
            .expect("finish_video")
    });
    library.wait_for_thumbnails();
    println!(
        "video: begin_video {:.1} ms; finish_video with a {}x{} poster {:.1} ms (poster PNG encode included); state {:?}, {} ms, thumb ready {}",
        ms(began),
        poster.width_px,
        poster.height_px,
        ms(took),
        finished.state,
        finished.duration_ms.unwrap_or(0),
        library.get(&item.id).expect("get").thumb_ready
    );
    let (cut_off, _) = library.begin_video(new()).expect("begin_video");
    drop(library); // a crash, as far as the bundles are concerned
    let library = Library::open_with(options).expect("reopen");
    let (unfinished, took) = timed(|| library.unfinished().expect("unfinished"));
    println!(
        "after a crash: unfinished() found {} bundle(s) in {:.2} ms, listed videos {}",
        unfinished.len(),
        ms(took),
        library
            .list(&Query {
                kind: Some(Kind::Video),
                ..Query::default()
            })
            .expect("list")
            .total
    );
    let recovered = library
        .mark_recovered(&cut_off.id, VideoMeta::new(0, Tracks::default()))
        .expect("mark_recovered");
    let acked = library.ack_recovered(&cut_off.id).expect("ack");
    println!(
        "recovered: flag {} then {} after ack; listed videos {}",
        recovered.recovered,
        acked.recovered,
        library
            .list(&Query {
                kind: Some(Kind::Video),
                ..Query::default()
            })
            .expect("list")
            .total
    );
    let (_, took) = timed(|| library.discard(&item.id).expect("discard"));
    println!(
        "discard {:.1} ms; bundle gone: {}",
        ms(took),
        !bundle.exists()
    );
}
