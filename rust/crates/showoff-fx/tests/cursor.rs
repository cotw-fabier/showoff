//! The cursor layer from synthetic tracks shaped like real ones.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use proptest::prelude::*;
use showoff_fx::{
    CursorLayer, CursorSettings, FRAME_LATENCY_US, Geometry, clicks, cursor, geometry,
};
use showoff_input::{Event, Mark, Track};

fn settings(smoothing: f32) -> CursorSettings {
    CursorSettings {
        smoothing,
        ..CursorSettings::default()
    }
}

/// A recording on the 1x display: arrow, glide, click, glide, double
/// click, drag, glide off the right edge.
fn session() -> Builder {
    let mut b = Builder::new(800.0, 600.0, display_1x());
    b.glide(0.0, 400.0, (800.0, 600.0), (1200.0, 700.0), 3.0);
    // The image arrives in the file after moves stamped later (M2 F2).
    b.cursor(14.8, 0xf3fe, (5.0, 5.0), (28.0, 40.0), 2);
    b.glide(400.0, 900.0, (1200.0, 700.0), (1500.0, 650.0), 3.0);
    b.click(1000.0, (1500.0, 650.0), 90.0);
    b.glide(1200.0, 1800.0, (1500.0, 650.0), (400.0, 300.0), 4.0);
    b.click(1900.0, (400.0, 300.0), 70.0);
    b.click(2050.0, (400.0, 300.0), 70.0);
    // A drag.
    b.push(
        at(2400.0),
        Event::Button {
            button: 0,
            down: true,
            clicks: 1,
            x: 400.0,
            y: 300.0,
        },
    );
    b.glide(2410.0, 2900.0, (400.0, 300.0), (900.0, 500.0), 2.0);
    b.push(
        at(2910.0),
        Event::Button {
            button: 0,
            down: false,
            clicks: 1,
            x: 900.0,
            y: 500.0,
        },
    );
    b.glide(3000.0, 3500.0, (900.0, 500.0), (3500.0, 500.0), 0.0);
    b
}

fn geo(track: &Track) -> Geometry {
    geometry(track, (3440, 1440), None).unwrap()
}

fn assert_clicks_exact(layer: &CursorLayer, track: &Track, g: &Geometry) {
    let cs = clicks(track, g);
    assert!(!cs.is_empty());
    for c in &cs {
        let p = layer.position_at(c.t_us).unwrap();
        assert!(
            (p.0 - c.x).abs() < 1e-9 && (p.1 - c.y).abs() < 1e-9,
            "click at {} us: path {p:?}, click ({}, {})",
            c.t_us,
            c.x,
            c.y
        );
        if let Some(end) = c.end_us {
            assert!(layer.position_at(end).is_some());
        }
    }
}

#[test]
fn clicks_stay_exact_at_every_smoothing() {
    let track = session().track();
    let g = geo(&track);
    for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let layer = cursor(&track, &g, &settings(s));
        assert_clicks_exact(&layer, &track, &g);
        // The release of a drag is exact too.
        let up = layer.position_at(2_910_000 + FRAME_LATENCY_US).unwrap();
        assert!((up.0 - 900.0).abs() < 1e-9 && (up.1 - 500.0).abs() < 1e-9);
    }
}

#[test]
fn a_still_press_holds_exactly_while_the_button_is_down() {
    let track = session().track();
    let g = geo(&track);
    let layer = cursor(&track, &g, &settings(1.0));
    let down = 1_000_000 + FRAME_LATENCY_US;
    for dt in (0..=90_000).step_by(5_000) {
        let p = layer.position_at(down + dt).unwrap();
        assert!(
            (p.0 - 1500.0).abs() < 1e-9 && (p.1 - 650.0).abs() < 1e-9,
            "{dt} us into the press: {p:?}"
        );
    }
}

/// Sum of squared second differences at 120 Hz over the jittery glide.
fn roughness(layer: &CursorLayer, from: i64, to: i64) -> f64 {
    let pts: Vec<(f64, f64)> = (from..to)
        .step_by(8_333)
        .map(|t| layer.position_at(t).unwrap())
        .collect();
    pts.windows(3)
        .map(|w| {
            let ax = w[2].0 - 2.0 * w[1].0 + w[0].0;
            let ay = w[2].1 - 2.0 * w[1].1 + w[0].1;
            ax * ax + ay * ay
        })
        .sum()
}

#[test]
fn smoothing_removes_jitter() {
    let track = session().track();
    let g = geo(&track);
    let raw = roughness(&cursor(&track, &g, &settings(0.0)), 1_250_000, 1_750_000);
    let half = roughness(&cursor(&track, &g, &settings(0.5)), 1_250_000, 1_750_000);
    let full = roughness(&cursor(&track, &g, &settings(1.0)), 1_250_000, 1_750_000);
    assert!(half < raw / 10.0, "raw {raw} half {half}");
    assert!(full < raw / 10.0, "raw {raw} full {full}");
}

#[test]
fn events_show_twelve_ms_later() {
    let mut b = Builder::new(100.0, 100.0, display_1x());
    b.push(at(500.0), Event::Move { x: 200.0, y: 100.0 });
    let track = b.track();
    let layer = cursor(&track, &geo(&track), &settings(0.0));
    let before = layer
        .position_at(500_000 + FRAME_LATENCY_US - 9_000)
        .unwrap();
    let after = layer.position_at(500_000 + FRAME_LATENCY_US).unwrap();
    assert_eq!(before, (100.0, 100.0));
    assert_eq!(after, (200.0, 100.0));
}

#[test]
fn keys_are_sorted_strictly_and_start_at_the_video_start() {
    let track = session().track();
    let layer = cursor(&track, &geo(&track), &settings(0.5));
    assert_eq!(layer.position.first().map(|k| k.t_us), Some(0));
    assert!(layer.position.windows(2).all(|w| w[0].t_us < w[1].t_us));
    assert!(
        layer
            .image
            .windows(2)
            .all(|w| w[0].0 < w[1].0 && w[0].1 != w[1].1)
    );
    assert_eq!(layer.image.first().map(|i| i.0), Some(0));
    // Unsmoothed, where the pointer was before the recording began.
    let raw = cursor(&track, &geo(&track), &settings(0.0));
    assert_eq!(raw.position_at(0), Some((800.0, 600.0)));
}

#[test]
fn simplification_keeps_the_path_within_a_fraction_of_a_pixel() {
    let track = session().track();
    let g = geo(&track);
    let layer = cursor(&track, &g, &settings(0.0));
    // The unsmoothed path is the 120 Hz sample-and-hold of the moves (at
    // their shown time); the keys must stay within 0.25 px of it.
    let mut moves: Vec<(f64, (f64, f64))> = track
        .records
        .iter()
        .filter_map(|r| match r.event {
            Event::Move { x, y } | Event::Button { x, y, .. } => Some((
                (track.video_time_ns(r.t_host_ns).unwrap() / 1000 + FRAME_LATENCY_US).max(0) as f64,
                (f64::from(x), f64::from(y)),
            )),
            _ => None,
        })
        .collect();
    moves.sort_by(|a, b| a.0.total_cmp(&b.0));
    let end = moves.last().unwrap().0;
    let mut k = 0usize;
    let mut i = 0usize;
    loop {
        let t = i as f64 * 1e6 / 120.0;
        if t > end {
            break;
        }
        while k + 1 < moves.len() && moves[k + 1].0 <= t {
            k += 1;
        }
        let want = moves[k].1;
        let got = layer.position_at(t.round() as i64).unwrap();
        assert!(
            (got.0 - want.0).hypot(got.1 - want.1) < 0.25,
            "at {t}: {got:?} vs {want:?}"
        );
        i += 1;
    }
    assert!(layer.position.len() < 700, "{} keys", layer.position.len());
}

#[test]
fn image_hotspot_and_scale_follow_the_recorded_pixels() {
    let track = session().track();
    let g = geo(&track);
    let layer = cursor(
        &track,
        &g,
        &CursorSettings {
            size: 1.5,
            ..settings(0.5)
        },
    );
    assert_eq!(layer.images.len(), 1);
    let img = &layer.images[0];
    assert_eq!((img.width_px, img.height_px), (56, 80));
    assert_eq!(img.hotspot_px, (10.0, 10.0));
    // 1x display: 1 video px per point; the PNG has 2 px per point.
    assert!((img.scale - 0.75).abs() < 1e-12);
    assert_eq!(layer.size, 1.5);
    assert_eq!(layer.image_at(100_000), Some(0));
}

#[test]
fn image_changes_switch_at_their_shown_time() {
    let mut b = session();
    b.cursor(1200.0, 0xbeef, (12.0, 12.0), (24.0, 24.0), 2);
    b.show(1700.0, 0xf3fe);
    let track = b.track();
    let layer = cursor(&track, &geo(&track), &settings(0.5));
    assert_eq!(layer.images.len(), 2);
    assert_eq!(layer.images[1].source_id, 0xbeef);
    let switch = 1_200_000 + FRAME_LATENCY_US;
    assert_eq!(layer.image_at(switch - 1), Some(0));
    assert_eq!(layer.image_at(switch), Some(1));
    assert_eq!(layer.image_at(1_700_000 + FRAME_LATENCY_US), Some(0));
}

#[test]
fn leaving_the_frame_hides_the_cursor() {
    let track = session().track();
    let layer = cursor(&track, &geo(&track), &settings(0.0));
    // The last glide runs to x = 3500 on a 3440 px wide video.
    assert_eq!(layer.image_at(3_600_000), None);
    assert_eq!(layer.image_at(3_100_000), Some(0));
}

#[test]
fn idle_hiding_and_reappearing() {
    let mut b = Builder::new(500.0, 500.0, display_1x());
    b.glide(0.0, 300.0, (500.0, 500.0), (600.0, 500.0), 0.0);
    b.glide(4000.0, 4200.0, (600.0, 500.0), (700.0, 500.0), 0.0);
    let track = b.track();
    let layer = cursor(
        &track,
        &geo(&track),
        &CursorSettings {
            hide_idle_ms: Some(1500),
            ..settings(0.5)
        },
    );
    assert_eq!(layer.image_at(1_000_000), Some(0));
    assert_eq!(layer.image_at(2_000_000), None);
    assert_eq!(layer.image_at(4_100_000), Some(0));
    assert_eq!(layer.image_at(6_000_000), None);
}

#[test]
fn hidden_when_not_shown_and_an_arrow_without_images() {
    let mut b = Builder::new(500.0, 500.0, display_1x());
    b.glide(0.0, 300.0, (500.0, 500.0), (600.0, 500.0), 0.0);
    let track = b.track();
    let g = geo(&track);
    let layer = cursor(&track, &g, &settings(0.5));
    // No cursor image recorded: the stand-in arrow (20x28 pt at 2x).
    assert_eq!(layer.images.len(), 1);
    assert_eq!(layer.images[0].source_id, 0);
    assert_eq!(
        (layer.images[0].width_px, layer.images[0].height_px),
        (40, 56)
    );
    assert!((layer.images[0].scale - 0.5).abs() < 1e-12);
    assert_eq!(layer.image_at(100_000), Some(0));
    let off = cursor(
        &track,
        &g,
        &CursorSettings {
            show: false,
            ..settings(0.5)
        },
    );
    assert_eq!(off.image, vec![(0, None)]);
}

#[test]
fn pauses_collapse_and_times_stay_monotonic() {
    let mut b = Builder::new(500.0, 500.0, display_1x());
    b.glide(0.0, 900.0, (500.0, 500.0), (900.0, 500.0), 1.0);
    b.mark(1000.0, Mark::Pause);
    b.glide(1100.0, 1900.0, (900.0, 500.0), (100.0, 100.0), 1.0);
    b.mark(2000.0, Mark::Resume);
    b.click(2100.0, (100.0, 100.0), 50.0);
    let track = b.track();
    let g = geo(&track);
    let layer = cursor(&track, &g, &settings(0.5));
    assert!(layer.position.windows(2).all(|w| w[0].t_us < w[1].t_us));
    let cs = clicks(&track, &g);
    assert_eq!(cs[0].t_us, 1_100_000 + FRAME_LATENCY_US);
    assert_clicks_exact(&layer, &track, &g);
}

#[test]
fn a_window_recording_maps_through_its_moves() {
    let w0 = showoff_input::CaptureFrame {
        x: 100.0,
        y: 100.0,
        w: 400.0,
        h: 300.0,
        scale: 2.0,
    };
    let mut b = Builder::new(300.0, 250.0, w0);
    b.push(
        at(1000.0),
        Event::CaptureFrame(showoff_input::CaptureFrame { x: 200.0, ..w0 }),
    );
    b.click(1500.0, (300.0, 250.0), 50.0);
    let track = b.track();
    let g = geometry(&track, (800, 600), None).unwrap();
    let layer = cursor(&track, &g, &settings(0.5));
    // Before the move the pointer is at (200, 150) pt into the window.
    let p = layer.position_at(500_000).unwrap();
    assert!(
        (p.0 - 400.0).abs() < 1e-9 && (p.1 - 300.0).abs() < 1e-9,
        "{p:?}"
    );
    let c = clicks(&track, &g)[0];
    assert!((c.x - 200.0).abs() < 1e-9 && (c.y - 300.0).abs() < 1e-9);
    assert_clicks_exact(&layer, &track, &g);
}

#[test]
fn no_video_start_gives_an_empty_layer() {
    let mut b = session();
    b.records
        .retain(|r| !matches!(r.event, Event::VideoStart { .. }));
    let track = b.track();
    let g = showoff_fx::Geometry::fixed(
        showoff_fx::RectPt {
            x: 0.0,
            y: 0.0,
            w: 3440.0,
            h: 1440.0,
        },
        (3440, 1440),
    );
    let layer = cursor(&track, &g, &settings(0.5));
    assert!(layer.position.is_empty());
    assert_eq!(layer.image, vec![(0, None)]);
    assert!(clicks(&track, &g).is_empty());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, ..ProptestConfig::default() })]

    /// Random glides and clicks: every press and release is exactly on the
    /// path at any smoothing, and keys are strictly ordered.
    #[test]
    fn clicks_are_exact_on_random_tracks(
        steps in proptest::collection::vec(
            (20.0f64..600.0, 0.0f32..3440.0, 0.0f32..1440.0, any::<bool>(), 0.0f64..200.0),
            1..12,
        ),
        smoothing in 0.0f32..=1.0,
        jitter in 0.0f64..6.0,
    ) {
        let mut b = Builder::new(1000.0, 700.0, display_1x());
        let (mut t, mut p) = (0.0f64, (1000.0f32, 700.0f32));
        for (dt, x, y, click, hold) in steps {
            b.glide(t, t + dt, p, (x, y), jitter);
            t += dt;
            p = (x, y);
            if click {
                b.click(t + 5.0, p, hold);
                t += hold + 10.0;
            }
        }
        let track = b.track();
        let g = geo(&track);
        let layer = cursor(&track, &g, &settings(smoothing));
        prop_assert!(layer.position.windows(2).all(|w| w[0].t_us < w[1].t_us));
        for c in clicks(&track, &g) {
            let q = layer.position_at(c.t_us).unwrap();
            prop_assert!((q.0 - c.x).abs() < 1e-9 && (q.1 - c.y).abs() < 1e-9,
                "down at {}: {:?} vs ({}, {})", c.t_us, q, c.x, c.y);
            if let Some(end) = c.end_us {
                let q = layer.position_at(end).unwrap();
                prop_assert!((q.0 - c.x).abs() < 1e-9 && (q.1 - c.y).abs() < 1e-9,
                    "up at {}: {:?} vs ({}, {})", end, q, c.x, c.y);
            }
        }
    }
}
