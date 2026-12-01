//! Storyboards and the presenter against generated media.
//!
//! Images are drawn in code, videos made by the engine (a white square
//! crossing a grey frame, a quiet tone) or by `ffmpeg -f lavfi` when it is
//! installed. Everything goes into temp dirs, deleted afterwards; sound goes
//! to the null output.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod media;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use showoff_craft::{
    AudioMode, ExportFormat, ExportPreset, FxLayers, Presenter, PresenterOptions, PreviewOptions,
    VideoCodec, VideoPreview, VideoProject,
};
use showoff_timeline::annot;
use showoff_timeline::{Media, StoryboardDefaults, VideoCommand, VideoDocument};

fn gpu() -> Option<Arc<showoff_craft::Gpu>> {
    match showoff_craft::Gpu::shared() {
        Ok(g) => Some(g),
        Err(e) => {
            eprintln!("skipped: no Metal device ({e})");
            None
        }
    }
}

fn cmd(json: &str) -> VideoCommand {
    serde_json::from_str(json).unwrap()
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

/// An opaque PNG of `w` x `h` in `rgb` with a white `mark` square (media
/// pixels) when given.
fn image(dir: &Path, name: &str, w: u32, h: u32, rgb: [u8; 3], mark: Option<(u32, u32, u32)>) {
    let mut px = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let white =
                mark.is_some_and(|(mx, my, s)| x >= mx && x < mx + s && y >= my && y < my + s);
            let c = if white { [255, 255, 255] } else { rgb };
            px[i..i + 3].copy_from_slice(&c);
            px[i + 3] = 255;
        }
    }
    let file = std::fs::File::create(dir.join(name)).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&px).unwrap();
}

fn near(p: [u8; 4], rgb: [u8; 3], tol: u8) -> bool {
    (0..3).all(|i| p[i].abs_diff(rgb[i]) <= tol)
}

fn px(img: &showoff_craft::Image, x: u32, y: u32) -> [u8; 4] {
    img.pixel(x, y).unwrap()
}

const BG: [u8; 3] = [0x20, 0x20, 0x20];
const RED: [u8; 3] = [200, 30, 30];
const GREEN: [u8; 3] = [30, 160, 60];
const BLUE: [u8; 3] = [30, 60, 200];

/// Three image slides: 4:3 red, 16:9 green, portrait blue; output 1920x1080.
fn three_images(dir: &Path) -> VideoDocument {
    image(dir, "a.png", 1600, 1200, RED, Some((0, 0, 100)));
    image(dir, "b.png", 1920, 1080, GREEN, None);
    image(dir, "c.png", 800, 1200, BLUE, None);
    let slides = vec![
        Media::image("a", "a.png", 1600, 1200),
        Media::image("b", "b.png", 1920, 1080),
        Media::image("c", "c.png", 800, 1200),
    ];
    let mut doc =
        VideoDocument::new_storyboard(slides, (1920, 1080), StoryboardDefaults::default());
    doc.apply(&cmd(r##"{"op":"background","color":"#202020"}"##))
        .unwrap();
    doc
}

#[test]
fn slides_are_fitted_over_the_background_and_fill_crops() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let mut doc = three_images(dir.path());
    let t = Instant::now();
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    assert_eq!(project.frame_size(), (1920, 1080));
    assert_eq!(project.duration_us(), 15_000_000);
    let p = preview(&project, gpu);
    eprintln!(
        "open to first picture: {:.1} ms",
        t.elapsed().as_secs_f64() * 1e3
    );

    // Slide a (1600x1200) fits as 1440x1080 at x 240: bars of background.
    p.seek(1_000_000, false).unwrap();
    let img = current_image(&p);
    assert!(near(px(&img, 100, 540), BG, 3), "{:?}", px(&img, 100, 540));
    assert!(near(px(&img, 960, 540), RED, 3), "{:?}", px(&img, 960, 540));
    assert!(near(px(&img, 1800, 540), BG, 3));
    // Its white mark (100 px at the media's corner) is 90 px at (240, 0).
    assert!(near(px(&img, 320, 20), [255, 255, 255], 3));
    assert!(near(px(&img, 340, 20), RED, 3));
    assert!(near(px(&img, 320, 100), RED, 3));
    // Slide b fills the frame exactly.
    p.seek(6_000_000, false).unwrap();
    let img = current_image(&p);
    assert!(near(px(&img, 2, 2), GREEN, 3) && near(px(&img, 1917, 1077), GREEN, 3));
    // Slide c (portrait) is 720 wide in the middle.
    p.seek(11_000_000, false).unwrap();
    let img = current_image(&p);
    assert!(near(px(&img, 500, 540), BG, 3));
    assert!(near(px(&img, 960, 540), BLUE, 3));
    assert!(near(px(&img, 1300, 540), BLUE, 3));
    assert!(near(px(&img, 1400, 540), BG, 3));

    // Fill: c covers the frame (1920 wide, cropped top and bottom).
    let c = doc.slides()[2].id;
    doc.apply(&cmd(&format!(r#"{{"op":"fill","clip":{c},"fill":true}}"#)))
        .unwrap();
    let s = project.sync(&doc, &FxLayers::default()).unwrap();
    assert!(s.tracks_written >= 1);
    p.refresh().unwrap();
    let img = current_image(&p);
    assert!(near(px(&img, 2, 540), BLUE, 3) && near(px(&img, 1917, 540), BLUE, 3));

    // Reorder: c first. Ripple: c now plays 0 to 5 s.
    doc.apply(&cmd(&format!(r#"{{"op":"reorder","clip":{c},"index":0}}"#)))
        .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    p.seek(1_000_000, false).unwrap();
    assert!(near(px(&current_image(&p), 960, 540), BLUE, 3));
    // Background colour.
    doc.apply(&cmd(r##"{"op":"background","color":"#ffffff"}"##))
        .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    p.seek(6_000_000, false).unwrap();
    assert!(near(px(&current_image(&p), 100, 540), [255, 255, 255], 3));
}

fn red_rect(media: &str, x: f64, y: f64, w: f64, h: f64, span: Option<(i64, i64)>) -> String {
    let span = span.map_or(String::new(), |(i, o)| {
        format!(r#","in_us":{i},"out_us":{o}"#)
    });
    format!(
        r##"{{"op":"annot","media":"{media}","command":{{"kind":"add","shape":{{"kind":"rectangle","rect":{{"x":{x},"y":{y},"w":{w},"h":{h}}},"stroke":{{"color":"#ff0000ff","width":2}},"fill":"#ff0000ff"}}}}{span}}}"##
    )
}

fn is_red(p: [u8; 4]) -> bool {
    p[0] > 220 && p[1] < 40 && p[2] < 40
}

#[test]
fn annotations_sit_on_their_media_in_its_pixels_and_time() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    image(dir.path(), "big.png", 3840, 2160, GREEN, None);
    image(dir.path(), "small.png", 960, 540, BLUE, None);
    let slides = vec![
        Media::image("big", "big.png", 3840, 2160),
        Media::image("small", "small.png", 960, 540),
    ];
    let mut doc =
        VideoDocument::new_storyboard(slides, (1920, 1080), StoryboardDefaults::default());
    // On `big` at media px (2000, 1000) 400x200 from its source 1 s to 3 s:
    // frame px (1000, 500) 200x100, timeline 1 s to 3 s.
    doc.apply(&cmd(&red_rect(
        "big",
        2000.0,
        1000.0,
        400.0,
        200.0,
        Some((1_000_000, 3_000_000)),
    )))
    .unwrap();
    // On `small` at media px (100, 100) 100x50: frame px (200, 200) 200x100.
    doc.apply(&cmd(&red_rect("small", 100.0, 100.0, 100.0, 50.0, None)))
        .unwrap();
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    p.seek(500_000, false).unwrap();
    let img = current_image(&p);
    assert!(!is_red(px(&img, 1100, 550)), "not before its in point");
    assert!(
        !is_red(px(&img, 300, 250)),
        "small's annotation is not on big"
    );
    p.seek(2_000_000, false).unwrap();
    let img = current_image(&p);
    assert!(is_red(px(&img, 1100, 550)), "{:?}", px(&img, 1100, 550));
    assert!(is_red(px(&img, 1005, 505)) && is_red(px(&img, 1195, 595)));
    assert!(!is_red(px(&img, 990, 550)) && !is_red(px(&img, 1210, 550)));
    p.seek(7_000_000, false).unwrap();
    let img = current_image(&p);
    assert!(!is_red(px(&img, 1100, 550)));
    assert!(is_red(px(&img, 300, 250)), "{:?}", px(&img, 300, 250));
    assert!(!is_red(px(&img, 190, 250)) && !is_red(px(&img, 410, 250)));

    // Retiming `big` to 2 s keeps the annotation in its source time: it now
    // shows from 1 s to the end of the slide (2 s).
    let big = doc.slides()[0].id;
    doc.apply(&cmd(&format!(
        r#"{{"op":"slide_duration","clip":{big},"duration_us":2000000}}"#
    )))
    .unwrap();
    let s = project.sync(&doc, &FxLayers::default()).unwrap();
    eprintln!("slide_duration sync: {s:?}");
    p.seek(1_500_000, false).unwrap();
    assert!(is_red(px(&current_image(&p), 1100, 550)));
    p.seek(2_500_000, false).unwrap();
    let img = current_image(&p);
    assert!(!is_red(px(&img, 1100, 550)));
    assert!(is_red(px(&img, 300, 250)));
}

#[test]
fn a_video_slide_plays_with_its_sound_then_holds_its_last_frame() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "clip.mp4", 640, 360, 60.0, 2.0, "h264");
    image(dir.path(), "a.png", 640, 360, RED, None);
    let slides = vec![
        Media::image("a", "a.png", 640, 360),
        Media::video("v", "clip.mp4", rec.duration_us, 640, 360, &[1]),
    ];
    let mut doc = VideoDocument::new_storyboard(slides, (1280, 720), StoryboardDefaults::default());
    // The image for 1 s, the video (2 s), then a hold of its last frame for
    // 1 s, as a narration pass lays it out.
    let a = doc.slides()[0].id;
    doc.apply(&cmd(&format!(
        r#"{{"op":"slide_duration","clip":{a},"duration_us":1000000}}"#
    )))
    .unwrap();
    let mut hold =
        showoff_timeline::Clip::new(doc.next_id, "v", None, 3_000_000, 2_000_000, 3_000_000);
    hold.hold = true;
    doc.next_id += 1;
    doc.tracks[0].clips.push(hold);
    doc.check().unwrap();
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    assert_eq!(project.frame_size(), (1280, 720));
    assert_eq!(project.fps(), (60, 1));
    assert_eq!(project.duration_us(), 4_000_000);
    let p = preview(&project, gpu);
    // Fitted at 2x: the square's x in the frame is twice its x in the clip.
    for (t, source) in [(1_500_000, 500_000), (2_500_000, 1_500_000)] {
        p.seek(t, false).unwrap();
        let img = current_image(&p);
        let x = media::find_square(&img, 360).unwrap() / 2.0;
        let shown = rec.time_at_x(x);
        assert!((shown - source).abs() <= 50_000, "at {t}: {shown}");
    }
    // In the hold: the last frame, still at 3.5 s.
    p.seek(3_500_000, false).unwrap();
    let x = media::find_square(&current_image(&p), 360).unwrap() / 2.0;
    assert!(
        rec.time_at_x(x) > rec.duration_us - 50_000,
        "{}",
        rec.time_at_x(x)
    );
    // Sound while it plays, none on the image or in the hold.
    let peak = |s: &[f32]| s.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak(&project.mix(500_000, 4800)) < 1e-4);
    let playing = peak(&project.mix(2_000_000, 4800));
    assert!(playing > media::TONE * 0.5, "{playing}");
    assert!(peak(&project.mix(3_500_000, 4800)) < 1e-4);
}

#[test]
fn a_revisited_slide_shows_only_its_own_annotations() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let mut doc = three_images(dir.path());
    let take = r##"{"op":"narration","take":{"voice_offset_us":0,"shown":[
        {"media":"a","from_us":0,"to_us":2000000,"source_in_us":0},
        {"media":"b","from_us":2000000,"to_us":4000000,"source_in_us":0},
        {"media":"a","from_us":4000000,"to_us":6000000,"source_in_us":0}],
        "annotations":[
        {"media":"a","in_us":4500000,"out_us":6000000,"object":{"id":1,"kind":"rectangle","rect":{"x":400,"y":400,"w":200,"h":200},"fill":"#ff0000ff","stroke":{"color":"#ff0000ff","width":2}}}]}}"##;
    doc.apply(&cmd(take)).unwrap();
    let ids: Vec<&str> = doc.slides().iter().map(|c| c.media.as_str()).collect();
    assert_eq!(ids.len(), 3);
    assert_ne!(ids[0], ids[2], "a revisit is a new media instance");
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    // Media px (500, 500) is frame px (240 + 500 * 0.9, 500 * 0.9).
    let (x, y) = (240 + 450, 450);
    p.seek(1_000_000, false).unwrap();
    assert!(
        !is_red(px(&current_image(&p), x, y)),
        "not on the first visit"
    );
    p.seek(5_000_000, false).unwrap();
    assert!(is_red(px(&current_image(&p), x, y)), "on the second");
}

#[test]
fn storyboard_edits_sync_in_under_a_millisecond_or_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut slides = Vec::new();
    for i in 0..20u32 {
        let name = format!("s{i}.png");
        image(dir.path(), &name, 320, 180, [(i * 12) as u8, 80, 120], None);
        slides.push(Media::image(&format!("s{i}"), &name, 320, 180));
    }
    let mut doc =
        VideoDocument::new_storyboard(slides, (1920, 1080), StoryboardDefaults::default());
    for i in 0..20 {
        doc.apply(&cmd(&red_rect(
            &format!("s{i}"),
            10.0,
            10.0,
            50.0,
            30.0,
            None,
        )))
        .unwrap();
    }
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let mut worst = 0f64;
    for k in 0..10 {
        let clip = doc.slides()[k].id;
        doc.apply(&cmd(&format!(
            r#"{{"op":"reorder","clip":{clip},"index":{}}}"#,
            19 - k
        )))
        .unwrap();
        let s = project.sync(&doc, &FxLayers::default()).unwrap();
        worst = worst.max(s.total_ms);
        let clip = doc.slides()[k].id;
        doc.apply(&cmd(&format!(
            r#"{{"op":"slide_duration","clip":{clip},"duration_us":{}}}"#,
            3_000_000 + k as i64 * 100_000
        )))
        .unwrap();
        let s = project.sync(&doc, &FxLayers::default()).unwrap();
        worst = worst.max(s.total_ms);
    }
    eprintln!("20 slides with 20 annotations: worst sync {worst:.2} ms (debug build)");
    // Release is 5 to 10 times faster; a debug bound only catches a rebuild.
    assert!(worst < 60.0, "{worst}");
}

#[test]
fn a_storyboard_exports() {
    if gpu().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let doc = three_images(dir.path());
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    // The poster: the first slide as edited, on the CPU.
    let poster = project.render_frame(0, 0.25).unwrap();
    assert_eq!((poster.width_px, poster.height_px), (480, 270));
    assert!(near(poster.pixel(240, 135).unwrap(), RED, 4));
    assert!(near(poster.pixel(20, 135).unwrap(), BG, 4));
    let cancel = AtomicBool::new(false);
    let mp4 = ExportPreset {
        format: ExportFormat::Mp4,
        codec: Some(VideoCodec::H264),
        max_width_px: Some(640),
        max_height_px: Some(360),
        fps: Some(10.0),
        quality: Some(50),
        audio: true,
    };
    let path = dir.path().join("out.mp4");
    showoff_craft::export(&project, &mp4, &path, |_, _| {}, &cancel).unwrap();
    assert!(std::fs::metadata(&path).unwrap().len() > 1000);
    // Read it back through the engine: a 640x360 video of 15 s.
    let check = VideoDocument::new_storyboard(
        vec![Media::video("o", "out.mp4", 15_000_000, 640, 360, &[])],
        (640, 360),
        StoryboardDefaults::default(),
    );
    let back = VideoProject::open(&check, dir.path(), &FxLayers::default()).unwrap();
    let frame = back.render_frame(6_000_000, 1.0).unwrap();
    assert_eq!((frame.width_px, frame.height_px), (640, 360));
    assert!(near(frame.pixel(320, 180).unwrap(), GREEN, 12));
    let gif = ExportPreset {
        format: ExportFormat::Gif,
        codec: None,
        max_width_px: Some(320),
        max_height_px: Some(180),
        fps: Some(5.0),
        quality: None,
        audio: false,
    };
    let path = dir.path().join("out.gif");
    showoff_craft::export(&project, &gif, &path, |_, _| {}, &cancel).unwrap();
    assert!(std::fs::metadata(&path).unwrap().len() > 100);
}

/// A 2 s 320x240 MOV with a tone, by ffmpeg's lavfi sources.
fn ffmpeg_mov(dir: &Path) -> Option<std::path::PathBuf> {
    let out = dir.join("lavfi.mov");
    let ok = std::process::Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=30:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=2:sample_rate=48000",
            "-filter:a",
            "volume=0.05",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&out)
        .status()
        .is_ok_and(|s| s.success());
    ok.then_some(out)
}

#[test]
fn a_video_made_by_ffmpeg_is_a_slide() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let Some(_) = ffmpeg_mov(dir.path()) else {
        eprintln!("skipped: no ffmpeg");
        return;
    };
    let doc = VideoDocument::new_storyboard(
        vec![Media::video("m", "lavfi.mov", 2_000_000, 320, 240, &[1])],
        (1280, 720),
        StoryboardDefaults::default(),
    );
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    assert_eq!(project.fps(), (30, 1));
    let p = preview(&project, gpu);
    p.seek(1_000_000, false).unwrap();
    let img = current_image(&p);
    // 4:3 in 16:9: bars of black left and right of a 960 wide picture.
    assert!(near(px(&img, 80, 360), [0, 0, 0], 2));
    let mid = px(&img, 640, 360);
    assert!(
        mid[0] as u32 + mid[1] as u32 + mid[2] as u32 > 30,
        "{mid:?}"
    );
    let peak = project
        .mix(1_000_000, 4800)
        .iter()
        .fold(0f32, |m, v| m.max(v.abs()));
    // lavfi's sine is at 1/8, times 0.05.
    assert!(peak > 0.004, "{peak}");
}

fn live_rect(id: u64, x: f64, y: f64) -> annot::Object {
    serde_json::from_value(serde_json::json!({
        "id": id, "kind": "rectangle",
        "rect": {"x": x, "y": y, "w": 100, "h": 100},
        "fill": "#ff0000ff", "stroke": {"color": "#ff0000ff", "width": 2}
    }))
    .unwrap()
}

#[test]
fn the_presenter_shows_slides_and_live_annotations() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "clip.mp4", 640, 360, 60.0, 1.0, "h264");
    image(dir.path(), "a.png", 1600, 1200, RED, None);
    let slides = vec![
        Media::image("a", "a.png", 1600, 1200),
        Media::video("v", "clip.mp4", rec.duration_us, 640, 360, &[1]),
    ];
    let mut doc = VideoDocument::new_storyboard(slides, (1280, 720), StoryboardDefaults::default());
    // A drawn-before annotation on `a` (media px 0,0 200x200 -> frame 160,0 120x120).
    doc.apply(&cmd(&red_rect("a", 0.0, 0.0, 200.0, 200.0, None)))
        .unwrap();
    let t = Instant::now();
    let presenter = Presenter::open(
        &doc,
        dir.path(),
        PresenterOptions {
            gpu: Some(gpu),
            audio: AudioMode::Null,
        },
    )
    .unwrap();
    eprintln!("presenter open: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    assert_eq!(presenter.frame_size(), (1280, 720));
    let frames = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let f2 = Arc::clone(&frames);
    presenter
        .attach(Some(Arc::new(move |_s| {
            f2.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        })))
        .unwrap();

    let mut live = doc.annotations.clone();
    live.objects.clear();
    let t = Instant::now();
    let s = presenter.show("a", 0, &live).unwrap();
    eprintln!("show image: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    assert_eq!(s.media.as_deref(), Some("a"));
    assert!(!s.playing);
    let img = presenter.surface().unwrap().read_rgba().unwrap();
    assert_eq!((img.width_px, img.height_px), (1280, 720));
    assert!(near(px(&img, 640, 360), RED, 3));
    assert!(near(px(&img, 80, 360), [0, 0, 0], 2));
    assert!(is_red(px(&img, 200, 40)), "the storyboard's own annotation");

    // A live rectangle at media px (800, 600): frame (160 + 480, 360).
    live.objects.push(live_rect(1, 800.0, 600.0));
    let t = Instant::now();
    presenter.set_live_wait(&live).unwrap();
    eprintln!(
        "live annotation on screen: {:.2} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    let img = presenter.surface().unwrap().read_rgba().unwrap();
    assert!(is_red(px(&img, 670, 390)), "{:?}", px(&img, 670, 390));
    // Many quick changes are coalesced, and the newest wins.
    for i in 0..30 {
        live.objects[0] = live_rect(1, 800.0 + f64::from(i) * 10.0, 600.0);
        presenter.set_live(&live);
    }
    live.objects[0] = live_rect(1, 100.0, 900.0);
    presenter.set_live_wait(&live).unwrap();
    let img = presenter.surface().unwrap().read_rgba().unwrap();
    assert!(is_red(px(&img, 160 + 90, 540 + 30)));
    assert!(!is_red(px(&img, 670, 390)));

    // The video slide plays from 0.2 s, then holds.
    live.objects.clear();
    let t = Instant::now();
    let s = presenter.show("v", 200_000, &live).unwrap();
    eprintln!("show video: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    assert!(s.playing && !s.held, "{s:?}");
    std::thread::sleep(std::time::Duration::from_millis(300));
    let s = presenter.state();
    assert!(s.source_us > 350_000 && s.source_us < 900_000, "{s:?}");
    let paused = presenter.pause().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(150));
    let still = presenter.state();
    assert!(!still.playing && (still.source_us - paused.source_us).abs() < 20_000);
    presenter.resume().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(900));
    let s = presenter.state();
    assert!(s.held && !s.playing, "{s:?}");
    let img = presenter.surface().unwrap().read_rgba().unwrap();
    let x = media::find_square(&img, 360).unwrap() / 2.0;
    assert!(rec.time_at_x(x) > rec.duration_us - 50_000);
    assert!(frames.load(std::sync::atomic::Ordering::Relaxed) > 20);
}

/// A mono AAC voice take of a 660 Hz tone, by ffmpeg.
fn ffmpeg_voice(dir: &Path, name: &str, seconds: f64) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!(
            "sine=frequency=660:duration={seconds}:sample_rate=48000"
        ))
        .args(["-ac", "1", "-c:a", "aac", "-b:a", "96k"])
        .arg(dir.join(name))
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn a_voice_take_plays_on_its_track_and_has_a_waveform() {
    let dir = tempfile::tempdir().unwrap();
    if !ffmpeg_voice(dir.path(), "voice-1.m4a", 2.0) {
        eprintln!("skipped: no ffmpeg");
        return;
    }
    image(dir.path(), "a.png", 640, 360, RED, None);
    let mut doc = VideoDocument::new_storyboard(
        vec![Media::image("a", "a.png", 640, 360)],
        (640, 360),
        StoryboardDefaults::default(),
    );
    doc.apply(&cmd(
        r#"{"op":"place_voice","at_us":1000000,"media":{"id":"voice-1","path":"voice-1.m4a","kind":"audio","duration_us":2000000,"streams":[{"index":0,"kind":"audio","role":"voice","channels":1}]}}"#,
    ))
    .unwrap();
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let peak = |s: &[f32]| s.iter().fold(0f32, |m, v| m.max(v.abs()));
    assert!(peak(&project.mix(500_000, 4800)) < 1e-4);
    // lavfi's sine is at 1/8.
    let on = peak(&project.mix(2_000_000, 4800));
    assert!(on > 0.1 && on < 0.15, "{on}");
    let voice = doc.voice_track().unwrap().id;
    let w = project.waveform(&doc, voice, 50).unwrap();
    assert_eq!(w.len(), 50);
    assert!(w[5] < 0.01 && w[20] > 0.05, "{w:?}");
    // Muting the voice track (as a voiceover does while recording).
    doc.apply(&cmd(&format!(
        r#"{{"op":"track","track":{voice},"muted":true}}"#
    )))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    assert!(peak(&project.mix(2_000_000, 4800)) < 1e-4);
}

#[test]
fn keys_on_a_scaled_slide_and_a_storyboard_camera() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let mut doc = three_images(dir.path());
    // On `a` (scale 0.9, at x 240): a rect at media (500, 500) 100x100,
    // moving 200 media px right over source 0 to 4 s.
    doc.apply(&cmd(
        r##"{"op":"annot","media":"a","command":{"kind":"add","shape":{"kind":"rectangle","rect":{"x":500,"y":500,"w":100,"h":100},"fill":"#ff0000ff","stroke":{"color":"#ff0000ff","width":2}}},
            "keys":{"x":[{"t_us":0,"value":0,"ease":"linear"},{"t_us":4000000,"value":200,"ease":"linear"}]}}"##,
    ))
    .unwrap();
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    // At 2 s it has moved 100 media px: frame x 240 + 0.9 * (600 .. 700).
    p.seek(2_000_000, false).unwrap();
    let img = current_image(&p);
    let y = (0.9f64 * 550.0) as u32;
    assert!(
        is_red(px(&img, 240 + 585, y)),
        "{:?}",
        px(&img, 240 + 585, y)
    );
    assert!(!is_red(px(&img, 240 + 500, y)));
    assert!(!is_red(px(&img, 240 + 650, y)));
    // A camera key in timeline time zooming 2x on the frame's top left
    // quarter from 0 s: `a`'s white mark (frame 240..330) doubles to
    // 480..660.
    doc.apply(&cmd(
        r#"{"op":"camera_key","t_us":0,"rect":{"x":0,"y":0,"w":960,"h":540},"ease":"hold"}"#,
    ))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    p.seek(500_000, false).unwrap();
    let img = current_image(&p);
    assert!(
        near(px(&img, 600, 150), [255, 255, 255], 4),
        "{:?}",
        px(&img, 600, 150)
    );
    assert!(near(px(&img, 400, 150), BG, 4));
    assert!(near(px(&img, 700, 150), RED, 4));
}

#[test]
fn probe_reads_the_container_without_decoding() {
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 60.0, 2.0, "h264");
    let t = Instant::now();
    let p = showoff_craft::probe_media(&rec.path).unwrap();
    eprintln!(
        "probe of a 2 s mp4: {:.2} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    assert_eq!(p.kind, showoff_craft::ProbeKind::Video);
    assert_eq!((p.width_px, p.height_px), (Some(640), Some(360)));
    assert_eq!(p.fps, Some((60, 1)));
    assert!((p.duration_us - 2_000_000).abs() < 50_000, "{p:?}");
    assert_eq!(p.audio_channels.len(), 1, "{p:?}");
    image(dir.path(), "a.png", 300, 200, RED, None);
    let p = showoff_craft::probe_media(&dir.path().join("a.png")).unwrap();
    assert_eq!(p.kind, showoff_craft::ProbeKind::Image);
    assert_eq!(
        (p.width_px, p.height_px, p.duration_us),
        (Some(300), Some(200), 0)
    );
    assert!(showoff_craft::probe_media(&dir.path().join("missing.mp4")).is_err());
    std::fs::write(dir.path().join("junk.mov"), b"not a movie at all").unwrap();
    assert!(showoff_craft::probe_media(&dir.path().join("junk.mov")).is_err());
    if ffmpeg_mov(dir.path()).is_some() && ffmpeg_voice(dir.path(), "v.m4a", 1.5) {
        let p = showoff_craft::probe_media(&dir.path().join("lavfi.mov")).unwrap();
        assert_eq!(p.kind, showoff_craft::ProbeKind::Video);
        assert_eq!(
            (p.width_px, p.height_px, p.fps),
            (Some(320), Some(240), Some((30, 1)))
        );
        assert!((p.duration_us - 2_000_000).abs() < 50_000, "{p:?}");
        let p = showoff_craft::probe_media(&dir.path().join("v.m4a")).unwrap();
        assert_eq!(p.kind, showoff_craft::ProbeKind::Audio);
        assert_eq!(p.audio_channels, vec![1]);
        assert!((p.duration_us - 1_500_000).abs() < 50_000, "{p:?}");
    }
}

#[test]
fn the_preview_says_when_a_timeline_time_is_heard() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 320, 180, 30.0, 3.0, "h264");
    let doc = VideoDocument::new_storyboard(
        vec![Media::video(
            "v",
            "rec.mp4",
            rec.duration_us,
            320,
            180,
            &[1],
        )],
        (320, 180),
        StoryboardDefaults::default(),
    );
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    assert_eq!(p.host_ns_at(1_000_000), None, "paused");
    p.play(1.0).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let now = showoff_audio::host_time_ns();
    let at = p.state().playhead_us;
    let h = p.host_ns_at(at + 1_000_000).expect("playing");
    // The null output has no latency: 1 s of timeline is 1 s from now,
    // within a frame or two of drawing and the clock's granularity.
    let ahead_ms = (h as f64 - now as f64) / 1e6;
    assert!((ahead_ms - 1000.0).abs() < 60.0, "{ahead_ms}");
    // Two times 0.5 s apart are heard 0.5 s apart.
    let a = p.host_ns_at(1_000_000).unwrap();
    let b = p.host_ns_at(1_500_000).unwrap();
    assert!(((b - a) as f64 / 1e6 - 500.0).abs() < 1.0);
    p.play(2.0).unwrap();
    assert_eq!(p.host_ns_at(2_000_000), None, "silent at 2x");
    p.pause().unwrap();
    assert_eq!(p.host_ns_at(2_000_000), None);
}
