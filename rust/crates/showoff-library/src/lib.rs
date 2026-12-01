//! The capture library: one bundle directory per capture, an SQLite index
//! that is only a cache of the bundles' manifests, thumbnails and retention
//! (spec sections 2.6 and 5.6).
//!
//! ```no_run
//! use showoff_library::{Library, NewStill, Query, Source, SourceKind};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let png: Vec<u8> = Vec::new();
//! let library = Library::open("/tmp/showoff-data")?;
//! let item = library.add_still(NewStill::from_png(png, 2.0, Source::new(SourceKind::Region)))?;
//! let page = library.list(&Query::default())?;
//! assert_eq!(page.items[0].id, item.id);
//! # Ok(()) }
//! ```

mod error;
mod index;
mod library;
mod manifest;
mod thumb;
mod types;

pub use error::LibraryError;
pub use library::import::{
    IMPORTED_VIDEO_STEM, ImportVideo, MEDIA_DIR, NewStoryboard, ORIGINAL_STEM, StoryboardContent,
    content_hash, copy_media,
};
pub use library::show::{NewShow, ShowContent};
pub use library::{INDEX_FILE_NAME, LIBRARY_DIR_NAME, Library, LibraryOptions, now_unix_ms};
pub use manifest::{
    BUNDLE_EXTENSION, DOCUMENT_FILE, EDITED_FILE, EditedRef, ExportedRef, INPUT_FILE,
    MANIFEST_FILE, MANIFEST_VERSION, Manifest, MediaRef, POSTER_FILE, PROJECT_FILE, SHOW_FILE,
    SHOW_LOG_FILE, SOURCES_DIR, STILL_FILE, THUMB_FILE, VIDEO_FILE, bundle_path,
    id_from_bundle_name, is_valid_id,
};
pub use thumb::{THUMB_MAX_PX, downscale, png_size, thumb_size, thumbnail_png};
pub use types::{
    DeleteMode, Disposal, Item, Kind, LibraryEvent, Listener, NewStill, NewVideo, Page, Query,
    Source, SourceKind, SyncReport, Tracks, VideoMeta, VideoState,
};
