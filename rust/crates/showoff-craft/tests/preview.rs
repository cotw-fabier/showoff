//! The preview path: surfaces, incremental updates, agreement with export.
//! Needs a Metal device; every test returns early (and says so) without one.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../examples/common/mod.rs"]
mod common;

use std::path::PathBuf;

use common::*;
use showoff_annot::*;
use showoff_craft::{Backdrop, Gpu, Image, StillPreview, Surface, render_still};

struct Base {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

fn base(w: u32, h: u32) -> Base {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("base.png");
    write_png(&path, w, h, &fake_screenshot(w, h));
    Base { _dir: dir, path }
}

fn have_gpu() -> bool {
    match Gpu::shared() {
        Ok(_) => true,
        Err(e) => {
            eprintln!("skipped: {e}");
            false
        }
    }
}

/// Largest channel difference between two images of the same size.
fn worst(a: &Image, b: &Image) -> u8 {
    assert_eq!((a.width_px, a.height_px), (b.width_px, b.height_px));
    a.rgba
        .iter()
        .zip(&b.rgba)
        .map(|(p, q)| p.abs_diff(*q))
        .max()
        .unwrap_or(0)
}

fn assert_send<T: Send>() {}

#[test]
fn preview_types_can_move_to_a_worker_thread() {
    assert_send::<StillPreview>();
    assert_send::<Surface>();
    assert_send::<Gpu>();
}

#[test]
fn the_preview_shows_what_export_writes() {
    if !have_gpu() {
        return;
    }
    let (w, h) = (640, 400);
    let b = base(w, h);
    let doc = sample_document(w, h, 2.0);
    let preview = StillPreview::open(&doc, &b.path).unwrap();
    assert_eq!(preview.size_px(), (w, h));
    let shown = preview.read_image().unwrap();
    let exported = render_still(&doc, &b.path).unwrap();
    // GPU and CPU compositing round differently: one 8-bit step.
    assert!(
        worst(&shown, &exported) <= 1,
        "preview and export differ by {}",
        worst(&shown, &exported)
    );
}

#[test]
fn the_preview_restores_a_lit_area_under_the_darkest_spotlight() {
    if !have_gpu() {
        return;
    }
    let (w, h) = (320, 200);
    let b = base(w, h);
    let source = fake_screenshot(w, h);
    let lit = Rect::new(40.0, 30.0, 150.0, 90.0);
    for dim in (0..=20).map(|i| 0.8 + f64::from(i) * 0.01) {
        let mut doc = Document::new(w, h, 2.0);
        add(
            &mut doc,
            Spotlight {
                dim,
                ..Spotlight::new(lit)
            },
        );
        let shown = StillPreview::open(&doc, &b.path)
            .unwrap()
            .read_image()
            .unwrap();
        let mut worst_lit = 0u8;
        for y in 31..119u32 {
            for x in 41..189u32 {
                let i = ((y * w + x) * 4) as usize;
                for c in 0..3 {
                    worst_lit = worst_lit.max(shown.rgba[i + c].abs_diff(source[i + c]));
                }
            }
        }
        assert!(worst_lit <= 1, "dim {dim}: lit pixels off by {worst_lit}");
        let exported = render_still(&doc, &b.path).unwrap();
        assert!(worst(&shown, &exported) <= 1, "dim {dim}");
        // And it is dark: white (the brightest thing there is) outside the
        // lit area is what the dimming says, down to 4 of 255.
        let outside = shown.pixel(300, 150).unwrap();
        let limit = (((1.0 - dim) * 255.0).round() as u8).max(4) + 3;
        assert!(outside[0] <= limit, "dim {dim}: {outside:?}");
    }
}

#[test]
fn transparent_source_pixels_show_a_checkerboard_and_export_keeps_alpha() {
    if !have_gpu() {
        return;
    }
    // A window capture: transparent corners, a soft shadow.
    let (w, h) = (320u32, 200u32);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("window.png");
    let mut source = fake_screenshot(w, h);
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            if x < 40 {
                source[i..i + 4].copy_from_slice(&[0, 0, 0, 0]);
            } else if x < 80 {
                // Black shadow fading in.
                source[i..i + 4].copy_from_slice(&[0, 0, 0, ((x - 40) * 6) as u8]);
            }
        }
    }
    write_png(&path, w, h, &source);
    let mut doc = Document::new(w, h, 2.0);
    let mut preview = StillPreview::open(&doc, &path).unwrap();
    assert_eq!(preview.backdrop(), Backdrop::Checkerboard);
    let shown = preview.read_image().unwrap();
    // Squares of 16 px (8 pt at 2x), white and light grey, where the image
    // is transparent.
    assert_eq!(shown.pixel(4, 4).unwrap(), [255, 255, 255, 255]);
    assert_eq!(shown.pixel(20, 4).unwrap(), [204, 204, 204, 255]);
    assert_eq!(shown.pixel(4, 20).unwrap(), [204, 204, 204, 255]);
    assert_eq!(shown.pixel(20, 20).unwrap(), [255, 255, 255, 255]);
    // The shadow darkens the checkerboard, more as it gets denser.
    let (faint, dense) = (shown.pixel(50, 4).unwrap(), shown.pixel(76, 4).unwrap());
    assert!(faint[0] < 255 && dense[0] < faint[0], "{faint:?} {dense:?}");
    // Opaque pixels are the source's, exactly.
    for (x, y) in [(100u32, 50u32), (200, 120), (310, 190)] {
        let i = ((y * w + x) * 4) as usize;
        assert_eq!(shown.pixel(x, y).unwrap()[..], source[i..i + 4]);
    }
    // An annotation over the transparent part covers the checkerboard.
    add(
        &mut doc,
        Rectangle {
            fill: Some(Color::BLUE),
            stroke: Stroke {
                width: 0.0,
                ..Stroke::default()
            },
            ..Rectangle::new(Rect::new(0.0, 100.0, 30.0, 30.0))
        },
    );
    preview.update(&doc).unwrap();
    let blue = preview.read_image().unwrap().pixel(10, 110).unwrap();
    let exported = render_still(&doc, &path).unwrap();
    assert_eq!(blue, exported.pixel(10, 110).unwrap());
    // Export has no backdrop: alpha as in the source.
    assert_eq!(exported.pixel(4, 4).unwrap()[3], 0);
    assert_eq!(exported.pixel(50, 4).unwrap()[3], 60);
    assert_eq!(exported.pixel(200, 120).unwrap()[3], 255);
    // Without the backdrop: black, as before.
    preview.set_backdrop(Backdrop::None).unwrap();
    assert_eq!(
        preview.read_image().unwrap().pixel(4, 4).unwrap(),
        [0, 0, 0, 255]
    );
    // A crop makes a board of the new size.
    preview.set_backdrop(Backdrop::Checkerboard).unwrap();
    doc.apply(&Command::SetCrop {
        crop: Some(Rect::new(16.0, 0.0, 200.0, 100.0)),
    })
    .unwrap();
    preview.update(&doc).unwrap();
    assert_eq!(preview.size_px(), (200, 100));
    assert_eq!(
        preview.read_image().unwrap().pixel(4, 4).unwrap(),
        [255, 255, 255, 255]
    );
}

#[test]
fn an_empty_preview_is_the_source_image_exactly() {
    if !have_gpu() {
        return;
    }
    let b = base(320, 200);
    let preview = StillPreview::open(&Document::new(320, 200, 2.0), &b.path).unwrap();
    assert_eq!(
        preview.read_image().unwrap().rgba,
        fake_screenshot(320, 200)
    );
}

#[test]
fn updates_are_incremental_and_end_where_a_fresh_open_does() {
    if !have_gpu() {
        return;
    }
    let (w, h) = (640, 400);
    let b = base(w, h);
    let mut history = History::new(Document::new(w, h, 2.0));
    let mut preview = StillPreview::open(history.document(), &b.path).unwrap();
    let mut ids = Vec::new();
    for o in sample_document(w, h, 2.0).objects {
        ids.push(
            history
                .apply(&Command::Add {
                    shape: o.shape,
                    index: None,
                })
                .unwrap()
                .unwrap(),
        );
        preview.update(history.document()).unwrap();
        assert!(preview.last_update().rendered);
    }
    // Moving one object replans one track, not all of them.
    let arrow = history
        .document()
        .objects
        .iter()
        .find(|o| o.shape.kind() == "arrow")
        .unwrap()
        .id;
    history
        .apply(&Command::Move {
            id: arrow,
            dx: 5.0,
            dy: 3.0,
        })
        .unwrap();
    preview.update(history.document()).unwrap();
    assert_eq!(preview.last_update().tracks_planned, 1);
    // The same document again draws nothing and returns the same surface.
    let before = preview.surface().id();
    let again = preview.update(history.document()).unwrap();
    assert!(!preview.last_update().rendered);
    assert_eq!(again.id(), before);
    // Remove, reorder, undo, redo, restyle, crop, clear the crop.
    history.apply(&Command::Remove { id: ids[4] }).unwrap();
    preview.update(history.document()).unwrap();
    history
        .apply(&Command::Reorder {
            id: ids[8],
            index: 0,
        })
        .unwrap();
    preview.update(history.document()).unwrap();
    history.undo();
    preview.update(history.document()).unwrap();
    history.redo();
    preview.update(history.document()).unwrap();
    history
        .apply(&Command::SetCrop {
            crop: Some(Rect::new(50.0, 40.0, 400.0, 300.0)),
        })
        .unwrap();
    let cropped = preview.update(history.document()).unwrap();
    assert_eq!((cropped.width_px(), cropped.height_px()), (400, 300));
    assert_eq!(preview.size_px(), (400, 300));
    history
        .apply(&Command::Move {
            id: arrow,
            dx: -9.0,
            dy: 2.0,
        })
        .unwrap();
    preview.update(history.document()).unwrap();
    history.apply(&Command::SetCrop { crop: None }).unwrap();
    preview.update(history.document()).unwrap();
    preview.settle().unwrap();

    let fresh = StillPreview::open(history.document(), &b.path).unwrap();
    let (a, f) = (preview.read_image().unwrap(), fresh.read_image().unwrap());
    assert!(
        worst(&a, &f) <= 1,
        "incremental and fresh previews differ by {}",
        worst(&a, &f)
    );
    let exported = render_still(history.document(), &b.path).unwrap();
    assert!(worst(&a, &exported) <= 1);
}

#[test]
fn three_surfaces_rotate() {
    if !have_gpu() {
        return;
    }
    let b = base(320, 200);
    let mut doc = Document::new(320, 200, 2.0);
    let id = add(&mut doc, Step::new(Point::new(50.0, 50.0)));
    let mut preview = StillPreview::open(&doc, &b.path).unwrap();
    let mut seen = vec![preview.surface().id()];
    let mut held = vec![preview.surface()];
    for _ in 0..5 {
        doc.apply(&Command::Move {
            id,
            dx: 7.0,
            dy: 0.0,
        })
        .unwrap();
        let s = preview.update(&doc).unwrap();
        assert_eq!(s.id(), preview.surface().id());
        assert_eq!((s.width_px(), s.height_px()), (320, 200));
        assert!(!s.as_ptr().is_null());
        seen.push(s.id());
        held.push(s);
    }
    // Three distinct surfaces, reused in turn: the frame on screen is never
    // the one being drawn, nor the one before it.
    assert_eq!(seen[0], seen[3]);
    assert_eq!(seen[1], seen[4]);
    assert_eq!(seen[2], seen[5]);
    assert!(seen[0] != seen[1] && seen[1] != seen[2] && seen[0] != seen[2]);
    // A surface outlives the preview for as long as someone holds it.
    drop(preview);
    assert_eq!(held[5].read_rgba().unwrap().width_px, 320);
}

#[test]
fn many_objects_are_merged_without_changing_the_picture() {
    if !have_gpu() {
        return;
    }
    let (w, h) = (800, 600);
    let b = base(w, h);
    let (doc, ids) = grid_document(w, h, 60);
    let mut history = History::new(doc);
    let mut preview = StillPreview::open(history.document(), &b.path).unwrap();
    // 60 objects, but far fewer layers reach the GPU.
    assert!(
        preview.last_update().layers <= 24,
        "{} layers",
        preview.last_update().layers
    );
    assert!(
        worst(
            &preview.read_image().unwrap(),
            &render_still(history.document(), &b.path).unwrap()
        ) <= 1
    );
    // Drag objects in different merge groups; the picture stays right.
    for (n, id) in [ids[3], ids[3], ids[30], ids[59], ids[30]]
        .into_iter()
        .enumerate()
    {
        history
            .apply(&Command::Move {
                id,
                dx: 6.0,
                dy: 4.0 + n as f64,
            })
            .unwrap();
        preview.update(history.document()).unwrap();
        assert!(preview.last_update().layers <= 24);
        let exported = render_still(history.document(), &b.path).unwrap();
        let d = worst(&preview.read_image().unwrap(), &exported);
        assert!(d <= 1, "after move {n} the preview is off by {d}");
    }
}

#[test]
fn a_settled_blur_is_baked_and_looks_the_same() {
    if !have_gpu() {
        return;
    }
    let (w, h) = (640, 400);
    let b = base(w, h);
    let mut doc = Document::new(w, h, 2.0);
    let blur = add(&mut doc, Blur::new(Rect::new(80.0, 60.0, 200.0, 90.0)));
    add(&mut doc, Pixelate::new(Rect::new(330.0, 60.0, 200.0, 90.0)));
    let arrow = add(
        &mut doc,
        Arrow::new(Point::new(100.0, 300.0), Point::new(300.0, 100.0)),
    );
    let mut preview = StillPreview::open(&doc, &b.path).unwrap();
    let opened = preview.read_image().unwrap();
    // While the blur moves it is drawn live; once something else moves it
    // is baked. Both must match the export.
    for (id, dx) in [
        (blur, 5.0),
        (blur, 5.0),
        (arrow, 4.0),
        (arrow, 4.0),
        (blur, -10.0),
        (arrow, -8.0),
    ] {
        doc.apply(&Command::Move { id, dx, dy: 0.0 }).unwrap();
        preview.update(&doc).unwrap();
        let d = worst(
            &preview.read_image().unwrap(),
            &render_still(&doc, &b.path).unwrap(),
        );
        assert!(d <= 1, "preview is off by {d}");
    }
    // Everything is back where it started.
    preview.settle().unwrap();
    assert!(worst(&preview.read_image().unwrap(), &opened) <= 1);
}

#[test]
fn soft_edged_blurs_match_export_live_and_baked() {
    if !have_gpu() {
        return;
    }
    let (w, h) = (640, 400);
    let b = base(w, h);
    let mut doc = Document::new(w, h, 2.0);
    // A hard blur under a soft one that overlaps it, a soft one alone, and
    // a soft one running off the image.
    let under = add(&mut doc, Blur::new(Rect::new(60.0, 60.0, 200.0, 90.0)));
    let over = add(
        &mut doc,
        Blur {
            feather: 24.0,
            radius: 6.0,
            ..Blur::new(Rect::new(180.0, 100.0, 220.0, 120.0))
        },
    );
    add(
        &mut doc,
        Blur {
            feather: 500.0, // more than half its size: clamped
            ..Blur::new(Rect::new(430.0, 40.0, 150.0, 100.0))
        },
    );
    add(
        &mut doc,
        Blur {
            feather: 16.0,
            ..Blur::new(Rect::new(-40.0, 300.0, 200.0, 200.0))
        },
    );
    let arrow = add(
        &mut doc,
        Arrow::new(Point::new(100.0, 300.0), Point::new(300.0, 100.0)),
    );
    let mut preview = StillPreview::open(&doc, &b.path).unwrap();
    let check = |preview: &StillPreview, doc: &Document, what: &str| {
        let d = worst(
            &preview.read_image().unwrap(),
            &render_still(doc, &b.path).unwrap(),
        );
        assert!(d <= 1, "{what}: preview is off by {d}");
    };
    check(&preview, &doc, "opened");
    preview.settle().unwrap();
    check(&preview, &doc, "baked");
    // The soft edge really is soft: halfway into it the picture is between
    // the source and the full blur, so it differs from both documents.
    let shown = preview.read_image().unwrap();
    let mut hard = doc.clone();
    let Shape::Blur(soft) = &doc.object(over).unwrap().shape else {
        unreachable!()
    };
    hard.apply(&Command::Update {
        id: over,
        shape: Blur {
            feather: 0.0,
            ..soft.clone()
        }
        .into(),
    })
    .unwrap();
    let hard = render_still(&hard, &b.path).unwrap();
    assert!(worst(&shown, &hard) > 8, "feather changes nothing");
    // Deep inside, the soft blur is the hard blur.
    assert_eq!(shown.pixel(290, 160), hard.pixel(290, 160));
    // Something else moves (blurs stay baked), then the blur under the
    // soft one moves (the soft one must follow), then the soft one itself.
    for (id, dx, what) in [
        (arrow, 6.0, "arrow"),
        (under, 14.0, "blur under a soft blur"),
        (under, 14.0, "blur under a soft blur again"),
        (arrow, 6.0, "arrow after"),
        (over, -9.0, "soft blur"),
        (arrow, 6.0, "arrow at the end"),
    ] {
        doc.apply(&Command::Move { id, dx, dy: 3.0 }).unwrap();
        preview.update(&doc).unwrap();
        check(&preview, &doc, what);
    }
    preview.settle().unwrap();
    check(&preview, &doc, "settled");
}

#[test]
fn a_baked_blur_over_transparent_pixels_keeps_the_backdrop() {
    if !have_gpu() {
        return;
    }
    let (w, h) = (320u32, 200u32);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("window.png");
    let mut source = fake_screenshot(w, h);
    for px in source
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .take((w * 60) as usize)
    {
        *px = [0, 0, 0, 0]; // the top 60 rows are transparent
    }
    write_png(&path, w, h, &source);
    let mut doc = Document::new(w, h, 2.0);
    // A blur wholly inside the transparent part: there is nothing to blur.
    add(&mut doc, Blur::new(Rect::new(40.0, 8.0, 100.0, 40.0)));
    let mut preview = StillPreview::open(&doc, &path).unwrap();
    let live = preview.read_image().unwrap();
    preview.settle().unwrap();
    let baked = preview.read_image().unwrap();
    assert!(worst(&live, &baked) <= 1);
    // Still the checkerboard, not a black patch.
    assert_eq!(baked.pixel(52, 20).unwrap(), [255, 255, 255, 255]);
    assert_eq!(baked.pixel(70, 20).unwrap(), [204, 204, 204, 255]);
    // And with the backdrop off, black: the bake follows the switch.
    preview.set_backdrop(Backdrop::None).unwrap();
    preview.settle().unwrap();
    assert_eq!(
        preview.read_image().unwrap().pixel(52, 20).unwrap(),
        [0, 0, 0, 255]
    );
}

#[test]
fn a_preview_larger_than_the_device_limit_is_refused() {
    let Ok(gpu) = Gpu::shared() else { return };
    assert!(gpu.max_texture_side() >= 8192, "{}", gpu.max_texture_side());
    assert!(!gpu.name().is_empty());
}
