//! The bundle directory and its manifest.
//!
//! ```text
//! <library>/<id>.showoff/
//!   manifest.json   everything the index holds, versioned
//!   capture.png     the source media of a still
//!   thumb.png       thumbnail, regenerated when missing
//!   document.json   the annotation document, once the capture was edited
//!   edited.png      the edited picture, rendered when an edit session closes
//!
//! <library>/<id>.showoff/        a video
//!   manifest.json   with `state`: recording, finished or recovered
//!   recording.mp4   written from the first frame (fragmented while
//!                   recording, a plain MP4 once finished)
//!   input.soit      the input track
//!   poster.png      a frame, once finished or recovered
//!   thumb.png       made from the poster (the edited timeline's, once
//!                   the video editor has closed on it)
//!   project.json    the video document, once edited
//! ```

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::LibraryError;
use crate::types::{Kind, Source, Tracks, VideoState};

/// Extension of a bundle directory.
pub const BUNDLE_EXTENSION: &str = "showoff";
/// The manifest's file name.
pub const MANIFEST_FILE: &str = "manifest.json";
/// The source media of a still.
pub const STILL_FILE: &str = "capture.png";
/// The thumbnail's file name.
pub const THUMB_FILE: &str = "thumb.png";
/// The annotation document of an edited capture.
pub const DOCUMENT_FILE: &str = "document.json";
/// The edited picture of a still.
pub const EDITED_FILE: &str = "edited.png";
/// The video of a recording.
pub const VIDEO_FILE: &str = "recording.mp4";
/// The input track of a recording.
pub const INPUT_FILE: &str = "input.soit";
/// The poster frame of a recording.
pub const POSTER_FILE: &str = "poster.png";
/// The video document of an edited recording (wave 20261130221546).
pub const PROJECT_FILE: &str = "project.json";
/// A show's plan inside its bundle (M5).
pub const SHOW_FILE: &str = "show.json";
/// A show's switch log inside its bundle (M5), JSON lines.
pub const SHOW_LOG_FILE: &str = "show.log";
/// The directory inside a show bundle that holds one directory per
/// recorded live source (M5).
pub const SOURCES_DIR: &str = "sources";
/// The manifest version this build writes and the newest it reads.
///
/// The fields added for editing (`document`, `edited_media`) are optional,
/// so the version did not move: a bundle written before them reads as an
/// unedited capture, and a build from before them keeps both keys in
/// `extra` and writes them back. The video fields (`state`, `duration_ms`,
/// `recovered`, `tracks`, `markers`, `poster`) are optional in the same way.
pub const MANIFEST_VERSION: u32 = 1;

/// The media file a manifest points at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRef {
    /// File name inside the bundle.
    pub file: String,
    /// Its size, so a truncated file is recognised.
    pub bytes: u64,
}

/// The edited picture a manifest points at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditedRef {
    /// File name inside the bundle.
    pub file: String,
    /// Its size.
    pub bytes: u64,
    /// Its width in pixels (the crop's, when the capture is cropped).
    pub width_px: u32,
    /// Its height in pixels.
    pub height_px: u32,
}

/// The latest export of an edited video (outside the bundle).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedRef {
    /// The file written, an absolute path.
    pub path: String,
    /// When it was finished.
    pub unix_ms: i64,
}

/// `manifest.json`: all that is needed to rebuild the index.
///
/// Keys this build does not know are kept in `extra` and written back, so a
/// newer build can add fields (project file, input track) without an older
/// one dropping them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    /// Format version; see [`MANIFEST_VERSION`].
    pub version: u32,
    /// The capture id; equals the bundle directory's stem.
    pub id: String,
    /// Still or video.
    pub kind: Kind,
    /// When the capture was made.
    pub created_unix_ms: i64,
    /// Media width in pixels.
    pub width_px: u32,
    /// Media height in pixels.
    pub height_px: u32,
    /// Pixels per point of the captured display.
    pub scale: f64,
    /// Display title.
    pub title: String,
    /// What was captured.
    pub source: Source,
    /// Whether the user has edited the capture.
    #[serde(default)]
    pub edited: bool,
    /// The source media.
    pub media: MediaRef,
    /// File name of the annotation document inside the bundle, once one has
    /// been saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<String>,
    /// The edited picture, once an edit session has rendered one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_media: Option<EditedRef>,
    /// Videos: recording, finished or recovered. A video manifest without
    /// it counts as finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<VideoState>,
    /// Videos: length in ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Videos: finished by crash recovery and not yet acknowledged.
    #[serde(default, skip_serializing_if = "is_false")]
    pub recovered: bool,
    /// Videos: tracks besides video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<Tracks>,
    /// Videos: marker times in ms of video time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub markers: Option<Vec<u64>>,
    /// Videos: file name of the poster frame inside the bundle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
    /// When the edit document last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_unix_ms: Option<i64>,
    /// Videos: the latest export of the edited video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exported: Option<ExportedRef>,
    /// Storyboards: how many slides (M4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slides: Option<u32>,
    /// Shows: how many scenes (M5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenes: Option<u32>,
    /// Unknown keys, preserved.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// True for ids the library accepts: 1 to 64 ASCII letters and digits.
pub fn is_valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The bundle directory for an id.
pub fn bundle_path(library_dir: &Path, id: &str) -> PathBuf {
    library_dir.join(format!("{id}.{BUNDLE_EXTENSION}"))
}

/// The id a directory name stands for, if it is a bundle name.
pub fn id_from_bundle_name(name: &str) -> Option<&str> {
    let id = name.strip_suffix(BUNDLE_EXTENSION)?.strip_suffix('.')?;
    is_valid_id(id).then_some(id)
}

impl Manifest {
    /// The edited picture, if the capture counts as edited and has one.
    pub fn edited_picture(&self) -> Option<&EditedRef> {
        self.edited_media.as_ref().filter(|_| self.edited)
    }

    /// The video state: `None` for a still, `Finished` for a video manifest
    /// that does not say.
    pub fn video_state(&self) -> Option<VideoState> {
        (self.kind == Kind::Video).then(|| self.state.unwrap_or(VideoState::Finished))
    }

    /// True while the bundle is a recording in progress (or cut off by a
    /// crash): its media may be missing or of any size.
    pub fn is_recording(&self) -> bool {
        self.video_state() == Some(VideoState::Recording)
    }

    /// Reads and checks the manifest of the bundle at `bundle`: it must
    /// parse, be of a known version, carry the directory's id, and point at
    /// a media file that exists with the recorded size (except while a
    /// video is being recorded, when the media is still growing).
    pub fn read(bundle: &Path) -> Result<Self, LibraryError> {
        let path = bundle.join(MANIFEST_FILE);
        let reject = |message: String| LibraryError::Manifest {
            path: path.clone(),
            message,
        };
        let text = fs::read(&path).map_err(|e| LibraryError::io(&path, e))?;
        let manifest: Manifest =
            serde_json::from_slice(&text).map_err(|e| reject(e.to_string()))?;
        if manifest.version == 0 || manifest.version > MANIFEST_VERSION {
            return Err(reject(format!(
                "unsupported manifest version {}",
                manifest.version
            )));
        }
        let expected = bundle
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(id_from_bundle_name);
        if expected != Some(manifest.id.as_str()) {
            return Err(reject(format!(
                "id {:?} does not match the bundle name",
                manifest.id
            )));
        }
        let file = &manifest.media.file;
        if file.is_empty() || file.contains('/') || file.starts_with('.') {
            return Err(reject(format!("bad media file name {file:?}")));
        }
        if manifest.width_px == 0 || manifest.height_px == 0 {
            return Err(reject("zero-sized media".into()));
        }
        let plain = |name: &str| !(name.is_empty() || name.contains('/') || name.starts_with('.'));
        if let Some(edited) = &manifest.edited_media
            && !(plain(&edited.file) && edited.width_px > 0 && edited.height_px > 0)
        {
            return Err(reject(format!("bad edited media {:?}", edited.file)));
        }
        if let Some(document) = &manifest.document
            && !plain(document)
        {
            return Err(reject(format!("bad document file name {document:?}")));
        }
        if let Some(poster) = &manifest.poster
            && !plain(poster)
        {
            return Err(reject(format!("bad poster file name {poster:?}")));
        }
        if manifest.is_recording() {
            return Ok(manifest);
        }
        match fs::metadata(bundle.join(file)) {
            Ok(meta) if meta.is_file() && meta.len() == manifest.media.bytes => Ok(manifest),
            Ok(meta) => Err(reject(format!(
                "{file} is {} bytes, manifest says {}",
                meta.len(),
                manifest.media.bytes
            ))),
            Err(e) => Err(reject(format!("{file}: {e}"))),
        }
    }

    /// Writes the manifest into `bundle`, replacing any there atomically.
    pub fn write(&self, bundle: &Path) -> Result<(), LibraryError> {
        let path = bundle.join(MANIFEST_FILE);
        let temp = bundle.join(format!(".{MANIFEST_FILE}.tmp"));
        let mut json = serde_json::to_vec_pretty(self).map_err(|e| LibraryError::Manifest {
            path: path.clone(),
            message: e.to_string(),
        })?;
        json.push(b'\n');
        fs::File::create(&temp)
            .and_then(|mut file| file.write_all(&json))
            .and_then(|()| fs::rename(&temp, &path))
            .map_err(|e| {
                let _ = fs::remove_file(&temp);
                LibraryError::io(&path, e)
            })
    }
}

/// Size and modification time of a bundle's manifest: how the index tells a
/// manifest has changed without reading it.
pub(crate) fn manifest_stamp(bundle: &Path) -> Option<(i64, i64)> {
    let meta = fs::metadata(bundle.join(MANIFEST_FILE)).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some((
        i64::try_from(modified.as_nanos()).ok()?,
        i64::try_from(meta.len()).ok()?,
    ))
}

/// Writes `bytes` as `name` inside `bundle`: whole or not at all.
pub(crate) fn write_in_bundle(bundle: &Path, name: &str, bytes: &[u8]) -> Result<(), LibraryError> {
    let path = bundle.join(name);
    let temp = bundle.join(format!(".{name}.tmp"));
    fs::write(&temp, bytes)
        .and_then(|()| fs::rename(&temp, &path))
        .map_err(|e| {
            let _ = fs::remove_file(&temp);
            LibraryError::io(&path, e)
        })
}
