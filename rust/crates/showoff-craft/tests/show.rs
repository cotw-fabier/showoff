//! Shows (wave 20261201054417) against generated media: several live
//! sources in sync, slides and clips, per-angle cursor effects, the angle
//! grid, a blank stage and export.
//!
//! Recordings are made by the engine (a white square crossing a grey frame,
//! a quiet tone), pictures drawn in code; everything goes into temp dirs,
//! deleted afterwards; sound goes to the null output.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod media;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use showoff_craft::{
    AudioMode, ExportFormat, ExportPreset, FxLayers, Presenter, PresenterOptions, PreviewOptions,
    VideoCodec, VideoPreview, VideoProject,
};
use showoff_timeline::{
    AngleRef, CursorSettings, Media, ShowTake, StoryboardDefaults, VideoCommand, VideoDocument,
};

fn gpu() -> Option<Arc<showoff_craft::Gpu>> {
    match showoff_craft::Gpu::shared() {
        Ok(g) => Some(g),
        Err(e) => {
            eprintln!("skipped: no Metal device ({e})");
            None
        }
    }
}

fn preview(project: &VideoProject, gpu: Arc<showoff_craft::Gpu>) -> VideoPreview {
    VideoPreview::open(
        project,
        PreviewOptions {
            gpu: Some(gpu),
            audio: AudioMode::Null,
            plan_whole: false,
        },
    )
    .unwrap()
}

fn current_image(p: &VideoPreview) -> showoff_craft::Image {
    p.surface().expect("a frame").read_rgba().unwrap()
}

/// An opaque PNG of `w` x `h` in `rgb`.
fn image(dir: &Path, name: &str, w: u32, h: u32, rgb: [u8; 3]) {
    let mut px = vec![0u8; (w * h * 4) as usize];
    for p in px.chunks_mut(4) {
        p[..3].copy_from_slice(&rgb);
        p[3] = 255;
    }
    let file = std::fs::File::create(dir.join(name)).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&px).unwrap();
}

fn png_bytes(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
    let px: Vec<u8> = (0..w * h).flat_map(|_| rgba).collect();
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&px).unwrap();
    }
    out
}

fn near(p: [u8; 4], rgb: [u8; 3], tol: u8) -> bool {
    (0..3).all(|i| p[i].abs_diff(rgb[i]) <= tol)
}

fn px(img: &showoff_craft::Image, x: u32, y: u32) -> [u8; 4] {
    img.pixel(x, y).unwrap()
}

const BG: [u8; 3] = [0x20, 0x20, 0x20];
const GREEN: [u8; 3] = [30, 160, 60];

/// Two live sources and a slide, built by `showoff-timeline`'s take
/// builder: `a` (1280x720, 3 s, offset 0.1 s, with a mic stream) and `b`
/// (640x360, 3 s, offset 0.2 s) recorded through the whole show; switches:
/// the slide at 0, `a` at 0.4 s, the slide at 1.0 s, `b` at 1.5 s; 2.8 s.
struct Show {
    doc: VideoDocument,
    a: media::Recording,
    b: media::Recording,
}

const A_OFFSET: i64 = 100_000;
const B_OFFSET: i64 = 200_000;

fn take_json(a: &media::Recording, b: &media::Recording) -> serde_json::Value {
    serde_json::json!({
        "duration_us": 2_800_000,
        "plan": {
            "version": 1, "title": "Test show",
            "output": {"width": 1280, "height": 720},
            "background": "#202020ff",
            "scenes": [
                {"id": "scene-1", "label": "Display", "key": 1, "fill": false,
                 "source": {"kind": "display", "display": 1}},
                {"id": "scene-2", "label": "Slide", "key": 2, "fill": false,
                 "source": {"kind": "slide", "media": {"id": "s", "path": "s.png", "kind": "image",
                    "duration_us": 0, "width_px": 1920, "height_px": 1080}}},
                {"id": "scene-3", "label": "Window", "key": 3, "fill": false,
                 "source": {"kind": "window", "window": 7}}
            ],
            "next_scene": 4
        },
        "sources": [
            {"angle": "a1", "scenes": ["scene-1"], "media": {"id": "a", "path": "a.mp4",
                "kind": "video", "duration_us": a.duration_us, "width_px": 1280, "height_px": 720,
                "show_offset_us": A_OFFSET,
                "streams": [{"index": 0, "kind": "video"},
                            {"index": 1, "kind": "audio", "role": "mic", "channels": 1}]}},
            {"angle": "a2", "scenes": ["scene-3"], "media": {"id": "b", "path": "b.mp4",
                "kind": "video", "duration_us": b.duration_us, "width_px": 640, "height_px": 360,
                "show_offset_us": B_OFFSET,
                "streams": [{"index": 0, "kind": "video"}]}}
        ],
        "audio_from": "a",
        "switches": [
            {"at_us": 0, "scene": "scene-2"},
            {"at_us": 400_000, "scene": "scene-1"},
            {"at_us": 1_000_000, "scene": "scene-2"},
            {"at_us": 1_500_000, "scene": "scene-3"}
        ],
        "pauses_removed": true
    })
}

fn show(dir: &Path) -> Show {
    let a = media::make(dir, "a.mp4", 1280, 720, 60.0, 3.0, "h264");
    let b = media::make(dir, "b.mp4", 640, 360, 60.0, 3.0, "h264");
    image(dir, "s.png", 1920, 1080, GREEN);
    let take: ShowTake = serde_json::from_value(take_json(&a, &b)).unwrap();
    let doc = VideoDocument::new_show(&take, CursorSettings::default()).unwrap();
    assert!(doc.is_show());
    assert_eq!(doc.angles.len(), 2);
    Show { doc, a, b }
}

#[test]
fn live_sources_play_in_sync_with_slides_between() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let s = show(dir.path());
    let project = VideoProject::open(&s.doc, dir.path(), &FxLayers::default()).unwrap();
    assert_eq!(project.frame_size(), (1280, 720));
    assert_eq!(project.fps(), (60, 1));
    let p = preview(&project, gpu);

    // The slide first, fitted over the background: none left over at 16:9.
    p.seek(200_000, false).unwrap();
    assert!(near(px(&current_image(&p), 640, 100), GREEN, 4));
    // `a` at show time 0.6 s shows its source 0.5 s, unscaled.
    p.seek(600_000, false).unwrap();
    let x = media::find_square(&current_image(&p), 360).unwrap();
    let want = s.a.square_x(600_000 - A_OFFSET);
    assert!((x - want).abs() < 4.0, "{x} vs {want}");
    // The slide.
    p.seek(1_200_000, false).unwrap();
    assert!(near(px(&current_image(&p), 640, 360), GREEN, 4));
    // `b` at show time 2.2 s shows its source 2.0 s, scaled 2x.
    p.seek(2_200_000, false).unwrap();
    let x = media::find_square(&current_image(&p), 360).unwrap();
    let want = 2.0 * s.b.square_x(2_200_000 - B_OFFSET);
    assert!((x - want).abs() < 6.0, "{x} vs {want}");
    // The mic plays under everything (the slides included).
    let peak = project
        .mix(200_000, 4800)
        .iter()
        .fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.02, "{peak}");
}

/// A cursor image: a solid magenta 10x10 square, hotspot at its corner.
fn magenta_cursor(points: Vec<(i64, f64, f64)>) -> FxLayers {
    FxLayers {
        cursor: Some(showoff_craft::CursorTrack {
            images: vec![showoff_craft::CursorImage {
                id: 1,
                png: Arc::new(png_bytes(10, 10, [255, 0, 255, 255])),
                hotspot_px: (0.0, 0.0),
                size_px: (10.0, 10.0),
            }],
            position: points,
            image: vec![(0, Some(1))],
            scale: 1.0,
        }),
        clicks: Vec::new(),
        keystrokes: vec![showoff_craft::KeyCaption {
            t_us: 0,
            end_us: 10_000_000,
            text: "B".into(),
        }],
    }
}

fn is_magenta(p: [u8; 4]) -> bool {
    p[0] > 200 && p[1] < 60 && p[2] > 200
}

#[test]
fn each_angle_draws_its_own_cursor_in_its_pixels_and_time() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let s = show(dir.path());
    // `b`'s cursor at media px (100, 50) from its source 0 on, (300, 100)
    // from source 2.2 s; `a`'s at (1000, 600) always.
    let b_fx = magenta_cursor(vec![(0, 100.0, 50.0), (2_200_000, 300.0, 100.0)]);
    let mut b_fx = b_fx;
    if let Some(c) = &mut b_fx.cursor {
        c.position = vec![
            (0, 100.0, 50.0),
            (2_199_999, 100.0, 50.0),
            (2_200_000, 300.0, 100.0),
        ];
    }
    let a_fx = magenta_cursor(vec![(0, 1000.0, 600.0)]);
    let mut project = VideoProject::open_with_media_fx(
        &s.doc,
        dir.path(),
        &FxLayers::default(),
        vec![("b".into(), b_fx.clone()), ("a".into(), a_fx.clone())],
    )
    .unwrap();
    let p = preview(&project, gpu);
    // While `a` is on: its cursor at frame (1000, 600) (unscaled), not `b`'s.
    p.seek(500_000, false).unwrap();
    let img = current_image(&p);
    assert!(is_magenta(px(&img, 1004, 604)), "{:?}", px(&img, 1004, 604));
    assert!(!is_magenta(px(&img, 208, 108)));
    // The slide: no cursor at all.
    p.seek(1_200_000, false).unwrap();
    let img = current_image(&p);
    assert!(!is_magenta(px(&img, 1004, 604)));
    // `b` at show time 1.8 s = source 1.6 s: (100, 50) x2, 20 px square.
    p.seek(1_800_000, false).unwrap();
    let img = current_image(&p);
    assert!(is_magenta(px(&img, 216, 116)), "{:?}", px(&img, 216, 116));
    assert!(!is_magenta(px(&img, 1004, 604)));
    // At source 2.3 s (show 2.5 s): (300, 100) x2.
    p.seek(2_500_000, false).unwrap();
    let img = current_image(&p);
    assert!(is_magenta(px(&img, 616, 216)), "{:?}", px(&img, 616, 216));
    // Kept through later syncs; cleared when set empty.
    project.sync(&s.doc, &FxLayers::default()).unwrap();
    p.refresh().unwrap();
    assert!(is_magenta(px(&current_image(&p), 616, 216)));
    project.set_media_fx(Vec::new());
    project.sync(&s.doc, &FxLayers::default()).unwrap();
    p.refresh().unwrap();
    assert!(!is_magenta(px(&current_image(&p), 616, 216)));
}

#[test]
fn the_presenter_blanks_and_comes_back() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    image(dir.path(), "s.png", 1920, 1080, GREEN);
    let rec = media::make(dir.path(), "c.mp4", 640, 360, 60.0, 2.0, "h264");
    let mut doc = VideoDocument::new_storyboard(
        vec![
            Media::image("s", "s.png", 1920, 1080),
            Media::video("c", "c.mp4", rec.duration_us, 640, 360, &[1]),
        ],
        (1280, 720),
        StoryboardDefaults::default(),
    );
    doc.background = showoff_annot::Color::rgb(BG[0], BG[1], BG[2]);
    let presenter = Presenter::open(
        &doc,
        dir.path(),
        PresenterOptions {
            gpu: Some(gpu),
            audio: AudioMode::Null,
        },
    )
    .unwrap();
    // Nothing shown yet: the background.
    let img = presenter.surface().unwrap().read_rgba().unwrap();
    assert!(near(px(&img, 640, 360), BG, 3), "{:?}", px(&img, 640, 360));
    let live = showoff_annot::Document {
        objects: Vec::new(),
        ..doc.annotations.clone()
    };
    presenter.show("c", 0, &live).unwrap();
    assert!(presenter.state().playing);
    let t = std::time::Instant::now();
    let s = presenter.blank().unwrap();
    eprintln!("blank: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    assert_eq!(s.media, None);
    assert!(!s.playing);
    let img = presenter.surface().unwrap().read_rgba().unwrap();
    assert!(near(px(&img, 640, 360), BG, 3), "{:?}", px(&img, 640, 360));
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!presenter.state().playing);
    let s = presenter.show("s", 0, &live).unwrap();
    assert_eq!(s.media.as_deref(), Some("s"));
    let img = presenter.surface().unwrap().read_rgba().unwrap();
    assert!(near(px(&img, 640, 360), GREEN, 3));
}

#[test]
fn a_show_exports() {
    if gpu().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let s = show(dir.path());
    let project = VideoProject::open(&s.doc, dir.path(), &FxLayers::default()).unwrap();
    let cancel = AtomicBool::new(false);
    let mp4 = ExportPreset {
        format: ExportFormat::Mp4,
        codec: Some(VideoCodec::H264),
        max_width_px: Some(640),
        max_height_px: Some(360),
        fps: Some(30.0),
        quality: Some(50),
        audio: true,
    };
    let path = dir.path().join("out.mp4");
    showoff_craft::export(&project, &mp4, &path, |_, _| {}, &cancel).unwrap();
    let check = VideoDocument::new_storyboard(
        vec![Media::video("o", "out.mp4", 2_800_000, 640, 360, &[2])],
        (640, 360),
        StoryboardDefaults::default(),
    );
    let back = VideoProject::open(&check, dir.path(), &FxLayers::default()).unwrap();
    // The slide at 1.2 s, `b` (scaled to 640 wide: 1x) at 2.2 s.
    let frame = back.render_frame(1_200_000, 1.0).unwrap();
    assert_eq!((frame.width_px, frame.height_px), (640, 360));
    assert!(near(frame.pixel(320, 180).unwrap(), GREEN, 12));
    let frame = back.render_frame(2_200_000, 1.0).unwrap();
    let x = media::find_square(&frame, 180).unwrap();
    let want = s.b.square_x(2_200_000 - B_OFFSET);
    assert!((x - want).abs() < 8.0, "{x} vs {want}");
    let peak = back
        .mix(1_200_000, 4800)
        .iter()
        .fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak > 0.02, "{peak}");
}

#[test]
fn the_angle_grid_draws_every_angle_at_the_show_time() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let s = show(dir.path());
    let t = std::time::Instant::now();
    let mut grid = showoff_craft::AngleGrid::open(
        &s.doc,
        dir.path(),
        960,
        showoff_craft::AngleGridOptions {
            gpu: Some(gpu),
            ..Default::default()
        },
    )
    .unwrap();
    eprintln!("grid open: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    let layout = grid.layout();
    // Two 16:9 cells side by side, 4 px apart: 478x269 each.
    assert_eq!(layout.width, 960);
    assert_eq!(layout.angles.len(), 2);
    let (ca, cb) = (&layout.angles[0], &layout.angles[1]);
    assert_eq!((ca.x, ca.y, ca.width), (0, 0, 478));
    assert_eq!((cb.x, cb.width), (482, 478));
    assert_eq!(ca.height, 269);
    assert_eq!(layout.height, 270);
    assert_eq!((ca.angle.as_str(), cb.label.as_str()), ("a1", "Window"));
    let frames = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let f2 = Arc::clone(&frames);
    grid.attach(Some(Arc::new(move |_| {
        f2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    })))
    .unwrap();

    let square = |img: &showoff_craft::Image, cell: &showoff_craft::AngleCell| {
        let y = cell.y + cell.height / 2;
        let mut sum = 0.0;
        let mut n = 0.0;
        for x in cell.x..cell.x + cell.width {
            let p = img.pixel(x, y).unwrap();
            if p[0] > 200 && p[1] > 200 && p[2] > 200 {
                sum += f64::from(x - cell.x);
                n += 1.0;
            }
        }
        (n > 0.0).then(|| (sum / n + 0.5) * 1280.0 / f64::from(cell.width))
    };
    // On the slide (timeline 1.2 s) as well: timeline time is show time.
    assert_eq!(grid.show_us(1_200_000), 1_200_000);
    assert_eq!(grid.show_us(600_000), 600_000);
    for t in [600_000i64, 1_200_000, 2_200_000] {
        let tt = std::time::Instant::now();
        grid.render(t).unwrap();
        eprintln!("grid render: {:.1} ms", tt.elapsed().as_secs_f64() * 1e3);
        let img = grid.surface().unwrap().read_rgba().unwrap();
        assert_eq!((img.width_px, img.height_px), (960, 270));
        let show = grid.show_us(t);
        // Both cells show their source at the same show time (`b`'s
        // square in 1280 terms: its 640 px picture is drawn at cell size).
        let xa = square(&img, ca).unwrap();
        let want_a = s.a.square_x(show - A_OFFSET);
        assert!((xa - want_a).abs() < 12.0, "a at {t}: {xa} vs {want_a}");
        let xb = square(&img, cb).unwrap();
        let want_b = 2.0 * s.b.square_x(show - B_OFFSET);
        assert!((xb - want_b).abs() < 12.0, "b at {t}: {xb} vs {want_b}");
    }
    // Requests are held to 15 a second, the newest drawn.
    grid.reset_stats();
    for i in 0..30 {
        grid.request(400_000 + i * 10_000);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    std::thread::sleep(std::time::Duration::from_millis(150));
    let st = grid.stats();
    assert!(st.refreshes >= 2 && st.refreshes <= 5, "{st:?}");
    assert!(st.coalesced > 20, "{st:?}");
    let img = grid.surface().unwrap().read_rgba().unwrap();
    let xa = square(&img, ca).unwrap();
    assert!((xa - s.a.square_x(690_000 - A_OFFSET)).abs() < 12.0);
    assert!(frames.load(std::sync::atomic::Ordering::Relaxed) >= 5);
    // A sync with nothing changed keeps the layout.
    assert!(!grid.sync(&s.doc).unwrap());
}

fn cmd(v: serde_json::Value) -> VideoCommand {
    serde_json::from_value(v).unwrap()
}

#[test]
fn angle_edits_are_drawn_and_sync_in_about_a_millisecond() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let mut s = show(dir.path());
    let mut project = VideoProject::open(&s.doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    let square_at = |p: &VideoPreview, t: i64| {
        p.seek(t, false).unwrap();
        media::find_square(&current_image(p), 360)
    };
    let mut worst = 0f64;
    // Cut to `b` at 0.7 s: at 0.8 s `b` shows its source 0.6 s, scaled 2x.
    s.doc
        .apply(&cmd(
            serde_json::json!({"op": "cut", "at_us": 700_000, "to": {"angle": "a2"}}),
        ))
        .unwrap();
    worst = worst.max(project.sync(&s.doc, &FxLayers::default()).unwrap().total_ms);
    let x = square_at(&p, 800_000).unwrap();
    let want = 2.0 * s.b.square_x(800_000 - B_OFFSET);
    assert!((x - want).abs() < 6.0, "{x} vs {want}");
    // Switch the second slide visit (1.0-1.5 s) to `a`: at 1.2 s, source 1.1 s.
    let slide = s.doc.program().unwrap().clip_at(1_200_000).unwrap().id;
    s.doc
        .apply(&VideoCommand::SwitchAngle {
            clip: slide,
            to: AngleRef::Angle { angle: "a1".into() },
        })
        .unwrap();
    worst = worst.max(project.sync(&s.doc, &FxLayers::default()).unwrap().total_ms);
    let x = square_at(&p, 1_200_000).unwrap();
    let want = s.a.square_x(1_200_000 - A_OFFSET);
    assert!((x - want).abs() < 4.0, "{x} vs {want}");
    // Roll the cut at 1.5 s back to 1.3 s: `b` from 1.3 s, still in sync.
    let left = s.doc.program().unwrap().clip_at(1_400_000).unwrap().id;
    s.doc
        .apply(&cmd(
            serde_json::json!({"op": "roll", "clip": left, "edge_us": 1_300_000}),
        ))
        .unwrap();
    worst = worst.max(project.sync(&s.doc, &FxLayers::default()).unwrap().total_ms);
    let x = square_at(&p, 1_400_000).unwrap();
    let want = 2.0 * s.b.square_x(1_400_000 - B_OFFSET);
    assert!((x - want).abs() < 6.0, "{x} vs {want}");
    assert_eq!(project.duration_us(), 2_800_000);
    eprintln!("angle edits: worst sync {worst:.2} ms (debug build)");
    assert!(worst < 30.0, "{worst}");
}

#[test]
fn a_clip_scene_holds_its_out_point_frame() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let c = media::make(dir.path(), "c.mp4", 1280, 720, 60.0, 3.0, "h264");
    image(dir.path(), "s.png", 1920, 1080, GREEN);
    let take: ShowTake = serde_json::from_value(serde_json::json!({
        "duration_us": 2_000_000,
        "plan": {"version": 1, "title": "Clip", "output": {"width": 1280, "height": 720},
            "background": "#202020ff", "next_scene": 3, "scenes": [
            {"id": "scene-1", "label": "Clip", "fill": false, "source": {"kind": "clip",
                "in_us": 200_000, "out_us": 800_000,
                "media": {"id": "c", "path": "c.mp4", "kind": "video", "duration_us": c.duration_us,
                    "width_px": 1280, "height_px": 720,
                    "streams": [{"index": 0, "kind": "video"}, {"index": 1, "kind": "audio", "channels": 1}]}}},
            {"id": "scene-2", "label": "Slide", "fill": false, "source": {"kind": "slide",
                "media": {"id": "s", "path": "s.png", "kind": "image", "duration_us": 0,
                    "width_px": 1920, "height_px": 1080}}}]},
        "switches": [{"at_us": 0, "scene": "scene-1"}, {"at_us": 1_500_000, "scene": "scene-2"}],
        "pauses_removed": true
    }))
    .unwrap();
    let doc = VideoDocument::new_show(&take, CursorSettings::default()).unwrap();
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    let square_at = |t: i64| {
        p.seek(t, false).unwrap();
        media::find_square(&current_image(&p), 360).unwrap()
    };
    // Plays from its in point...
    let x = square_at(300_000);
    assert!((x - c.square_x(500_000)).abs() < 4.0, "{x}");
    // ...then holds the frame at its out point, not the file's last frame.
    let x = square_at(1_200_000);
    assert!(
        (x - c.square_x(800_000)).abs() < 4.0,
        "{x} vs {}",
        c.square_x(800_000)
    );
}
