//! Capture geometry from synthetic tracks.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use showoff_fx::{GeometrySource, RectPt, geometry};
use showoff_input::{CaptureFrame, Event, Mark};

fn close(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
}

#[test]
fn a_retina_display_maps_points_to_pixels() {
    let b = Builder::new(0.0, 0.0, builtin_2x());
    let g = geometry(&b.track(), (3024, 1964), None).unwrap();
    assert_eq!(g.source, GeometrySource::Recorded);
    assert!(close(g.to_video(0, -1512.0, 458.0), (0.0, 0.0)));
    assert!(close(g.to_video(0, -756.0, 949.0), (1512.0, 982.0)));
    assert!((g.px_per_pt(0) - 2.0).abs() < 1e-12);
}

#[test]
fn a_region_that_lost_its_odd_pixel_maps_with_the_video_size() {
    // A 333x221 px region at 1x recorded as 332x220: the recorder shrinks
    // the rect with it, so mapping by video size over rect stays exact.
    let frame = CaptureFrame {
        x: 100.0,
        y: 50.0,
        w: 332.0,
        h: 220.0,
        scale: 1.0,
    };
    let g = geometry(&Builder::new(0.0, 0.0, frame).track(), (332, 220), None).unwrap();
    assert!(close(g.to_video(0, 432.0, 270.0), (332.0, 220.0)));
}

#[test]
fn a_window_that_moves_is_followed_from_the_frame_that_shows_it() {
    let w0 = CaptureFrame {
        x: 120.0,
        y: 120.0,
        w: 400.0,
        h: 300.0,
        scale: 2.0,
    };
    let mut b = Builder::new(300.0, 200.0, w0);
    // Moved 1 s in, resized (and scaled into the fixed frame) 2 s in.
    b.push(
        at(1000.0),
        Event::CaptureFrame(CaptureFrame {
            x: 320.0,
            y: 220.0,
            ..w0
        }),
    );
    b.push(
        at(2000.0),
        Event::CaptureFrame(CaptureFrame {
            x: 320.0,
            y: 220.0,
            w: 800.0,
            h: 600.0,
            scale: 1.0,
        }),
    );
    let g = geometry(&b.track(), (800, 600), None).unwrap();
    assert_eq!(g.frames.len(), 3);
    assert!(close(g.to_video(999_999, 320.0, 220.0), (400.0, 200.0)));
    assert!(close(g.to_video(1_000_000, 320.0, 220.0), (0.0, 0.0)));
    assert!(close(g.to_video(2_500_000, 720.0, 520.0), (400.0, 300.0)));
}

#[test]
fn pauses_are_taken_out_of_geometry_times() {
    let mut b = Builder::new(0.0, 0.0, display_1x());
    b.mark(500.0, Mark::Pause);
    b.mark(1500.0, Mark::Resume);
    b.push(
        at(2000.0),
        Event::CaptureFrame(CaptureFrame {
            x: 10.0,
            ..display_1x()
        }),
    );
    let g = geometry(&b.track(), (3440, 1440), None).unwrap();
    assert_eq!(g.frames[1].t_us, 1_000_000);
}

#[test]
fn records_before_video_start_apply_from_zero_and_the_last_wins() {
    let mut b = Builder::new(0.0, 0.0, display_1x());
    b.records.insert(
        0,
        showoff_input::Record::new(
            at(-5.0),
            Event::CaptureFrame(CaptureFrame {
                x: -99.0,
                ..display_1x()
            }),
        ),
    );
    let g = geometry(&b.track(), (3440, 1440), None).unwrap();
    assert_eq!(g.frames.len(), 1);
    assert_eq!(g.frames[0].rect.x, 0.0);
}

#[test]
fn fallback_only_without_records_and_none_without_either() {
    let mut b = Builder::new(0.0, 0.0, display_1x());
    b.records
        .retain(|r| !matches!(r.event, Event::CaptureFrame(_)));
    let track = b.track();
    assert!(geometry(&track, (3440, 1440), None).is_none());
    let rect = RectPt {
        x: 0.0,
        y: 0.0,
        w: 3440.0,
        h: 1440.0,
    };
    let g = geometry(&track, (3440, 1440), Some(rect)).unwrap();
    assert_eq!(g.source, GeometrySource::Fallback);
    assert!(close(g.to_video(5, 1720.0, 720.0), (1720.0, 720.0)));
    // No video start: nothing can be aligned.
    let mut c = Builder::new(0.0, 0.0, display_1x());
    c.records
        .retain(|r| !matches!(r.event, Event::VideoStart { .. }));
    assert!(geometry(&c.track(), (3440, 1440), Some(rect)).is_none());
    assert!(geometry(&track, (0, 1440), Some(rect)).is_none());
}
