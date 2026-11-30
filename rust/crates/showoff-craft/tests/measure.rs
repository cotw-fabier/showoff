//! Measured bounds and hit tests against what is actually rendered, and the
//! text that has to fit: wrapped text, callouts that grow, long step
//! numbers.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../examples/common/mod.rs"]
mod common;

use std::path::PathBuf;

use common::*;
use showoff_annot::*;
use showoff_craft::{EngineText, Image, hit_test, measured_bounds, render_still};

const W: u32 = 400;
const H: u32 = 300;
const GREY: [u8; 4] = [128, 128, 128, 255];

struct Base {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

/// A flat grey image: anything drawn on it shows as a changed pixel.
fn flat() -> Base {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("flat.png");
    write_png(&path, W, H, &GREY.repeat((W * H) as usize));
    Base { _dir: dir, path }
}

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

/// The rectangle of whole pixels that `keep` holds for, as pixel edges.
fn extent(image: &Image, keep: impl Fn([u8; 4]) -> bool) -> Option<Rect> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for y in 0..image.height_px {
        for x in 0..image.width_px {
            if keep(image.pixel(x, y).unwrap()) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    (x1 > x0).then(|| {
        Rect::new(
            f64::from(x0),
            f64::from(y0),
            f64::from(x1 - x0),
            f64::from(y1 - y0),
        )
    })
}

/// Everything that is not the background, however faintly.
fn ink(image: &Image) -> Rect {
    extent(image, |px| px != GREY).expect("something was drawn")
}

/// Pixels that are at least half covered by something else.
fn solid(image: &Image) -> Rect {
    extent(image, |px| px[..3].iter().any(|c| c.abs_diff(128) > 64)).expect("something was drawn")
}

fn bounds_of(doc: &Document, id: ObjectId) -> Rect {
    measured_bounds(doc)
        .into_iter()
        .find(|(o, _)| *o == id)
        .unwrap()
        .1
}

fn edges(a: Rect) -> [f64; 4] {
    [a.x, a.y, a.right(), a.bottom()]
}

/// Largest distance between corresponding edges of two rectangles.
fn edge_gap(a: Rect, b: Rect) -> f64 {
    edges(a)
        .iter()
        .zip(edges(b))
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

#[test]
fn a_text_plate_is_where_the_measured_bounds_say() {
    // The plate is drawn by the engine around its own layout box, so its
    // rendered edges are the engine's measurement, to the pixel.
    let b = flat();
    for (text, size, width) in [
        ("Hello, world", 24.0, None),
        ("Two lines\nthe second is longer", 17.0, None),
        ("iiii", 40.0, None),
        ("WWWW MMMM", 31.0, None),
        (
            "wrapped text that needs a few lines to fit",
            18.0,
            Some(150.0),
        ),
    ] {
        let mut doc = Document::new(W, H, 2.0);
        let id = add(
            &mut doc,
            Text {
                font_size: size,
                width,
                color: Color::WHITE,
                background: Some(Color::BLACK),
                ..Text::new(p(40.0, 50.0), text)
            },
        );
        let image = render_still(&doc, &b.path).unwrap();
        let measured = bounds_of(&doc, id);
        let drawn = solid(&image);
        assert!(
            edge_gap(drawn, measured) <= 1.0,
            "{text:?}: drawn {drawn:?}, measured {measured:?}"
        );
        // The estimate this replaces is off by far more than a pixel for
        // text that is not average.
        if text == "iiii" {
            let estimate = doc.bounds(id).unwrap();
            assert!(estimate.w - measured.w > size, "{estimate:?} {measured:?}");
        }
    }
}

#[test]
fn glyphs_stay_inside_the_measured_bounds_and_fill_them() {
    let b = flat();
    for (text, size, width) in [
        ("Hxgjpqy|", 30.0, None),
        ("AV To Wa fi", 22.0, None),
        ("one two three four five six seven", 20.0, Some(120.0)),
    ] {
        let mut doc = Document::new(W, H, 2.0);
        let id = add(
            &mut doc,
            Text {
                font_size: size,
                width,
                ..Text::new(p(30.0, 40.0), text)
            },
        );
        let image = render_still(&doc, &b.path).unwrap();
        let measured = bounds_of(&doc, id);
        let drawn = ink(&image);
        assert!(
            measured.inflate(1.0).contains(p(drawn.x, drawn.y))
                && measured
                    .inflate(1.0)
                    .contains(p(drawn.right(), drawn.bottom())),
            "{text:?}: ink {drawn:?} outside {measured:?}"
        );
        // Side bearings and the space above capitals: the ink is a little
        // smaller than the line box, never much.
        if width.is_none() {
            assert!(
                (measured.w - drawn.w).abs() < size * 0.2,
                "{text:?}: ink {drawn:?}, measured {measured:?}"
            );
        }
        assert!(measured.h - drawn.h < size * 0.5, "{drawn:?} {measured:?}");
    }
}

#[test]
fn text_wraps_at_its_width_and_only_then() {
    let text = "The quick brown fox jumps over the lazy dog";
    let m = EngineText;
    let free = m.measure(text, 20.0, false, None);
    assert_eq!(free.lines, 1);
    let boxed = m.measure(text, 20.0, false, Some(160.0));
    assert!(boxed.lines >= 3, "{boxed:?}");
    assert!(boxed.width <= 160.0);
    assert!((boxed.height - f64::from(boxed.lines) * free.height).abs() < 0.01);
    // The font constants the model uses for placing text are the engine's.
    assert!((free.ascent - 20.0 * TEXT_ASCENT).abs() < 0.01, "{free:?}");
    assert!(
        (free.height - 20.0 * TEXT_LINE_HEIGHT).abs() < 0.05,
        "{free:?}"
    );
    // A wide box changes nothing.
    assert_eq!(m.measure(text, 20.0, false, Some(2000.0)).lines, 1);
    // Bold is wider; empty text is one line with no width.
    assert!(m.measure("128", 20.0, true, None).width > m.measure("128", 20.0, false, None).width);
    let empty = m.measure("", 20.0, false, None);
    assert_eq!((empty.width, empty.lines), (0.0, 1));
    assert!((empty.height - free.height).abs() < 0.01);

    // Rendered: nothing is drawn right of the box, and several lines are.
    let b = flat();
    let mut doc = Document::new(W, H, 2.0);
    add(
        &mut doc,
        Text {
            font_size: 20.0,
            width: Some(160.0),
            ..Text::new(p(30.0, 30.0), text)
        },
    );
    let drawn = ink(&render_still(&doc, &b.path).unwrap());
    assert!(drawn.right() <= 191.0 && drawn.x >= 29.0, "{drawn:?}");
    assert!(drawn.h > 60.0, "{drawn:?}");
}

#[test]
fn a_callout_grows_to_hold_its_text() {
    let b = flat();
    let rect = r(40.0, 30.0, 150.0, 40.0);
    let text = "A callout with a good deal more text than its box was drawn for, on purpose";
    let mut doc = Document::new(W, H, 2.0);
    let id = add(
        &mut doc,
        Callout {
            font_size: 16.0,
            fill: Color::BLACK,
            color: Color::WHITE,
            ..Callout::new(rect, p(60.0, 35.0), text)
        },
    );
    let Shape::Callout(c) = &doc.object(id).unwrap().shape else {
        unreachable!()
    };
    let placed = c.layout(&EngineText);
    assert_eq!((placed.bubble.x, placed.bubble.y), (rect.x, rect.y));
    assert_eq!(placed.bubble.w, rect.w, "wrapping keeps the width");
    assert!(placed.bubble.h > 100.0, "{placed:?}");
    assert_eq!(bounds_of(&doc, id), placed.bubble);
    assert_eq!(doc.object(id).unwrap().shape, Shape::Callout(c.clone()));

    let image = render_still(&doc, &b.path).unwrap();
    // The bubble as drawn is the bubble as measured.
    let drawn = solid(&image);
    assert!(
        edge_gap(drawn, placed.bubble) <= 1.0,
        "{drawn:?} {placed:?}"
    );
    // No glyph outside it: below the bubble the background is untouched,
    // where before this the text ran on.
    let below = placed.bubble.bottom().ceil() as u32 + 1;
    for y in below..H {
        for x in 0..W {
            assert_eq!(image.pixel(x, y).unwrap(), GREY, "({x},{y})");
        }
    }
    // The glyphs (white on the black bubble) keep the padding on every side.
    let glyphs = extent(&image, |px| px[0] > 200).unwrap();
    let pad = 16.0 * CALLOUT_PADDING;
    assert!(glyphs.x >= rect.x + pad - 1.0 && glyphs.right() <= rect.right() - pad + 1.0);
    assert!(glyphs.y >= rect.y + pad - 1.0);
    assert!(
        glyphs.bottom() <= placed.bubble.bottom() - pad + 1.0,
        "{glyphs:?} {placed:?}"
    );

    // A click in the grown part selects it; the estimate-free hit test
    // agrees with the bounds.
    let low = p(100.0, placed.bubble.bottom() - 5.0);
    assert!(low.y > rect.bottom() + 20.0);
    assert_eq!(hit_test(&doc, low, 0.0), vec![id]);
    assert!(hit_test(&doc, p(100.0, placed.bubble.bottom() + 5.0), 0.0).is_empty());

    // Text that fits leaves the box alone.
    let mut small = Document::new(W, H, 2.0);
    let id = add(
        &mut small,
        Callout {
            font_size: 16.0,
            ..Callout::new(r(40.0, 30.0, 200.0, 80.0), p(60.0, 35.0), "Fits")
        },
    );
    assert_eq!(bounds_of(&small, id), r(40.0, 30.0, 200.0, 80.0));
    // One long word cannot wrap: the bubble widens instead.
    let mut wide = Document::new(W, H, 2.0);
    let id = add(
        &mut wide,
        Callout {
            font_size: 16.0,
            ..Callout::new(
                r(40.0, 30.0, 60.0, 30.0),
                p(50.0, 35.0),
                "Pneumonoultramicroscopic",
            )
        },
    );
    let grown = bounds_of(&wide, id);
    assert!(grown.w > 150.0, "{grown:?}");
    let glyphs = ink(&render_still(&wide, &b.path).unwrap());
    assert!(edge_gap(glyphs, grown) <= 1.0, "{glyphs:?} {grown:?}");
}

#[test]
fn hit_tests_use_the_measured_text() {
    let mut doc = Document::new(W, H, 2.0);
    let narrow = add(
        &mut doc,
        Text {
            font_size: 40.0,
            ..Text::new(p(20.0, 20.0), "illicit")
        },
    );
    let wide = add(
        &mut doc,
        Text {
            font_size: 40.0,
            ..Text::new(p(20.0, 120.0), "WWWWMMM")
        },
    );
    let (nb, wb) = (bounds_of(&doc, narrow), bounds_of(&doc, wide));
    // Seven characters each; the estimate gives both the same width.
    assert_eq!(doc.bounds(narrow).unwrap().w, doc.bounds(wide).unwrap().w);
    assert!(wb.w > 2.0 * nb.w, "{nb:?} {wb:?}");
    // Right of the narrow word: the estimate hits, the measurement does not.
    let beside = p(nb.right() + 15.0, 40.0);
    assert_eq!(doc.objects_at(beside, 0.0), vec![narrow]);
    assert!(hit_test(&doc, beside, 0.0).is_empty());
    // Near the end of the wide word: the estimate misses it.
    let end = p(wb.right() - 5.0, 140.0);
    assert!(doc.objects_at(end, 0.0).is_empty());
    assert_eq!(hit_test(&doc, end, 0.0), vec![wide]);
    // Tolerance and order: topmost first.
    let over = add(
        &mut doc,
        Rectangle {
            fill: Some(Color::BLUE),
            ..Rectangle::new(r(0.0, 100.0, 400.0, 100.0))
        },
    );
    assert_eq!(hit_test(&doc, end, 0.0), vec![over, wide]);
    assert_eq!(hit_test(&doc, p(nb.right() + 3.0, 40.0), 4.0), vec![narrow]);
    // One entry per object, in paint order, also for objects with no text.
    let empty = add(&mut doc, Text::new(p(300.0, 250.0), ""));
    let all = measured_bounds(&doc);
    assert_eq!(
        all.iter().map(|b| b.0).collect::<Vec<_>>(),
        vec![narrow, wide, over, empty]
    );
    let caret = all[3].1;
    assert_eq!((caret.x, caret.y, caret.w), (300.0, 250.0, 0.0));
    assert!((caret.h - 32.0 * TEXT_LINE_HEIGHT).abs() < 0.1);
}

#[test]
fn every_kind_is_drawn_inside_its_measured_bounds() {
    let b = flat();
    let mut doc = Document::new(W, H, 2.0);
    for o in sample_document(W, H, 2.0).objects {
        // Image effects change nothing on a flat image and are not "drawn".
        if matches!(
            o.shape,
            Shape::Blur(_) | Shape::Pixelate(_) | Shape::Spotlight(_)
        ) {
            continue;
        }
        add(&mut doc, o.shape);
    }
    for (id, bounds) in measured_bounds(&doc) {
        let mut one = Document::new(W, H, 2.0);
        add(&mut one, doc.object(id).unwrap().shape.clone());
        let drawn = ink(&render_still(&one, &b.path).unwrap());
        let kind = doc.object(id).unwrap().shape.kind();
        let outer = bounds.inflate(1.0);
        assert!(
            outer.contains(p(drawn.x, drawn.y)) && outer.contains(p(drawn.right(), drawn.bottom())),
            "{kind}: ink {drawn:?} outside {bounds:?}"
        );
    }
}

#[test]
fn a_three_digit_step_number_fits_its_disc() {
    let b = flat();
    let mut doc = Document::new(W, H, 2.0);
    // 127 badges off the image, then the one looked at.
    for _ in 0..127 {
        add(&mut doc, Step::new(p(-500.0, -500.0)));
    }
    let centre = p(200.0, 150.0);
    let id = add(
        &mut doc,
        Step {
            radius: 40.0,
            fill: Color::BLACK,
            color: Color::WHITE,
            ..Step::new(centre)
        },
    );
    assert_eq!(doc.step_number(id), Some(128));
    let image = render_still(&doc, &b.path).unwrap();
    // The digits: white pixels inside the ring (the ring is white too).
    let inside = |q: Point| q.distance(centre) < 40.0 * 0.9;
    let glyphs = {
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, 0.0f64, 0.0f64);
        for y in 0..H {
            for x in 0..W {
                let q = p(f64::from(x) + 0.5, f64::from(y) + 0.5);
                if inside(q) && image.pixel(x, y).unwrap()[0] > 200 {
                    (x0, y0) = (x0.min(q.x - 0.5), y0.min(q.y - 0.5));
                    (x1, y1) = (x1.max(q.x + 0.5), y1.max(q.y + 0.5));
                }
            }
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    };
    // Every corner of the number is inside the disc with air to the ring,
    // the number is centred, and it is as large as that allows: at least
    // 60 % of the diameter wide.
    for corner in [
        p(glyphs.x, glyphs.y),
        p(glyphs.right(), glyphs.y),
        p(glyphs.x, glyphs.bottom()),
        p(glyphs.right(), glyphs.bottom()),
    ] {
        assert!(corner.distance(centre) <= 40.0 * 0.84, "{glyphs:?}");
    }
    assert!((glyphs.center().x - centre.x).abs() <= 1.5, "{glyphs:?}");
    assert!((glyphs.center().y - centre.y).abs() <= 1.5, "{glyphs:?}");
    assert!(glyphs.w >= 40.0 * 1.2, "{glyphs:?}");
}
