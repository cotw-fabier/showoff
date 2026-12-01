//! Auto zoom.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::*;
use proptest::prelude::*;
use showoff_fx::{
    CameraKey, Click, CursorLayer, CursorSettings, Key, RectPx, ZoomOptions, auto_zoom, camera_at,
    clicks, cursor, geometry,
};

const BASE: RectPx = RectPx {
    x: 0.0,
    y: 0.0,
    w: 1920.0,
    h: 1080.0,
};

fn click(t_ms: i64, x: f64, y: f64) -> Click {
    Click {
        t_us: t_ms * 1000,
        end_us: Some(t_ms * 1000 + 80_000),
        x,
        y,
        button: 0,
        clicks: 1,
    }
}

/// A cursor that sits on each click from a little before it.
fn cursor_on(clicks: &[Click]) -> CursorLayer {
    let mut position = Vec::new();
    for c in clicks {
        position.push(Key {
            t_us: c.t_us - 300_000,
            value: (c.x, c.y),
        });
        position.push(Key {
            t_us: c.t_us + 100_000,
            value: (c.x, c.y),
        });
    }
    position.sort_by_key(|k| k.t_us);
    position.dedup_by_key(|k| k.t_us);
    CursorLayer {
        position,
        image: vec![(0, Some(0))],
        size: 1.0,
        ..CursorLayer::default()
    }
}

fn check_invariants(keys: &[CameraKey], base: RectPx, max_scale: f64) {
    assert!(keys.windows(2).all(|w| w[0].t_us < w[1].t_us), "{keys:#?}");
    for k in keys {
        assert!(k.auto);
        let r = k.rect;
        assert!(
            r.w >= base.w / max_scale - 1e-6 && r.w <= base.w + 1e-6,
            "{r:?}"
        );
        assert!(((r.w / r.h) - base.w / base.h).abs() < 1e-9, "aspect {r:?}");
        assert!(r.x >= base.x - 1e-6 && r.y >= base.y - 1e-6, "{r:?}");
        assert!(r.x + r.w <= base.x + base.w + 1e-6, "{r:?}");
        assert!(r.y + r.h <= base.y + base.h + 1e-6, "{r:?}");
    }
    if let (Some(f), Some(l)) = (keys.first(), keys.last()) {
        assert_eq!(f.rect, base, "starts from the base");
        assert_eq!(l.rect, base, "ends on the base");
    }
}

#[test]
fn no_clicks_no_keys() {
    assert!(auto_zoom(&[], &CursorLayer::default(), BASE, &ZoomOptions::default()).is_empty());
    let cs = [click(1000, 500.0, 500.0)];
    let no_zoom = ZoomOptions {
        max_scale: 1.0,
        ..ZoomOptions::default()
    };
    assert!(auto_zoom(&cs, &cursor_on(&cs), BASE, &no_zoom).is_empty());
}

#[test]
fn one_click_zooms_in_holds_and_zooms_out() {
    let cs = [click(3000, 600.0, 400.0)];
    let o = ZoomOptions::default();
    let keys = auto_zoom(&cs, &cursor_on(&cs), BASE, &o);
    check_invariants(&keys, BASE, o.max_scale);
    let t: Vec<i64> = keys.iter().map(|k| k.t_us).collect();
    assert_eq!(t, vec![2_150_000, 2_850_000, 4_500_000, 5_300_000]);
    let zoomed = keys[1].rect;
    assert_eq!(zoomed.w, 960.0);
    assert_eq!(zoomed.center(), (600.0, 400.0));
    assert_eq!(keys[2].rect, zoomed);
    // At the click it is fully zoomed and the click is in view.
    assert_eq!(camera_at(&keys, BASE, 3_000_000), zoomed);
    // Halfway through the zoom-in it is part way.
    let mid = camera_at(&keys, BASE, 2_500_000);
    assert!(mid.w < 1920.0 && mid.w > 960.0);
}

#[test]
fn near_the_edge_the_view_stays_inside_the_base() {
    let cs = [click(2000, 10.0, 1070.0)];
    let keys = auto_zoom(&cs, &cursor_on(&cs), BASE, &ZoomOptions::default());
    check_invariants(&keys, BASE, 2.0);
    assert_eq!(keys[1].rect.x, 0.0);
    assert_eq!(keys[1].rect.y, 540.0);
}

#[test]
fn clicks_close_in_time_merge_and_far_ones_do_not() {
    let o = ZoomOptions::default();
    // 2 s apart: one session, the camera pans.
    let cs = [click(2000, 400.0, 300.0), click(4000, 1500.0, 800.0)];
    let keys = auto_zoom(&cs, &cursor_on(&cs), BASE, &o);
    check_invariants(&keys, BASE, o.max_scale);
    let at_base = keys.iter().filter(|k| k.rect == BASE).count();
    assert_eq!(at_base, 2, "one zoom in, one zoom out: {keys:#?}");
    for c in &cs {
        let v = camera_at(&keys, BASE, c.t_us);
        assert!(v.contains(c.x, c.y), "{c:?} not in {v:?}");
        assert!(v.w < BASE.w);
    }
    // 10 s apart: two sessions.
    let cs = [click(2000, 400.0, 300.0), click(12_000, 1500.0, 800.0)];
    let keys = auto_zoom(&cs, &cursor_on(&cs), BASE, &o);
    check_invariants(&keys, BASE, o.max_scale);
    assert_eq!(keys.iter().filter(|k| k.rect == BASE).count(), 4);
    assert_eq!(camera_at(&keys, BASE, 7_000_000), BASE);
}

#[test]
fn quick_clicks_far_apart_zoom_less_to_keep_both_in_view() {
    let cs = [click(2000, 300.0, 540.0), click(2400, 1100.0, 540.0)];
    let o = ZoomOptions {
        max_scale: 3.0,
        ..ZoomOptions::default()
    };
    let keys = auto_zoom(&cs, &cursor_on(&cs), BASE, &o);
    check_invariants(&keys, BASE, o.max_scale);
    let v = camera_at(&keys, BASE, 2_000_000);
    assert!(
        v.contains(300.0, 540.0) && v.contains(1100.0, 540.0),
        "{v:?}"
    );
    assert!(v.w > 640.0, "not zoomed to 3x: {v:?}");
}

#[test]
fn the_camera_follows_the_cursor_while_zoomed() {
    let cs = [click(2000, 400.0, 300.0)];
    let mut layer = cursor_on(&cs);
    // After the click the cursor wanders to the far side and stays there.
    layer.position.push(Key {
        t_us: 2_700_000,
        value: (1700.0, 900.0),
    });
    let o = ZoomOptions {
        hold_ms: 3000,
        ..ZoomOptions::default()
    };
    let keys = auto_zoom(&cs, &layer, BASE, &o);
    check_invariants(&keys, BASE, o.max_scale);
    let v = camera_at(&keys, BASE, 4_500_000);
    assert!(v.w < BASE.w);
    assert!(v.contains(1700.0, 900.0), "cursor not followed: {v:?}");
}

#[test]
fn a_crop_base_is_respected() {
    let base = RectPx {
        x: 200.0,
        y: 100.0,
        w: 1200.0,
        h: 900.0,
    };
    let cs = [click(1500, 1350.0, 950.0), click(1600, 100.0, 50.0)];
    let keys = auto_zoom(&cs, &cursor_on(&cs[..1]), base, &ZoomOptions::default());
    check_invariants(&keys, base, 2.0);
    // The click outside the crop is ignored.
    assert_eq!(keys.len(), 4);
    assert_eq!(keys[1].rect.w, 600.0);
}

#[test]
fn works_from_a_real_shaped_track() {
    let mut b = Builder::new(800.0, 600.0, display_1x());
    b.cursor(14.8, 1, (5.0, 5.0), (28.0, 40.0), 2);
    b.glide(0.0, 900.0, (800.0, 600.0), (1500.0, 650.0), 3.0);
    b.click(1000.0, (1500.0, 650.0), 90.0);
    b.glide(1200.0, 1800.0, (1500.0, 650.0), (400.0, 300.0), 4.0);
    b.click(1900.0, (400.0, 300.0), 70.0);
    b.glide(2100.0, 5000.0, (400.0, 300.0), (3000.0, 1200.0), 4.0);
    let track = b.track();
    let g = geometry(&track, (3440, 1440), None).unwrap();
    let layer = cursor(&track, &g, &CursorSettings::default());
    let cs = clicks(&track, &g);
    let base = RectPx::frame((3440, 1440));
    let keys = auto_zoom(&cs, &layer, base, &ZoomOptions::default());
    check_invariants(&keys, base, 2.0);
    for c in &cs {
        assert!(camera_at(&keys, base, c.t_us).contains(c.x, c.y));
    }
    let json = serde_json::to_string(&keys[0]).unwrap();
    assert!(json.contains(r#""ease":"ease_in_out""#), "{json}");
    assert!(json.contains(r#""auto":true"#), "{json}");
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 64, ..ProptestConfig::default() })]

    #[test]
    fn invariants_hold_for_random_clicks(
        raw in proptest::collection::vec((0i64..30_000, 0.0f64..1920.0, 0.0f64..1080.0), 0..20),
        max_scale in 1.0f64..4.0,
        hold_ms in 0u32..4000,
        min_gap_ms in 0u32..3000,
    ) {
        let mut cs: Vec<Click> = raw.into_iter().map(|(t, x, y)| click(t, x, y)).collect();
        cs.sort_by_key(|c| c.t_us);
        cs.dedup_by_key(|c| c.t_us);
        let o = ZoomOptions { max_scale, hold_ms, min_gap_ms };
        let keys = auto_zoom(&cs, &cursor_on(&cs), BASE, &o);
        check_invariants(&keys, BASE, max_scale.max(1.0));
        prop_assert!(keys.iter().all(|k| k.t_us >= 0));
    }
}
