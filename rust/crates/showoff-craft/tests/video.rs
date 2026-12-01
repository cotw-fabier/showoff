//! The video project and preview against generated recordings.
//!
//! Each test makes its own short recording with the engine (a white square
//! crossing a grey frame, a quiet tone) in a temp dir, deleted afterwards.
//! Sound goes to the null output; nothing is played aloud.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod media;

use std::sync::Arc;

use showoff_craft::{AudioMode, FxLayers, PreviewOptions, VideoPreview, VideoProject};
use showoff_timeline::{CursorSettings, Media, RecordingTracks, VideoCommand, VideoDocument};

fn gpu() -> Option<Arc<showoff_craft::Gpu>> {
    match showoff_craft::Gpu::shared() {
        Ok(g) => Some(g),
        Err(e) => {
            eprintln!("skipped: no Metal device ({e})");
            None
        }
    }
}

fn doc_for(rec: &media::Recording, system_audio: bool) -> VideoDocument {
    let name = rec.path.file_name().unwrap().to_str().unwrap();
    let m = Media::recording(
        name,
        rec.duration_us,
        rec.width,
        rec.height,
        system_audio,
        false,
    );
    VideoDocument::new_for_recording(m, RecordingTracks::default(), CursorSettings::default())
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

/// The source time the frame on screen shows, from where the square is.
fn shown_source_time(p: &VideoPreview, rec: &media::Recording, frame: (u32, u32)) -> Option<i64> {
    let img = current_image(p);
    assert_eq!((img.width_px, img.height_px), frame);
    media::find_square(&img, frame.1 / 2).map(|x| rec.time_at_x(x))
}

fn current_image(p: &VideoPreview) -> showoff_craft::Image {
    p.surface().expect("a frame").read_rgba().unwrap()
}

#[test]
fn a_recording_opens_and_seeks_to_the_right_frame() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 60.0, 2.0, "h264");
    let doc = doc_for(&rec, true);
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    assert_eq!(project.frame_size(), (640, 360));
    assert_eq!(project.fps(), (60, 1));
    assert_eq!(project.duration_us(), rec.duration_us);
    let p = preview(&project, gpu);
    for t in [0, 500_000, 1_000_000, 1_500_000] {
        let s = p.seek(t, false).unwrap();
        assert!((s.playhead_us - t).abs() <= 16_667, "{s:?}");
        let shown = shown_source_time(&p, &rec, (640, 360)).unwrap();
        // One frame of motion is 600 / 120 = 5 px; allow two frames.
        assert!((shown - t).abs() <= 40_000, "at {t}: shows {shown}");
    }
}

#[test]
fn timeline_edits_change_what_plays_and_nothing_else() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 60.0, 2.0, "h264");
    let mut doc = doc_for(&rec, true);
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    // Cut 0.5 s to 1.0 s out (ripple), then play the rest at 2x.
    let video_clip = doc.tracks[0].clips[0].id;
    doc.apply(&cmd(r#"{"op":"split","at_us":500000}"#)).unwrap();
    doc.apply(&cmd(r#"{"op":"split","at_us":1000000}"#))
        .unwrap();
    let middle = doc.tracks[0].clips[1].id;
    doc.apply(&cmd(&format!(
        r#"{{"op":"delete","clips":[{middle}],"ripple":true}}"#
    )))
    .unwrap();
    let last = doc.tracks[0].clips[1].id;
    doc.apply(&cmd(&format!(
        r#"{{"op":"speed","clips":[{last}],"speed":2.0}}"#
    )))
    .unwrap();
    assert_eq!(doc.tracks[0].clips[0].id, video_clip);
    let stats = project.sync(&doc, &FxLayers::default()).unwrap();
    assert!(stats.tracks_written >= 1);
    assert_eq!(project.duration_us(), 500_000 + 500_000);
    p.refresh().unwrap();
    for (timeline, source) in [
        (250_000, 250_000),
        (600_000, 1_200_000),
        (900_000, 1_800_000),
    ] {
        p.seek(timeline, false).unwrap();
        let shown = shown_source_time(&p, &rec, (640, 360)).unwrap();
        assert!(
            (shown - source).abs() <= 50_000,
            "timeline {timeline}: shows source {shown}, expected {source}"
        );
    }
    // An unchanged document writes nothing.
    let again = project.sync(&doc, &FxLayers::default()).unwrap();
    assert_eq!(again.tracks_written, 0);
    assert_eq!(again.commands, 0);
}

/// Whether the pixel at (x, y) is (nearly) pure red.
fn is_red(img: &showoff_craft::Image, x: u32, y: u32) -> bool {
    img.pixel(x, y)
        .is_some_and(|p| p[0] > 200 && p[1] < 60 && p[2] < 60)
}

#[test]
fn annotations_show_in_their_span_and_move_with_their_keys() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 60.0, 2.0, "h264");
    let mut doc = doc_for(&rec, true);
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    doc.apply(&cmd(
        r##"{"op":"annot","command":{"kind":"add","shape":{"kind":"rectangle","rect":{"x":100,"y":50,"w":80,"h":60},"stroke":{"color":"#ff0000ff","width":2},"fill":"#ff0000ff"}},
            "in_us":500000,"out_us":1000000,
            "keys":{"x":[{"t_us":500000,"value":0,"ease":"linear"},{"t_us":1000000,"value":200,"ease":"linear"}]}}"##,
    ))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    // Before its span: nothing.
    p.seek(250_000, false).unwrap();
    let img = current_image(&p);
    assert!(!is_red(&img, 140, 80) && !is_red(&img, 240, 80));
    // Half way: moved by half of 200.
    p.seek(750_000, false).unwrap();
    let img = current_image(&p);
    assert!(is_red(&img, 240, 80), "moved");
    assert!(!is_red(&img, 120, 80), "not at rest");
    // After its span: nothing.
    p.seek(1_250_000, false).unwrap();
    let img = current_image(&p);
    assert!(!is_red(&img, 340, 80) && !is_red(&img, 140, 80));
    // Cut the start of the recording away: the annotation stays on the
    // content (source time), so it now shows 0.4 s earlier on the timeline.
    let first = doc.tracks[0].clips[0].id;
    doc.apply(&cmd(&format!(
        r#"{{"op":"trim","clip":{first},"edge":"in","to_us":400000,"ripple":true}}"#
    )))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    p.seek(350_000, false).unwrap();
    let img = current_image(&p);
    assert!(is_red(&img, 240, 80), "follows the content after a trim");
}

#[test]
fn edits_while_paused_are_drawn_without_being_asked() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 320, 180, 60.0, 1.0, "h264");
    let mut doc = doc_for(&rec, false);
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    let seen = Arc::new(std::sync::Mutex::new(Vec::<u32>::new()));
    let s2 = Arc::clone(&seen);
    p.attach(Some(Arc::new(move |s: showoff_craft::Surface| {
        s2.lock().unwrap().push(s.id());
    })))
    .unwrap();
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "attach presents the current frame"
    );
    doc.apply(&cmd(
        r##"{"op":"annot","command":{"kind":"add","shape":{"kind":"rectangle","rect":{"x":10,"y":10,"w":40,"h":40},"fill":"#ff0000ff"}}}"##,
    ))
    .unwrap();
    let t = std::time::Instant::now();
    project.sync(&doc, &FxLayers::default()).unwrap();
    // Wait for the redraw (it is asynchronous), at most a second.
    while seen.lock().unwrap().len() < 2 && t.elapsed().as_secs() < 1 {
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    eprintln!(
        "edit to screen while paused: {:.2} ms",
        t.elapsed().as_secs_f64() * 1e3
    );
    assert!(seen.lock().unwrap().len() >= 2);
    assert!(is_red(&current_image(&p), 30, 30));
}

#[test]
fn the_camera_crops_and_zooms() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 60.0, 2.0, "h264");
    let mut doc = doc_for(&rec, false);
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    p.seek(1_000_000, false).unwrap();
    let plain = current_image(&p);
    let plain_w = media::square_width(&plain, 180);
    assert!((38..=42).contains(&plain_w), "{plain_w}");
    // A static crop: the frame becomes the crop, at source pixel scale.
    doc.apply(&cmd(
        r#"{"op":"camera_base","rect":{"x":160,"y":90,"w":320,"h":180}}"#,
    ))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    assert_eq!(project.frame_size(), (320, 180));
    p.seek(1_000_000, false).unwrap();
    let cropped = current_image(&p);
    assert_eq!((cropped.width_px, cropped.height_px), (320, 180));
    let x = media::find_square(&cropped, 90).unwrap();
    assert!((x - (rec.square_x(1_000_000) - 160.0)).abs() < 6.0, "{x}");
    // Back to the whole frame, with a key zooming 2x on the centre at 1 s.
    doc.apply(&cmd(
        r#"{"op":"camera_base","rect":{"x":0,"y":0,"w":640,"h":360}}"#,
    ))
    .unwrap();
    doc.apply(&cmd(
        r#"{"op":"keys","target":"camera","keys":[{"t_us":0,"rect":{"x":0,"y":0,"w":640,"h":360},"ease":"linear"},{"t_us":1000000,"rect":{"x":160,"y":90,"w":320,"h":180},"ease":"hold"}]}"#,
    ))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    assert_eq!(project.frame_size(), (640, 360));
    // At 1 s the square is in the middle of the source, so in view.
    p.seek(1_000_000, false).unwrap();
    let zoomed = current_image(&p);
    let w = media::square_width(&zoomed, 180);
    assert!((76..=84).contains(&w), "2x zoom: square is {w} px wide");
    // Half way into the zoom (linear in the view's rectangle).
    p.seek(500_000, false).unwrap();
    let half = current_image(&p);
    let w = media::square_width(&half, 180);
    let want = 640.0 / 480.0 * 40.0;
    assert!((f64::from(w) - want).abs() <= 3.0, "{w} against {want}");
}

#[test]
fn the_mix_follows_track_mute_and_gain() {
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 320, 180, 60.0, 1.0, "h264");
    let mut doc = doc_for(&rec, true);
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let peak = |p: &VideoProject| {
        let buf = p.mix(200_000, 4_800);
        buf.iter().fold(0f32, |m, x| m.max(x.abs()))
    };
    let loud = peak(&project);
    assert!(
        (loud - media::TONE).abs() < media::TONE * 0.2,
        "tone peak {loud}, made at {}",
        media::TONE
    );
    let track = doc.tracks[1].id;
    doc.apply(&cmd(&format!(
        r#"{{"op":"track","track":{track},"gain_db":-6.0}}"#
    )))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    let quieter = peak(&project);
    assert!((quieter / loud - 0.5).abs() < 0.05, "{quieter} / {loud}");
    doc.apply(&cmd(&format!(
        r#"{{"op":"track","track":{track},"muted":true}}"#
    )))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    assert_eq!(peak(&project), 0.0);
}

#[test]
fn playback_follows_the_clock_and_stops_at_the_end() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 320, 180, 60.0, 1.0, "h264");
    let doc = doc_for(&rec, true);
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let p = preview(&project, gpu);
    let events = Arc::new(std::sync::Mutex::new(Vec::<(i64, bool)>::new()));
    let e2 = Arc::clone(&events);
    p.on_playhead(Some(Arc::new(move |t, playing| {
        e2.lock().unwrap().push((t, playing))
    })));
    p.reset_stats();
    let start = std::time::Instant::now();
    p.play(1.0).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    let s = p.state();
    let elapsed = start.elapsed().as_micros() as i64;
    assert!(s.playing);
    assert!(
        s.playhead_us > 250_000 && s.playhead_us <= elapsed + 20_000,
        "playhead {} after {elapsed} us",
        s.playhead_us
    );
    std::thread::sleep(std::time::Duration::from_millis(900));
    let s = p.state();
    assert!(!s.playing, "stopped at the end: {s:?}");
    let stats = p.stats();
    assert!(stats.played >= 40, "{stats:?}");
    let ev = events.lock().unwrap().clone();
    assert!(ev.len() >= 10, "{} playhead events", ev.len());
    assert_eq!(ev.last().map(|e| e.1), Some(false));
    // Step and shuttle.
    p.seek(500_000, false).unwrap();
    let s = p.step(3).unwrap();
    assert!((s.playhead_us - 550_000).abs() <= 1, "{s:?}");
    let s = p.step(-1).unwrap();
    assert!((s.playhead_us - 533_334).abs() <= 1, "{s:?}");
    p.play(-2.0).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let s = p.pause().unwrap();
    assert!(s.playhead_us < 533_334 - 100_000, "{s:?}");
}

#[test]
fn waveform_and_filmstrip() {
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 320, 180, 60.0, 1.0, "h264");
    let mut doc = doc_for(&rec, true);
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let track = doc.tracks[1].id;
    let peaks = project.waveform(&doc, track, 50).unwrap();
    assert_eq!(peaks.len(), 50);
    // The middle is the tone; the AAC encoder's first and last packets
    // may ramp.
    for p in &peaks[5..45] {
        assert!((p - media::TONE).abs() < media::TONE * 0.25, "{peaks:?}");
    }
    // Speed 2 halves the track's length; the same peaks fill the buckets.
    let clip = doc.tracks[0].clips[0].id;
    doc.apply(&cmd(&format!(
        r#"{{"op":"speed","clips":[{clip}],"speed":2.0}}"#
    )))
    .unwrap();
    project.sync(&doc, &FxLayers::default()).unwrap();
    let peaks = project.waveform(&doc, track, 50).unwrap();
    assert!(peaks[10..40].iter().all(|p| *p > media::TONE * 0.7));
    // Track gain shows.
    doc.apply(&cmd(&format!(
        r#"{{"op":"track","track":{track},"gain_db":-6.0}}"#
    )))
    .unwrap();
    let quiet = project.waveform(&doc, track, 50).unwrap();
    assert!((quiet[25] / peaks[25] - 0.5).abs() < 0.05);
    // A video track is refused.
    assert!(project.waveform(&doc, doc.tracks[0].id, 10).is_err());

    let strip_dir = dir.path().join("strip");
    let frames = project.filmstrip(&doc, 4, 45, &strip_dir).unwrap();
    assert_eq!(frames.len(), 4);
    let mut xs = Vec::new();
    for f in &frames {
        let file = std::fs::File::open(&f.path).unwrap();
        let mut reader = png::Decoder::new(std::io::BufReader::new(file))
            .read_info()
            .unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height), (80, 45));
        let img = showoff_craft::Image {
            width_px: info.width,
            height_px: info.height,
            rgba: buf[..info.buffer_size()].to_vec(),
        };
        xs.push(media::find_square(&img, 22).unwrap_or(-1.0));
    }
    // The square moves right from frame to frame.
    assert!(xs.windows(2).all(|w| w[1] > w[0]), "{xs:?}");
}

/// A 24x24 cursor picture: opaque blue, hotspot at its top-left corner.
fn cursor_png(rgb: [u8; 3]) -> Arc<Vec<u8>> {
    let mut px = Vec::new();
    for _ in 0..24 * 24 {
        px.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
    }
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, 24, 24);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&px).unwrap();
    }
    Arc::new(out)
}

#[test]
fn the_cursor_moves_switches_images_and_hides() {
    use showoff_craft::{ClickMark, CursorImage, CursorTrack, KeyCaption};
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 60.0, 2.0, "h264");
    let doc = doc_for(&rec, false);
    let fx = FxLayers {
        cursor: Some(CursorTrack {
            images: vec![
                CursorImage {
                    id: 1,
                    png: cursor_png([0, 0, 255]),
                    hotspot_px: (0.0, 0.0),
                    size_px: (24.0, 24.0),
                },
                CursorImage {
                    id: 2,
                    png: cursor_png([0, 255, 0]),
                    hotspot_px: (12.0, 12.0),
                    size_px: (12.0, 12.0),
                },
            ],
            position: vec![(0, 100.0, 300.0), (1_000_000, 500.0, 300.0)],
            image: vec![(0, Some(1)), (1_000_000, Some(2)), (1_500_000, None)],
            scale: 1.0,
        }),
        clicks: vec![ClickMark {
            t_us: 400_000,
            x: 320.0,
            y: 60.0,
        }],
        keystrokes: vec![KeyCaption {
            t_us: 0,
            end_us: 300_000,
            text: "⌘S".into(),
        }],
    };
    let project = VideoProject::open(&doc, dir.path(), &fx).unwrap();
    let p = preview(&project, gpu);
    let blue = |img: &showoff_craft::Image, x: u32, y: u32| {
        img.pixel(x, y)
            .is_some_and(|p| p[2] > 200 && p[0] < 60 && p[1] < 60)
    };
    let green = |img: &showoff_craft::Image, x: u32, y: u32| {
        img.pixel(x, y)
            .is_some_and(|p| p[1] > 200 && p[0] < 60 && p[2] < 60)
    };
    // Half way along the path, image 1 with its hotspot (top-left) there.
    p.seek(500_000, false).unwrap();
    let img = current_image(&p);
    assert!(
        blue(&img, 305, 305) && blue(&img, 320, 320),
        "image 1 at (300, 300)"
    );
    assert!(!blue(&img, 295, 305), "nothing left of the hotspot");
    // At 1.2 s: image 2, 12 px, centred on its hotspot at (500, 300).
    p.seek(1_200_000, false).unwrap();
    let img = current_image(&p);
    assert!(green(&img, 500, 300) && green(&img, 495, 295));
    assert!(!green(&img, 510, 300) && !blue(&img, 505, 305));
    // Hidden from 1.5 s.
    p.seek(1_700_000, false).unwrap();
    let img = current_image(&p);
    assert!(!green(&img, 500, 300) && !blue(&img, 505, 305));
    // A click ring around (320, 60) shortly after the click, none long after.
    let ring_at = |img: &showoff_craft::Image| {
        (0..640u32).any(|x| {
            img.pixel(x, 60)
                .is_some_and(|p| (x as i32 - 320).abs() > 8 && p[0] > 120 && p[0] == p[2])
        })
    };
    p.seek(600_000, false).unwrap();
    assert!(ring_at(&current_image(&p)), "ring while it grows");
    p.seek(1_000_000, false).unwrap();
    assert!(!ring_at(&current_image(&p)), "ring gone");
    // The keystroke caption: a dark plate with white text near the bottom.
    let caption = |img: &showoff_craft::Image| {
        (250..390u32).any(|x| {
            (300..355u32).any(|y| img.pixel(x, y).is_some_and(|p| p[0] > 230 && p[1] > 230))
        })
    };
    p.seek(100_000, false).unwrap();
    assert!(caption(&current_image(&p)), "caption shown");
    p.seek(800_000, false).unwrap();
    assert!(!caption(&current_image(&p)), "caption gone");
}

#[test]
fn a_poster_frame_renders_without_a_device() {
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 60.0, 1.0, "h264");
    let mut doc = doc_for(&rec, false);
    doc.apply(&cmd(
        r#"{"op":"camera_base","rect":{"x":0,"y":90,"w":320,"h":180}}"#,
    ))
    .unwrap();
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let img = project.render_frame(250_000, 1.0).unwrap();
    assert_eq!((img.width_px, img.height_px), (320, 180));
    let row: Vec<[u8; 4]> = (0..320)
        .step_by(20)
        .map(|x| img.pixel(x, 90).unwrap())
        .collect();
    let x = media::find_square(&img, 90).unwrap_or_else(|| panic!("{row:?}"));
    assert!((x - rec.square_x(250_000)).abs() < 6.0, "{x}");
    let half = project.render_frame(250_000, 0.5).unwrap();
    assert_eq!((half.width_px, half.height_px), (160, 90));
}

#[test]
fn keeping_still_layers_draws_the_same_picture_as_planning_everything() {
    let Some(gpu) = gpu() else { return };
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 60.0, 2.0, "h264");
    let mut doc = doc_for(&rec, false);
    // Still drawings under and over an animated one, a spotlight, a blur,
    // and a zoom: every kind of run.
    for json in [
        r##"{"op":"annot","command":{"kind":"add","shape":{"kind":"rectangle","rect":{"x":20,"y":20,"w":100,"h":60},"fill":"#ff0000ff"}}}"##,
        r##"{"op":"annot","command":{"kind":"add","shape":{"kind":"blur","rect":{"x":300,"y":150,"w":120,"h":80}}}}"##,
        r##"{"op":"annot","command":{"kind":"add","shape":{"kind":"text","origin":{"x":200,"y":300},"text":"moving","font_size":30,"color":"#ffffffff"}},"keys":{"x":[{"t_us":0,"value":0,"ease":"linear"},{"t_us":2000000,"value":200,"ease":"linear"}]}}"##,
        r##"{"op":"annot","command":{"kind":"add","shape":{"kind":"spotlight","rect":{"x":400,"y":40,"w":120,"h":90},"dim":0.5}},"in_us":500000}"##,
        r##"{"op":"annot","command":{"kind":"add","shape":{"kind":"ellipse","rect":{"x":500,"y":250,"w":80,"h":80},"stroke":{"color":"#00ff00ff","width":6}}}}"##,
        r#"{"op":"keys","target":"camera","keys":[{"t_us":0,"rect":{"x":0,"y":0,"w":640,"h":360},"ease":"linear"},{"t_us":2000000,"rect":{"x":80,"y":45,"w":480,"h":270},"ease":"hold"}]}"#,
    ] {
        doc.apply(&cmd(json)).unwrap();
    }
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let open = |whole: bool| {
        VideoPreview::open(
            &project,
            PreviewOptions {
                gpu: Some(Arc::clone(&gpu)),
                audio: AudioMode::Null,
                plan_whole: whole,
            },
        )
        .unwrap()
    };
    let (runs, whole) = (open(false), open(true));
    for t in [100_000, 700_000, 1_300_000, 1_900_000] {
        runs.seek(t, false).unwrap();
        whole.seek(t, false).unwrap();
        let (a, b) = (current_image(&runs), current_image(&whole));
        let differ = a.rgba.iter().zip(&b.rgba).filter(|(x, y)| x != y).count();
        assert_eq!(differ, 0, "at {t}: {differ} bytes differ");
    }
}

#[test]
fn the_project_and_preview_cross_threads() {
    fn send<T: Send>() {}
    fn sync<T: Sync>() {}
    send::<VideoProject>();
    send::<VideoPreview>();
    sync::<VideoPreview>();
    send::<showoff_craft::FilmstripJob>();
}
