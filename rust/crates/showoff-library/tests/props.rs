//! Property tests: the library against a simple model, search against a
//! predicate, and the thumbnail scaler.
// Test code: helpers outside `#[test]` functions unwrap too.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;

use common::*;
use proptest::prelude::*;
use showoff_dest::{AlphaMode, ColorProfile, Image, PixelFormat};
use showoff_library::{Kind, MANIFEST_FILE, NewStill, Query, downscale, thumb_size};

const T0: i64 = 1_796_052_907_000;
const DAY: i64 = 86_400_000;

#[derive(Clone, Debug)]
enum Op {
    Add {
        app: usize,
        word: usize,
        age_days: i64,
    },
    Delete(usize),
    Edit(usize, bool),
    /// The bundle directory vanishes without the library being told.
    Vanish(usize),
    /// The manifest is destroyed without the library being told.
    Damage(usize),
    Prune(u32),
    Sync,
    Rebuild,
    Reopen,
    /// Reopen after deleting the index file.
    LoseIndex,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => (0usize..4, 0usize..5, 0i64..40).prop_map(|(app, word, age_days)| Op::Add { app, word, age_days }),
        2 => any::<usize>().prop_map(Op::Delete),
        2 => (any::<usize>(), any::<bool>()).prop_map(|(i, e)| Op::Edit(i, e)),
        1 => any::<usize>().prop_map(Op::Vanish),
        1 => any::<usize>().prop_map(Op::Damage),
        1 => (0u32..45).prop_map(Op::Prune),
        1 => Just(Op::Sync),
        1 => Just(Op::Rebuild),
        1 => Just(Op::Reopen),
        1 => Just(Op::LoseIndex),
    ]
}

const APPS: [&str; 4] = ["Safari", "Xcode", "Terminal", "Préview"];
const WORDS: [&str; 5] = ["report", "Invoice 2026", "draft_v2", "100% done", "ÉTÉ"];

#[derive(Clone, Debug, PartialEq)]
struct Model {
    created: i64,
    title: String,
    app: String,
    window: String,
    edited: bool,
}

fn key(model: &BTreeMap<String, Model>, pick: usize) -> Option<String> {
    (!model.is_empty())
        .then(|| model.keys().nth(pick % model.len()).cloned())
        .flatten()
}

fn check(
    library: &showoff_library::Library,
    model: &BTreeMap<String, Model>,
) -> Result<(), TestCaseError> {
    let page = library
        .list(&Query {
            limit: 10_000,
            ..Query::default()
        })
        .unwrap();
    let mut expected: Vec<(&String, &Model)> = model.iter().collect();
    expected.sort_by(|a, b| (b.1.created, b.0).cmp(&(a.1.created, a.0)));
    prop_assert_eq!(page.total as usize, expected.len());
    prop_assert_eq!(page.items.len(), expected.len());
    for (item, (id, want)) in page.items.iter().zip(expected) {
        prop_assert_eq!(&item.id, id);
        prop_assert_eq!(item.created_unix_ms, want.created);
        prop_assert_eq!(&item.title, &want.title);
        prop_assert_eq!(item.edited, want.edited);
        prop_assert_eq!(item.kind, Kind::Still);
        prop_assert!(item.media_path.is_file());
    }
    // Search agrees with a plain predicate over the same text.
    for words in [
        "report",
        "xcode draft",
        "é",
        "2026 safari",
        "%",
        "_v2",
        "zzz",
    ] {
        let found = library
            .list(&Query {
                text: Some(words.into()),
                limit: 10_000,
                ..Query::default()
            })
            .unwrap();
        let matches = |m: &Model| {
            let hay = format!("{}\n{}\n{}", m.title, m.app, m.window).to_lowercase();
            words
                .to_lowercase()
                .split_whitespace()
                .all(|w| hay.contains(w))
        };
        let want = model.values().filter(|m| matches(m)).count();
        prop_assert_eq!(found.total as usize, want, "search {:?}", words);
        prop_assert!(found.items.iter().all(|item| matches(&model[&item.id])));
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 40, max_shrink_iters: 200, ..ProptestConfig::default() })]

    #[test]
    fn the_library_matches_a_model_whatever_happens_to_it(ops in proptest::collection::vec(op(), 1..40)) {
        let dir = tempfile::tempdir().unwrap();
        let mut library = open(dir.path());
        let mut model: BTreeMap<String, Model> = BTreeMap::new();
        let now = T0 + 1000 * DAY;
        let mut tick = 0i64;
        for op in ops {
            match op {
                Op::Add { app, word, age_days } => {
                    tick += 1;
                    let created = now - age_days * DAY - DAY / 2 + tick;
                    let item = library.add_still(still(APPS[app], WORDS[word], created)).unwrap();
                    let title = format!("{}: {}", APPS[app], WORDS[word]);
                    prop_assert_eq!(&item.title, &title);
                    model.insert(item.id, Model {
                        created, title, app: APPS[app].into(), window: WORDS[word].into(), edited: false,
                    });
                }
                Op::Delete(pick) => {
                    if let Some(id) = key(&model, pick) {
                        library.delete(&id).unwrap();
                        model.remove(&id);
                        prop_assert!(library.get(&id).is_err());
                    }
                }
                Op::Edit(pick, edited) => {
                    if let Some(id) = key(&model, pick) {
                        prop_assert_eq!(library.mark_edited(&id, edited).unwrap().edited, edited);
                        if let Some(entry) = model.get_mut(&id) { entry.edited = edited; }
                    }
                }
                Op::Vanish(pick) => {
                    if let Some(id) = key(&model, pick) {
                        library.wait_for_thumbnails();
                        fs::remove_dir_all(library.get(&id).unwrap().bundle_path).unwrap();
                        model.remove(&id);
                    }
                }
                Op::Damage(pick) => {
                    if let Some(id) = key(&model, pick) {
                        let bundle = library.get(&id).unwrap().bundle_path;
                        fs::write(bundle.join(MANIFEST_FILE), b"\0\0garbage").unwrap();
                        model.remove(&id);
                        // The index cannot know until it looks.
                        library.sync().unwrap();
                        prop_assert!(bundle.is_dir(), "damaged bundles stay on disk");
                    }
                }
                Op::Prune(days) => {
                    let mut removed = library.prune_at(days, now).unwrap();
                    removed.sort();
                    let cutoff = now - i64::from(days) * DAY;
                    let mut expected: Vec<String> = model.iter()
                        .filter(|(_, m)| days > 0 && !m.edited && m.created < cutoff)
                        .map(|(id, _)| id.clone()).collect();
                    expected.sort();
                    prop_assert_eq!(&removed, &expected);
                    for id in removed { model.remove(&id); }
                }
                Op::Sync => { library.sync().unwrap(); }
                Op::Rebuild => {
                    let report = library.rebuild().unwrap();
                    prop_assert_eq!(report.total as usize, model.len());
                }
                Op::Reopen => {
                    drop(library);
                    library = open(dir.path());
                }
                Op::LoseIndex => {
                    drop(library);
                    for suffix in ["", "-wal", "-shm"] {
                        let _ = fs::remove_file(dir.path().join(format!("{}{suffix}", showoff_library::INDEX_FILE_NAME)));
                    }
                    library = open(dir.path());
                }
            }
            check(&library, &model)?;
        }
        library.wait_for_thumbnails();
        check(&library, &model)?;
    }

    #[test]
    fn thumbnails_fit_keep_shape_and_never_grow(w in 1u32..20_000, h in 1u32..20_000, max in 1u32..1024) {
        let (tw, th) = thumb_size(w, h, max);
        prop_assert!(tw >= 1 && th >= 1);
        prop_assert!(tw <= max.max(w.min(max)) && th <= max.max(h.min(max)));
        prop_assert!(tw <= w && th <= h, "never enlarged");
        if w <= max && h <= max {
            prop_assert_eq!((tw, th), (w, h));
        } else {
            prop_assert_eq!(tw.max(th), max, "the longer side is exactly the limit");
            // Shape kept to within rounding of the shorter side.
            let ideal = f64::from(w.min(h)) * f64::from(max) / f64::from(w.max(h));
            prop_assert!((f64::from(tw.min(th)) - ideal.max(1.0)).abs() <= 1.0);
        }
    }

    #[test]
    fn scaling_a_flat_colour_keeps_the_colour(
        w in 1u32..300, h in 1u32..300, max in 1u32..64,
        color in any::<[u8; 3]>(), alpha in any::<u8>(), mode in 0u8..3, bgra in any::<bool>(), pad in 0usize..5,
    ) {
        let alpha_mode = [AlphaMode::Opaque, AlphaMode::Straight, AlphaMode::Premultiplied][mode as usize];
        // Premultiplied colour cannot exceed alpha.
        let pm = |c: u8| ((u32::from(c) * u32::from(alpha) + 127) / 255) as u8;
        let stored = if alpha_mode == AlphaMode::Premultiplied { color.map(pm) } else { color };
        let px = if bgra { [stored[2], stored[1], stored[0], alpha] } else { [stored[0], stored[1], stored[2], alpha] };
        let stride = w as usize * 4 + pad;
        let mut data = vec![0x5Au8; stride * h as usize];
        for row in data.chunks_mut(stride) {
            for p in row[..w as usize * 4].as_chunks_mut::<4>().0.iter_mut() { p.copy_from_slice(&px); }
        }
        let image = Image {
            width_px: w, height_px: h, stride,
            format: if bgra { PixelFormat::Bgra8 } else { PixelFormat::Rgba8 },
            alpha: alpha_mode, color: ColorProfile::DisplayP3, data,
        };
        let small = downscale(image.as_ref(), max).unwrap();
        prop_assert_eq!((small.width_px, small.height_px), thumb_size(w, h, max));
        prop_assert_eq!(small.format, PixelFormat::Rgba8);
        prop_assert_eq!(&small.color, &ColorProfile::DisplayP3);
        let want: [u8; 4] = match alpha_mode {
            AlphaMode::Opaque => [color[0], color[1], color[2], 255],
            _ if alpha == 0 => [0, 0, 0, 0],
            AlphaMode::Straight => [color[0], color[1], color[2], alpha],
            _ => {
                let un = |c: u8| ((u32::from(c) * 255 + u32::from(alpha) / 2) / u32::from(alpha)).min(255) as u8;
                [un(stored[0]), un(stored[1]), un(stored[2]), alpha]
            }
        };
        for got in small.data.as_chunks::<4>().0.iter() {
            prop_assert_eq!(got, &want[..]);
        }
    }
}

#[test]
fn scaling_averages_areas() {
    // A 4x2 image of two 2x2 blocks, each half black half white, scales to
    // 2x1 mid-grey: every source pixel counts once.
    let px = |v: u8| [v, v, v, 255];
    let row: Vec<u8> = [px(0), px(255), px(255), px(0)].concat();
    let data = [row.clone(), row].concat();
    let image = Image::new(4, 2, PixelFormat::Rgba8, AlphaMode::Opaque, data).unwrap();
    let small = downscale(image.as_ref(), 2).unwrap();
    assert_eq!((small.width_px, small.height_px), (2, 1));
    assert_eq!(small.data, [128, 128, 128, 255, 128, 128, 128, 255]);

    // A transparent neighbour does not darken an opaque colour.
    let data = [[200u8, 100, 50, 255], [0, 0, 0, 0]].concat();
    let image = Image::new(2, 1, PixelFormat::Rgba8, AlphaMode::Straight, data).unwrap();
    let small = downscale(image.as_ref(), 1).unwrap();
    assert_eq!(small.data, [200, 100, 50, 128]);
    let _ = NewStill::from_png(
        Vec::new(),
        1.0,
        showoff_library::Source::new(showoff_library::SourceKind::Region),
    );
}
