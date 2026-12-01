//! M6: a laser object on a recording plays as a moving dot with a fading
//! trail, drawn from its own sample times (one engine unit per frame while
//! the trail moves). Generated media in a temp dir; nothing played aloud.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod media;

use showoff_annot::{Laser, LaserPoint, Object, ObjectId};
use showoff_craft::{FxLayers, VideoProject};
use showoff_timeline::{CursorSettings, Media, RecordingTracks, VideoCommand, VideoDocument};

fn doc_for(rec: &media::Recording) -> VideoDocument {
    let name = rec.path.file_name().unwrap().to_str().unwrap();
    let m = Media::recording(name, rec.duration_us, rec.width, rec.height, false, false);
    VideoDocument::new_for_recording(m, RecordingTracks::default(), CursorSettings::default())
}

fn red(img: &showoff_craft::Image, x: u32, y: u32) -> u8 {
    // How strongly red over the grey frame: red minus green.
    img.pixel(x, y).map_or(0, |p| p[0].saturating_sub(p[1]))
}

/// A laser sweeping right along y = 300 from x = 100 at 0.5 s, 400 px a
/// second, for 1 s (60 samples a second).
fn sweep(samples: i64) -> Object {
    let points = (0..=samples)
        .map(|i| LaserPoint::new(100.0 + 400.0 * i as f64 / 60.0, 300.0, i * 16_667))
        .collect();
    let mut o = Object::new(ObjectId(1), Laser::new(points).into());
    o.in_us = Some(500_000);
    o.out_us = Some(1_900_000 + samples * 16_667);
    o
}

#[test]
fn a_laser_moves_with_its_samples_and_its_trail_fades() {
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 960, 540, 60.0, 3.0, "h264");
    let mut doc = doc_for(&rec);
    doc.apply(&VideoCommand::LiveTake {
        objects: vec![sweep(60)],
    })
    .unwrap();
    let project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    // Before its first sample: nothing.
    let img = project.render_frame(400_000, 1.0).unwrap();
    assert!(red(&img, 100, 300) < 40);
    // At 1.0 s the dot is at x = 300 (0.5 s in), the trail behind it fades
    // towards x = 140 (0.4 s back) and nothing lies ahead.
    let img = project.render_frame(1_000_000, 1.0).unwrap();
    let dot = red(&img, 300, 300);
    let near = red(&img, 260, 300);
    let far = red(&img, 160, 300);
    assert!(dot > 150, "dot {dot}");
    assert!(near > far, "fading: near {near}, far {far}");
    assert!(far > 0 && far < near, "far {far}");
    assert!(red(&img, 120, 300) < 30, "beyond the trail");
    assert!(red(&img, 340, 300) < 30, "ahead of the dot");
    // A frame later it has moved on: drawn from the samples' own times.
    let img = project.render_frame(1_250_000, 1.0).unwrap();
    assert!(red(&img, 400, 300) > 150);
    // After the last sample (1.5 s) plus the trail: the dot alone at the end.
    let img = project.render_frame(2_100_000, 1.0).unwrap();
    assert!(red(&img, 500, 300) > 150);
    assert!(red(&img, 440, 300) < 30, "trail gone");
}

#[test]
fn a_long_laser_syncs_in_reasonable_time() {
    // A 20 s laser at 60 samples a second: about 1 200 engine units.
    let dir = tempfile::tempdir().unwrap();
    let rec = media::make(dir.path(), "rec.mp4", 640, 360, 30.0, 1.0, "h264");
    let mut doc = doc_for(&rec);
    let t = std::time::Instant::now();
    let mut project = VideoProject::open(&doc, dir.path(), &FxLayers::default()).unwrap();
    let open_ms = t.elapsed().as_secs_f64() * 1e3;
    let mut o = sweep(20 * 60);
    o.in_us = Some(0);
    o.out_us = None;
    doc.apply(&VideoCommand::LiveTake { objects: vec![o] })
        .unwrap();
    let t = std::time::Instant::now();
    project.sync(&doc, &FxLayers::default()).unwrap();
    let sync_ms = t.elapsed().as_secs_f64() * 1e3;
    // An unrelated edit does not rebuild the laser's lane.
    doc.apply(&VideoCommand::Marker {
        t_us: 100_000,
        label: Some("m".into()),
        remove: false,
    })
    .unwrap();
    let t = std::time::Instant::now();
    project.sync(&doc, &FxLayers::default()).unwrap();
    let again_ms = t.elapsed().as_secs_f64() * 1e3;
    println!("open {open_ms:.1} ms; 20 s laser sync {sync_ms:.1} ms; next edit {again_ms:.1} ms");
    assert!(again_ms < sync_ms / 4.0 + 50.0, "{again_ms} vs {sync_ms}");
}
