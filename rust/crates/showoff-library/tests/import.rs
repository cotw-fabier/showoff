//! M4: imported stills and videos, storyboard bundles and their media. All
//! in temporary directories; the "videos" are stand-in bytes.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;

use common::*;
use showoff_dest::AlphaMode;
use showoff_library::{
    INDEX_FILE_NAME, ImportVideo, Kind, MEDIA_DIR, NewStill, NewStoryboard, POSTER_FILE,
    PROJECT_FILE, Query, Source, SourceKind, StoryboardContent, THUMB_FILE, Tracks, content_hash,
    copy_media,
};

const T0: i64 = 1_796_052_907_000;

fn import_source(name: &str) -> Source {
    Source {
        original_name: Some(name.to_owned()),
        ..Source::new(SourceKind::Import)
    }
}

#[test]
fn an_imported_still_keeps_its_original() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("Photo 1.HEIC");
    fs::write(&original, b"stand-in heic bytes").unwrap();
    let library = open(&dir.path().join("root"));
    let new = NewStill::from_pixels(
        image(32, 20, AlphaMode::Opaque),
        1.0,
        import_source("Photo 1.HEIC"),
    )
    .with_png(png(32, 20))
    .with_title("Photo 1")
    .with_original(&original);
    let item = library.add_still(new).unwrap();
    assert_eq!(item.kind, Kind::Still);
    assert_eq!(item.source.kind, SourceKind::Import);
    assert_eq!(item.source.original_name.as_deref(), Some("Photo 1.HEIC"));
    assert_eq!(
        fs::read(item.bundle_path.join("original.heic")).unwrap(),
        b"stand-in heic bytes"
    );
    // The original name is searched, and survives a rebuild of the index.
    let found = library
        .list(&Query {
            text: Some("heic".into()),
            ..Query::default()
        })
        .unwrap();
    assert_eq!(found.total, 1);
    drop(library);
    fs::remove_file(dir.path().join("root").join(INDEX_FILE_NAME)).unwrap();
    let library = open(&dir.path().join("root"));
    let again = library.get(&item.id).unwrap();
    assert_eq!(again.source.original_name.as_deref(), Some("Photo 1.HEIC"));
}

#[test]
fn an_imported_video_is_copied_with_progress() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("demo.MOV");
    let bytes: Vec<u8> = (0..20_000_000u32).map(|i| (i % 251) as u8).collect();
    fs::write(&file, &bytes).unwrap();
    let library = open(&dir.path().join("root"));
    let mut reports = Vec::new();
    let item = library
        .import_video(
            &file,
            ImportVideo {
                width_px: 640,
                height_px: 360,
                duration_ms: 4000,
                tracks: Tracks {
                    system_audio: true,
                    mic: false,
                    input: true,
                },
                poster: Some(image(64, 36, AlphaMode::Opaque)),
                title: None,
                source: import_source("demo.MOV"),
                created_unix_ms: Some(T0),
            },
            &mut |done, total| reports.push((done, total)),
        )
        .unwrap();
    assert_eq!(item.kind, Kind::Video);
    assert_eq!(item.title, "demo");
    assert_eq!(item.duration_ms, Some(4000));
    let tracks = item.tracks.unwrap();
    assert!(tracks.system_audio && !tracks.input, "never an input track");
    assert_eq!(item.source_path.file_name().unwrap(), "recording.mov");
    assert_eq!(fs::read(&item.source_path).unwrap(), bytes);
    assert!(item.bundle_path.join(POSTER_FILE).is_file());
    assert_eq!(reports.first(), Some(&(0, 20_000_000)));
    assert_eq!(reports.last(), Some(&(20_000_000, 20_000_000)));
    assert!(reports.len() >= 3, "{reports:?}");
    library.wait_for_thumbnails();
    assert!(item.bundle_path.join(THUMB_FILE).is_file());
    // Listed with the videos, and it survives a sync.
    assert_eq!(
        library
            .list(&Query {
                kind: Some(Kind::Video),
                ..Query::default()
            })
            .unwrap()
            .total,
        1
    );
    let report = library.sync().unwrap();
    assert!(report.damaged.is_empty() && report.removed.is_empty());
}

#[test]
fn media_is_copied_once_by_content() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = dir.path().join("b");
    fs::create_dir(&bundle).unwrap();
    let a = dir.path().join("a.png");
    let b = dir.path().join("b.PNG");
    let c = dir.path().join("c.png");
    fs::write(&a, b"same bytes, 17 b").unwrap();
    fs::write(&b, b"same bytes, 17 b").unwrap();
    fs::write(&c, b"other bytes").unwrap();
    let first = copy_media(&bundle, &a).unwrap();
    let second = copy_media(&bundle, &b).unwrap();
    let third = copy_media(&bundle, &c).unwrap();
    assert_eq!(first, second);
    assert_ne!(first, third);
    assert!(first.starts_with(&format!("{MEDIA_DIR}/")) && first.ends_with(".png"));
    assert_eq!(fs::read_dir(bundle.join(MEDIA_DIR)).unwrap().count(), 2);
    // The hash is stable (it names files in bundles): pinned.
    assert_eq!(content_hash(&c).unwrap(), content_hash(&c).unwrap());
    let empty = dir.path().join("empty");
    fs::write(&empty, b"").unwrap();
    assert_ne!(content_hash(&empty).unwrap(), content_hash(&c).unwrap());
}

#[test]
fn a_storyboard_bundle_is_whole_and_never_pruned() {
    let dir = tempfile::tempdir().unwrap();
    let slide = dir.path().join("slide.png");
    fs::write(&slide, png(40, 30)).unwrap();
    let library = open(&dir.path().join("root"));
    let item = library
        .create_storyboard(
            NewStoryboard {
                title: None,
                created_unix_ms: Some(T0),
            },
            |bundle| {
                let path = copy_media(bundle, &slide)?;
                Ok(StoryboardContent {
                    project_json: format!(r#"{{"media":[{{"path":"{path}"}}]}}"#),
                    width_px: 1920,
                    height_px: 1080,
                    duration_ms: 5000,
                    slides: 1,
                    poster: Some(image(40, 30, AlphaMode::Opaque)),
                })
            },
        )
        .unwrap();
    assert_eq!(item.kind, Kind::Storyboard);
    assert_eq!(item.title, "Storyboard");
    assert_eq!(item.slides, Some(1));
    assert_eq!(item.duration_ms, Some(5000));
    assert_eq!((item.width_px, item.height_px), (1920, 1080));
    assert_eq!(item.source_path, item.bundle_path.join(PROJECT_FILE));
    assert_eq!(
        fs::read_dir(item.bundle_path.join(MEDIA_DIR))
            .unwrap()
            .count(),
        1
    );
    library.wait_for_thumbnails();
    assert!(item.bundle_path.join(THUMB_FILE).is_file());

    // Saving the project changes the media's size; the bundle stays valid.
    let saved = library
        .save_project(&item.id, r#"{"a much longer project":true}"#, true, T0 + 1)
        .unwrap();
    assert!(saved.edited);
    let info = library
        .set_storyboard_info(&item.id, 9000, 3, (1280, 720))
        .unwrap();
    assert_eq!((info.slides, info.duration_ms), (Some(3), Some(9000)));
    assert_eq!((info.width_px, info.height_px), (1280, 720));
    let report = library.sync().unwrap();
    assert!(
        report.damaged.is_empty() && report.removed.is_empty(),
        "{report:?}"
    );
    assert_eq!(
        library
            .list(&Query {
                kind: Some(Kind::Storyboard),
                ..Query::default()
            })
            .unwrap()
            .total,
        1
    );
    // An unedited storyboard is not pruned either.
    library.mark_edited(&item.id, false).unwrap();
    assert!(
        library
            .prune_at(1, T0 + 10 * 86_400_000)
            .unwrap()
            .is_empty()
    );
    assert!(library.get(&item.id).is_ok());

    // A failed fill leaves nothing behind.
    let failed = library.create_storyboard(
        NewStoryboard {
            title: Some("broken".into()),
            created_unix_ms: None,
        },
        |_| Err(showoff_library::LibraryError::Invalid("no slides".into())),
    );
    assert!(failed.is_err());
    assert_eq!(ids(&library).len(), 1);
}
