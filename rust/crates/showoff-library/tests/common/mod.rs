//! Shared helpers. Every library here lives in a temp directory and unlinks
//! on delete, so no test touches the real library or the real Trash.
#![allow(dead_code, missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use showoff_dest::{AlphaMode, Format, Image, PixelFormat, encode};
use showoff_library::{
    DeleteMode, Library, LibraryEvent, LibraryOptions, NewStill, Source, SourceKind,
};

pub fn options(root: &Path) -> LibraryOptions {
    LibraryOptions::under(root).delete_mode(DeleteMode::Unlink)
}

pub fn open(root: &Path) -> Library {
    Library::open_with(options(root)).unwrap()
}

pub type Events = Arc<Mutex<Vec<LibraryEvent>>>;

pub fn open_listening(root: &Path) -> (Library, Events) {
    let events: Events = Arc::default();
    let sink = Arc::clone(&events);
    let listener = Arc::new(move |event| sink.lock().unwrap().push(event));
    (
        Library::open_with(options(root).listener(listener)).unwrap(),
        events,
    )
}

pub fn image(width: u32, height: u32, alpha: AlphaMode) -> Image {
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            data.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255]);
        }
    }
    Image::new(width, height, PixelFormat::Bgra8, alpha, data).unwrap()
}

pub fn png(width: u32, height: u32) -> Vec<u8> {
    encode(
        image(width, height, AlphaMode::Opaque).as_ref(),
        Format::Png,
        0,
    )
    .unwrap()
}

pub fn window(app: &str, title: &str) -> Source {
    Source {
        kind: SourceKind::Window,
        app: Some(app.to_owned()),
        window_title: Some(title.to_owned()),
        display: Some(1),
        original_name: None,
    }
}

/// A small still from `app` / `title`, made at `created_unix_ms`.
pub fn still(app: &str, title: &str, created_unix_ms: i64) -> NewStill {
    NewStill::from_png(png(16, 10), 2.0, window(app, title)).created_at(created_unix_ms)
}

pub fn ids(library: &Library) -> Vec<String> {
    let query = showoff_library::Query {
        limit: 10_000,
        ..Default::default()
    };
    library
        .list(&query)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect()
}

/// Copies a directory tree (to put a bundle somewhere behind the library's back).
pub fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
