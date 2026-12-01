//! The library's public data types. Field names follow the wave contract's
//! `CaptureItem` where they overlap.

use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use showoff_dest::Image;

/// Still or video.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A screenshot.
    Still,
    /// A recording (M2), or an imported video (M4).
    Video,
    /// A storyboard (M4): `project.json` and the slides' files in `media/`.
    Storyboard,
    /// A live show (M5): `show.json` (the plan), the slides' and clips'
    /// files in `media/`, and once recorded `project.json`, `sources/` and
    /// `show.log`.
    Show,
}

impl Kind {
    /// The contract's name: `still`, `video`, `storyboard` or `show`.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Still => "still",
            Kind::Video => "video",
            Kind::Storyboard => "storyboard",
            Kind::Show => "show",
        }
    }

    /// Parses the contract's name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "still" => Some(Kind::Still),
            "video" => Some(Kind::Video),
            "storyboard" => Some(Kind::Storyboard),
            "show" => Some(Kind::Show),
            _ => None,
        }
    }
}

/// Where a video bundle is in its life (`manifest.json` `state`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VideoState {
    /// Being recorded, or the app died while it was: the media is still
    /// growing (or was cut off) and its size is not yet known.
    Recording,
    /// Stopped normally and finalised.
    Finished,
    /// Finished by crash recovery after the app died mid-recording.
    Recovered,
}

impl VideoState {
    /// The manifest's name: `recording`, `finished` or `recovered`.
    pub fn as_str(self) -> &'static str {
        match self {
            VideoState::Recording => "recording",
            VideoState::Finished => "finished",
            VideoState::Recovered => "recovered",
        }
    }

    /// Parses the manifest's name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "recording" => Some(VideoState::Recording),
            "finished" => Some(VideoState::Finished),
            "recovered" => Some(VideoState::Recovered),
            _ => None,
        }
    }
}

/// Which tracks a recording has besides its video.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tracks {
    /// System audio (stereo AAC).
    pub system_audio: bool,
    /// Microphone (mono AAC).
    pub mic: bool,
    /// The input track, `input.soit`.
    pub input: bool,
}

/// What was captured.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    /// A whole display.
    Display,
    /// A dragged region.
    Region,
    /// One window.
    Window,
    /// A file imported from disk (M4), or a storyboard made of items.
    Import,
}

impl SourceKind {
    /// The contract's name.
    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Display => "display",
            SourceKind::Region => "region",
            SourceKind::Window => "window",
            SourceKind::Import => "import",
        }
    }

    /// Parses the contract's name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "display" => Some(SourceKind::Display),
            "region" => Some(SourceKind::Region),
            "window" => Some(SourceKind::Window),
            "import" => Some(SourceKind::Import),
            _ => None,
        }
    }
}

/// Where a capture came from. `app` and `window_title` are searched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// Display, region or window.
    pub kind: SourceKind,
    /// The application's name, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// The window's title, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    /// The display id, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<u32>,
    /// The imported file's name, for an import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_name: Option<String>,
}

impl Source {
    /// A source of the given kind with nothing else known.
    pub fn new(kind: SourceKind) -> Self {
        Self {
            kind,
            app: None,
            window_title: None,
            display: None,
            original_name: None,
        }
    }
}

/// One capture as the library reports it (the contract's `CaptureItem`,
/// plus `thumb_ready`).
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Sorts by creation time (a ULID).
    pub id: String,
    /// Still or video.
    pub kind: Kind,
    /// When the capture was made.
    pub created_unix_ms: i64,
    /// Width in pixels of the picture at `media_path`.
    pub width_px: u32,
    /// Height in pixels of the picture at `media_path`.
    pub height_px: u32,
    /// Pixels per point of the captured display.
    pub scale: f64,
    /// Display title.
    pub title: String,
    /// What was captured.
    pub source: Source,
    /// The bundle directory.
    pub bundle_path: PathBuf,
    /// The picture to show: the edited image when the capture is edited and
    /// has one, otherwise the source media.
    pub media_path: PathBuf,
    /// The source media inside the bundle: what was captured. Editing never
    /// changes it.
    pub source_path: PathBuf,
    /// Where the thumbnail is, or will be once `thumb_ready`.
    pub thumb_path: PathBuf,
    /// Whether the thumbnail file exists yet.
    pub thumb_ready: bool,
    /// Whether the user has edited this capture (protects it from pruning).
    pub edited: bool,
    /// Size of the source media in bytes (0 while recording).
    pub bytes: u64,
    /// Videos: recording, finished or recovered. `None` for stills.
    pub state: Option<VideoState>,
    /// Videos: length in ms, once finished or recovered.
    pub duration_ms: Option<u64>,
    /// A recording finished by crash recovery that the user has not yet
    /// acknowledged. Always false for stills.
    pub recovered: bool,
    /// Videos: the tracks besides video, once finished or recovered.
    pub tracks: Option<Tracks>,
    /// Videos: marker times in ms of video time.
    pub markers: Option<Vec<u64>>,
    /// When the edit document last changed.
    pub edited_unix_ms: Option<i64>,
    /// Videos: the latest export of the edited video and when it finished.
    pub exported: Option<(PathBuf, i64)>,
    /// Storyboards: how many slides.
    pub slides: Option<u32>,
    /// Shows: how many scenes.
    pub scenes: Option<u32>,
}

/// A still to add. Give the encoded PNG, the pixels, or both.
///
/// With both, nothing is encoded or decoded twice: the PNG is written as it
/// is and the thumbnail is scaled from the pixels. With pixels only the
/// library encodes the PNG; with a PNG only the thumbnail is made by decoding
/// it in the background.
#[derive(Clone, Debug)]
pub struct NewStill {
    /// The encoded capture.
    pub png: Option<Arc<[u8]>>,
    /// The raw capture.
    pub pixels: Option<Image>,
    /// Pixels per point of the captured display.
    pub scale: f64,
    /// Title; derived from the source when absent.
    pub title: Option<String>,
    /// What was captured.
    pub source: Source,
    /// Capture time; now when absent.
    pub created_unix_ms: Option<i64>,
    /// An imported file to keep in the bundle as `original.<ext>` (M4).
    pub original: Option<PathBuf>,
}

impl NewStill {
    /// A still held as pixels.
    pub fn from_pixels(pixels: Image, scale: f64, source: Source) -> Self {
        Self {
            png: None,
            pixels: Some(pixels),
            scale,
            title: None,
            source,
            created_unix_ms: None,
            original: None,
        }
    }

    /// A still already encoded as PNG.
    pub fn from_png(png: impl Into<Arc<[u8]>>, scale: f64, source: Source) -> Self {
        Self {
            png: Some(png.into()),
            pixels: None,
            scale,
            title: None,
            source,
            created_unix_ms: None,
            original: None,
        }
    }

    /// Keeps `file` in the bundle as `original.<ext>` (an import).
    pub fn with_original(mut self, file: impl Into<PathBuf>) -> Self {
        self.original = Some(file.into());
        self
    }

    /// Adds the PNG encoding of the pixels already given.
    pub fn with_png(mut self, png: impl Into<Arc<[u8]>>) -> Self {
        self.png = Some(png.into());
        self
    }

    /// Sets the title.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the capture time.
    pub fn created_at(mut self, unix_ms: i64) -> Self {
        self.created_unix_ms = Some(unix_ms);
        self
    }
}

/// A video about to be recorded: what is known at `record.start`.
#[derive(Clone, Debug, PartialEq)]
pub struct NewVideo {
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// Pixels per point of the recorded display.
    pub scale: f64,
    /// Title; derived from the source when absent.
    pub title: Option<String>,
    /// What is recorded.
    pub source: Source,
    /// Start time; now when absent.
    pub created_unix_ms: Option<i64>,
}

impl NewVideo {
    /// A video of this pixel size and scale.
    pub fn new(width_px: u32, height_px: u32, scale: f64, source: Source) -> Self {
        Self {
            width_px,
            height_px,
            scale,
            title: None,
            source,
            created_unix_ms: None,
        }
    }

    /// Sets the title.
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Sets the start time.
    pub fn created_at(mut self, unix_ms: i64) -> Self {
        self.created_unix_ms = Some(unix_ms);
        self
    }
}

/// What is known about a recording once it is finished or recovered.
#[derive(Clone, Debug)]
pub struct VideoMeta {
    /// Length in ms (pauses excluded). 0 for a recovered bundle with
    /// nothing decodable.
    pub duration_ms: u64,
    /// Tracks besides video.
    pub tracks: Tracks,
    /// Marker times in ms of video time.
    pub markers: Vec<u64>,
    /// A frame to show: written as `poster.png`, and the thumbnail is made
    /// from it.
    pub poster: Option<Image>,
    /// The video's pixel size, if it differs from what `begin_video` was
    /// told.
    pub size_px: Option<(u32, u32)>,
}

impl VideoMeta {
    /// Duration and tracks; no markers, no poster.
    pub fn new(duration_ms: u64, tracks: Tracks) -> Self {
        Self {
            duration_ms,
            tracks,
            markers: Vec::new(),
            poster: None,
            size_px: None,
        }
    }

    /// Sets the markers.
    pub fn with_markers(mut self, markers: Vec<u64>) -> Self {
        self.markers = markers;
        self
    }

    /// Sets the poster frame.
    pub fn with_poster(mut self, poster: Image) -> Self {
        self.poster = Some(poster);
        self
    }

    /// Sets the final pixel size.
    pub fn with_size(mut self, width_px: u32, height_px: u32) -> Self {
        self.size_px = Some((width_px, height_px));
        self
    }
}

/// A page request for [`crate::Library::list`]. Results are newest first.
/// Videos still being recorded are never listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    /// Words that must all appear (any case) in the title, the application
    /// name or the window title.
    pub text: Option<String>,
    /// Only this kind.
    pub kind: Option<Kind>,
    /// Page size.
    pub limit: u32,
    /// Items to skip.
    pub offset: u32,
}

impl Default for Query {
    fn default() -> Self {
        Self {
            text: None,
            kind: None,
            limit: 100,
            offset: 0,
        }
    }
}

/// One page of results.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The page, newest first.
    pub items: Vec<Item>,
    /// How many captures match the query in all.
    pub total: u32,
}

/// What a reconcile of the index against the bundles found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Ids newly indexed.
    pub added: Vec<String>,
    /// Ids whose manifest had changed.
    pub updated: Vec<String>,
    /// Ids dropped because their bundle is gone or no longer valid.
    pub removed: Vec<String>,
    /// Bundle directories that are present but unusable (missing or
    /// unreadable manifest, missing or truncated media). They are left on
    /// disk untouched and kept out of the list.
    pub damaged: Vec<PathBuf>,
    /// Captures in the index afterwards.
    pub total: u32,
}

impl SyncReport {
    /// True when the index already matched the bundles.
    pub fn is_unchanged(&self) -> bool {
        self.added.is_empty() && self.updated.is_empty() && self.removed.is_empty()
    }
}

/// How `delete` and `prune` dispose of a bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DeleteMode {
    /// Move it to the user's Trash (the default).
    #[default]
    Trash,
    /// Remove it from disk. Tests use this so nothing lands in the real Trash.
    Unlink,
}

/// What became of a deleted bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposal {
    /// It is in the user's Trash and can be put back by hand.
    Trashed,
    /// It was removed from disk.
    Unlinked,
}

/// Something the library did on its own thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibraryEvent {
    /// A capture's thumbnail file now exists at its `thumb_path`.
    ThumbnailReady {
        /// The capture.
        id: String,
    },
    /// A thumbnail could not be made; `thumb_ready` stays false.
    ThumbnailFailed {
        /// The capture.
        id: String,
        /// Why.
        message: String,
    },
}

/// Receives [`LibraryEvent`]s. Called on the library's worker thread: hand
/// the event off, do not block.
pub type Listener = Arc<dyn Fn(LibraryEvent) + Send + Sync>;
