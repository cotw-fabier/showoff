//! The seams between the core and the crates that do the work.
//!
//! The core owns the orchestration (what a capture does after the pixels
//! exist, which events go out, where settings apply); these traits are what
//! it needs from capture, the library and the destinations. [`crate::real`]
//! implements them over `showoff-capture`, `showoff-library` and
//! `showoff-dest`; [`Unsupported`] stands in where there is nothing; tests
//! plug in fakes.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use showoff_dest::Image;
use showoff_types::{
    CaptureItem, CaptureSource, ContentReply, CoreError, ErrorCode, LibraryListReply,
    LibraryListRequest, Permission, Rect, StillFormat,
};

use crate::surface::RetainedSurface;

/// A boxed future, so the service traits stay object-safe.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A capture target with `last_region` already resolved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StillTarget {
    /// A whole display.
    Display {
        /// The display id.
        display: u32,
    },
    /// Part of a display, in display-local points.
    Region {
        /// The display id.
        display: u32,
        /// The part.
        rect: Rect,
    },
    /// One window.
    Window {
        /// The window id.
        window: u32,
    },
}

/// A captured still, before it is in the library.
#[derive(Debug, Clone)]
pub struct Still {
    /// The pixels, with their alpha mode and colour profile set.
    pub image: Image,
    /// Pixels per point.
    pub scale: f64,
    /// What it is a picture of.
    pub source: CaptureSource,
}

/// A display still as a surface, for the overlay's magnifier.
pub struct Snapshot {
    /// The retained surface.
    pub surface: Box<dyn RetainedSurface>,
    /// Width in pixels.
    pub width_px: u32,
    /// Height in pixels.
    pub height_px: u32,
}

/// What the core needs from `showoff-capture`.
pub trait CaptureService: Send + Sync + 'static {
    /// The Screen Recording permission, without prompting.
    fn permission_status(&self) -> BoxFuture<'_, Result<Permission, CoreError>>;
    /// Ask for the Screen Recording permission.
    fn request_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>>;
    /// Displays and capturable windows. Also warms whatever makes the next
    /// still fast.
    fn content(&self) -> BoxFuture<'_, Result<ContentReply, CoreError>>;
    /// A still of a display as a surface.
    fn snapshot(&self, display: u32) -> BoxFuture<'_, Result<Snapshot, CoreError>>;
    /// A still of a target as pixels.
    fn still(&self, target: StillTarget) -> BoxFuture<'_, Result<Still, CoreError>>;
}

/// What the core needs from `showoff-library`.
pub trait LibraryService: Send + Sync + 'static {
    /// Open the library now rather than at first use.
    fn warm(&self) -> BoxFuture<'_, Result<(), CoreError>>;
    /// Use another directory for the bundles from now on.
    fn relocate(&self, library_dir: PathBuf) -> BoxFuture<'_, Result<(), CoreError>>;
    /// Store a still as a new bundle. `png` is the encoding of
    /// `still.image`, so nothing is encoded twice.
    fn add_still(
        &self,
        still: Still,
        png: Arc<[u8]>,
        created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>>;
    /// A page of captures, newest first.
    fn list(
        &self,
        request: LibraryListRequest,
    ) -> BoxFuture<'_, Result<LibraryListReply, CoreError>>;
    /// One capture; `NotFound` if there is none.
    fn get(&self, id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>>;
    /// Delete a capture; `NotFound` if there is none.
    fn delete(&self, id: String) -> BoxFuture<'_, Result<(), CoreError>>;
    /// Delete unedited captures older than `retention_days`; the ids removed.
    fn prune(&self, retention_days: u32) -> BoxFuture<'_, Result<Vec<String>, CoreError>>;
    /// The capture's saved annotation document (JSON), if it has one.
    fn document(&self, id: String) -> BoxFuture<'_, Result<Option<String>, CoreError>>;
    /// Save the capture's annotation document. `edited` says whether the
    /// document changes the picture; the capture is marked accordingly.
    fn save_document(
        &self,
        id: String,
        json: String,
        edited: bool,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>>;
    /// Store the edited picture and make the thumbnail from it. `png` is the
    /// encoding of `image`. The item returned shows the edited picture.
    fn set_edited(
        &self,
        id: String,
        image: Image,
        png: Arc<[u8]>,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>>;
    /// Return the capture to what was captured: no document, no edited
    /// picture, the thumbnail of the source.
    fn clear_edits(&self, id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>>;
}

/// What the core needs from `showoff-dest`. Encoding is not here: it is a
/// pure function the core calls itself.
pub trait ExportService: Send + Sync + 'static {
    /// Replace the clipboard with an encoded image and, when `file` is
    /// given, a reference to the saved file that holds it.
    fn copy_image(
        &self,
        format: StillFormat,
        bytes: Arc<[u8]>,
        file: Option<PathBuf>,
    ) -> BoxFuture<'_, Result<(), CoreError>>;
    /// Write a new file in `dir`, named from the capture time, never
    /// replacing one. Returns its path.
    fn save_new(
        &self,
        dir: PathBuf,
        format: StillFormat,
        bytes: Arc<[u8]>,
        created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>>;
    /// Write exactly `path`, replacing what is there.
    fn save_to(&self, path: PathBuf, bytes: Arc<[u8]>) -> BoxFuture<'_, Result<(), CoreError>>;
    /// Show a file or directory in Finder.
    fn reveal(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>>;
}

/// The services a core runs on.
#[derive(Clone)]
pub struct Services {
    /// Capture.
    pub capture: Arc<dyn CaptureService>,
    /// The library.
    pub library: Arc<dyn LibraryService>,
    /// Destinations.
    pub export: Arc<dyn ExportService>,
}

impl Services {
    /// Every service answers `unsupported`.
    pub fn unsupported() -> Self {
        Self {
            capture: Arc::new(Unsupported),
            library: Arc::new(Unsupported),
            export: Arc::new(Unsupported),
        }
    }
}

/// Stands in for a service that is not available: every method fails with
/// `unsupported`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unsupported;

fn unsupported<T: Send + 'static>(what: &'static str) -> BoxFuture<'static, Result<T, CoreError>> {
    Box::pin(async move {
        Err(CoreError::new(
            ErrorCode::Unsupported,
            format!("{what} is not available in this build"),
        ))
    })
}

impl CaptureService for Unsupported {
    fn permission_status(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        unsupported("permission status")
    }
    fn request_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        unsupported("permission request")
    }
    fn content(&self) -> BoxFuture<'_, Result<ContentReply, CoreError>> {
        unsupported("capture")
    }
    fn snapshot(&self, _display: u32) -> BoxFuture<'_, Result<Snapshot, CoreError>> {
        unsupported("capture")
    }
    fn still(&self, _target: StillTarget) -> BoxFuture<'_, Result<Still, CoreError>> {
        unsupported("capture")
    }
}

impl LibraryService for Unsupported {
    fn warm(&self) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("the library")
    }
    fn relocate(&self, _library_dir: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("the library")
    }
    fn add_still(
        &self,
        _still: Still,
        _png: Arc<[u8]>,
        _created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    fn list(
        &self,
        _request: LibraryListRequest,
    ) -> BoxFuture<'_, Result<LibraryListReply, CoreError>> {
        unsupported("the library")
    }
    fn get(&self, _id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    fn delete(&self, _id: String) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("the library")
    }
    fn prune(&self, _retention_days: u32) -> BoxFuture<'_, Result<Vec<String>, CoreError>> {
        unsupported("the library")
    }
    fn document(&self, _id: String) -> BoxFuture<'_, Result<Option<String>, CoreError>> {
        unsupported("the library")
    }
    fn save_document(
        &self,
        _id: String,
        _json: String,
        _edited: bool,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    fn set_edited(
        &self,
        _id: String,
        _image: Image,
        _png: Arc<[u8]>,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    fn clear_edits(&self, _id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
}

impl ExportService for Unsupported {
    fn copy_image(
        &self,
        _format: StillFormat,
        _bytes: Arc<[u8]>,
        _file: Option<PathBuf>,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("the clipboard")
    }
    fn save_new(
        &self,
        _dir: PathBuf,
        _format: StillFormat,
        _bytes: Arc<[u8]>,
        _created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        unsupported("export")
    }
    fn save_to(&self, _path: PathBuf, _bytes: Arc<[u8]>) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("export")
    }
    fn reveal(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("reveal")
    }
}
