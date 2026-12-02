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
    LibraryChange, LibraryListReply, LibraryListRequest, Permission, RecordedTracks, Rect,
    SourceKind, StillFormat, Window,
};
use tokio::sync::broadcast;

use crate::paths::DataPaths;
use crate::services::{
    BoxFuture, CaptureService, CopyProgress, ExportService, ImportedVideo, LibraryService,
    NewVideo, Services, ShowFill, Snapshot, Still, StillTarget, StoryboardFill, VideoMeta,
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
        recorder: Arc::new(crate::real_record::RealRecorder),
        video: Arc::new(crate::real_video::RealVideo::default()),
        mic: Arc::new(crate::mic::RealMic),
        show: Arc::new(crate::real_show::RealShowRecorder),
        live: Arc::new(crate::live_screen::RealScreen),
    }
}

/// How long `add_still` waits for the thumbnail file before replying
/// without it.
const THUMBNAIL_WAIT: Duration = Duration::from_millis(250);

/// Run blocking work off the runtime's worker threads.
pub(crate) async fn blocking<T, F>(work: F) -> Result<T, CoreError>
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
pub(crate) fn capture_error(error: CaptureError) -> CoreError {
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

pub(crate) fn permission(permission: showoff_capture::Permission) -> Permission {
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

pub(crate) fn capture_source(source: showoff_capture::Source) -> CaptureSource {
    CaptureSource {
        kind: match source.kind {
            showoff_capture::SourceKind::Display => SourceKind::Display,
            showoff_capture::SourceKind::Region => SourceKind::Region,
            showoff_capture::SourceKind::Window => SourceKind::Window,
        },
        app: source.app,
        window_title: source.window_title,
        display: source.display,
        original_name: None,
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

    fn still(&self, target: StillTarget, cursor: bool) -> BoxFuture<'_, Result<Still, CoreError>> {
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
            // Wave 20261202082141: `showoff_capture::StillOptions` has no
            // pointer switch yet (notes -1, Request 1); until it does, a
            // still asked for with the pointer is taken without it.
            if cursor {
                log::info!("capture: the pointer in stills needs showoff-capture support");
            }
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
            showoff_library::Kind::Storyboard => CaptureKind::Storyboard,
            showoff_library::Kind::Show => CaptureKind::Show,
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
                showoff_library::SourceKind::Import => SourceKind::Import,
            },
            app: item.source.app,
            window_title: item.source.window_title,
            display: item.source.display,
            original_name: item.source.original_name,
        },
        bundle_path: path_string(&item.bundle_path),
        media_path: path_string(&item.media_path),
        source_path: path_string(&item.source_path),
        // Where the thumbnail is or will be; `library.changed {updated}`
        // says when it has landed.
        thumb_path: path_string(&item.thumb_path),
        edited: item.edited,
        bytes: item.bytes,
        duration_ms: item.duration_ms,
        recovered: item.recovered,
        tracks: item.tracks.map(|t| RecordedTracks {
            system_audio: t.system_audio,
            mic: t.mic,
            input: t.input,
        }),
        markers: item.markers,
        edited_unix_ms: item.edited_unix_ms.and_then(|t| u64::try_from(t).ok()),
        exported_path: item.exported.as_ref().map(|(path, _)| path_string(path)),
        exported_unix_ms: item
            .exported
            .as_ref()
            .and_then(|(_, at)| u64::try_from(*at).ok()),
        slides: item.slides,
        scenes: item.scenes,
    }
}

fn library_source(source: CaptureSource) -> showoff_library::Source {
    showoff_library::Source {
        kind: match source.kind {
            SourceKind::Display => showoff_library::SourceKind::Display,
            SourceKind::Region => showoff_library::SourceKind::Region,
            SourceKind::Window => showoff_library::SourceKind::Window,
            SourceKind::Import => showoff_library::SourceKind::Import,
        },
        app: source.app,
        window_title: source.window_title,
        display: source.display,
        original_name: source.original_name,
    }
}

fn library_meta(meta: VideoMeta) -> showoff_library::VideoMeta {
    let tracks = showoff_library::Tracks {
        system_audio: meta.tracks.system_audio,
        mic: meta.tracks.mic,
        input: meta.tracks.input,
    };
    let mut out =
        showoff_library::VideoMeta::new(meta.duration_ms, tracks).with_markers(meta.markers);
    if let Some(poster) = meta.poster {
        out = out.with_poster(poster);
    }
    if let Some((w, h)) = meta.size_px
        && w > 0
        && h > 0
    {
        out = out.with_size(w, h);
    }
    out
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
            let source = library_source(still.source);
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
                    CaptureKind::Storyboard => showoff_library::Kind::Storyboard,
                    CaptureKind::Show => showoff_library::Kind::Show,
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

    fn project(&self, id: String) -> BoxFuture<'_, Result<Option<String>, CoreError>> {
        self.with(move |library| library.project(&id))
    }

    fn save_project(
        &self,
        id: String,
        json: String,
        edited: bool,
        changed_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            let at = i64::try_from(changed_unix_ms).unwrap_or(i64::MAX);
            library
                .save_project(&id, &json, edited, at)
                .map(capture_item)
        })
    }

    fn set_video_poster(
        &self,
        id: String,
        image: Image,
        png: Arc<[u8]>,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            library
                .set_video_poster(&id, &png, image.as_ref())
                .map(capture_item)
        })
    }

    fn set_exported(
        &self,
        id: String,
        path: PathBuf,
        unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            let at = i64::try_from(unix_ms).unwrap_or(i64::MAX);
            library.set_exported(&id, &path, at).map(capture_item)
        })
    }

    fn begin_video(
        &self,
        video: NewVideo,
    ) -> BoxFuture<'_, Result<(CaptureItem, PathBuf), CoreError>> {
        self.with(move |library| {
            let new = showoff_library::NewVideo::new(
                video.width_px,
                video.height_px,
                video.scale,
                library_source(video.source),
            )
            .created_at(i64::try_from(video.created_unix_ms).unwrap_or(i64::MAX));
            library
                .begin_video(new)
                .map(|(item, bundle)| (capture_item(item), bundle))
        })
    }

    fn finish_video(
        &self,
        id: String,
        meta: VideoMeta,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            let item = library.finish_video(&id, library_meta(meta))?;
            wait_for_thumbnail(&item);
            Ok(capture_item(item))
        })
    }

    fn mark_recovered(
        &self,
        id: String,
        meta: VideoMeta,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            library
                .mark_recovered(&id, library_meta(meta))
                .map(capture_item)
        })
    }

    fn ack_recovered(&self, id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| library.ack_recovered(&id).map(capture_item))
    }

    fn unfinished(&self) -> BoxFuture<'_, Result<Vec<(String, PathBuf)>, CoreError>> {
        self.with(|library| library.unfinished())
    }

    fn discard(&self, id: String) -> BoxFuture<'_, Result<(), CoreError>> {
        self.with(move |library| library.discard(&id))
    }

    fn import_still(
        &self,
        still: Still,
        png: Arc<[u8]>,
        original: PathBuf,
        title: String,
        created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            let source = library_source(still.source);
            let new = NewStill::from_pixels(still.image, still.scale, source)
                .with_png(png)
                .with_title(title)
                .with_original(original)
                .created_at(i64::try_from(created_unix_ms).unwrap_or(i64::MAX));
            let item = library.add_still(new)?;
            let waited = Instant::now();
            while !item.thumb_path.exists() && waited.elapsed() < THUMBNAIL_WAIT {
                std::thread::sleep(Duration::from_micros(250));
            }
            Ok(capture_item(item))
        })
    }

    fn import_video(
        &self,
        file: PathBuf,
        video: ImportedVideo,
        mut progress: CopyProgress,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            let import = showoff_library::ImportVideo {
                width_px: video.width_px,
                height_px: video.height_px,
                duration_ms: video.duration_ms,
                tracks: showoff_library::Tracks {
                    system_audio: video.audio,
                    mic: false,
                    input: false,
                },
                poster: video.poster,
                title: Some(video.title),
                source: library_source(video.source),
                created_unix_ms: Some(i64::try_from(video.created_unix_ms).unwrap_or(i64::MAX)),
            };
            let item = library.import_video(&file, import, &mut *progress)?;
            wait_for_thumbnail(&item);
            Ok(capture_item(item))
        })
    }

    fn create_storyboard(
        &self,
        title: Option<String>,
        created_unix_ms: u64,
        fill: StoryboardFill,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        let inner = self.inner.clone();
        Box::pin(blocking(move || {
            let library = inner.library()?;
            // The fill's own error, with its code, wins over the library's.
            let mut failure: Option<CoreError> = None;
            let made = library.create_storyboard(
                showoff_library::NewStoryboard {
                    title,
                    created_unix_ms: Some(i64::try_from(created_unix_ms).unwrap_or(i64::MAX)),
                },
                |bundle| match fill(bundle) {
                    Ok(filled) => Ok(showoff_library::StoryboardContent {
                        project_json: filled.project_json,
                        width_px: filled.size_px.0,
                        height_px: filled.size_px.1,
                        duration_ms: filled.duration_ms,
                        slides: filled.slides,
                        poster: filled.poster,
                    }),
                    Err(err) => {
                        let message = err.message.clone();
                        failure = Some(err);
                        Err(LibraryError::Invalid(message))
                    }
                },
            );
            match (made, failure) {
                (Ok(item), _) => {
                    wait_for_thumbnail(&item);
                    Ok(capture_item(item))
                }
                (Err(_), Some(err)) => Err(err),
                (Err(e), None) => Err(library_error(e)),
            }
        }))
    }

    fn set_storyboard_info(
        &self,
        id: String,
        duration_ms: u64,
        slides: u32,
        size_px: (u32, u32),
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            library
                .set_storyboard_info(&id, duration_ms, slides, size_px)
                .map(capture_item)
        })
    }

    fn create_show(
        &self,
        title: Option<String>,
        created_unix_ms: u64,
        fill: ShowFill,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        let inner = self.inner.clone();
        Box::pin(blocking(move || {
            let library = inner.library()?;
            // The fill's own error, with its code, wins over the library's.
            let mut failure: Option<CoreError> = None;
            let made = library.create_show(
                showoff_library::NewShow {
                    title,
                    created_unix_ms: Some(i64::try_from(created_unix_ms).unwrap_or(i64::MAX)),
                },
                |bundle| match fill(bundle) {
                    Ok(filled) => Ok(showoff_library::ShowContent {
                        plan_json: filled.plan_json,
                        width_px: filled.size_px.0,
                        height_px: filled.size_px.1,
                        scenes: filled.scenes,
                        poster: filled.poster,
                    }),
                    Err(err) => {
                        let message = err.message.clone();
                        failure = Some(err);
                        Err(LibraryError::Invalid(message))
                    }
                },
            );
            match (made, failure) {
                (Ok(item), _) => {
                    wait_for_thumbnail(&item);
                    Ok(capture_item(item))
                }
                (Err(_), Some(err)) => Err(err),
                (Err(e), None) => Err(library_error(e)),
            }
        }))
    }

    fn show_plan(&self, id: String) -> BoxFuture<'_, Result<String, CoreError>> {
        self.with(move |library| library.show_plan(&id))
    }

    fn save_show_plan(
        &self,
        id: String,
        json: String,
        scenes: u32,
        size_px: (u32, u32),
        poster: Option<Image>,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            library
                .save_show_plan(&id, &json, scenes, size_px, poster)
                .map(capture_item)
        })
    }

    fn set_show_recorded(
        &self,
        id: String,
        project_json: String,
        duration_ms: u64,
        size_px: (u32, u32),
        changed_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            library
                .set_show_recorded(
                    &id,
                    &project_json,
                    duration_ms,
                    size_px,
                    i64::try_from(changed_unix_ms).unwrap_or(i64::MAX),
                )
                .map(capture_item)
        })
    }

    fn set_show_info(
        &self,
        id: String,
        duration_ms: u64,
        size_px: (u32, u32),
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.with(move |library| {
            library
                .set_show_info(&id, duration_ms, size_px)
                .map(capture_item)
        })
    }
}

/// How long `finish_video` waits for a recording's thumbnail (made from the
/// poster on the library's thread) before replying without it.
const VIDEO_THUMBNAIL_WAIT: Duration = Duration::from_secs(1);

fn wait_for_thumbnail(item: &Item) {
    let waited = Instant::now();
    while !item.thumb_path.exists() && waited.elapsed() < VIDEO_THUMBNAIL_WAIT {
        std::thread::sleep(Duration::from_millis(1));
    }
    if !item.thumb_path.exists() {
        log::warn!("library: thumbnail of {} is late", item.id);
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
        DestError::UnsupportedFormat(_) => ErrorCode::UnsupportedFormat,
        DestError::TooLarge(_) => ErrorCode::TooLarge,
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
        // `open -R` selects the item in a Finder window. It needs no
        // Automation permission, unlike scripting Finder.
        Box::pin(blocking(move || run_open(&["-R"], &path)))
    }

    fn open(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        // Launch Services picks the default app, as a double-click would.
        Box::pin(blocking(move || run_open(&[], &path)))
    }

    fn copy_file(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(blocking(move || {
            Clipboard::new().put_file(&path).map_err(dest_error)
        }))
    }

    fn save_file_copy(
        &self,
        dir: PathBuf,
        source: PathBuf,
        created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        Box::pin(blocking(move || {
            let created = i64::try_from(created_unix_ms).unwrap_or(i64::MAX);
            let extension = source
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("mp4")
                .to_owned();
            let stem = FileDest::new(dir.clone()).file_stem(created);
            showoff_dest::write_new(&dir, &stem, &extension, |file| {
                let mut input = std::fs::File::open(&source)?;
                std::io::copy(&mut input, file).map(|_| ())
            })
            .map_err(dest_error)
        }))
    }

    fn copy_file_to(&self, source: PathBuf, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(blocking(move || {
            // Copy beside the target, then rename over it: never a half file.
            let temp = path.with_extension("showoff-tmp");
            std::fs::copy(&source, &temp)
                .and_then(|_| std::fs::rename(&temp, &path))
                .map_err(|e| {
                    let _ = std::fs::remove_file(&temp);
                    let code = match e.kind() {
                        std::io::ErrorKind::NotFound => ErrorCode::NotFound,
                        _ => ErrorCode::Io,
                    };
                    CoreError::new(code, format!("copy to {}: {e}", path.display()))
                })
        }))
    }
}

/// Run `/usr/bin/open` with `flags` on `path`.
fn run_open(flags: &[&str], path: &Path) -> Result<(), CoreError> {
    let command = std::iter::once("open")
        .chain(flags.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");
    if !path.exists() {
        return Err(CoreError::new(
            ErrorCode::NotFound,
            format!("{command}: {} does not exist", path.display()),
        ));
    }
    let status = std::process::Command::new("/usr/bin/open")
        .args(flags)
        .arg(path)
        .status()
        .map_err(|e| CoreError::new(ErrorCode::Platform, format!("{command}: {e}")))?;
    if status.success() {
        Ok(())
    } else {
        Err(CoreError::new(
            ErrorCode::Platform,
            format!("{command} {} exited with {status}", path.display()),
        ))
    }
}
