//! The library against real directories (all temporary).
// Test code: helpers outside `#[test]` functions unwrap too.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use common::*;
use showoff_dest::AlphaMode;
use showoff_library::{
    DOCUMENT_FILE, Disposal, EDITED_FILE, INDEX_FILE_NAME, Kind, Library, LibraryError,
    LibraryEvent, LibraryOptions, MANIFEST_FILE, Manifest, NewStill, Query, STILL_FILE, Source,
    SourceKind, THUMB_FILE, THUMB_MAX_PX, bundle_path, png_size,
};

const DAY: i64 = 86_400_000;
const T0: i64 = 1_796_052_907_000;

fn all() -> Query {
    Query {
        limit: 1000,
        ..Query::default()
    }
}

fn text(words: &str) -> Query {
    Query {
        text: Some(words.to_owned()),
        ..all()
    }
}

#[test]
fn add_still_from_png_writes_a_complete_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let (library, events) = open_listening(dir.path());
    let bytes = png(1280, 500);
    let item = library
        .add_still(NewStill::from_png(bytes.clone(), 2.0, window("Safari", "Spec")).created_at(T0))
        .unwrap();

    assert_eq!(item.kind, Kind::Still);
    assert_eq!((item.width_px, item.height_px), (1280, 500));
    assert_eq!(item.scale, 2.0);
    assert_eq!(item.created_unix_ms, T0);
    assert_eq!(item.title, "Safari: Spec");
    assert_eq!(item.source, window("Safari", "Spec"));
    assert_eq!(item.bytes, bytes.len() as u64);
    assert!(!item.edited);
    assert_eq!(
        item.bundle_path,
        dir.path()
            .join("Library")
            .join(format!("{}.showoff", item.id))
    );
    assert_eq!(item.media_path, item.bundle_path.join(STILL_FILE));
    assert_eq!(item.thumb_path, item.bundle_path.join(THUMB_FILE));
    assert_eq!(fs::read(&item.media_path).unwrap(), bytes);

    // The manifest alone describes the capture.
    let manifest = Manifest::read(&item.bundle_path).unwrap();
    assert_eq!(manifest.id, item.id);
    assert_eq!(manifest.version, 1);
    assert_eq!(manifest.media.bytes, bytes.len() as u64);
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(item.bundle_path.join(MANIFEST_FILE)).unwrap()).unwrap();
    assert_eq!(json["kind"], "still");
    assert_eq!(json["source"]["kind"], "window");
    assert_eq!(json["source"]["window_title"], "Spec");
    assert_eq!(json["width_px"], 1280);

    // The thumbnail arrives afterwards and the listener is told.
    library.wait_for_thumbnails();
    assert_eq!(
        *events.lock().unwrap(),
        [LibraryEvent::ThumbnailReady {
            id: item.id.clone()
        }]
    );
    let again = library.get(&item.id).unwrap();
    assert!(again.thumb_ready);
    let (tw, th) = png_size(&fs::read(&again.thumb_path).unwrap()).unwrap();
    assert_eq!((tw, th), (THUMB_MAX_PX, 250));

    // Nothing but the bundle in the library directory.
    let names: Vec<_> = fs::read_dir(library.library_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, [format!("{}.showoff", item.id)]);
}

#[test]
fn add_still_from_pixels_encodes_and_thumbnails_with_alpha() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let pixels = image(200, 900, AlphaMode::Premultiplied);
    let item = library
        .add_still(NewStill::from_pixels(
            pixels,
            1.0,
            Source::new(SourceKind::Region),
        ))
        .unwrap();
    assert_eq!(item.title, "Region capture");
    assert_eq!(
        png_size(&fs::read(&item.media_path).unwrap()),
        Some((200, 900))
    );
    assert_eq!(item.bytes, fs::metadata(&item.media_path).unwrap().len());
    library.wait_for_thumbnails();
    assert_eq!(
        png_size(&fs::read(&item.thumb_path).unwrap()),
        Some((142, 640))
    );

    // Both given: the PNG is stored as is.
    let bytes = png(40, 30);
    let item = library
        .add_still(
            NewStill::from_pixels(image(40, 30, AlphaMode::Opaque), 2.0, window("A", "A"))
                .with_png(bytes.clone())
                .with_title("  Mine  "),
        )
        .unwrap();
    assert_eq!(item.title, "Mine");
    assert_eq!(fs::read(&item.media_path).unwrap(), bytes);
}

#[test]
fn unusable_input_is_refused_and_leaves_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let region = || Source::new(SourceKind::Region);
    let not_png = NewStill::from_png(b"GIF89a....................".to_vec(), 2.0, region());
    assert!(matches!(
        library.add_still(not_png),
        Err(LibraryError::Invalid(_))
    ));
    let mut nothing = NewStill::from_png(Vec::new(), 2.0, region());
    nothing.png = None;
    assert!(matches!(
        library.add_still(nothing),
        Err(LibraryError::Invalid(_))
    ));
    let bad_scale = NewStill::from_png(png(4, 4), 0.0, region());
    assert!(matches!(
        library.add_still(bad_scale),
        Err(LibraryError::Invalid(_))
    ));
    assert_eq!(fs::read_dir(library.library_dir()).unwrap().count(), 0);
    assert_eq!(library.list(&all()).unwrap().total, 0);
}

#[test]
fn list_is_newest_first_with_paging_and_totals() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    // Added out of order on purpose.
    let mut added = Vec::new();
    for minute in [3, 1, 4, 0, 2] {
        let item = library.add_still(still("App", &format!("n{minute}"), T0 + minute * 60_000));
        added.push((minute, item.unwrap().id));
    }
    added.sort();
    let newest_first: Vec<String> = added.iter().rev().map(|(_, id)| id.clone()).collect();
    assert_eq!(ids(&library), newest_first);

    // Ids sort the same way as time.
    let mut by_id = newest_first.clone();
    by_id.sort();
    by_id.reverse();
    assert_eq!(by_id, newest_first);

    let page = library
        .list(&Query {
            limit: 2,
            offset: 1,
            ..Query::default()
        })
        .unwrap();
    assert_eq!(page.total, 5);
    let page_ids: Vec<_> = page.items.iter().map(|item| item.id.clone()).collect();
    assert_eq!(page_ids, newest_first[1..3]);
    let past_the_end = library
        .list(&Query {
            limit: 2,
            offset: 9,
            ..Query::default()
        })
        .unwrap();
    assert!(past_the_end.items.is_empty());
    assert_eq!(past_the_end.total, 5);
    let none = library
        .list(&Query {
            limit: 0,
            ..Query::default()
        })
        .unwrap();
    assert!(none.items.is_empty());
    assert_eq!(none.total, 5);

    assert_eq!(
        library
            .list(&Query {
                kind: Some(Kind::Still),
                ..all()
            })
            .unwrap()
            .total,
        5
    );
    assert_eq!(
        library
            .list(&Query {
                kind: Some(Kind::Video),
                ..all()
            })
            .unwrap()
            .total,
        0
    );
}

#[test]
fn captures_made_in_the_same_millisecond_keep_their_order() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let made: Vec<String> = (0..20)
        .map(|i| {
            library
                .add_still(still("A", &format!("{i}"), T0))
                .unwrap()
                .id
        })
        .collect();
    let mut newest_first = made.clone();
    newest_first.reverse();
    assert_eq!(ids(&library), newest_first);
}

#[test]
fn search_covers_title_app_and_window_title() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let a = library
        .add_still(still("Safari", "Quarterly Report — Draft", T0))
        .unwrap();
    let b = library
        .add_still(still("Xcode", "report.swift", T0 + 1))
        .unwrap();
    let c = library
        .add_still(still("Finder", "Downloads", T0 + 2).with_title("Ünïcode 100%_done"))
        .unwrap();
    let found = |words: &str| -> Vec<String> {
        library
            .list(&text(words))
            .unwrap()
            .items
            .into_iter()
            .map(|item| item.id)
            .collect()
    };
    assert_eq!(
        found("report"),
        [b.id.clone(), a.id.clone()],
        "newest first"
    );
    assert_eq!(
        found("REPORT safari"),
        std::slice::from_ref(&a.id),
        "all words, any case"
    );
    assert_eq!(
        found("xcode"),
        std::slice::from_ref(&b.id),
        "application name"
    );
    assert_eq!(
        found("downloads"),
        std::slice::from_ref(&c.id),
        "window title when the title differs"
    );
    assert_eq!(
        found("ünïCODE"),
        std::slice::from_ref(&c.id),
        "case folding beyond ASCII"
    );
    assert_eq!(found("100%_done"), std::slice::from_ref(&c.id));
    assert_eq!(
        found("%"),
        std::slice::from_ref(&c.id),
        "% is a character, not a wildcard"
    );
    assert_eq!(
        found("_"),
        std::slice::from_ref(&c.id),
        "_ is a character, not a wildcard"
    );
    assert!(found("report finder").is_empty());
    assert_eq!(found("   ").len(), 3, "blank text is no filter");
    assert_eq!(library.list(&text("report")).unwrap().total, 2);
}

#[test]
fn get_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let item = library.add_still(still("A", "a", T0)).unwrap();
    let other = library.add_still(still("B", "b", T0 + 1)).unwrap();
    library.wait_for_thumbnails();
    assert_eq!(library.get(&item.id).unwrap().id, item.id);

    assert_eq!(library.delete(&item.id).unwrap(), Disposal::Unlinked);
    assert!(!item.bundle_path.exists());
    assert!(matches!(
        library.get(&item.id),
        Err(LibraryError::NotFound(_))
    ));
    assert!(matches!(
        library.delete(&item.id),
        Err(LibraryError::NotFound(_))
    ));
    assert_eq!(ids(&library), [other.id]);
    // Nothing left over in the directory but the other bundle.
    assert_eq!(fs::read_dir(library.library_dir()).unwrap().count(), 1);

    for bad in ["", "../escape", "a/b", "a.b", "..", &"x".repeat(65)] {
        assert!(
            matches!(library.get(bad), Err(LibraryError::InvalidId(_))),
            "{bad:?}"
        );
        assert!(
            matches!(library.delete(bad), Err(LibraryError::InvalidId(_))),
            "{bad:?}"
        );
        assert!(matches!(
            library.mark_edited(bad, true),
            Err(LibraryError::InvalidId(_))
        ));
    }
    assert!(matches!(
        library.get("01ARZ3NDEKTSV4RRFFQ69G5FAV"),
        Err(LibraryError::NotFound(_))
    ));
}

#[test]
fn mark_edited_lives_in_the_manifest_and_keeps_unknown_keys() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let item = library.add_still(still("A", "a", T0)).unwrap();

    // A newer build added keys this one does not know.
    let path = item.bundle_path.join(MANIFEST_FILE);
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    json["project"] = serde_json::json!({"file": "project.json", "objects": 3});
    json["input_track"] = serde_json::json!("input.track");
    fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();

    assert!(library.mark_edited(&item.id, true).unwrap().edited);
    assert!(library.get(&item.id).unwrap().edited);
    let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["edited"], true);
    assert_eq!(json["project"]["objects"], 3);
    assert_eq!(json["input_track"], "input.track");

    drop(library);
    fs::remove_file(dir.path().join(INDEX_FILE_NAME)).unwrap();
    let library = open(dir.path());
    assert!(
        library.get(&item.id).unwrap().edited,
        "survives an index rebuild"
    );
    assert!(!library.mark_edited(&item.id, false).unwrap().edited);
}

#[test]
fn prune_removes_only_old_unedited_captures() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let now = T0 + 100 * DAY;
    let old = library
        .add_still(still("A", "old", now - 31 * DAY))
        .unwrap();
    let old_edited = library
        .add_still(still("A", "old edited", now - 40 * DAY))
        .unwrap();
    let boundary = library
        .add_still(still("A", "exactly 30 days", now - 30 * DAY))
        .unwrap();
    let recent = library
        .add_still(still("A", "recent", now - 29 * DAY))
        .unwrap();
    library.mark_edited(&old_edited.id, true).unwrap();

    assert!(
        library.prune_at(0, now).unwrap().is_empty(),
        "0 keeps forever"
    );
    assert_eq!(ids(&library).len(), 4);

    assert_eq!(
        library.prune_at(30, now).unwrap(),
        std::slice::from_ref(&old.id)
    );
    assert!(!old.bundle_path.exists());
    let left = ids(&library);
    assert_eq!(
        left,
        [
            recent.id.clone(),
            boundary.id.clone(),
            old_edited.id.clone()
        ]
    );
    assert!(library.prune_at(30, now).unwrap().is_empty(), "idempotent");

    // Un-editing makes it prunable again.
    library.mark_edited(&old_edited.id, false).unwrap();
    assert_eq!(library.prune_at(30, now).unwrap(), [old_edited.id]);
}

#[test]
fn prune_trusts_the_manifest_over_a_stale_index() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let now = T0 + 100 * DAY;
    let item = library.add_still(still("A", "old", T0)).unwrap();
    // Marked edited on disk without the index hearing of it, keeping the
    // manifest's size and time so the index cannot tell by looking.
    let path = item.bundle_path.join(MANIFEST_FILE);
    let before = fs::metadata(&path).unwrap();
    let json = fs::read_to_string(&path).unwrap();
    let edited = json.replace("\"edited\": false", "\"edited\": true ");
    assert_eq!(edited.len(), json.len());
    assert_ne!(edited, json);
    fs::write(&path, edited).unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(before.modified().unwrap())
        .unwrap();

    assert!(library.prune_at(1, now).unwrap().is_empty());
    assert!(item.bundle_path.exists());
}

#[test]
fn a_missing_index_is_rebuilt_from_the_bundles() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let a = library.add_still(still("Safari", "one", T0)).unwrap();
    let b = library.add_still(still("Xcode", "two", T0 + 1)).unwrap();
    library.mark_edited(&a.id, true).unwrap();
    library.wait_for_thumbnails();
    let before = library.list(&all()).unwrap();
    drop(library);

    for suffix in ["", "-wal", "-shm"] {
        let _ = fs::remove_file(dir.path().join(format!("{INDEX_FILE_NAME}{suffix}")));
    }
    let library = open(dir.path());
    assert_eq!(
        library.list(&all()).unwrap(),
        before,
        "identical items, from manifests alone"
    );
    assert_eq!(library.list(&text("xcode")).unwrap().items[0].id, b.id);
}

#[test]
fn a_corrupt_index_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let a = library.add_still(still("A", "one", T0)).unwrap();
    library.wait_for_thumbnails();
    drop(library);

    // Not a database at all.
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(dir.path().join(format!("{INDEX_FILE_NAME}{suffix}")));
    }
    fs::write(dir.path().join(INDEX_FILE_NAME), b"definitely not sqlite").unwrap();
    let library = open(dir.path());
    assert_eq!(ids(&library), std::slice::from_ref(&a.id));
    drop(library);

    // A real database, cut in half.
    let index = dir.path().join(INDEX_FILE_NAME);
    let library = open(dir.path());
    for i in 0..300 {
        library
            .add_still(still("A", &format!("filler {i}"), T0 + 10 + i))
            .unwrap();
    }
    library.wait_for_thumbnails();
    drop(library);
    let bytes = fs::read(&index).unwrap();
    assert!(bytes.len() > 8192, "index is {} bytes", bytes.len());
    fs::write(&index, &bytes[..bytes.len() / 2]).unwrap();
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(dir.path().join(format!("{INDEX_FILE_NAME}{suffix}")));
    }
    let library = open(dir.path());
    assert_eq!(library.list(&all()).unwrap().total, 301);
    assert_eq!(library.get(&a.id).unwrap().title, "A: one");
}

#[test]
fn an_index_corrupted_while_open_heals_on_the_next_call() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    for i in 0..300 {
        library
            .add_still(still("A", &format!("n{i}"), T0 + i))
            .unwrap();
    }
    library.wait_for_thumbnails();
    // Scribble over the middle of the live database file.
    let index = dir.path().join(INDEX_FILE_NAME);
    library.sync().unwrap();
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = fs::File::options().write(true).open(&index).unwrap();
        let len = file.metadata().unwrap().len();
        file.seek(SeekFrom::Start(4096)).unwrap();
        file.write_all(&vec![
            0xA5u8;
            (len.saturating_sub(4096)).min(64 * 1024) as usize
        ])
        .unwrap();
    }
    // Whatever SQLite still had cached, every answer must stay right.
    for _ in 0..3 {
        let page = library.list(&all()).unwrap();
        assert_eq!(page.total, 300);
        assert_eq!(page.items.len(), 300);
    }
    assert_eq!(library.rebuild().unwrap().total, 300);
}

#[test]
fn an_index_built_for_another_library_is_not_trusted() {
    let dir = tempfile::tempdir().unwrap();
    let first = LibraryOptions {
        library_dir: dir.path().join("one"),
        ..options(dir.path())
    };
    let second = LibraryOptions {
        library_dir: dir.path().join("two"),
        ..options(dir.path())
    };
    let library = Library::open_with(first.clone()).unwrap();
    let a = library.add_still(still("A", "in one", T0)).unwrap();
    library.wait_for_thumbnails();
    drop(library);

    let library = Library::open_with(second).unwrap();
    assert!(
        ids(&library).is_empty(),
        "same index file, different library directory"
    );
    drop(library);
    let library = Library::open_with(first).unwrap();
    assert_eq!(ids(&library), [a.id]);
}

#[test]
fn bundles_added_and_removed_behind_its_back_are_noticed() {
    let dir = tempfile::tempdir().unwrap();
    let other_dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let kept = library.add_still(still("A", "kept", T0)).unwrap();
    let doomed = library.add_still(still("A", "doomed", T0 + 1)).unwrap();

    // Another library makes a bundle; it is copied in (a restore, a sync tool).
    let other = open(other_dir.path());
    let foreign = other
        .add_still(still("Mail", "restored from backup", T0 + 2))
        .unwrap();
    other.wait_for_thumbnails();
    library.wait_for_thumbnails();
    copy_dir(
        &foreign.bundle_path,
        &bundle_path(library.library_dir(), &foreign.id),
    );
    fs::remove_dir_all(&doomed.bundle_path).unwrap();

    // Without any sync: the vanished one is never returned, and its absence
    // is reflected in the total; the new one is reachable by id.
    let page = library.list(&all()).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.total, 1);
    assert!(matches!(
        library.get(&doomed.id),
        Err(LibraryError::NotFound(_))
    ));
    assert_eq!(
        library.get(&foreign.id).unwrap().title,
        "Mail: restored from backup"
    );

    let dir2 = tempfile::tempdir().unwrap();
    let other2 = open(dir2.path());
    let second = other2
        .add_still(still("Notes", "also restored", T0 + 3))
        .unwrap();
    other2.wait_for_thumbnails();
    copy_dir(
        &second.bundle_path,
        &bundle_path(library.library_dir(), &second.id),
    );

    let report = library.sync().unwrap();
    assert_eq!(report.added, std::slice::from_ref(&second.id));
    assert!(report.removed.is_empty() && report.damaged.is_empty());
    assert_eq!(report.total, 3);
    assert_eq!(ids(&library), [second.id, foreign.id, kept.id]);
    assert!(library.sync().unwrap().is_unchanged());
}

#[test]
fn a_manifest_edited_behind_its_back_is_re_read() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let item = library.add_still(still("A", "before", T0)).unwrap();
    let path = item.bundle_path.join(MANIFEST_FILE);
    let json = fs::read_to_string(&path)
        .unwrap()
        .replace("A: before", "Renamed elsewhere");
    fs::write(&path, json).unwrap();

    let report = library.sync().unwrap();
    assert_eq!(report.updated, std::slice::from_ref(&item.id));
    assert_eq!(library.get(&item.id).unwrap().title, "Renamed elsewhere");
    assert_eq!(library.list(&text("renamed")).unwrap().total, 1);
}

#[test]
fn damaged_bundles_are_skipped_reported_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let good = library.add_still(still("A", "good", T0)).unwrap();
    let mut victims = Vec::new();
    for i in 0..6 {
        victims.push(
            library
                .add_still(still("A", &format!("victim {i}"), T0 + 1 + i))
                .unwrap(),
        );
    }
    library.wait_for_thumbnails();

    let manifest = |i: usize| victims[i].bundle_path.join(MANIFEST_FILE);
    fs::remove_file(manifest(0)).unwrap();
    fs::write(manifest(1), b"{ not json").unwrap();
    fs::write(victims[2].media_path.clone(), b"cut short").unwrap();
    fs::remove_file(victims[3].media_path.clone()).unwrap();
    let wrong_id = fs::read_to_string(manifest(4))
        .unwrap()
        .replace(&victims[4].id, &good.id);
    fs::write(manifest(4), wrong_id).unwrap();
    let future = fs::read_to_string(manifest(5))
        .unwrap()
        .replace("\"version\": 1", "\"version\": 99");
    fs::write(manifest(5), future).unwrap();
    // Things that are not bundles at all are ignored without comment.
    fs::write(library.library_dir().join("notes.txt"), b"hello").unwrap();
    fs::write(
        library.library_dir().join("FILE.showoff"),
        b"a file, not a directory",
    )
    .unwrap();
    fs::create_dir(library.library_dir().join("has spaces.showoff")).unwrap();
    fs::create_dir(library.library_dir().join(".tmp-half-written")).unwrap();

    let report = library.sync().unwrap();
    let mut expected: Vec<_> = victims.iter().map(|v| v.bundle_path.clone()).collect();
    expected.sort();
    assert_eq!(report.damaged, expected);
    let mut removed: Vec<_> = victims.iter().map(|v| v.id.clone()).collect();
    removed.sort();
    assert_eq!(report.removed, removed);
    assert_eq!(ids(&library), std::slice::from_ref(&good.id));
    for victim in &victims {
        assert!(
            victim.bundle_path.is_dir(),
            "damaged bundles are never deleted"
        );
        assert!(library.get(&victim.id).is_err());
    }

    // The same holds for a full rebuild and a fresh open.
    let rebuilt = library.rebuild().unwrap();
    assert_eq!(
        (rebuilt.added.as_slice(), rebuilt.total),
        (std::slice::from_ref(&good.id), 1)
    );
    assert_eq!(rebuilt.damaged, expected);
    drop(library);
    assert_eq!(ids(&open(dir.path())), std::slice::from_ref(&good.id));

    // Repairing one brings it back.
    fs::write(
        manifest(5),
        fs::read_to_string(manifest(5))
            .unwrap()
            .replace("\"version\": 99", "\"version\": 1"),
    )
    .unwrap();
    let library = open(dir.path());
    assert_eq!(ids(&library), [victims[5].id.clone(), good.id]);
}

#[test]
fn a_crash_mid_add_leaves_nothing_in_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let item = library.add_still(still("A", "whole", T0)).unwrap();
    library.wait_for_thumbnails();
    drop(library);

    // What a crash between "write files" and "rename" leaves: a temporary
    // directory holding a perfectly good-looking bundle. One old, one fresh.
    let lib_dir = dir.path().join("Library");
    let stale = lib_dir.join(".tmp-01ARZ3NDEKTSV4RRFFQ69G5FAV");
    let fresh = lib_dir.join(".tmp-01ARZ3NDEKTSV4RRFFQ69G5FAW");
    copy_dir(&item.bundle_path, &stale);
    copy_dir(&item.bundle_path, &fresh);
    let long_ago = SystemTime::now() - Duration::from_secs(3600);
    fs::File::open(&stale)
        .unwrap()
        .set_modified(long_ago)
        .unwrap();

    let library = open(dir.path());
    assert_eq!(ids(&library), std::slice::from_ref(&item.id));
    assert_eq!(library.rebuild().unwrap().total, 1);
    assert!(
        !stale.exists(),
        "an old temporary directory is cleaned up on open"
    );
    assert!(
        fresh.exists(),
        "a young one may belong to a capture in progress elsewhere"
    );
}

#[test]
fn missing_thumbnails_are_remade_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let item = library.add_still(still("A", "a", T0)).unwrap();
    library.wait_for_thumbnails();
    drop(library);
    fs::remove_file(&item.thumb_path).unwrap();

    let (library, events) = open_listening(dir.path());
    library.wait_for_thumbnails();
    assert!(library.get(&item.id).unwrap().thumb_ready);
    assert_eq!(
        *events.lock().unwrap(),
        [LibraryEvent::ThumbnailReady { id: item.id }]
    );
}

#[test]
fn a_thumbnail_that_cannot_be_made_is_reported_not_fatal() {
    let dir = tempfile::tempdir().unwrap();
    let (library, events) = open_listening(dir.path());
    // A PNG header with nothing behind it: the size parses, decoding fails.
    let mut broken = png(8, 8);
    broken.truncate(40);
    let item = library
        .add_still(NewStill::from_png(
            broken,
            1.0,
            Source::new(SourceKind::Display),
        ))
        .unwrap();
    library.wait_for_thumbnails();
    let events = events.lock().unwrap();
    assert!(
        matches!(&events[..], [LibraryEvent::ThumbnailFailed { id, .. }] if *id == item.id),
        "{events:?}"
    );
    let listed = library.get(&item.id).unwrap();
    assert!(!listed.thumb_ready);
    assert_eq!(listed.title, "Display capture");
}

#[test]
fn concurrent_adds_all_land() {
    let dir = tempfile::tempdir().unwrap();
    let library = Arc::new(open(dir.path()));
    let handles: Vec<_> = (0..8)
        .map(|t| {
            let library = Arc::clone(&library);
            std::thread::spawn(move || {
                (0..10)
                    .map(|i| {
                        library
                            .add_still(still("T", &format!("{t}-{i}"), T0 + i))
                            .unwrap()
                            .id
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let mut made: Vec<String> = handles
        .into_iter()
        .flat_map(|h| h.join().unwrap())
        .collect();
    made.sort();
    made.dedup();
    assert_eq!(made.len(), 80, "ids are unique");
    let mut listed = ids(&library);
    listed.sort();
    assert_eq!(listed, made);
    library.wait_for_thumbnails();
    assert!(
        library
            .list(&all())
            .unwrap()
            .items
            .iter()
            .all(|item| item.thumb_ready)
    );
    assert_eq!(library.rebuild().unwrap().total, 80);
}

#[test]
fn the_whole_library_folder_can_disappear() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    library.add_still(still("A", "a", T0)).unwrap();
    library.wait_for_thumbnails();
    fs::remove_dir_all(library.library_dir()).unwrap();
    assert_eq!(library.list(&all()).unwrap().total, 0);
    assert!(library.sync().unwrap().is_unchanged());
    let item = library.add_still(still("A", "after", T0 + 1)).unwrap();
    assert_eq!(ids(&library), [item.id]);
}

#[test]
#[ignore = "moves one small bundle to the real Trash; run with -- --ignored"]
fn delete_moves_the_bundle_to_the_trash() {
    let dir = tempfile::tempdir().unwrap();
    let library = Library::open(dir.path()).unwrap(); // default: DeleteMode::Trash
    let item = library
        .add_still(still("ShowOff test", "safe to empty", T0))
        .unwrap();
    library.wait_for_thumbnails();
    assert_eq!(library.delete(&item.id).unwrap(), Disposal::Trashed);
    assert!(!item.bundle_path.exists());
    assert!(ids(&library).is_empty());
    let home = std::env::var("HOME").unwrap();
    let in_trash = std::path::Path::new(&home)
        .join(".Trash")
        .join(format!("{}.showoff", item.id));
    // Reading ~/.Trash needs Full Disk Access on some setups; check only if we can.
    if let Ok(meta) = fs::metadata(&in_trash) {
        assert!(meta.is_dir());
    }
}

/// Decodes a PNG file's size.
fn size_of(path: &std::path::Path) -> (u32, u32) {
    png_size(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn a_document_is_saved_whole_and_marks_the_capture_edited() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let item = library.add_still(still("Safari", "Spec", T0)).unwrap();
    library.wait_for_thumbnails();
    assert_eq!(library.document(&item.id).unwrap(), None);

    let saved = library
        .save_document(&item.id, r#"{"objects":[1]}"#, true)
        .unwrap();
    assert!(saved.edited);
    // No edited picture yet: the item still shows the source.
    assert_eq!(saved.media_path, item.media_path);
    assert_eq!(saved.source_path, item.media_path);
    assert_eq!(
        library.document(&item.id).unwrap().as_deref(),
        Some(r#"{"objects":[1]}"#)
    );
    assert_eq!(
        fs::read_to_string(item.bundle_path.join(DOCUMENT_FILE)).unwrap(),
        r#"{"objects":[1]}"#
    );
    let manifest = Manifest::read(&item.bundle_path).unwrap();
    assert_eq!(manifest.document.as_deref(), Some(DOCUMENT_FILE));
    assert!(manifest.edited);
    // No temporary file is left behind.
    assert!(
        fs::read_dir(&item.bundle_path).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp"))
    );

    // An emptied document counts as unedited again; the file stays.
    let emptied = library.save_document(&item.id, "{}", false).unwrap();
    assert!(!emptied.edited);
    assert_eq!(library.document(&item.id).unwrap().as_deref(), Some("{}"));

    // The flag survives a reopen and an index rebuild.
    library.save_document(&item.id, "{}", true).unwrap();
    drop(library);
    fs::remove_file(dir.path().join(INDEX_FILE_NAME)).unwrap();
    let library = open(dir.path());
    assert!(library.get(&item.id).unwrap().edited);

    for bad in ["", "../x", "nope"] {
        assert!(library.document(bad).is_err());
        assert!(library.save_document(bad, "{}", true).is_err());
    }
}

#[test]
fn the_edited_picture_replaces_the_source_in_the_item_and_the_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let source_png = png(1280, 500);
    let item = library
        .add_still(
            NewStill::from_png(source_png.clone(), 2.0, window("Safari", "Spec")).created_at(T0),
        )
        .unwrap();
    library.wait_for_thumbnails();
    assert_eq!(size_of(&item.thumb_path), (640, 250));
    let thumb_before = fs::read(&item.thumb_path).unwrap();

    // A cropped, edited picture.
    let edited = image(300, 600, AlphaMode::Opaque);
    let edited_png = showoff_dest::encode(edited.as_ref(), showoff_dest::Format::Png, 0).unwrap();
    let after = library
        .set_edited_image(&item.id, &edited_png, edited.as_ref())
        .unwrap();
    assert!(after.edited);
    assert_eq!(after.media_path, item.bundle_path.join(EDITED_FILE));
    assert_eq!(after.source_path, item.bundle_path.join(STILL_FILE));
    assert_eq!((after.width_px, after.height_px), (300, 600));
    // `bytes` stays the source's size, and the source is untouched.
    assert_eq!(after.bytes, source_png.len() as u64);
    assert_eq!(fs::read(&after.source_path).unwrap(), source_png);
    assert_eq!(fs::read(&after.media_path).unwrap(), edited_png);
    // The thumbnail is of the edited picture, and is there at once.
    assert!(after.thumb_ready);
    assert_eq!(size_of(&after.thumb_path), (300, 600));
    assert_ne!(fs::read(&after.thumb_path).unwrap(), thumb_before);

    // List, get, a reopen and an index rebuild all agree.
    assert_eq!(library.get(&item.id).unwrap(), after);
    assert_eq!(
        library.list(&all()).unwrap().items,
        std::slice::from_ref(&after)
    );
    drop(library);
    fs::remove_file(dir.path().join(INDEX_FILE_NAME)).unwrap();
    let library = open(dir.path());
    assert_eq!(library.get(&item.id).unwrap(), after);

    // A missing thumbnail is remade from the edited picture, not the source.
    drop(library);
    fs::remove_file(&after.thumb_path).unwrap();
    let library = open(dir.path());
    library.wait_for_thumbnails();
    assert_eq!(size_of(&after.thumb_path), (300, 600));

    // Edited captures are never pruned.
    assert!(library.prune_at(1, T0 + 30 * DAY).unwrap().is_empty());

    // If the edited file vanishes, the item falls back to the source.
    fs::remove_file(&after.media_path).unwrap();
    let fallback = library.get(&item.id).unwrap();
    assert_eq!(fallback.media_path, fallback.source_path);
    assert_eq!((fallback.width_px, fallback.height_px), (1280, 500));
}

#[test]
fn clearing_edits_returns_the_bundle_to_what_was_captured() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let item = library
        .add_still(NewStill::from_png(png(1280, 500), 2.0, window("Safari", "Spec")).created_at(T0))
        .unwrap();
    library.wait_for_thumbnails();
    let pristine_thumb = fs::read(&item.thumb_path).unwrap();
    let pristine_manifest = fs::read(item.bundle_path.join(MANIFEST_FILE)).unwrap();

    // Clearing a capture with no edits changes nothing.
    assert_eq!(library.clear_edits(&item.id).unwrap(), {
        let mut same = item.clone();
        same.thumb_ready = true;
        same
    });

    library.save_document(&item.id, "{}", true).unwrap();
    let edited = image(64, 64, AlphaMode::Opaque);
    let edited_png = showoff_dest::encode(edited.as_ref(), showoff_dest::Format::Png, 0).unwrap();
    library
        .set_edited_image(&item.id, &edited_png, edited.as_ref())
        .unwrap();

    let cleared = library.clear_edits(&item.id).unwrap();
    assert!(!cleared.edited);
    assert_eq!(cleared.media_path, cleared.source_path);
    assert_eq!((cleared.width_px, cleared.height_px), (1280, 500));
    assert_eq!(library.document(&item.id).unwrap(), None);
    assert!(!item.bundle_path.join(EDITED_FILE).exists());
    assert!(!item.bundle_path.join(DOCUMENT_FILE).exists());
    assert_eq!(fs::read(&item.thumb_path).unwrap(), pristine_thumb);
    assert_eq!(
        fs::read(item.bundle_path.join(MANIFEST_FILE)).unwrap(),
        pristine_manifest
    );
    // And it can be pruned again.
    assert_eq!(library.prune_at(1, T0 + 30 * DAY).unwrap(), [item.id]);
}

#[test]
fn a_bundle_from_before_editing_reads_as_unedited() {
    let dir = tempfile::tempdir().unwrap();
    let id = "01M8Q57J0J7F7JAS3CWR0G5XNR";
    let bundle = bundle_path(&dir.path().join("Library"), id);
    fs::create_dir_all(&bundle).unwrap();
    let media = png(40, 30);
    fs::write(bundle.join(STILL_FILE), &media).unwrap();
    // A manifest exactly as the previous wave wrote it.
    let manifest = format!(
        r#"{{
  "version": 1,
  "id": "{id}",
  "kind": "still",
  "created_unix_ms": {T0},
  "width_px": 40,
  "height_px": 30,
  "scale": 1.0,
  "title": "Region capture",
  "source": {{
    "kind": "region",
    "display": 4
  }},
  "edited": false,
  "media": {{
    "file": "capture.png",
    "bytes": {}
  }}
}}
"#,
        media.len()
    );
    fs::write(bundle.join(MANIFEST_FILE), &manifest).unwrap();

    let library = open(dir.path());
    let item = library.get(id).unwrap();
    assert!(!item.edited);
    assert_eq!(item.media_path, bundle.join(STILL_FILE));
    assert_eq!(item.source_path, item.media_path);
    assert_eq!(library.document(id).unwrap(), None);
    // Reading it did not rewrite it.
    assert_eq!(
        fs::read_to_string(bundle.join(MANIFEST_FILE)).unwrap(),
        manifest
    );
    // And it can be edited.
    library.save_document(id, "{}", true).unwrap();
    assert!(library.get(id).unwrap().edited);
}
