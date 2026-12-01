//! Video bundles: begin, finish, recover, discard, the index fields and the
//! schema migration from M1. All in temporary directories; the media files
//! are stand-in bytes, not recordings.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;

use common::*;
use showoff_dest::AlphaMode;
use showoff_library::{
    DeleteMode, INDEX_FILE_NAME, INPUT_FILE, Kind, Library, LibraryError, LibraryOptions,
    MANIFEST_FILE, NewVideo, POSTER_FILE, PROJECT_FILE, Query, Source, SourceKind, THUMB_FILE,
    Tracks, VIDEO_FILE, VideoMeta, VideoState,
};

const T0: i64 = 1_796_052_907_000;

fn all() -> Query {
    Query {
        limit: 1000,
        ..Query::default()
    }
}

fn kind(kind: Kind) -> Query {
    Query {
        kind: Some(kind),
        ..all()
    }
}

fn text(words: &str) -> Query {
    Query {
        text: Some(words.to_owned()),
        ..all()
    }
}

fn tracks() -> Tracks {
    Tracks {
        system_audio: true,
        mic: false,
        input: true,
    }
}

fn new_video(app: &str, title: &str, at: i64) -> NewVideo {
    NewVideo::new(1920, 1080, 2.0, window(app, title)).created_at(at)
}

/// Starts a recording and writes stand-in media into its bundle.
fn recorded(library: &Library, app: &str, title: &str, at: i64) -> String {
    let (item, bundle) = library.begin_video(new_video(app, title, at)).unwrap();
    fs::write(bundle.join(VIDEO_FILE), vec![7u8; 4096]).unwrap();
    fs::write(bundle.join(INPUT_FILE), b"SOIT").unwrap();
    item.id
}

fn finished(library: &Library, app: &str, title: &str, at: i64) -> String {
    let id = recorded(library, app, title, at);
    library
        .finish_video(&id, VideoMeta::new(10_000, tracks()))
        .unwrap();
    id
}

#[test]
fn begin_video_makes_a_recording_bundle_that_is_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let (item, bundle) = library
        .begin_video(new_video("Safari", "Docs", T0))
        .unwrap();
    assert!(bundle.is_dir());
    assert_eq!(item.bundle_path, bundle);
    assert_eq!(item.kind, Kind::Video);
    assert_eq!(item.state, Some(VideoState::Recording));
    assert_eq!(item.source_path, bundle.join(VIDEO_FILE));
    assert_eq!(item.media_path, bundle.join(VIDEO_FILE));
    assert_eq!((item.width_px, item.height_px), (1920, 1080));
    assert_eq!(item.duration_ms, None);
    assert!(!item.recovered);
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(bundle.join(MANIFEST_FILE)).unwrap()).unwrap();
    assert_eq!(json["state"], "recording");
    assert_eq!(json["kind"], "video");
    assert_eq!(json["media"]["file"], VIDEO_FILE);

    // Not in any list, but `get` finds it before any media exists.
    assert_eq!(library.list(&all()).unwrap().total, 0);
    assert_eq!(
        library.get(&item.id).unwrap().state,
        Some(VideoState::Recording)
    );
    assert_eq!(
        library.unfinished().unwrap(),
        vec![(item.id.clone(), bundle.clone())]
    );

    // The media grows behind the library's back: never damaged, never listed.
    fs::write(bundle.join(VIDEO_FILE), vec![1u8; 1000]).unwrap();
    let report = library.sync().unwrap();
    assert!(report.damaged.is_empty());
    fs::write(bundle.join(VIDEO_FILE), vec![1u8; 5000]).unwrap();
    let report = library.sync().unwrap();
    assert!(report.damaged.is_empty() && report.removed.is_empty());
    assert_eq!(library.list(&all()).unwrap().total, 0);
    assert!(library.get(&item.id).is_ok());
}

#[test]
fn default_titles_say_recording() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let (item, _) = library
        .begin_video(NewVideo::new(10, 10, 1.0, Source::new(SourceKind::Region)))
        .unwrap();
    assert_eq!(item.title, "Region recording");
    let (item, _) = library
        .begin_video(new_video("Keynote", "Deck", T0).with_title("  My take  "))
        .unwrap();
    assert_eq!(item.title, "My take");
}

#[test]
fn finish_video_records_the_metadata_poster_and_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let id = recorded(&library, "Xcode", "Project", T0);
    let poster = image(1920, 1080, AlphaMode::Opaque);
    let item = library
        .finish_video(
            &id,
            VideoMeta::new(12_345, tracks())
                .with_markers(vec![1_000, 5_500])
                .with_poster(poster)
                .with_size(1918, 1080),
        )
        .unwrap();
    assert_eq!(item.state, Some(VideoState::Finished));
    assert_eq!(item.duration_ms, Some(12_345));
    assert_eq!(item.tracks, Some(tracks()));
    assert_eq!(item.markers, Some(vec![1_000, 5_500]));
    assert_eq!(item.bytes, 4096);
    assert_eq!((item.width_px, item.height_px), (1918, 1080));
    assert!(!item.recovered);
    assert!(item.bundle_path.join(POSTER_FILE).is_file());

    library.wait_for_thumbnails();
    let item = library.get(&id).unwrap();
    assert!(item.thumb_ready);
    assert_eq!(item.thumb_path, item.bundle_path.join(THUMB_FILE));
    let (w, h) = showoff_library::png_size(&fs::read(&item.thumb_path).unwrap()).unwrap();
    assert_eq!((w, h), (640, 360));

    let page = library.list(&all()).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0], item);
    assert!(library.unfinished().unwrap().is_empty());

    // Once finished it cannot be finished or recovered again.
    for result in [
        library.finish_video(&id, VideoMeta::new(1, tracks())),
        library.mark_recovered(&id, VideoMeta::new(1, tracks())),
    ] {
        assert!(matches!(result, Err(LibraryError::Invalid(_))));
    }
}

#[test]
fn finishing_without_media_fails_and_leaves_it_recording() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let (item, _) = library.begin_video(new_video("A", "B", T0)).unwrap();
    assert!(matches!(
        library.finish_video(&item.id, VideoMeta::new(1, tracks())),
        Err(LibraryError::Invalid(_))
    ));
    assert_eq!(
        library.get(&item.id).unwrap().state,
        Some(VideoState::Recording)
    );
    // A still is not a recording either.
    let still = library.add_still(still("A", "B", T0)).unwrap();
    assert!(matches!(
        library.finish_video(&still.id, VideoMeta::new(1, tracks())),
        Err(LibraryError::Invalid(_))
    ));
}

#[test]
fn a_recording_cut_off_by_a_crash_is_found_recovered_and_acknowledged() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let library = open(dir.path());
        recorded(&library, "Terminal", "build", T0)
        // The process "dies" here: the library is dropped, the manifest
        // still says recording.
    };
    let library = open(dir.path());
    let unfinished = library.unfinished().unwrap();
    assert_eq!(unfinished.len(), 1);
    assert_eq!(unfinished[0].0, id);
    assert_eq!(library.list(&all()).unwrap().total, 0);

    let item = library
        .mark_recovered(
            &id,
            VideoMeta::new(4_000, tracks()).with_poster(image(64, 36, AlphaMode::Opaque)),
        )
        .unwrap();
    assert_eq!(item.state, Some(VideoState::Recovered));
    assert!(item.recovered);
    assert_eq!(item.duration_ms, Some(4_000));
    assert!(library.unfinished().unwrap().is_empty());
    library.wait_for_thumbnails();
    let item = library.get(&id).unwrap();
    assert!(item.thumb_ready);
    assert_eq!(library.list(&all()).unwrap().items, vec![item.clone()]);

    let acked = library.ack_recovered(&id).unwrap();
    assert!(!acked.recovered);
    assert_eq!(acked.state, Some(VideoState::Recovered));
    // It survives a rebuild of the index from the bundles.
    library.rebuild().unwrap();
    assert!(!library.get(&id).unwrap().recovered);
}

#[test]
fn a_bundle_with_nothing_decodable_is_kept_as_recovered_with_zero_duration() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let (item, bundle) = library.begin_video(new_video("A", "B", T0)).unwrap();
    // No recording.mp4 at all (the crash came before the first fragment).
    let item = library
        .mark_recovered(&item.id, VideoMeta::new(0, Tracks::default()))
        .unwrap();
    assert_eq!(item.duration_ms, Some(0));
    assert!(item.recovered);
    assert!(!item.thumb_ready);
    assert_eq!(fs::metadata(bundle.join(VIDEO_FILE)).unwrap().len(), 0);
    assert_eq!(library.list(&all()).unwrap().total, 1);
    // Reopening keeps it (an empty media file matches the manifest).
    drop(library);
    let library = open(dir.path());
    assert_eq!(library.list(&all()).unwrap().total, 1);
}

#[test]
fn discard_unlinks_even_when_deletes_go_to_the_trash() {
    let dir = tempfile::tempdir().unwrap();
    let library =
        Library::open_with(LibraryOptions::under(dir.path()).delete_mode(DeleteMode::Trash))
            .unwrap();
    let (item, bundle) = library.begin_video(new_video("A", "B", T0)).unwrap();
    fs::write(bundle.join(VIDEO_FILE), b"partial").unwrap();
    library.discard(&item.id).unwrap();
    assert!(!bundle.exists());
    assert!(matches!(
        library.get(&item.id),
        Err(LibraryError::NotFound(_))
    ));
    assert!(matches!(
        library.discard(&item.id),
        Err(LibraryError::NotFound(_))
    ));
    assert!(matches!(
        library.discard("../x"),
        Err(LibraryError::InvalidId(_))
    ));
    // Nothing else is left in the library directory.
    let left: Vec<_> = fs::read_dir(library.library_dir()).unwrap().collect();
    assert!(left.is_empty());
}

#[test]
fn videos_are_searched_and_filtered_by_kind_beside_stills() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let still = library.add_still(still("Safari", "Docs page", T0)).unwrap();
    let video = finished(&library, "Safari", "Docs walkthrough", T0 + 1);
    let other = finished(&library, "Figma", "Mockups", T0 + 2);
    let ids = |q: &Query| -> Vec<String> {
        library
            .list(q)
            .unwrap()
            .items
            .into_iter()
            .map(|i| i.id)
            .collect()
    };
    assert_eq!(
        ids(&all()),
        vec![other.clone(), video.clone(), still.id.clone()]
    );
    assert_eq!(ids(&kind(Kind::Video)), vec![other.clone(), video.clone()]);
    assert_eq!(ids(&kind(Kind::Still)), vec![still.id.clone()]);
    assert_eq!(ids(&text("safari")), vec![video.clone(), still.id.clone()]);
    assert_eq!(ids(&text("walkthrough")), vec![video.clone()]);
    assert_eq!(
        ids(&Query {
            kind: Some(Kind::Video),
            ..text("figma")
        }),
        vec![other]
    );
    // Stills are unaffected by the video fields.
    let still = library.get(&still.id).unwrap();
    assert_eq!(still.state, None);
    assert_eq!(still.duration_ms, None);
    assert_eq!(still.tracks, None);
    assert_eq!(still.markers, None);
    assert!(!still.recovered);
}

#[test]
fn the_index_is_rebuilt_from_video_bundles() {
    let dir = tempfile::tempdir().unwrap();
    let (before, recording) = {
        let library = open(dir.path());
        let id = recorded(&library, "Mail", "Inbox", T0);
        library
            .finish_video(
                &id,
                VideoMeta::new(9_000, tracks()).with_markers(vec![3, 4]),
            )
            .unwrap();
        let (recording, _) = library.begin_video(new_video("X", "Y", T0 + 5)).unwrap();
        (library.list(&all()).unwrap().items, recording.id)
    };
    fs::remove_file(dir.path().join(INDEX_FILE_NAME)).unwrap();
    let library = open(dir.path());
    assert_eq!(library.list(&all()).unwrap().items, before);
    assert_eq!(
        library.get(&recording).unwrap().state,
        Some(VideoState::Recording)
    );
    let report = library.rebuild().unwrap();
    assert_eq!(report.total, 2);
    assert_eq!(library.list(&all()).unwrap().items, before);
}

#[test]
fn prune_never_takes_a_recording_in_progress() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let (recording, _) = library.begin_video(new_video("A", "B", T0)).unwrap();
    let old = finished(&library, "A", "old", T0);
    let removed = library.prune_at(1, T0 + 10 * 86_400_000).unwrap();
    assert_eq!(removed, vec![old]);
    assert!(library.get(&recording.id).is_ok());
}

/// The M1 index (schema 2) is migrated in place: its rows survive (a title
/// changed only in the index proves no rebuild happened) and gain the video
/// columns with still defaults.
#[test]
fn an_m1_index_is_migrated_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let library = open(dir.path());
        library.add_still(still("Notes", "list", T0)).unwrap().id
    };
    let index = dir.path().join(INDEX_FILE_NAME);
    {
        let conn = rusqlite::Connection::open(&index).unwrap();
        for column in [
            "state",
            "duration_ms",
            "recovered",
            "track_system_audio",
            "track_mic",
            "track_input",
            "markers",
            "edited_unix_ms",
            "exported_path",
            "exported_unix_ms",
            "original_name",
            "slides",
            "scenes",
        ] {
            conn.execute_batch(&format!("ALTER TABLE captures DROP COLUMN {column}"))
                .unwrap();
        }
        conn.execute("UPDATE captures SET title = 'kept from the index'", [])
            .unwrap();
        conn.pragma_update(None, "user_version", 2).unwrap();
    }
    let library = open(dir.path());
    let item = library.get(&id).unwrap();
    assert_eq!(item.title, "kept from the index");
    assert_eq!(item.state, None);
    assert!(!item.recovered);
    drop(library);
    let conn = rusqlite::Connection::open(&index).unwrap();
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 6);

    // An index of an unknown schema is rebuilt from the bundles instead.
    conn.execute("UPDATE captures SET title = 'stale'", [])
        .unwrap();
    conn.pragma_update(None, "user_version", 1).unwrap();
    drop(conn);
    let library = open(dir.path());
    assert_eq!(library.get(&id).unwrap().title, "Notes: list");
}

/// The video editor's bundle fields (M3): the project, its edit time, the
/// edited poster and the latest export, kept through a rebuild.
#[test]
fn a_video_project_poster_and_export_are_stored() {
    let dir = tempfile::tempdir().unwrap();
    let library = open(dir.path());
    let id = finished(&library, "Mail", "Inbox", T0);
    assert_eq!(library.project(&id).unwrap(), None);
    let item = library
        .save_project(&id, r#"{"version":1}"#, true, T0 + 100)
        .unwrap();
    assert!(item.edited);
    assert_eq!(item.edited_unix_ms, Some(T0 + 100));
    assert_eq!(item.media_path, item.bundle_path.join(VIDEO_FILE));
    assert_eq!(
        library.project(&id).unwrap().as_deref(),
        Some(r#"{"version":1}"#)
    );
    assert!(item.bundle_path.join(PROJECT_FILE).is_file());

    let pixels = image(64, 36, AlphaMode::Opaque);
    let png = png(64, 36);
    let item = library
        .set_video_poster(&id, &png, pixels.as_ref())
        .unwrap();
    assert!(item.thumb_ready);
    assert_eq!(fs::read(item.bundle_path.join(POSTER_FILE)).unwrap(), png);

    let out = dir.path().join("out.mp4");
    let item = library.set_exported(&id, &out, T0 + 200).unwrap();
    assert_eq!(item.exported, Some((out.clone(), T0 + 200)));

    // Not for stills.
    let still_id = library.add_still(still("Notes", "list", T0)).unwrap().id;
    assert!(library.save_project(&still_id, "{}", true, T0).is_err());

    // A rebuild from the manifests keeps it all.
    drop(library);
    fs::remove_file(dir.path().join(INDEX_FILE_NAME)).unwrap();
    let library = open(dir.path());
    let item = library.get(&id).unwrap();
    assert!(item.edited);
    assert_eq!(item.edited_unix_ms, Some(T0 + 100));
    assert_eq!(item.exported, Some((out, T0 + 200)));
}

/// An M2 index (schema 3) gains the M3 columns in place.
#[test]
fn an_m2_index_is_migrated_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let library = open(dir.path());
        finished(&library, "Mail", "Inbox", T0)
    };
    let index = dir.path().join(INDEX_FILE_NAME);
    {
        let conn = rusqlite::Connection::open(&index).unwrap();
        for column in [
            "edited_unix_ms",
            "exported_path",
            "exported_unix_ms",
            "original_name",
            "slides",
            "scenes",
        ] {
            conn.execute_batch(&format!("ALTER TABLE captures DROP COLUMN {column}"))
                .unwrap();
        }
        conn.execute("UPDATE captures SET title = 'kept from the index'", [])
            .unwrap();
        conn.pragma_update(None, "user_version", 3).unwrap();
    }
    let library = open(dir.path());
    let item = library.get(&id).unwrap();
    assert_eq!(item.title, "kept from the index");
    assert_eq!(item.edited_unix_ms, None);
    assert_eq!(item.exported, None);
}

/// An M3 index (schema 4) gains the M4 columns in place.
#[test]
fn an_m3_index_is_migrated_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let library = open(dir.path());
        finished(&library, "Mail", "Inbox", T0)
    };
    let index = dir.path().join(INDEX_FILE_NAME);
    {
        let conn = rusqlite::Connection::open(&index).unwrap();
        for column in ["original_name", "slides", "scenes"] {
            conn.execute_batch(&format!("ALTER TABLE captures DROP COLUMN {column}"))
                .unwrap();
        }
        conn.execute("UPDATE captures SET title = 'kept from the index'", [])
            .unwrap();
        conn.pragma_update(None, "user_version", 4).unwrap();
    }
    let library = open(dir.path());
    let item = library.get(&id).unwrap();
    assert_eq!(item.title, "kept from the index");
    assert_eq!(item.source.original_name, None);
    assert_eq!(item.slides, None);
}

/// An M4 index (schema 5) gains the M5 column in place.
#[test]
fn an_m4_index_is_migrated_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let id = {
        let library = open(dir.path());
        finished(&library, "Mail", "Inbox", T0)
    };
    let index = dir.path().join(INDEX_FILE_NAME);
    {
        let conn = rusqlite::Connection::open(&index).unwrap();
        conn.execute_batch("ALTER TABLE captures DROP COLUMN scenes")
            .unwrap();
        conn.execute("UPDATE captures SET title = 'kept from the index'", [])
            .unwrap();
        conn.pragma_update(None, "user_version", 5).unwrap();
    }
    let library = open(dir.path());
    let item = library.get(&id).unwrap();
    assert_eq!(item.title, "kept from the index");
    assert_eq!(item.scenes, None);
}
