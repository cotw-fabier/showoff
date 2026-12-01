//! `library.import` (op 56, `WAVE_20261201002821.md` decision 1): image and
//! video files from disk become library items, copied into their bundles off
//! the request thread, with progress.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use showoff_types::{
    CaptureItem, CaptureSource, CoreError, ErrorCode, Event, ImportFailure, ImportResult,
    LibraryChange, LibraryImportRequest, SourceKind, StillFormat, VideoAddMediaRequest,
};

use crate::services::{ImportedVideo, Still};
use crate::{Core, codec, now_unix_ms};

/// Image files ImageIO decodes for us (GIF and animated WebP: the first
/// frame).
pub(crate) const IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "heic", "heif", "tif", "tiff", "webp", "gif",
];
/// Video files copied as they are.
pub(crate) const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "m4v"];
/// The largest file `library.import` takes (the contract's `too_large`).
pub const MAX_IMPORT_BYTES: u64 = 20 * 1024 * 1024 * 1024;
/// Progress events while one file is copied: at most this often.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Which kind of file a path is, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileKind {
    Image,
    Video,
}

pub(crate) fn file_kind(path: &Path) -> Option<FileKind> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    if IMAGE_EXTENSIONS.contains(&extension.as_str()) {
        Some(FileKind::Image)
    } else if VIDEO_EXTENSIONS.contains(&extension.as_str()) {
        Some(FileKind::Video)
    } else {
        None
    }
}

fn error(code: ErrorCode, message: impl Into<String>) -> CoreError {
    CoreError::new(code, message)
}

fn import_source(path: &Path) -> CaptureSource {
    CaptureSource {
        kind: SourceKind::Import,
        app: None,
        window_title: None,
        display: None,
        original_name: path.file_name().and_then(|n| n.to_str()).map(str::to_owned),
    }
}

fn title_of(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_owned)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Imported".to_owned())
}

impl Core {
    /// Import image and video files (`library.import`). Each file is its
    /// own item; a file that fails is listed in `failed` and the others go
    /// on. `library.import_progress` after every file and about 4 a second
    /// while a large one is copied; `library.changed {imported}` per item.
    /// With `open_in`, the items are then added to that video session.
    pub async fn library_import(
        &self,
        request: LibraryImportRequest,
    ) -> Result<ImportResult, CoreError> {
        if request.paths.is_empty() {
            return Err(error(
                ErrorCode::InvalidArgument,
                "library.import: no paths",
            ));
        }
        self.library_ready().await;
        let total = u32::try_from(request.paths.len()).unwrap_or(u32::MAX);
        let mut items = Vec::new();
        let mut failed = Vec::new();
        for (index, path) in request.paths.iter().enumerate() {
            let done = u32::try_from(index).unwrap_or(u32::MAX);
            match self.import_one(path, done, total).await {
                Ok(item) => {
                    self.emit(Event::LibraryChanged {
                        reason: LibraryChange::Imported,
                        id: Some(item.id.clone()),
                    });
                    items.push(item);
                }
                Err(err) => {
                    log::info!("import: {path}: {err}");
                    failed.push(ImportFailure {
                        path: path.clone(),
                        code: err.code,
                        message: err.message,
                    });
                }
            }
            let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            self.emit(Event::LibraryImportProgress {
                done: done.saturating_add(1),
                total,
                path: path.clone(),
                bytes_done: bytes,
                bytes_total: bytes,
            });
        }
        if let Some(session) = request.open_in
            && !items.is_empty()
        {
            let ids = items.iter().map(|item| item.id.clone()).collect();
            if let Err(err) = self
                .video_add_media(VideoAddMediaRequest {
                    session,
                    ids,
                    at_index: None,
                })
                .await
            {
                log::warn!("import: adding to video session {session} failed: {err}");
            }
        }
        Ok(ImportResult { items, failed })
    }

    async fn import_one(
        &self,
        path: &str,
        done: u32,
        total: u32,
    ) -> Result<CaptureItem, CoreError> {
        let file = PathBuf::from(path);
        if !file.is_absolute() {
            return Err(error(
                ErrorCode::InvalidArgument,
                "the path must be absolute",
            ));
        }
        let meta = std::fs::metadata(&file).map_err(|e| {
            let code = match e.kind() {
                std::io::ErrorKind::NotFound => ErrorCode::NotFound,
                _ => ErrorCode::Io,
            };
            error(code, e.to_string())
        })?;
        if !meta.is_file() {
            return Err(error(ErrorCode::UnsupportedFormat, "not a file"));
        }
        if meta.len() > MAX_IMPORT_BYTES {
            return Err(error(
                ErrorCode::TooLarge,
                format!("{} bytes, at most 20 GB", meta.len()),
            ));
        }
        match file_kind(&file) {
            Some(FileKind::Image) => self.import_image(file).await,
            Some(FileKind::Video) => self.import_video_file(file, done, total).await,
            None => Err(error(
                ErrorCode::UnsupportedFormat,
                "not an image (PNG, JPEG, HEIC, TIFF, WebP, GIF) or video (MP4, MOV, M4V)",
            )),
        }
    }

    async fn import_image(&self, file: PathBuf) -> Result<CaptureItem, CoreError> {
        let decode = file.clone();
        let decoded = crate::real::blocking(move || {
            showoff_dest::decode_image(&decode, showoff_dest::MAX_IMAGE_SIDE_PX)
                .map_err(crate::real::dest_error)
        })
        .await?;
        let (image, png) = codec::encode(decoded.image, StillFormat::Png, 0).await?;
        let still = Still {
            image,
            scale: 1.0,
            source: import_source(&file),
        };
        let title = title_of(&file);
        self.services
            .library
            .import_still(still, png, file, title, now_unix_ms())
            .await
    }

    async fn import_video_file(
        &self,
        file: PathBuf,
        done: u32,
        total: u32,
    ) -> Result<CaptureItem, CoreError> {
        let probe = file.clone();
        let probed = crate::real::blocking(move || crate::real_record::probe_video(&probe))
            .await
            .map_err(|e| error(ErrorCode::UnsupportedFormat, e.message))?;
        let events = self.events.clone();
        let path = file.to_string_lossy().into_owned();
        let mut last: Option<Instant> = None;
        let progress = Box::new(move |bytes_done: u64, bytes_total: u64| {
            let due = last.is_none_or(|at| at.elapsed() >= PROGRESS_EVERY);
            if due || bytes_done == bytes_total {
                last = Some(Instant::now());
                let _ = events.send(Event::LibraryImportProgress {
                    done,
                    total,
                    path: path.clone(),
                    bytes_done,
                    bytes_total,
                });
            }
        });
        let video = ImportedVideo {
            width_px: probed.width_px,
            height_px: probed.height_px,
            duration_ms: probed.duration_ms,
            audio: probed.audio_tracks > 0,
            poster: probed.poster,
            title: title_of(&file),
            source: import_source(&file),
            created_unix_ms: now_unix_ms(),
        };
        self.services
            .library
            .import_video(file, video, progress)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_told_apart_by_extension() {
        for name in [
            "a.png", "b.JPG", "c.heic", "d.tiff", "e.webp", "f.gif", "g.jpeg",
        ] {
            assert_eq!(file_kind(Path::new(name)), Some(FileKind::Image), "{name}");
        }
        for name in ["a.mp4", "b.MOV", "c.m4v"] {
            assert_eq!(file_kind(Path::new(name)), Some(FileKind::Video), "{name}");
        }
        for name in ["a.pdf", "b", "c.key", "d.m4a"] {
            assert_eq!(file_kind(Path::new(name)), None, "{name}");
        }
    }
}
