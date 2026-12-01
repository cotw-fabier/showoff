//! Export: colour exactness, crop, errors, and one golden image per object
//! kind.
//!
//! Goldens live in `tests/golden/`. To regenerate them after an intended
//! change, run with `SHOWOFF_UPDATE_GOLDENS=1` and look at every image.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../examples/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};

use common::*;
use showoff_annot::*;
use showoff_craft::{CraftError, Image, render_still};

const W: u32 = 320;
const H: u32 = 200;

struct Base {
    _dir: tempfile::TempDir,
    path: PathBuf,
    rgba: Vec<u8>,
}

fn base(w: u32, h: u32) -> Base {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("base.png");
    let rgba = fake_screenshot(w, h);
    write_png(&path, w, h, &rgba);
    Base {
        _dir: dir,
        path,
        rgba,
    }
}

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

/// How two images of the same size differ: pixels with any channel more
/// than `threshold` apart, and the largest channel difference.
fn compare(a: &[u8], b: &[u8], threshold: u8) -> (usize, u8) {
    assert_eq!(a.len(), b.len());
    let over = a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| {
            x.iter()
                .zip(y.iter())
                .any(|(p, q)| p.abs_diff(*q) > threshold)
        })
        .count();
    let max = a
        .iter()
        .zip(b)
        .map(|(p, q)| p.abs_diff(*q))
        .max()
        .unwrap_or(0);
    (over, max)
}

/// Compare `image` with `tests/golden/<name>.png`, tolerantly: at most
/// 0.2 % of the pixels may be more than 8/255 off (anti-aliased edges move
/// a little between CPUs), none more than 64/255.
fn check_golden(name: &str, image: &Image) {
    let path = golden_dir().join(format!("{name}.png"));
    if std::env::var_os("SHOWOFF_UPDATE_GOLDENS").is_some() {
        write_png(&path, image.width_px, image.height_px, &image.rgba);
        return;
    }
    assert!(
        path.exists(),
        "no golden {}; run with SHOWOFF_UPDATE_GOLDENS=1",
        path.display()
    );
    let (w, h, want) = read_png(&path);
    assert_eq!((w, h), (image.width_px, image.height_px), "{name}: size");
    let (over, max) = compare(&image.rgba, &want, 8);
    let allowed = (w * h) as usize / 500;
    if over > allowed || max > 64 {
        let actual = std::env::temp_dir().join(format!("showoff-golden-{name}-actual.png"));
        write_png(&actual, image.width_px, image.height_px, &image.rgba);
        panic!(
            "{name}: {over} pixels differ by more than 8 (allowed {allowed}), largest difference {max}; actual image at {}",
            actual.display()
        );
    }
}

fn golden(name: &str, build: impl FnOnce(&mut Document)) {
    let b = base(W, H);
    let mut doc = Document::new(W, H, 2.0);
    build(&mut doc);
    assert!(!doc.objects.is_empty());
    let image = render_still(&doc, &b.path).expect("render");
    assert_ne!(image.rgba, b.rgba, "{name}: nothing was drawn");
    check_golden(name, &image);
}

fn p(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

#[test]
fn an_empty_document_exports_the_source_pixels_exactly() {
    let b = base(W, H);
    let image = render_still(&Document::new(W, H, 2.0), &b.path).unwrap();
    assert_eq!((image.width_px, image.height_px), (W, H));
    assert_eq!(compare(&image.rgba, &b.rgba, 0), (0, 0));
}

#[test]
fn pixels_nothing_is_drawn_on_are_untouched() {
    let b = base(W, H);
    let doc = sample_document(W, H, 2.0);
    let image = render_still(&doc, &b.path).unwrap();
    // The sample has a spotlight, which dims everything outside it; leave
    // it out to check the rest.
    let mut plain = doc.clone();
    let spots: Vec<ObjectId> = plain
        .objects
        .iter()
        .filter(|o| o.shape.kind() == "spotlight")
        .map(|o| o.id)
        .collect();
    for id in spots {
        plain.apply(&Command::Remove { id }).unwrap();
    }
    let image_plain = render_still(&plain, &b.path).unwrap();
    assert_ne!(image.rgba, image_plain.rgba);
    let covered: Vec<Rect> = plain
        .objects
        .iter()
        .map(|o| o.shape.bounds().inflate(3.0))
        .collect();
    let (mut checked, mut wrong) = (0, 0);
    for y in 0..H {
        for x in 0..W {
            let at = p(f64::from(x) + 0.5, f64::from(y) + 0.5);
            if covered.iter().any(|c| c.contains(at)) {
                continue;
            }
            checked += 1;
            let i = ((y * W + x) * 4) as usize;
            if image_plain.rgba[i..i + 4] != b.rgba[i..i + 4] {
                wrong += 1;
            }
        }
    }
    assert!(
        checked > 5_000,
        "only {checked} pixels were outside every object"
    );
    assert_eq!(wrong, 0, "{wrong} of {checked} untouched pixels changed");
}

#[test]
fn a_lit_spotlight_area_keeps_the_source_pixels_exactly() {
    let b = base(W, H);
    let mut doc = Document::new(W, H, 2.0);
    add(
        &mut doc,
        Spotlight {
            dim: 0.7,
            ..Spotlight::new(r(40.0, 30.0, 150.0, 90.0))
        },
    );
    let image = render_still(&doc, &b.path).unwrap();
    for (x, y) in [(60u32, 50u32), (100, 100), (180, 110), (45, 35)] {
        let i = ((y * W + x) * 4) as usize;
        assert_eq!(
            image.rgba[i..i + 4],
            b.rgba[i..i + 4],
            "lit pixel ({x},{y})"
        );
    }
    // Outside it is darker: a white pixel becomes grey 77 (30 % of 255).
    let lit = r(40.0, 30.0, 150.0, 90.0).inflate(2.0);
    let white = (0..W * H)
        .find(|i| {
            !lit.contains(p(f64::from(i % W), f64::from(i / W)))
                && b.rgba[(*i * 4) as usize..(*i * 4 + 3) as usize] == [255, 255, 255]
        })
        .expect("a white pixel");
    for c in &image.rgba[(white * 4) as usize..(white * 4 + 3) as usize] {
        assert!(c.abs_diff(77) <= 1, "dimmed white is {c}, expected 77");
    }
}

#[test]
fn a_spotlight_can_dim_to_black_and_still_restores_the_lit_area() {
    let b = base(W, H);
    let lit = r(40.0, 30.0, 150.0, 90.0);
    // Above 0.9 the grey snaps to one the GPU restores well too: see
    // `DARK_SPOTLIGHT_GREYS` in `src/project.rs`.
    for (dim, white) in [
        (0.9, 26u8),
        (0.93, 18),
        (0.95, 12),
        (0.97, 8),
        (0.99, 4),
        (1.0, 4),
    ] {
        let mut doc = Document::new(W, H, 2.0);
        add(
            &mut doc,
            Spotlight {
                dim,
                ..Spotlight::new(lit)
            },
        );
        let image = render_still(&doc, &b.path).unwrap();
        let (mut inside, mut brightest) = (0, 0u8);
        for y in 0..H {
            for x in 0..W {
                let at = p(f64::from(x) + 0.5, f64::from(y) + 0.5);
                let i = ((y * W + x) * 4) as usize;
                if lit.inflate(-1.0).contains(at) {
                    inside += 1;
                    assert_eq!(
                        image.rgba[i..i + 4],
                        b.rgba[i..i + 4],
                        "dim {dim}: lit pixel ({x},{y})"
                    );
                } else if !lit.inflate(1.0).contains(at) {
                    brightest = brightest.max(image.rgba[i]).max(image.rgba[i + 1]);
                    assert_eq!(image.rgba[i + 3], 255);
                }
            }
        }
        assert!(inside > 10_000);
        // The image has pure white in it; that is the brightest dimmed pixel.
        assert!(
            brightest.abs_diff(white) <= 1,
            "dim {dim}: white became {brightest}, expected {white}"
        );
    }
}

#[test]
fn transparency_in_the_source_survives() {
    // A window capture has transparent corners and a soft shadow.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("alpha.png");
    let mut rgba = fake_screenshot(W, H);
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            if x < 20 {
                rgba[i..i + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else if x < 60 {
                rgba[i + 3] = ((x - 20) * 6) as u8;
            }
        }
    }
    write_png(&path, W, H, &rgba);
    let image = render_still(&Document::new(W, H, 2.0), &path).unwrap();
    // Alpha is exact everywhere; colour is exact where opaque or fully
    // transparent. Half-transparent pixels go through premultiplied linear
    // light in the engine and come back within a few steps: the lower the
    // alpha, the less precision the colour has.
    let (mut worst, mut worst_solid) = (0u8, 0u8);
    for (got, want) in image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks::<4>().0)
    {
        assert_eq!(got[3], want[3], "alpha");
        let d = got[..3]
            .iter()
            .zip(&want[..3])
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        match want[3] {
            255 => worst_solid = worst_solid.max(d),
            0 => {}
            a if a >= 32 => worst = worst.max(d),
            _ => {}
        }
    }
    assert_eq!(worst_solid, 0);
    assert!(worst <= 4, "colour under partial alpha is off by {worst}");
}

#[test]
fn the_crop_is_the_output_frame() {
    let b = base(W, H);
    let mut doc = Document::new(W, H, 2.0);
    doc.apply(&Command::SetCrop {
        crop: Some(r(33.0, 21.0, 200.0, 120.0)),
    })
    .unwrap();
    let image = render_still(&doc, &b.path).unwrap();
    assert_eq!((image.width_px, image.height_px), (200, 120));
    for y in 0..120u32 {
        let got = &image.rgba[(y * 200 * 4) as usize..((y + 1) * 200 * 4) as usize];
        let from = (((y + 21) * W + 33) * 4) as usize;
        assert_eq!(got, &b.rgba[from..from + 800], "row {y}");
    }
    // An object keeps its place in the image when the crop moves the frame.
    let id = add(
        &mut doc,
        Rectangle {
            fill: Some(Color::BLUE),
            stroke: Stroke {
                width: 0.0,
                ..Stroke::default()
            },
            ..Rectangle::new(r(100.0, 80.0, 40.0, 30.0))
        },
    );
    let image = render_still(&doc, &b.path).unwrap();
    assert_eq!(
        image.pixel(100 - 33 + 20, 80 - 21 + 15),
        Some([0x0a, 0x84, 0xff, 255])
    );
    assert_eq!(doc.bounds(id), Some(r(100.0, 80.0, 40.0, 30.0)));
}

#[test]
fn errors_name_the_problem() {
    let b = base(W, H);
    let wrong_size = Document::new(W + 1, H, 2.0);
    assert!(matches!(
        render_still(&wrong_size, &b.path),
        Err(CraftError::SizeMismatch {
            doc_w: 321,
            image_w: 320,
            ..
        })
    ));
    let missing = Path::new("/nonexistent/showoff/base.png");
    assert!(matches!(
        render_still(&Document::new(W, H, 2.0), missing),
        Err(CraftError::BaseImage(_))
    ));
}

#[test]
fn text_is_kept_as_typed() {
    // The engine's text command turns "straight" quotes into curly ones;
    // the adapter must not let it. Curly quotes render differently, so the
    // two documents must give the same picture only if nothing was changed.
    let b = base(W, H);
    let render = |text: &str| {
        let mut doc = Document::new(W, H, 2.0);
        add(
            &mut doc,
            Text {
                font_size: 28.0,
                color: Color::BLACK,
                ..Text::new(p(20.0, 60.0), text)
            },
        );
        render_still(&doc, &b.path).unwrap().rgba
    };
    assert_ne!(render("\"quoted\""), render("\u{201c}quoted\u{201d}"));
}

#[test]
fn golden_arrow() {
    golden("arrow", |d| {
        add(d, Arrow::new(p(30.0, 40.0), p(150.0, 90.0)));
        add(
            d,
            Arrow {
                head: ArrowHead::Open,
                stroke: Stroke {
                    color: Color::BLUE,
                    width: 4.0,
                },
                ..Arrow::new(p(290.0, 30.0), p(180.0, 70.0))
            },
        );
        add(
            d,
            Arrow {
                head: ArrowHead::None,
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 3.0,
                },
                ..Arrow::new(p(30.0, 150.0), p(140.0, 170.0))
            },
        );
        add(
            d,
            Arrow {
                opacity: 0.5,
                stroke: Stroke {
                    width: 10.0,
                    ..Stroke::default()
                },
                ..Arrow::new(p(180.0, 170.0), p(290.0, 110.0))
            },
        );
        add(d, Arrow::new(p(160.0, 130.0), p(165.0, 131.0))); // shorter than its head
    });
}

#[test]
fn golden_line() {
    golden("line", |d| {
        add(d, Line::new(p(30.0, 40.0), p(290.0, 60.0)));
        add(
            d,
            Line {
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 1.0,
                },
                ..Line::new(p(30.0, 80.0), p(290.0, 80.0))
            },
        );
        add(
            d,
            Line {
                stroke: Stroke {
                    color: Color::BLUE,
                    width: 14.0,
                },
                opacity: 0.6,
                ..Line::new(p(60.0, 170.0), p(260.0, 110.0))
            },
        );
    });
}

#[test]
fn golden_rectangle() {
    golden("rectangle", |d| {
        add(d, Rectangle::new(r(30.0, 30.0, 110.0, 60.0)));
        add(
            d,
            Rectangle {
                corner_radius: 14.0,
                stroke: Stroke {
                    color: Color::BLUE,
                    width: 3.0,
                },
                ..Rectangle::new(r(170.0, 30.0, 120.0, 60.0))
            },
        );
        add(
            d,
            Rectangle {
                fill: Some(Color::rgba(0x34, 0xc7, 0x59, 120)),
                stroke: Stroke {
                    color: Color::rgb(0x34, 0xc7, 0x59),
                    width: 4.0,
                },
                ..Rectangle::new(r(30.0, 115.0, 110.0, 60.0))
            },
        );
        add(
            d,
            Rectangle {
                fill: Some(Color::BLACK),
                corner_radius: 30.0,
                stroke: Stroke {
                    width: 0.0,
                    ..Stroke::default()
                },
                opacity: 0.5,
                ..Rectangle::new(r(170.0, 115.0, 120.0, 60.0))
            },
        );
    });
}

#[test]
fn golden_ellipse() {
    golden("ellipse", |d| {
        add(d, Ellipse::new(r(30.0, 30.0, 110.0, 60.0)));
        add(
            d,
            Ellipse {
                fill: Some(Color::BLUE.with_alpha(100)),
                stroke: Stroke {
                    color: Color::BLUE,
                    width: 2.0,
                },
                ..Ellipse::new(r(170.0, 30.0, 120.0, 120.0))
            },
        );
        add(
            d,
            Ellipse {
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 10.0,
                },
                opacity: 0.5,
                ..Ellipse::new(r(40.0, 110.0, 100.0, 70.0))
            },
        );
    });
}

#[test]
fn golden_freehand() {
    golden("freehand", |d| {
        let wave: Vec<Point> = (0..=80)
            .map(|i| {
                p(
                    30.0 + f64::from(i) * 3.2,
                    50.0 + 20.0 * (f64::from(i) * 0.3).sin(),
                )
            })
            .collect();
        add(d, Freehand::new(wave));
        // sharp turns, a reversal and a crossing
        add(
            d,
            Freehand {
                stroke: Stroke {
                    color: Color::BLUE,
                    width: 8.0,
                },
                opacity: 0.7,
                ..Freehand::new(vec![
                    p(40.0, 110.0),
                    p(120.0, 170.0),
                    p(120.0, 110.0),
                    p(40.0, 170.0),
                    p(60.0, 130.0),
                    p(40.0, 110.0),
                ])
            },
        );
        add(
            d,
            Freehand {
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 3.0,
                },
                ..Freehand::new(vec![
                    p(170.0, 120.0),
                    p(280.0, 120.0),
                    p(170.0, 124.0),
                    p(280.0, 170.0),
                ])
            },
        );
        add(
            d,
            Freehand {
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 12.0,
                },
                ..Freehand::new(vec![p(230.0, 150.0)])
            },
        ); // a dot
    });
}

#[test]
fn golden_text() {
    golden("text", |d| {
        add(
            d,
            Text {
                font_size: 22.0,
                ..Text::new(p(20.0, 20.0), "Plain \"text\" gjpqy")
            },
        );
        add(
            d,
            Text {
                font_size: 16.0,
                color: Color::WHITE,
                background: Some(Color::rgba(28, 28, 30, 230)),
                ..Text::new(p(26.0, 70.0), "On a plate\nsecond line")
            },
        );
        add(
            d,
            Text {
                font_size: 11.0,
                color: Color::BLACK,
                ..Text::new(p(150.0, 112.0), "Small 11 px: Il1 O0 rn m")
            },
        );
        add(
            d,
            Text {
                font_size: 40.0,
                color: Color::BLUE,
                opacity: 0.6,
                ..Text::new(p(20.0, 130.0), "Big 60 %")
            },
        );
    });
}

#[test]
fn golden_callout() {
    golden("callout", |d| {
        add(
            d,
            Callout {
                font_size: 13.0,
                ..Callout::new(
                    r(20.0, 20.0, 130.0, 50.0),
                    p(60.0, 100.0),
                    "Tail below; this text wraps",
                )
            },
        );
        add(
            d,
            Callout {
                font_size: 13.0,
                fill: Color::WHITE,
                color: Color::BLACK,
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 2.0,
                },
                ..Callout::new(r(180.0, 20.0, 120.0, 40.0), p(160.0, 90.0), "Outlined")
            },
        );
        add(
            d,
            Callout {
                font_size: 13.0,
                fill: Color::BLUE,
                corner_radius: 0.0,
                ..Callout::new(
                    r(60.0, 130.0, 110.0, 40.0),
                    p(230.0, 110.0),
                    "Tail to the right",
                )
            },
        );
        add(
            d,
            Callout {
                font_size: 13.0,
                fill: Color::BLACK,
                opacity: 0.7,
                ..Callout::new(r(200.0, 140.0, 100.0, 40.0), p(250.0, 160.0), "No tail")
            },
        );
    });
}

#[test]
fn golden_step() {
    golden("step", |d| {
        for i in 0..12 {
            let radius = if i < 9 { 14.0 } else { 20.0 };
            let fill = [Color::RED, Color::BLUE, Color::BLACK][i % 3];
            add(
                d,
                Step {
                    radius,
                    fill,
                    ..Step::new(p(
                        30.0 + f64::from(i as u32 % 6) * 50.0,
                        55.0 + f64::from(i as u32 / 6) * 80.0,
                    ))
                },
            );
        }
    });
}

#[test]
fn golden_arrow_double() {
    golden("arrow_double", |d| {
        add(
            d,
            Arrow {
                tail: ArrowHead::Triangle,
                ..Arrow::new(p(30.0, 40.0), p(150.0, 90.0))
            },
        );
        add(
            d,
            Arrow {
                head: ArrowHead::Open,
                tail: ArrowHead::Open,
                stroke: Stroke {
                    color: Color::BLUE,
                    width: 4.0,
                },
                ..Arrow::new(p(290.0, 30.0), p(180.0, 70.0))
            },
        );
        // A head of each style, and a tail alone.
        add(
            d,
            Arrow {
                head: ArrowHead::Open,
                tail: ArrowHead::Triangle,
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 3.0,
                },
                ..Arrow::new(p(30.0, 150.0), p(140.0, 170.0))
            },
        );
        add(
            d,
            Arrow {
                head: ArrowHead::None,
                tail: ArrowHead::Triangle,
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 3.0,
                },
                ..Arrow::new(p(30.0, 110.0), p(120.0, 120.0))
            },
        );
        // Translucent: the open barbs must not darken the shaft under them.
        add(
            d,
            Arrow {
                opacity: 0.5,
                head: ArrowHead::Open,
                tail: ArrowHead::Triangle,
                stroke: Stroke {
                    width: 10.0,
                    ..Stroke::default()
                },
                ..Arrow::new(p(180.0, 170.0), p(290.0, 110.0))
            },
        );
        // Shorter than its two heads.
        add(
            d,
            Arrow {
                tail: ArrowHead::Triangle,
                ..Arrow::new(p(160.0, 130.0), p(172.0, 133.0))
            },
        );
    });
}

#[test]
fn golden_text_wrapped() {
    golden("text_wrapped", |d| {
        add(
            d,
            Text {
                font_size: 15.0,
                width: Some(130.0),
                ..Text::new(
                    p(16.0, 14.0),
                    "Wrapped at 130 px: the quick brown fox jumps over the lazy dog",
                )
            },
        );
        add(
            d,
            Text {
                font_size: 14.0,
                width: Some(120.0),
                color: Color::WHITE,
                background: Some(Color::rgba(28, 28, 30, 230)),
                ..Text::new(
                    p(176.0, 20.0),
                    "On a plate, wrapped.\nA new line, then more words",
                )
            },
        );
        add(
            d,
            Text {
                font_size: 13.0,
                width: Some(60.0),
                color: Color::BLACK,
                ..Text::new(p(176.0, 130.0), "Incomprehensibilities stay whole")
            },
        );
    });
}

#[test]
fn golden_callout_grown() {
    golden("callout_grown", |d| {
        add(
            d,
            Callout {
                font_size: 13.0,
                ..Callout::new(
                    r(16.0, 14.0, 130.0, 30.0),
                    p(60.0, 180.0),
                    "The box was drawn one line tall; the bubble grows so that all of this text is inside it",
                )
            },
        );
        add(
            d,
            Callout {
                font_size: 13.0,
                fill: Color::WHITE,
                color: Color::BLACK,
                stroke: Stroke {
                    color: Color::BLACK,
                    width: 2.0,
                },
                ..Callout::new(
                    r(170.0, 20.0, 60.0, 24.0),
                    p(300.0, 120.0),
                    "Unbreakableword widens it",
                )
            },
        );
        add(
            d,
            Callout {
                font_size: 12.0,
                fill: Color::BLUE,
                ..Callout::new(
                    r(170.0, 120.0, 110.0, 60.0),
                    p(150.0, 100.0),
                    "Fits: box kept",
                )
            },
        );
    });
}

#[test]
fn golden_step_hundreds() {
    golden("step_hundreds", |d| {
        for _ in 0..97 {
            add(d, Step::new(p(-400.0, -400.0)));
        }
        // 98 to 109: two digits, then three, at three sizes.
        for i in 0..12u32 {
            let radius = [14.0, 22.0, 34.0][(i / 4) as usize];
            add(
                d,
                Step {
                    radius,
                    fill: [Color::RED, Color::BLUE, Color::BLACK][(i % 3) as usize],
                    ..Step::new(p(
                        40.0 + f64::from(i % 4) * 80.0,
                        30.0 + f64::from(i / 4) * 62.0 + radius * 0.3,
                    ))
                },
            );
        }
    });
}

#[test]
fn golden_highlight() {
    golden("highlight", |d| {
        add(d, Highlight::new(r(40.0, 66.0, 150.0, 20.0)));
        add(
            d,
            Highlight {
                color: Color::rgb(0x7d, 0xf9, 0x8c),
                opacity: 0.6,
                ..Highlight::new(r(120.0, 86.0, 160.0, 24.0))
            },
        );
        add(
            d,
            Highlight {
                color: Color::rgb(0xff, 0x9f, 0xd6),
                ..Highlight::new(r(40.0, 150.0, 240.0, 30.0))
            },
        );
    });
}

#[test]
fn golden_spotlight() {
    golden("spotlight", |d| {
        add(
            d,
            Spotlight {
                corner_radius: 10.0,
                ..Spotlight::new(r(40.0, 40.0, 140.0, 70.0))
            },
        );
        add(
            d,
            Spotlight {
                shape: RegionShape::Ellipse,
                ..Spotlight::new(r(150.0, 80.0, 120.0, 90.0))
            },
        );
        // drawn objects are not dimmed
        add(d, Arrow::new(p(290.0, 30.0), p(200.0, 70.0)));
    });
}

#[test]
fn golden_blur() {
    golden("blur", |d| {
        add(d, Blur::new(r(40.0, 60.0, 120.0, 50.0)));
        add(
            d,
            Blur {
                radius: 3.0,
                ..Blur::new(r(180.0, 60.0, 100.0, 50.0))
            },
        );
        add(
            d,
            Blur {
                radius: 20.0,
                ..Blur::new(r(-20.0, 150.0, 200.0, 80.0))
            },
        ); // runs off the image
    });
}

#[test]
fn golden_blur_soft() {
    golden("blur_soft", |d| {
        add(
            d,
            Blur {
                feather: 16.0,
                ..Blur::new(r(30.0, 50.0, 130.0, 70.0))
            },
        );
        add(
            d,
            Blur {
                radius: 4.0,
                feather: 6.0,
                ..Blur::new(r(180.0, 60.0, 100.0, 50.0))
            },
        );
        add(
            d,
            Blur {
                radius: 20.0,
                feather: 30.0,
                ..Blur::new(r(-20.0, 140.0, 240.0, 90.0))
            },
        ); // runs off the image: the edge of the image is a soft edge too
    });
}

#[test]
fn golden_pixelate() {
    golden("pixelate", |d| {
        add(d, Pixelate::new(r(40.0, 60.0, 120.0, 50.0)));
        add(
            d,
            Pixelate {
                cell_size: 5.0,
                ..Pixelate::new(r(180.0, 60.0, 100.0, 50.0))
            },
        );
        add(d, Pixelate::new(r(150.0, 150.0, 200.0, 80.0))); // runs off the image
    });
}

#[test]
fn golden_laser() {
    // A still shows a laser as at its last sample: the dot there, the whole
    // trail behind it, tapering and fading.
    golden("laser", |d| {
        let curve: Vec<LaserPoint> = (0..=24)
            .map(|i| {
                let u = f64::from(i) / 24.0;
                LaserPoint::new(
                    30.0 + 200.0 * u,
                    150.0 - 100.0 * (u * std::f64::consts::PI).sin(),
                    i64::from(i) * 16_667,
                )
            })
            .collect();
        add(d, Laser::new(curve));
        add(
            d,
            Laser {
                color: Color::rgb(0x0a, 0x84, 0xff),
                width: 20.0,
                trail_ms: 250,
                ..Laser::new(vec![
                    LaserPoint::new(250.0, 40.0, 0),
                    LaserPoint::new(290.0, 100.0, 100_000),
                    LaserPoint::new(250.0, 170.0, 200_000),
                ])
            },
        );
    });
}

#[test]
fn golden_everything() {
    let b = base(640, 400);
    let image = render_still(&sample_document(640, 400, 2.0), &b.path).unwrap();
    check_golden("everything", &image);
}
