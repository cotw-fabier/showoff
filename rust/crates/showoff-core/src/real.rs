//! The service traits over the real crates: `showoff-capture`,
//! `showoff-library` and `showoff-dest`.
//!
//! Capture's functions are async and need the tokio time driver. Library and
//! destination calls block for about a millisecond on files, SQLite or the
//! pasteboard, so each runs in a blocking task.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use showoff_capture::{CaptureError, StillOptions, Surface};
use showoff_dest::{AlphaMode, Clipboard, ColorProfile, DestError, FileDest, Image, PixelFormat};
use showoff_library::{
    DeleteMode, Item, Library, LibraryError, LibraryEvent, LibraryOptions, NewStill, Query,
};
use showoff_types::{
    CaptureItem, CaptureKind, CaptureSource, ContentReply, CoreError, Display, ErrorCode, Event,
    LibraryChange, LibraryListReply, LibraryListRequest, Permission, Rect, SourceKind, StillFormat,
    Window,
};
use tokio::sync::broadcast;

use crate::paths::DataPaths;
use crate::services::{
    BoxFuture, CaptureService, ExportService, LibraryService, Services, Snapshot, Still,
    StillTarget,
};
use crate::surface::RetainedSurface;

/// The real services.
///
/// `library_dir` is where the bundles are now (`Settings::library_dir`);
/// the index is always at [`DataPaths::index_file`]. Deletes go to the Trash
/// when `trash` is set and are unlinked otherwise. Library events are sent
/// on `events`.
pub fn services(
    paths: &DataPaths,
    library_dir: PathBuf,
    trash: bool,
    events: broadcast::Sender<Event>,
) -> Services {
    Services {
        capture: Arc::new(RealCapture),
        library: Arc::new(RealLibrary {
            inner: Arc::new(LibraryInner {
                index_file: paths.index_file(),
                delete_mode: if trash {
                    DeleteMode::Trash
                } else {
                    DeleteMode::Unlink
                },
                events,
                open: Mutex::new(OpenLibrary {
                    dir: library_dir,
                    library: None,
                }),
            }),
        }),
        export: Arc::new(RealExport),
    }
}

/// How long `add_still` waits for the thumbnail file before replying
/// without it.
const THUMBNAIL_WAIT: Duration = Duration::from_millis(250);

/// Run blocking work off the runtime's worker threads.
async fn blocking<T, F>(work: F) -> Result<T, CoreError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CoreError> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(e) => Err(CoreError::new(
            ErrorCode::Internal,
            format!("a blocking task failed: {e}"),
        )),
    }
}

// ---------------------------------------------------------------- capture

/// The contract's code for a capture failure.
fn capture_error(error: CaptureError) -> CoreError {
    let code = match &error {
        CaptureError::PermissionDenied => ErrorCode::PermissionDenied,
        CaptureError::DisplayNotFound(_) | CaptureError::WindowNotFound(_) => ErrorCode::NotFound,
        CaptureError::OwnWindow(_) | CaptureError::InvalidRegion => ErrorCode::InvalidArgument,
        CaptureError::DisplaysAsleep | CaptureError::Timeout(_) | CaptureError::Backend(_) => {
            ErrorCode::Platform
        }
    };
    let message = match &error {
        // The contract: the message names the permission.
        CaptureError::PermissionDenied => "screen_recording".to_owned(),
        other => other.to_string(),
    };
    CoreError::new(code, message)
}

fn permission(permission: showoff_capture::Permission) -> Permission {
    match permission {
        showoff_capture::Permission::Granted => Permission::Granted,
        showoff_capture::Permission::Denied => Permission::Denied,
        showoff_capture::Permission::Unknown => Permission::Unknown,
    }
}

fn rect(rect: showoff_capture::Rect) -> Rect {
    Rect {
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
    }
}

fn capture_source(source: showoff_capture::Source) -> CaptureSource {
    CaptureSource {
        kind: match source.kind {
            showoff_capture::SourceKind::Display => SourceKind::Display,
            showoff_capture::SourceKind::Region => SourceKind::Region,
            showoff_capture::SourceKind::Window => SourceKind::Window,
        },
        app: source.app,
        window_title: source.window_title,
        display: source.display,
    }
}

/// A capture surface in the token table. Dropping it releases the core's
/// retain; `into_raw` hands the caller a retain of its own first.
struct CaptureSurface(Surface);

impl RetainedSurface for CaptureSurface {
    fn into_raw(self: Box<Self>) -> *mut c_void {
        self.0.to_retained_ptr()
    }
}

struct RealCapture;

impl CaptureService for RealCapture {
    fn permission_status(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(permission(showoff_capture::permission_status())) })
    }

    fn request_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        // May sit behind a system prompt.
        Box::pin(blocking(|| {
            Ok(permission(showoff_capture::request_permission()))
        }))
    }

    fn content(&self) -> BoxFuture<'_, Result<ContentReply, CoreError>> {
        Box::pin(async {
            let content = showoff_capture::content().await.map_err(capture_error)?;
            Ok(ContentReply {
                displays: content
                    .displays
                    .into_iter()
                    .map(|d| Display {
                        id: d.id,
                        name: d.name,
                        frame: rect(d.frame),
                        scale: d.scale,
                        main: d.main,
                    })
                    .collect(),
                windows: content
                    .windows
                    .into_iter()
                    .map(|w| Window {
                        id: w.id,
                        title: w.title,
                        app: w.app,
                        bundle_id: w.bundle_id,
                        pid: w.pid,
                        frame: rect(w.frame),
                        layer: w.layer,
                        z: w.z,
                        display: w.display,
                    })
                    .collect(),
            })
        })
    }

    fn snapshot(&self, display: u32) -> BoxFuture<'_, Result<Snapshot, CoreError>> {
        Box::pin(async move {
            let surface = showoff_capture::snapshot(display)
                .await
                .map_err(capture_error)?;
            Ok(Snapshot {
                width_px: surface.width_px(),
                height_px: surface.height_px(),
                surface: Box::new(CaptureSurface(surface)),
            })
        })
    }

    fn still(&self, target: StillTarget) -> BoxFuture<'_, Result<Still, CoreError>> {
        Box::pin(async move {
            let target = match target {
                StillTarget::Display { display } => showoff_capture::Target::Display { display },
                StillTarget::Region { display, rect } => showoff_capture::Target::Region {
                    display,
                    rect: showoff_capture::Rect {
                        x: rect.x,
                        y: rect.y,
                        w: rect.w,
                        h: rect.h,
                    },
                },
                StillTarget::Window { window } => showoff_capture::Target::Window { window },
            };
            let options = StillOptions::default();
            let still = showoff_capture::still(&target, &options)
                .await
                .map_err(capture_error)?;
            // One copy out of the IOSurface (about 2 ms for a display); the
            // encoder and the thumbnail both read it.
            let alpha = if still.surface.is_opaque() {
                AlphaMode::Opaque
            } else {
                AlphaMode::Premultiplied
            };
            let color = match still.color_space {
                showoff_capture::ColorSpace::Srgb => ColorProfile::Srgb,
                showoff_capture::ColorSpace::DisplayP3 => ColorProfile::DisplayP3,
            };
            let data = still
                .surface
                .to_bgra8_premultiplied()
                .map_err(capture_error)?;
            let image = Image::new(
                still.width_px,
                still.height_px,
                PixelFormat::Bgra8,
                alpha,
                data,
            )
            .map_err(dest_error)?
            .with_color(color);
            Ok(Still {
                image,
                scale: still.scale,
                source: capture_source(still.source),
            })
        })
    }
}

// ---------------------------------------------------------------- library

fn library_error(error: LibraryError) -> CoreError {
    let code = match &error {
        // An id the library could never have issued names nothing.
        LibraryError::NotFound(_) | LibraryError::InvalidId(_) => ErrorCode::NotFound,
        LibraryError::Invalid(_) => ErrorCode::InvalidArgument,
        LibraryError::Io { .. } | LibraryError::Manifest { .. } => ErrorCode::Io,
        LibraryError::Index(_) => ErrorCode::Internal,
        LibraryError::Encode(_) => ErrorCode::Platform,
    };
    CoreError::new(code, error.to_string())
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn capture_item(item: Item) -> CaptureItem {
    CaptureItem {
        id: item.id,
        kind: match item.kind {
            showoff_library::Kind::Still => CaptureKind::Still,
            showoff_library::Kind::Video => CaptureKind::Video,
        },
        created_unix_ms: u64::try_from(item.created_unix_ms).unwrap_or(0),
        width_px: item.width_px,
        height_px: item.height_px,
        scale: item.scale,
        title: item.title,
        source: CaptureSource {
            kind: match item.source.kind {
                showoff_library::SourceKind::Display => SourceKind::Display,
                showoff_library::SourceKind::Region => SourceKind::Region,
                showoff_library::SourceKind::Window => SourceKind::Window,
            },
            app: item.source.app,
            window_title: item.source.window_title,
            display: item.source.display,
        },
        bundle_path: path_string(&item.bundle_path),
        media_path: path_string(&item.media_path),
        source_path: path_string(&item.source_path),
        // Where the thumbnail is or will be; `library.changed {updated}`
        // says when it has landed.
        thumb_path: path_string(&item.thumb_path),
        edited: item.edited,
        bytes: item.bytes,
    }
}

struct OpenLibrary {
    dir: PathBuf,
    library: Option<Arc<Library>>,
}

struct LibraryInner {
    index_file: PathBuf,
    delete_mode: DeleteMode,
    events: broadcast::Sender<Event>,
    open: Mutex<OpenLibrary>,
}

impl LibraryInner {
    /// The library, opened on first use. Blocks.
    fn library(&self) -> Result<Arc<Library>, CoreError> {
        let mut open = self.open.lock();
        if let Some(library) = &open.library {
            return Ok(library.clone());
        }
        let events = self.events.clone();
        let options = LibraryOptions {
            library_dir: open.dir.clone(),
            index_path: self.index_file.clone(),
            delete_mode: self.delete_mode,
            listener: Some(Arc::new(move |event| match event {
                LibraryEvent::ThumbnailReady { id } => {
                    // No listeners is fine.
                    let _ = events.send(Event::LibraryChanged {
                        reason: LibraryChange::Updated,
                        id: Some(id),
                    });
                }
                LibraryEvent::ThumbnailFailed { id, message } => {
                    log::warn!("library: thumbnail of {id} failed: {message}");
                }
            })),
        };
        let library = Arc::new(Library::open_with(options).map_err(library_error)?);
        log::info!("library: opened {}", open.dir.display());
        open.library = Some(library.clone());
        Ok(library)
    }
}

struct RealLibrary {
    inner: Arc<LibraryInner>,
}

impl RealLibrary {
    /// Run `work` with the open library in a blocking task.
    fn with<T, F>(&self, work: F) -> BoxFuture<'_, Result<T, CoreError>>
    where
        T: Send + 'static,
        F: FnOnce(&Library) -> Result<T, LibraryError> + Send + 'static,
    {
        let inner = self.inner.clone();
        Box::pin(blocking(move || {
            let library = inner.library()?;
            work(&library).map_err(library_error)
        }))
    }
}

impl LibraryService for RealLibrary {
    fn warm(&self) -> BoxFuture<'_, Result<(), CoreError>> {
        self.with(|_| Ok(()))
    }

    fn relocate(&self, library_dir: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        let inner = self.inner.clone();
        Box::pin(blocking(move || {
            {
                let mut open = inner.open.lock();
                if open.dir == library_dir {
                    return Ok(());
                }
                open.dir = library_dir;
                open.library = None;
            }
            inner.library().map(|_| ())
        }))
    }

    fn add_still(
        &self,
        still: Still,
        png: Arc<[u8]>,
        created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            let source = showoff_library::Source {
                kind: match still.source.kind {
                    SourceKind::Display => showoff_library::SourceKind::Display,
                    SourceKind::Region => showoff_library::SourceKind::Region,
                    SourceKind::Window => showoff_library::SourceKind::Window,
                },
                app: still.source.app,
                window_title: still.source.window_title,
                display: still.source.display,
            };
            let new = NewStill::from_pixels(still.image, still.scale, source)
                .with_png(png)
                .created_at(i64::try_from(created_unix_ms).unwrap_or(i64::MAX));
            let item = library.add_still(new)?;
            // The thumbnail is made on the library's own thread, a few
            // milliseconds behind. Hold the reply until the file is there
            // (it appears by rename, so existing means complete), so a
            // front-end can show `thumb_path` as soon as it has the item.
            // Past the cap the reply goes anyway and `library.changed
            // {updated}` follows when the file lands.
            let waited = Instant::now();
            while !item.thumb_path.exists() && waited.elapsed() < THUMBNAIL_WAIT {
                std::thread::sleep(Duration::from_micros(250));
            }
            if !item.thumb_path.exists() {
                log::warn!("library: thumbnail of {} is late", item.id);
            }
            Ok(capture_item(item))
        })
    }

    fn list(
        &self,
        request: LibraryListRequest,
    ) -> BoxFuture<'_, Result<LibraryListReply, CoreError>> {
        self.with(move |library| {
            let query = Query {
                text: request.query.filter(|text| !text.trim().is_empty()),
                kind: request.kind.map(|kind| match kind {
                    CaptureKind::Still => showoff_library::Kind::Still,
                    CaptureKind::Video => showoff_library::Kind::Video,
                }),
                limit: request.limit,
                offset: request.offset,
            };
            let page = library.list(&query)?;
            Ok(LibraryListReply {
                items: page.items.into_iter().map(capture_item).collect(),
                total: page.total,
            })
        })
    }

    fn get(&self, id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| library.get(&id).map(capture_item))
    }

    fn delete(&self, id: String) -> BoxFuture<'_, Result<(), CoreError>> {
        self.with(move |library| {
            let disposal = library.delete(&id)?;
            log::info!("library: {id} deleted ({disposal:?})");
            Ok(())
        })
    }

    fn prune(&self, retention_days: u32) -> BoxFuture<'_, Result<Vec<String>, CoreError>> {
        self.with(move |library| library.prune(retention_days))
    }

    fn document(&self, id: String) -> BoxFuture<'_, Result<Option<String>, CoreError>> {
        self.with(move |library| library.document(&id))
    }

    fn save_document(
        &self,
        id: String,
        json: String,
        edited: bool,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| library.save_document(&id, &json, edited).map(capture_item))
    }

    fn set_edited(
        &self,
        id: String,
        image: Image,
        png: Arc<[u8]>,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            library
                .set_edited_image(&id, &png, image.as_ref())
                .map(capture_item)
        })
    }

    fn clear_edits(&self, id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| library.clear_edits(&id).map(capture_item))
    }
}

// ----------------------------------------------------------- destinations

/// The contract's code for a destination failure.
pub(crate) fn dest_error(error: DestError) -> CoreError {
    let code = match &error {
        DestError::InvalidImage(_) => ErrorCode::InvalidArgument,
        DestError::Io { .. } => ErrorCode::Io,
        DestError::Unsupported(_) | DestError::UnknownDestination(_) => ErrorCode::Unsupported,
        DestError::Encode(_) | DestError::Pasteboard(_) => ErrorCode::Platform,
    };
    CoreError::new(code, error.to_string())
}

/// The destination crate's name for a contract format.
pub(crate) fn dest_format(format: StillFormat) -> showoff_dest::Format {
    match format {
        StillFormat::Png => showoff_dest::Format::Png,
        StillFormat::Jpeg => showoff_dest::Format::Jpeg,
        StillFormat::Webp => showoff_dest::Format::WebP,
    }
}

struct RealExport;

impl ExportService for RealExport {
    fn copy_image(
        &self,
        format: StillFormat,
        bytes: Arc<[u8]>,
        file: Option<PathBuf>,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(blocking(move || {
            Clipboard::new()
                .put_image(dest_format(format), &bytes, file.as_deref())
                .map_err(dest_error)
        }))
    }

    fn save_new(
        &self,
        dir: PathBuf,
        format: StillFormat,
        bytes: Arc<[u8]>,
        created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        Box::pin(blocking(move || {
            let created = i64::try_from(created_unix_ms).unwrap_or(i64::MAX);
            FileDest::new(dir)
                .save(&bytes, dest_format(format), created)
                .map_err(dest_error)
        }))
    }

    fn save_to(&self, path: PathBuf, bytes: Arc<[u8]>) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(blocking(move || {
            showoff_dest::write_replace(&path, &bytes).map_err(dest_error)
        }))
    }

    fn reveal(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(blocking(move || {
            // `open -R` selects the item in a Finder window. It needs no
            // Automation permission, unlike scripting Finder.
            let status = std::process::Command::new("/usr/bin/open")
                .arg("-R")
                .arg(&path)
                .status()
                .map_err(|e| CoreError::new(ErrorCode::Platform, format!("open -R: {e}")))?;
            if status.success() {
                Ok(())
            } else {
                Err(CoreError::new(
                    ErrorCode::Platform,
                    format!("open -R {} exited with {status}", path.display()),
                ))
            }
        }))
    }
}
