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
    LibraryListRequest, Permission, RecordedTracks, Rect, StillFormat, TextLine,
};

use crate::recorder::RecorderService;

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
    /// A still of a target as pixels, with the system pointer drawn in
    /// when `cursor`.
    fn still(&self, target: StillTarget, cursor: bool) -> BoxFuture<'_, Result<Still, CoreError>>;
}

/// A picture to read text from.
#[derive(Debug, Clone)]
pub enum TextImage {
    /// Captured pixels.
    Pixels(Image),
    /// An image file's bytes (a library still's PNG).
    Encoded(Arc<[u8]>),
}

/// What the core needs from `showoff-ocr`.
pub trait TextService: Send + Sync + 'static {
    /// Whether this platform can read text at all. When false, `recognize`
    /// fails with `unsupported` and the core does not capture for it.
    fn available(&self) -> bool {
        true
    }
    /// The lines of text in `image`, top to bottom then left to right; none
    /// is not an error. Never logs the text.
    fn recognize(&self, image: TextImage) -> BoxFuture<'_, Result<Vec<TextLine>, CoreError>>;
}

/// A recording about to start, for its bundle.
#[derive(Debug, Clone, PartialEq)]
pub struct NewVideo {
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// Pixels per point.
    pub scale: f64,
    /// What is recorded.
    pub source: CaptureSource,
    /// Start time.
    pub created_unix_ms: u64,
}

/// What is known about a recording once finished or recovered.
#[derive(Debug, Clone)]
pub struct VideoMeta {
    /// Length in ms.
    pub duration_ms: u64,
    /// Tracks besides video.
    pub tracks: RecordedTracks,
    /// Markers in ms of video time.
    pub markers: Vec<u64>,
    /// The poster frame.
    pub poster: Option<Image>,
    /// The final pixel size, when known.
    pub size_px: Option<(u32, u32)>,
}

/// An imported video, probed, for its bundle (M4).
#[derive(Debug, Clone)]
pub struct ImportedVideo {
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// Length in ms.
    pub duration_ms: u64,
    /// Whether it has sound.
    pub audio: bool,
    /// The poster frame.
    pub poster: Option<Image>,
    /// Its title (the file's name).
    pub title: String,
    /// Kind `import` with `original_name`.
    pub source: CaptureSource,
    /// Import time.
    pub created_unix_ms: u64,
}

/// Told `(bytes_done, bytes_total)` while a file is copied.
pub type CopyProgress = Box<dyn FnMut(u64, u64) + Send>;

/// What a new storyboard's bundle holds, made by [`StoryboardFill`].
#[derive(Debug, Clone)]
pub struct StoryboardFilled {
    /// `project.json`.
    pub project_json: String,
    /// The output size.
    pub size_px: (u32, u32),
    /// Its length in ms.
    pub duration_ms: u64,
    /// How many slides.
    pub slides: u32,
    /// The poster (its first slide).
    pub poster: Option<Image>,
}

/// Fills a new storyboard bundle (given its directory): copies the slides'
/// files in and returns the document. Runs on a blocking thread.
pub type StoryboardFill =
    Box<dyn FnOnce(&std::path::Path) -> Result<StoryboardFilled, CoreError> + Send>;

/// What a new show's bundle holds, made by [`ShowFill`] (M5).
#[derive(Debug, Clone)]
pub struct ShowFilled {
    /// `show.json`.
    pub plan_json: String,
    /// The output size.
    pub size_px: (u32, u32),
    /// How many scenes.
    pub scenes: u32,
    /// The poster (its first scene).
    pub poster: Option<Image>,
}

/// Fills a new show bundle (given its directory): copies the scenes'
/// files in and returns the plan. Runs on a blocking thread.
pub type ShowFill = Box<dyn FnOnce(&std::path::Path) -> Result<ShowFilled, CoreError> + Send>;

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
    /// Create a recording's bundle (state `recording`): the item and the
    /// bundle directory.
    fn begin_video(
        &self,
        _video: NewVideo,
    ) -> BoxFuture<'_, Result<(CaptureItem, PathBuf), CoreError>> {
        unsupported("the library")
    }
    /// A recording stopped normally.
    fn finish_video(
        &self,
        _id: String,
        _meta: VideoMeta,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// A recording finished by crash recovery.
    fn mark_recovered(
        &self,
        _id: String,
        _meta: VideoMeta,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// Clear the `recovered` flag.
    fn ack_recovered(&self, _id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// Bundles still in state `recording`.
    fn unfinished(&self) -> BoxFuture<'_, Result<Vec<(String, PathBuf)>, CoreError>> {
        unsupported("the library")
    }
    /// Remove a capture from disk at once (not to the Trash).
    fn discard(&self, _id: String) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("the library")
    }
    /// A recording's saved video document (`project.json`), if it has one.
    fn project(&self, _id: String) -> BoxFuture<'_, Result<Option<String>, CoreError>> {
        unsupported("the library")
    }
    /// Save a recording's video document; `edited` says whether it differs
    /// from the fresh one; `changed_unix_ms` is when it last changed.
    fn save_project(
        &self,
        _id: String,
        _json: String,
        _edited: bool,
        _changed_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// Replace a recording's poster with a frame of the edited timeline and
    /// make the thumbnail from it. `png` is the encoding of `image`.
    fn set_video_poster(
        &self,
        _id: String,
        _image: Image,
        _png: Arc<[u8]>,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// Record the latest export of an edited video.
    fn set_exported(
        &self,
        _id: String,
        _path: PathBuf,
        _unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// Store an imported image as a still, keeping `original` beside it.
    fn import_still(
        &self,
        _still: Still,
        _png: Arc<[u8]>,
        _original: PathBuf,
        _title: String,
        _created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// Copy an imported video into a new finished video bundle.
    fn import_video(
        &self,
        _file: PathBuf,
        _video: ImportedVideo,
        _progress: CopyProgress,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// Make a storyboard bundle; `fill` copies the slides in.
    fn create_storyboard(
        &self,
        _title: Option<String>,
        _created_unix_ms: u64,
        _fill: StoryboardFill,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// A storyboard's length, slide count and output size changed.
    fn set_storyboard_info(
        &self,
        _id: String,
        _duration_ms: u64,
        _slides: u32,
        _size_px: (u32, u32),
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// Make a show bundle; `fill` copies the scenes in (M5).
    fn create_show(
        &self,
        _title: Option<String>,
        _created_unix_ms: u64,
        _fill: ShowFill,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// A show's plan (`show.json`).
    fn show_plan(&self, _id: String) -> BoxFuture<'_, Result<String, CoreError>> {
        unsupported("the library")
    }
    /// Save a show's plan, scene count and output size; a `poster`
    /// replaces the poster and thumbnail.
    fn save_show_plan(
        &self,
        _id: String,
        _json: String,
        _scenes: u32,
        _size_px: (u32, u32),
        _poster: Option<Image>,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// A show was recorded: its `project.json`, length and size.
    fn set_show_recorded(
        &self,
        _id: String,
        _project_json: String,
        _duration_ms: u64,
        _size_px: (u32, u32),
        _changed_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
    /// A recorded show's length and size changed.
    fn set_show_info(
        &self,
        _id: String,
        _duration_ms: u64,
        _size_px: (u32, u32),
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        unsupported("the library")
    }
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
    /// Open a file in its default app.
    fn open(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>>;
    /// Replace the clipboard with a reference to a file.
    fn copy_file(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("the clipboard")
    }
    /// Replace the clipboard with plain text.
    fn copy_text(&self, _text: String) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("the clipboard")
    }
    /// Copy `source` into `dir` under a new name from the capture time, with
    /// `source`'s extension. Returns the new path.
    fn save_file_copy(
        &self,
        _dir: PathBuf,
        _source: PathBuf,
        _created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        unsupported("export")
    }
    /// Copy `source` to exactly `path`, replacing what is there.
    fn copy_file_to(
        &self,
        _source: PathBuf,
        _path: PathBuf,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("export")
    }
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
    /// Recording.
    pub recorder: Arc<dyn RecorderService>,
    /// The video editor's engine side.
    pub video: Arc<dyn crate::video_backend::VideoBackend>,
    /// The microphone, for voiceover and narration (M4).
    pub mic: Arc<dyn crate::mic::MicService>,
    /// Recording a show's live sources (M5).
    pub show: Arc<dyn crate::show_backend::ShowRecorderService>,
    /// The screen under live annotation: windows, the lens stream (M6).
    pub live: Arc<dyn crate::live_screen::LiveScreen>,
    /// Reading text in a picture (wave 20261203081857).
    pub text: Arc<dyn TextService>,
}

impl Services {
    /// Every service answers `unsupported`.
    pub fn unsupported() -> Self {
        Self {
            capture: Arc::new(Unsupported),
            library: Arc::new(Unsupported),
            export: Arc::new(Unsupported),
            recorder: Arc::new(crate::recorder::Unsupported),
            video: Arc::new(crate::video_backend::UnsupportedVideo),
            mic: Arc::new(crate::mic::NoMic),
            show: Arc::new(crate::show_backend::UnsupportedShow),
            live: Arc::new(crate::live_screen::NoScreen),
            text: Arc::new(Unsupported),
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
    fn still(
        &self,
        _target: StillTarget,
        _cursor: bool,
    ) -> BoxFuture<'_, Result<Still, CoreError>> {
        unsupported("capture")
    }
}

impl TextService for Unsupported {
    fn available(&self) -> bool {
        false
    }
    fn recognize(&self, _image: TextImage) -> BoxFuture<'_, Result<Vec<TextLine>, CoreError>> {
        unsupported("text recognition")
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
    fn open(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("open")
    }
}
