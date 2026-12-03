use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::json;
use showoff_dest::{AlphaMode, ColorProfile, Image, PixelFormat};
use showoff_types::{CaptureKind, CaptureSource, Permission, Rect, SourceKind};

use super::*;

mod copy_text_tests;
mod live_tests;
mod record_tests;
mod show_tests;
mod video_tests;
use crate::services::{CaptureService, ExportService, LibraryService, Snapshot, Still};
use crate::surface::tests::FakeSurface;

/// Locations under `dir`, whatever `SHOWOFF_DATA_DIR` says.
fn paths(dir: &tempfile::TempDir) -> DataPaths {
    DataPaths::resolve_with(Some(dir.path()), None, None).unwrap()
}

/// A core with no services under `dir`.
fn open_bare(dir: &tempfile::TempDir) -> Core {
    Core::open_at(paths(dir), Services::unsupported())
}

/// Everything already on the bus.
fn drain(events: &mut broadcast::Receiver<Event>) -> Vec<Event> {
    std::iter::from_fn(|| events.try_recv().ok()).collect()
}

fn still_image() -> Image {
    // Two opaque pixels, BGRA: one red, one blue.
    Image::new(
        2,
        1,
        PixelFormat::Bgra8,
        AlphaMode::Opaque,
        vec![0, 0, 255, 255, 255, 0, 0, 255],
    )
    .unwrap()
    .with_color(ColorProfile::Srgb)
}

#[derive(Default)]
struct FakeCapture {
    stills: Mutex<Vec<StillTarget>>,
    /// The `cursor` of each still asked for.
    cursors: Mutex<Vec<bool>>,
    released: Arc<AtomicUsize>,
}

impl CaptureService for FakeCapture {
    fn permission_status(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(Permission::Denied) })
    }
    fn request_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(Permission::Granted) })
    }
    fn content(&self) -> BoxFuture<'_, Result<ContentReply, CoreError>> {
        Box::pin(async {
            Ok(ContentReply {
                displays: vec![],
                windows: vec![],
            })
        })
    }
    fn snapshot(&self, display: u32) -> BoxFuture<'_, Result<Snapshot, CoreError>> {
        Box::pin(async move {
            Ok(Snapshot {
                surface: Box::new(FakeSurface {
                    address: 0x2000 + display as usize,
                    released: self.released.clone(),
                }),
                width_px: 3024,
                height_px: 1964,
            })
        })
    }
    fn still(&self, target: StillTarget, cursor: bool) -> BoxFuture<'_, Result<Still, CoreError>> {
        Box::pin(async move {
            if target == (StillTarget::Window { window: 404 }) {
                return Err(CoreError::new(ErrorCode::NotFound, "window 404"));
            }
            self.stills.lock().push(target);
            self.cursors.lock().push(cursor);
            Ok(Still {
                image: still_image(),
                scale: 2.0,
                source: CaptureSource {
                    kind: SourceKind::Region,
                    app: None,
                    window_title: None,
                    display: Some(1),
                    original_name: None,
                },
            })
        })
    }
}

/// Keeps items in memory and their PNGs in a directory.
struct FakeLibrary {
    dir: PathBuf,
    items: Mutex<Vec<CaptureItem>>,
    warmed: AtomicUsize,
    relocated: Mutex<Vec<PathBuf>>,
    prunable: Mutex<Vec<String>>,
    pruned_with: Mutex<Vec<u32>>,
    broken: AtomicBool,
    /// Videos still recording: found by `get`, not listed.
    recording: Mutex<Vec<String>>,
    /// Every `save_project`: id, document, edited.
    projects: Mutex<Vec<(String, String, bool)>>,
}

impl FakeLibrary {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            items: Mutex::new(Vec::new()),
            warmed: AtomicUsize::new(0),
            relocated: Mutex::new(Vec::new()),
            prunable: Mutex::new(Vec::new()),
            pruned_with: Mutex::new(Vec::new()),
            broken: AtomicBool::new(false),
            recording: Mutex::new(Vec::new()),
            projects: Mutex::new(Vec::new()),
        }
    }
}

impl LibraryService for FakeLibrary {
    fn warm(&self) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async {
            self.warmed.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }
    fn relocate(&self, library_dir: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            if library_dir.ends_with("unusable") {
                return Err(CoreError::new(ErrorCode::Io, "cannot create"));
            }
            self.relocated.lock().push(library_dir);
            Ok(())
        })
    }
    fn add_still(
        &self,
        still: Still,
        png: Arc<[u8]>,
        created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        Box::pin(async move {
            if self.broken.load(Ordering::SeqCst) {
                return Err(CoreError::new(ErrorCode::Io, "disk full"));
            }
            let mut items = self.items.lock();
            let id = format!("item-{}", items.len() + 1);
            let bundle = self.dir.join(format!("{id}.showoff"));
            std::fs::create_dir_all(&bundle).unwrap();
            let media = bundle.join("capture.png");
            std::fs::write(&media, &png).unwrap();
            let item = CaptureItem {
                bundle_path: bundle.to_string_lossy().into_owned(),
                media_path: media.to_string_lossy().into_owned(),
                source_path: media.to_string_lossy().into_owned(),
                thumb_path: bundle.join("thumb.png").to_string_lossy().into_owned(),
                id,
                kind: CaptureKind::Still,
                created_unix_ms,
                width_px: still.image.width_px,
                height_px: still.image.height_px,
                scale: still.scale,
                title: "Region".into(),
                source: still.source,
                edited: false,
                bytes: png.len() as u64,
                duration_ms: None,
                recovered: false,
                tracks: None,
                markers: None,
                edited_unix_ms: None,
                exported_path: None,
                exported_unix_ms: None,
                slides: None,
                scenes: None,
            };
            items.push(item.clone());
            Ok(item)
        })
    }
    fn list(
        &self,
        _request: LibraryListRequest,
    ) -> BoxFuture<'_, Result<LibraryListReply, CoreError>> {
        Box::pin(async {
            let recording = self.recording.lock().clone();
            let items: Vec<CaptureItem> = self
                .items
                .lock()
                .iter()
                .filter(|i| !recording.contains(&i.id))
                .cloned()
                .collect();
            Ok(LibraryListReply {
                total: items.len() as u32,
                items,
            })
        })
    }
    fn get(&self, id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        Box::pin(async move {
            let found = self.items.lock().iter().find(|i| i.id == id).cloned();
            found.ok_or_else(|| CoreError::new(ErrorCode::NotFound, id))
        })
    }
    fn delete(&self, id: String) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            let mut items = self.items.lock();
            let before = items.len();
            items.retain(|i| i.id != id);
            if items.len() == before {
                return Err(CoreError::new(ErrorCode::NotFound, id));
            }
            Ok(())
        })
    }
    fn prune(&self, retention_days: u32) -> BoxFuture<'_, Result<Vec<String>, CoreError>> {
        Box::pin(async move {
            self.pruned_with.lock().push(retention_days);
            Ok(std::mem::take(&mut *self.prunable.lock()))
        })
    }
    fn document(&self, _id: String) -> BoxFuture<'_, Result<Option<String>, CoreError>> {
        Box::pin(async { Ok(None) })
    }
    fn save_document(
        &self,
        id: String,
        _json: String,
        _edited: bool,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.get(id)
    }
    fn set_edited(
        &self,
        id: String,
        _image: Image,
        _png: Arc<[u8]>,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.get(id)
    }
    fn clear_edits(&self, id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        self.get(id)
    }
    fn begin_video(
        &self,
        video: crate::services::NewVideo,
    ) -> BoxFuture<'_, Result<(CaptureItem, PathBuf), CoreError>> {
        Box::pin(async move { Ok(self.add_video(video)) })
    }
    fn finish_video(
        &self,
        id: String,
        meta: crate::services::VideoMeta,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        Box::pin(async move { self.complete_video(&id, meta, false) })
    }
    fn save_project(
        &self,
        id: String,
        json: String,
        edited: bool,
        changed_unix_ms: u64,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        Box::pin(async move {
            let mut items = self.items.lock();
            let item = items
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or_else(|| CoreError::new(ErrorCode::NotFound, id.clone()))?;
            item.edited = edited;
            item.edited_unix_ms = Some(changed_unix_ms);
            let item = item.clone();
            drop(items);
            self.projects.lock().push((id, json, edited));
            Ok(item)
        })
    }
    fn mark_recovered(
        &self,
        id: String,
        meta: crate::services::VideoMeta,
    ) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        Box::pin(async move { self.complete_video(&id, meta, true) })
    }
    fn ack_recovered(&self, id: String) -> BoxFuture<'_, Result<CaptureItem, CoreError>> {
        Box::pin(async move {
            let mut items = self.items.lock();
            let item = items
                .iter_mut()
                .find(|i| i.id == id)
                .ok_or_else(|| CoreError::new(ErrorCode::NotFound, id.clone()))?;
            item.recovered = false;
            Ok(item.clone())
        })
    }
    fn unfinished(&self) -> BoxFuture<'_, Result<Vec<(String, PathBuf)>, CoreError>> {
        Box::pin(async {
            let recording = self.recording.lock().clone();
            Ok(self
                .items
                .lock()
                .iter()
                .filter(|i| recording.contains(&i.id))
                .map(|i| (i.id.clone(), PathBuf::from(&i.bundle_path)))
                .collect())
        })
    }
    fn discard(&self, id: String) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            let mut items = self.items.lock();
            let Some(at) = items.iter().position(|i| i.id == id) else {
                return Err(CoreError::new(ErrorCode::NotFound, id));
            };
            let item = items.remove(at);
            self.recording.lock().retain(|r| *r != id);
            let _ = std::fs::remove_dir_all(&item.bundle_path);
            Ok(())
        })
    }
}

impl FakeLibrary {
    /// A video bundle in state recording.
    fn add_video(&self, video: crate::services::NewVideo) -> (CaptureItem, PathBuf) {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let mut items = self.items.lock();
        let id = format!("video-{}", NEXT.fetch_add(1, Ordering::SeqCst));
        let bundle = self.dir.join(format!("{id}.showoff"));
        std::fs::create_dir_all(&bundle).unwrap();
        let media = bundle.join("recording.mp4");
        let item = CaptureItem {
            id: id.clone(),
            kind: CaptureKind::Video,
            created_unix_ms: video.created_unix_ms,
            width_px: video.width_px,
            height_px: video.height_px,
            scale: video.scale,
            title: "Recording".into(),
            source: video.source,
            bundle_path: bundle.to_string_lossy().into_owned(),
            media_path: media.to_string_lossy().into_owned(),
            source_path: media.to_string_lossy().into_owned(),
            thumb_path: bundle.join("thumb.png").to_string_lossy().into_owned(),
            edited: false,
            bytes: 0,
            duration_ms: None,
            recovered: false,
            tracks: None,
            markers: None,
            edited_unix_ms: None,
            exported_path: None,
            exported_unix_ms: None,
            slides: None,
            scenes: None,
        };
        items.push(item.clone());
        self.recording.lock().push(id);
        (item, bundle)
    }

    fn complete_video(
        &self,
        id: &str,
        meta: crate::services::VideoMeta,
        recovered: bool,
    ) -> Result<CaptureItem, CoreError> {
        if !self.recording.lock().iter().any(|r| r == id) {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                format!("{id} is not recording"),
            ));
        }
        let mut items = self.items.lock();
        let item = items
            .iter_mut()
            .find(|i| i.id == id)
            .ok_or_else(|| CoreError::new(ErrorCode::NotFound, id.to_owned()))?;
        let media = PathBuf::from(&item.media_path);
        if !recovered && !media.is_file() {
            return Err(CoreError::new(
                ErrorCode::InvalidArgument,
                "no recording.mp4",
            ));
        }
        item.bytes = std::fs::metadata(&media).map_or(0, |m| m.len());
        item.duration_ms = Some(meta.duration_ms);
        item.tracks = Some(meta.tracks);
        item.markers = Some(meta.markers);
        item.recovered = recovered;
        if let Some((w, h)) = meta.size_px {
            item.width_px = w;
            item.height_px = h;
        }
        if meta.poster.is_some() {
            std::fs::write(&item.thumb_path, b"thumb").unwrap();
        }
        self.recording.lock().retain(|r| r != id);
        Ok(item.clone())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Copied {
    format: StillFormat,
    bytes: Arc<[u8]>,
    file: Option<PathBuf>,
}

#[derive(Default)]
struct FakeExport {
    clipboard: Mutex<Vec<Copied>>,
    revealed: Mutex<Vec<PathBuf>>,
    opened: Mutex<Vec<PathBuf>>,
    /// Files put on the clipboard as file references.
    files: Mutex<Vec<PathBuf>>,
    /// Text put on the clipboard.
    texts: Mutex<Vec<String>>,
    clipboard_broken: AtomicBool,
}

impl ExportService for FakeExport {
    fn copy_image(
        &self,
        format: StillFormat,
        bytes: Arc<[u8]>,
        file: Option<PathBuf>,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            if self.clipboard_broken.load(Ordering::SeqCst) {
                return Err(CoreError::new(ErrorCode::Platform, "pasteboard"));
            }
            self.clipboard.lock().push(Copied {
                format,
                bytes,
                file,
            });
            Ok(())
        })
    }
    fn save_new(
        &self,
        dir: PathBuf,
        format: StillFormat,
        bytes: Arc<[u8]>,
        _created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        Box::pin(async move {
            let extension = match format {
                StillFormat::Png => "png",
                StillFormat::Jpeg => "jpg",
                StillFormat::Webp => "webp",
            };
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join(format!("saved.{extension}"));
            std::fs::write(&path, &bytes).unwrap();
            Ok(path)
        })
    }
    fn save_to(&self, path: PathBuf, bytes: Arc<[u8]>) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            std::fs::write(&path, &bytes).unwrap();
            Ok(())
        })
    }
    fn reveal(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            self.revealed.lock().push(path);
            Ok(())
        })
    }
    fn open(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            self.opened.lock().push(path);
            Ok(())
        })
    }
    fn copy_file(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            self.files.lock().push(path);
            Ok(())
        })
    }
    fn copy_text(&self, text: String) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            if self.clipboard_broken.load(Ordering::SeqCst) {
                return Err(CoreError::new(ErrorCode::Platform, "pasteboard"));
            }
            self.texts.lock().push(text);
            Ok(())
        })
    }
    fn save_file_copy(
        &self,
        dir: PathBuf,
        source: PathBuf,
        _created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        Box::pin(async move {
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("saved.mp4");
            std::fs::copy(&source, &path)
                .map_err(|e| CoreError::new(ErrorCode::Io, e.to_string()))?;
            Ok(path)
        })
    }
    fn copy_file_to(&self, source: PathBuf, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            std::fs::copy(&source, &path)
                .map(|_| ())
                .map_err(|e| CoreError::new(ErrorCode::Io, e.to_string()))
        })
    }
}

struct Fakes {
    capture: Arc<FakeCapture>,
    library: Arc<FakeLibrary>,
    export: Arc<FakeExport>,
    recorder: Arc<record_tests::FakeRecorder>,
    text: Arc<copy_text_tests::FakeText>,
    core: Core,
    dir: tempfile::TempDir,
}

fn with_fakes() -> Fakes {
    with_fakes_and_mic(Arc::new(crate::mic::NoMic))
}

fn with_fakes_and_mic(mic: Arc<dyn crate::mic::MicService>) -> Fakes {
    let dir = tempfile::tempdir().unwrap();
    let capture = Arc::new(FakeCapture::default());
    let library = Arc::new(FakeLibrary::new(dir.path().join("bundles")));
    let export = Arc::new(FakeExport::default());
    let recorder = Arc::new(record_tests::FakeRecorder::default());
    let text = Arc::new(copy_text_tests::FakeText::default());
    let services = Services {
        capture: capture.clone(),
        library: library.clone(),
        export: export.clone(),
        recorder: recorder.clone(),
        video: Arc::new(crate::video_backend::UnsupportedVideo),
        mic,
        show: Arc::new(crate::show_backend::UnsupportedShow),
        live: Arc::new(crate::live_screen::NoScreen),
        text: text.clone(),
    };
    let core = Core::open_at(paths(&dir), services);
    Fakes {
        capture,
        library,
        export,
        recorder,
        text,
        core,
        dir,
    }
}

fn region() -> Target {
    Target::Region {
        display: 1,
        rect: Rect {
            x: 10.0,
            y: 20.0,
            w: 300.0,
            h: 200.0,
        },
    }
}

fn take(target: Target) -> TakeRequest {
    TakeRequest {
        target,
        copy: None,
        save: None,
        cursor: None,
        edit: None,
        copy_text: None,
    }
}

const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_MAGIC: &[u8] = b"\xff\xd8\xff";

#[test]
fn ping_and_info_report_the_version_and_the_locations() {
    let dir = tempfile::tempdir().unwrap();
    let core = open_bare(&dir);
    assert_eq!(core.ping().abi, ABI_VERSION);
    let info = core.info();
    assert_eq!(info.abi, 8);
    assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(Path::new(&info.data_dir), core.data_dir());
    assert_eq!(
        Path::new(&info.library_dir),
        core.data_dir().join("Pictures/Library")
    );
    // Opening and reading wrote nothing.
    assert_eq!(std::fs::read_dir(core.data_dir()).unwrap().count(), 0);
}

#[tokio::test]
async fn settings_set_persists_and_broadcasts() {
    let dir = tempfile::tempdir().unwrap();
    let core = open_bare(&dir);
    let mut events = core.subscribe();
    let settings = core
        .set_settings(&json!({"copy_after_capture": false, "still_format": "jpeg"}))
        .await
        .unwrap();
    assert!(!settings.copy_after_capture);
    assert_eq!(settings.still_format, StillFormat::Jpeg);
    assert_eq!(
        drain(&mut events),
        [Event::SettingsChanged {
            settings: settings.clone()
        }]
    );
    assert_eq!(core.settings(), settings);
    drop(core);
    assert_eq!(open_bare(&dir).settings(), settings);
}

#[tokio::test]
async fn a_rejected_settings_change_sends_no_event() {
    let dir = tempfile::tempdir().unwrap();
    let core = open_bare(&dir);
    let mut events = core.subscribe();
    for bad in [
        json!({"nope": true}),
        json!({"primary_shortcut": "not a key"}),
        json!({"primary_shortcut": "cmd+"}),
        json!({"primary_shortcut": ""}),
    ] {
        let err = core.set_settings(&bad).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{bad}");
    }
    assert!(drain(&mut events).is_empty());
    assert_eq!(core.settings().primary_shortcut, "cmd+shift+2");
    // A well-formed one is accepted.
    let settings = core
        .set_settings(&json!({"primary_shortcut": "cmd+shift+5"}))
        .await
        .unwrap();
    assert_eq!(settings.primary_shortcut, "cmd+shift+5");
}

#[tokio::test]
async fn recording_shortcuts_are_checked_like_the_primary_one() {
    let dir = tempfile::tempdir().unwrap();
    let core = open_bare(&dir);
    for bad in [
        json!({"shortcut_record_stop": "not a key"}),
        json!({"shortcut_record_pause": ""}),
        json!({"shortcut_record_marker": "cmd+"}),
        json!({"record_fps": 25}),
        json!({"record_countdown_s": 7}),
        json!({"shortcut_screenshot_open": "not a key"}),
        json!({"shortcut_record_open": "cmd+"}),
        json!({"shortcut_text_open": "not a key"}),
        json!({"shortcut_text_open": ""}),
    ] {
        let err = core.set_settings(&bad).await.unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{bad}");
    }
    let settings = core
        .set_settings(&json!({
            "shortcut_record_stop": "cmd+shift+9",
            "shortcut_record_open": "cmd+shift+6",
            "record_countdown_s": 10,
            "record_mic": true,
            "record_mic_device": "USB-Mic",
            "record_codec": "h264",
        }))
        .await
        .unwrap();
    assert_eq!(
        settings.shortcut_record_stop.as_deref(),
        Some("cmd+shift+9")
    );
    assert!(settings.record_mic);
    let settings = core
        .set_settings(&json!({"shortcut_record_stop": null, "record_mic_device": null}))
        .await
        .unwrap();
    assert_eq!(settings.shortcut_record_stop, None);
    assert_eq!(settings.record_mic_device, None);
    assert_eq!(open_bare(&dir).settings(), settings);
}

#[tokio::test]
async fn a_new_library_dir_is_opened_first_and_announced() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    let wanted = fakes.dir.path().join("elsewhere");
    let settings = fakes
        .core
        .set_settings(&json!({"library_dir": wanted}))
        .await
        .unwrap();
    assert_eq!(*fakes.library.relocated.lock(), [wanted]);
    assert_eq!(
        drain(&mut events),
        [
            Event::SettingsChanged { settings },
            Event::LibraryChanged {
                reason: LibraryChange::Rebuilt,
                id: None,
            },
        ]
    );

    // A directory the library cannot use changes nothing.
    let before = fakes.core.settings();
    let unusable = fakes.dir.path().join("unusable");
    let err = fakes
        .core
        .set_settings(&json!({"library_dir": unusable}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Io);
    assert_eq!(fakes.core.settings(), before);
    assert!(drain(&mut events).is_empty());
}

#[test]
fn a_ui_request_is_rebroadcast() {
    let dir = tempfile::tempdir().unwrap();
    let core = open_bare(&dir);
    let mut events = core.subscribe();
    core.ui_request(UiRequest {
        action: "overlay.open".into(),
        args: Some(json!({"mode": "window"})),
    })
    .unwrap();
    core.ui_request(UiRequest {
        action: "library.open".into(),
        args: None,
    })
    .unwrap();
    assert_eq!(
        drain(&mut events),
        [
            Event::UiRequested {
                action: "overlay.open".into(),
                args: json!({"mode": "window"}),
            },
            Event::UiRequested {
                action: "library.open".into(),
                args: json!({}),
            },
        ]
    );
    for bad in [
        UiRequest {
            action: String::new(),
            args: None,
        },
        UiRequest {
            action: "x".into(),
            args: Some(json!([1])),
        },
    ] {
        assert_eq!(
            core.ui_request(bad).unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }
}

#[tokio::test]
async fn without_services_the_work_ops_are_unsupported() {
    let dir = tempfile::tempdir().unwrap();
    let core = open_bare(&dir);
    let mut events = core.subscribe();
    let unsupported = ErrorCode::Unsupported;
    assert_eq!(
        core.permission_status().await.unwrap_err().code,
        unsupported
    );
    assert_eq!(core.content().await.unwrap_err().code, unsupported);
    assert_eq!(core.snapshot(1).await.unwrap_err().code, unsupported);
    assert_eq!(
        core.library_get("a".into()).await.unwrap_err().code,
        unsupported
    );
    assert!(drain(&mut events).is_empty());

    let err = core
        .take(take(Target::Display { display: 1 }))
        .await
        .unwrap_err();
    assert_eq!(err.code, unsupported);
    assert_eq!(
        drain(&mut events),
        [Event::CaptureFailed {
            code: unsupported,
            message: err.message,
        }]
    );
}

#[tokio::test]
async fn a_capture_is_copied_stored_and_announced() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    let item = fakes
        .core
        .take(take(Target::Display { display: 1 }))
        .await
        .unwrap();
    assert_eq!(item.id, "item-1");
    assert_eq!((item.width_px, item.height_px), (2, 1));
    // `added` comes before `finished`.
    assert_eq!(
        drain(&mut events),
        [
            Event::LibraryChanged {
                reason: LibraryChange::Added,
                id: Some("item-1".into()),
            },
            Event::CaptureFinished {
                item: item.clone(),
                copied: true,
                opened_editor: false,
                text_lines: None,
                saved_path: None,
            },
        ]
    );
    // Default settings: the clipboard gets the PNG alone, and the library
    // stores those same bytes.
    let clipboard = fakes.export.clipboard.lock().clone();
    assert_eq!(clipboard.len(), 1);
    assert_eq!(clipboard[0].format, StillFormat::Png);
    assert_eq!(clipboard[0].file, None);
    assert!(clipboard[0].bytes.starts_with(PNG_MAGIC));
    assert_eq!(
        std::fs::read(&item.media_path).unwrap(),
        clipboard[0].bytes.to_vec()
    );
    // The PNG is the picture: red, then blue.
    let decoded = codec::decode_png(&clipboard[0].bytes).unwrap();
    assert_eq!(decoded.data, [255, 0, 0, 255, 0, 0, 255, 255]);

    let timings = fakes.core.last_take_timings().unwrap();
    assert!(timings.total_ms >= timings.to_clipboard_ms && timings.to_clipboard_ms > 0.0);
    assert_eq!(timings.save_ms, 0.0);
}

#[tokio::test]
async fn the_request_overrides_the_settings_for_copy_and_save() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    let item = fakes
        .core
        .take(TakeRequest {
            target: Target::Window { window: 7 },
            copy: Some(false),
            save: Some(true),
            cursor: None,
            edit: None,
            copy_text: None,
        })
        .await
        .unwrap();
    let saved = PathBuf::from(fakes.core.settings().export_dir).join("saved.png");
    assert!(std::fs::read(&saved).unwrap().starts_with(PNG_MAGIC));
    assert!(fakes.export.clipboard.lock().is_empty());
    assert_eq!(
        drain(&mut events).pop(),
        Some(Event::CaptureFinished {
            item,
            copied: false,
            opened_editor: false,
            text_lines: None,
            saved_path: Some(saved.to_string_lossy().into_owned()),
        })
    );

    // Reveal shows the saved file while it exists, then the bundle.
    fakes.core.library_reveal("item-1".into()).await.unwrap();
    std::fs::remove_file(&saved).unwrap();
    fakes.core.library_reveal("item-1".into()).await.unwrap();
    assert_eq!(
        *fakes.export.revealed.lock(),
        [saved, fakes.dir.path().join("bundles/item-1.showoff")]
    );
    assert_eq!(
        fakes
            .core
            .library_reveal("nope".into())
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn saved_and_copied_puts_the_file_reference_on_the_clipboard() {
    let fakes = with_fakes();
    fakes
        .core
        .set_settings(&json!({"save_after_capture": true, "still_format": "jpeg"}))
        .await
        .unwrap();
    let item = fakes.core.take(take(region())).await.unwrap();
    let saved = PathBuf::from(fakes.core.settings().export_dir).join("saved.jpg");
    // The file is in the settings' format; the clipboard image and the
    // library's media stay PNG.
    assert!(std::fs::read(&saved).unwrap().starts_with(JPEG_MAGIC));
    let clipboard = fakes.export.clipboard.lock().clone();
    assert_eq!(clipboard.len(), 1);
    assert_eq!(clipboard[0].format, StillFormat::Png);
    assert_eq!(clipboard[0].file.as_deref(), Some(saved.as_path()));
    assert!(
        std::fs::read(&item.media_path)
            .unwrap()
            .starts_with(PNG_MAGIC)
    );
    assert!(fakes.core.last_take_timings().unwrap().save_ms > 0.0);
}

#[tokio::test]
async fn a_failed_copy_does_not_fail_the_capture() {
    let fakes = with_fakes();
    fakes.export.clipboard_broken.store(true, Ordering::SeqCst);
    let mut events = fakes.core.subscribe();
    let item = fakes.core.take(take(region())).await.unwrap();
    assert!(matches!(
        drain(&mut events).pop(),
        Some(Event::CaptureFinished { item: got, copied: false, opened_editor: false, text_lines: None, saved_path: None }) if got == item
    ));
}

#[tokio::test]
async fn a_failed_capture_is_an_error_and_an_event() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    let err = fakes
        .core
        .take(take(Target::Window { window: 404 }))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert_eq!(
        drain(&mut events),
        [Event::CaptureFailed {
            code: ErrorCode::NotFound,
            message: "window 404".into(),
        }]
    );
    let empty = Target::Region {
        display: 1,
        rect: Rect {
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 10.0,
        },
    };
    assert_eq!(
        fakes.core.take(take(empty)).await.unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert!(matches!(
        drain(&mut events)[..],
        [Event::CaptureFailed {
            code: ErrorCode::InvalidArgument,
            ..
        }]
    ));

    // A library that cannot store it is a failed capture too.
    fakes.library.broken.store(true, Ordering::SeqCst);
    let err = fakes.core.take(take(region())).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Io);
    assert_eq!(
        drain(&mut events),
        [Event::CaptureFailed {
            code: ErrorCode::Io,
            message: "disk full".into(),
        }]
    );
    assert_eq!(fakes.core.settings().last_region, None);
}

#[tokio::test]
async fn the_last_region_is_remembered_and_can_be_taken_again() {
    let fakes = with_fakes();
    let err = fakes.core.take(take(Target::LastRegion)).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);

    let mut events = fakes.core.subscribe();
    fakes.core.take(take(region())).await.unwrap();
    let Target::Region { display, rect } = region() else {
        unreachable!()
    };
    let remembered = DisplayRegion { display, rect };
    assert_eq!(fakes.core.settings().last_region, Some(remembered));
    assert!(drain(&mut events).iter().any(|event| matches!(
        event,
        Event::SettingsChanged { settings } if settings.last_region == Some(remembered)
    )));
    // It survives a restart.
    assert_eq!(
        Core::open_at(paths(&fakes.dir), Services::unsupported())
            .settings()
            .last_region,
        Some(remembered)
    );

    fakes.core.take(take(Target::LastRegion)).await.unwrap();
    let expected = StillTarget::Region { display, rect };
    assert_eq!(*fakes.capture.stills.lock(), [expected, expected]);
    // The same region again is not a settings change.
    assert!(
        !drain(&mut events)
            .iter()
            .any(|event| matches!(event, Event::SettingsChanged { .. }))
    );
}

#[tokio::test]
async fn export_picks_the_format_and_reports_the_path() {
    let fakes = with_fakes();
    let item = fakes.core.take(take(region())).await.unwrap();
    let stored = std::fs::read(&item.media_path).unwrap();
    let request = |destination, format, path: Option<&Path>| ExportRequest {
        id: "item-1".into(),
        destination,
        format,
        quality: None,
        path: path.map(|p| p.to_string_lossy().into_owned()),
    };

    // A path: written exactly there, in the format its extension names.
    let png_path = fakes.dir.path().join("out/exact.png");
    std::fs::create_dir_all(png_path.parent().unwrap()).unwrap();
    let reply = fakes
        .core
        .export(request(ExportDestination::File, None, Some(&png_path)))
        .await
        .unwrap();
    assert_eq!(
        reply.path.as_deref().map(Path::new),
        Some(png_path.as_path())
    );
    // An unedited capture as PNG is the stored file, byte for byte.
    assert_eq!(std::fs::read(&png_path).unwrap(), stored);

    let jpg_path = fakes.dir.path().join("out/exact.jpg");
    fakes
        .core
        .export(request(ExportDestination::File, None, Some(&jpg_path)))
        .await
        .unwrap();
    assert!(std::fs::read(&jpg_path).unwrap().starts_with(JPEG_MAGIC));

    // The request's format wins over the extension.
    let odd_path = fakes.dir.path().join("out/odd.png");
    fakes
        .core
        .export(request(
            ExportDestination::File,
            Some(StillFormat::Webp),
            Some(&odd_path),
        ))
        .await
        .unwrap();
    assert!(std::fs::read(&odd_path).unwrap().starts_with(b"RIFF"));

    // No path: a new file in the export directory, in the settings' format.
    fakes
        .core
        .set_settings(&json!({"still_format": "jpeg", "jpeg_quality": 75}))
        .await
        .unwrap();
    let reply = fakes
        .core
        .export(request(ExportDestination::File, None, None))
        .await
        .unwrap();
    let generated = PathBuf::from(fakes.core.settings().export_dir).join("saved.jpg");
    assert_eq!(
        reply.path.as_deref().map(Path::new),
        Some(generated.as_path())
    );
    assert!(std::fs::read(&generated).unwrap().starts_with(JPEG_MAGIC));

    // The clipboard gets a PNG whatever the settings say, with a reference
    // to the file the capture was last exported as.
    fakes.export.clipboard.lock().clear();
    assert_eq!(
        fakes
            .core
            .export(request(ExportDestination::Clipboard, None, None))
            .await
            .unwrap(),
        ExportReply { path: None }
    );
    assert_eq!(
        *fakes.export.clipboard.lock(),
        [Copied {
            format: StillFormat::Png,
            bytes: stored.into(),
            file: Some(generated),
        }]
    );

    let mut missing = request(ExportDestination::Clipboard, None, None);
    missing.id = "nope".into();
    assert_eq!(
        fakes.core.export(missing).await.unwrap_err().code,
        ErrorCode::NotFound
    );
    let mut bad_quality = request(ExportDestination::Clipboard, None, None);
    bad_quality.quality = Some(0);
    assert_eq!(
        fakes.core.export(bad_quality).await.unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    let relative = request(ExportDestination::File, None, Some(Path::new("a.png")));
    assert_eq!(
        fakes.core.export(relative).await.unwrap_err().code,
        ErrorCode::InvalidArgument
    );
}

#[tokio::test]
async fn delete_removes_and_announces() {
    let fakes = with_fakes();
    fakes.core.take(take(region())).await.unwrap();
    let mut events = fakes.core.subscribe();
    fakes.core.library_delete("item-1".into()).await.unwrap();
    assert_eq!(
        drain(&mut events),
        [Event::LibraryChanged {
            reason: LibraryChange::Removed,
            id: Some("item-1".into()),
        }]
    );
    assert_eq!(
        fakes
            .core
            .library_delete("item-1".into())
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    assert!(drain(&mut events).is_empty());
}

#[tokio::test]
async fn retention_runs_when_the_library_is_first_used() {
    let fakes = with_fakes();
    fakes
        .core
        .set_settings(&json!({"retention_days": 30}))
        .await
        .unwrap();
    *fakes.library.prunable.lock() = vec!["old-1".into(), "old-2".into()];
    let mut events = fakes.core.subscribe();
    let list = LibraryListRequest {
        query: None,
        kind: None,
        limit: 10,
        offset: 0,
    };
    fakes.core.library_list(list.clone()).await.unwrap();
    fakes.core.library_list(list).await.unwrap();
    // Once, with the setting's value, and each removal is announced.
    assert_eq!(*fakes.library.pruned_with.lock(), [30]);
    assert_eq!(fakes.library.warmed.load(Ordering::SeqCst), 1);
    assert_eq!(
        drain(&mut events),
        [
            Event::LibraryChanged {
                reason: LibraryChange::Removed,
                id: Some("old-1".into()),
            },
            Event::LibraryChanged {
                reason: LibraryChange::Removed,
                id: Some("old-2".into()),
            },
        ]
    );
}

#[tokio::test]
async fn without_a_retention_setting_nothing_is_pruned() {
    let fakes = with_fakes();
    // `capture.content` warms the library too.
    fakes.core.content().await.unwrap();
    assert_eq!(fakes.library.warmed.load(Ordering::SeqCst), 1);
    assert!(fakes.library.pruned_with.lock().is_empty());
}

#[tokio::test]
async fn a_snapshot_is_parked_under_a_single_use_token() {
    let fakes = with_fakes();
    let reply = fakes.core.snapshot(3).await.unwrap();
    assert_eq!((reply.width_px, reply.height_px), (3024, 1964));
    let surface = fakes.core.take_surface(reply.surface_token).unwrap();
    assert_eq!(surface.into_raw() as usize, 0x2003);
    assert!(fakes.core.take_surface(reply.surface_token).is_none());

    // One nobody collects is released when the core goes away.
    fakes.core.snapshot(3).await.unwrap();
    let released = fakes.capture.released.clone();
    let before = released.load(Ordering::SeqCst);
    drop(fakes);
    assert_eq!(released.load(Ordering::SeqCst), before + 1);
}

#[tokio::test]
async fn permissions_come_from_the_capture_service() {
    let fakes = with_fakes();
    assert_eq!(
        fakes.core.permission_status().await.unwrap(),
        PermissionReply {
            screen_recording: Permission::Denied,
            microphone: Permission::Granted,
            input_monitoring: Permission::Granted,
        }
    );
    assert_eq!(
        fakes
            .core
            .request_permission(PermissionKind::ScreenRecording)
            .await
            .unwrap(),
        PermissionReply {
            screen_recording: Permission::Granted,
            microphone: Permission::Granted,
            input_monitoring: Permission::Granted,
        }
    );
    // Microphone and Input Monitoring come from the recorder.
    *fakes.recorder.mic.lock() = Permission::Unknown;
    *fakes.recorder.input.lock() = Permission::Denied;
    let status = fakes.core.permission_status().await.unwrap();
    assert_eq!(status.microphone, Permission::Unknown);
    assert_eq!(status.input_monitoring, Permission::Denied);
    let asked = fakes
        .core
        .request_permission(PermissionKind::Microphone)
        .await
        .unwrap();
    assert_eq!(asked.microphone, Permission::Granted);
    assert_eq!(*fakes.recorder.asked.lock(), ["microphone"]);
    let asked = fakes
        .core
        .request_permission(PermissionKind::InputMonitoring)
        .await
        .unwrap();
    assert_eq!(asked.input_monitoring, Permission::Granted);
}

#[tokio::test]
async fn library_open_opens_the_media_and_ack_recovered_returns_the_item() {
    let fakes = with_fakes();
    let item = fakes
        .core
        .take(TakeRequest {
            target: region(),
            copy: Some(false),
            save: Some(false),
            cursor: None,
            edit: None,
            copy_text: None,
        })
        .await
        .unwrap();
    fakes.core.library_open(item.id.clone()).await.unwrap();
    assert_eq!(
        *fakes.export.opened.lock(),
        [PathBuf::from(&item.media_path)]
    );
    let err = fakes.core.library_open("nope".into()).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);

    // A capture that is not recovered comes back as it is.
    let acked = fakes
        .core
        .library_ack_recovered(item.id.clone())
        .await
        .unwrap();
    assert_eq!(acked, item);
    assert!(!acked.recovered);
    let err = fakes
        .core
        .library_ack_recovered("nope".into())
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn recording_ops_answer_without_a_recorder() {
    let dir = tempfile::tempdir().unwrap();
    let core = open_bare(&dir);
    let mut events = core.subscribe();
    assert_eq!(
        core.record_status().await.unwrap(),
        showoff_types::RecordStatusReply { state: None }
    );
    let unsupported = [
        core.record_prepare(Default::default()).await.unwrap_err(),
        core.record_start(showoff_types::RecordStartRequest {
            target: Target::Display { display: 1 },
            mic: None,
            system_audio: None,
            countdown_s: None,
            cursor: None,
            edit: None,
        })
        .await
        .unwrap_err(),
    ];
    for err in unsupported {
        assert_eq!(err.code, ErrorCode::Unsupported, "{err}");
    }
    assert_eq!(
        core.audio_devices().await.unwrap_err().code,
        ErrorCode::Unsupported
    );
    let not_recording = [
        core.record_pause().await.map(|_| ()).unwrap_err(),
        core.record_resume().await.map(|_| ()).unwrap_err(),
        core.record_stop().await.map(|_| ()).unwrap_err(),
        core.record_discard().await.unwrap_err(),
        core.record_restart().await.map(|_| ()).unwrap_err(),
        core.record_marker(Default::default())
            .await
            .map(|_| ())
            .unwrap_err(),
        core.record_set_mic(Default::default())
            .await
            .map(|_| ())
            .unwrap_err(),
    ];
    for err in not_recording {
        assert_eq!(err.code, ErrorCode::NotRecording, "{err}");
    }
    // Only the refused start says anything.
    let events = drain(&mut events);
    assert!(
        events.iter().all(|e| matches!(
            e,
            Event::RecordFailed {
                code: ErrorCode::Unsupported,
                ..
            }
        )),
        "{events:?}"
    );
    assert_eq!(events.len(), 1);
}

#[test]
fn open_resolves_the_configured_data_dir() {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open(CoreConfig {
        data_dir: Some(dir.path().to_path_buf()),
        trash: Some(false),
        silent: false,
        tone_mic: false,
    })
    .unwrap();
    // `SHOWOFF_DATA_DIR`, if set for the test run, wins over the config.
    match std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty()) {
        None => assert_eq!(core.data_dir(), dir.path()),
        Some(env) => assert_eq!(core.data_dir(), std::path::absolute(env).unwrap()),
    }
}

// ------------------------------------------------------------------------
// The real library and destinations (no screen and no clipboard needed).

/// A core over the real services under `dir`, with the capture replaced by
/// the fake so the test needs no screen. Deletes unlink.
fn with_real_library(dir: &tempfile::TempDir) -> (Core, Arc<FakeExport>) {
    let paths = paths(dir);
    let settings = SettingsStore::open(&paths);
    let (events, _) = broadcast::channel(EVENT_BUFFER);
    let mut services = real::services(
        &paths,
        PathBuf::from(settings.get().library_dir),
        false,
        events.clone(),
    );
    services.capture = Arc::new(FakeCapture::default());
    // The real file destination, but never the real clipboard or Finder.
    let export = Arc::new(FakeExport::default());
    services.export = Arc::new(RealFilesFakeClipboard {
        files: real::services(&paths, PathBuf::new(), false, events.clone()).export,
        fake: export.clone(),
    });
    (
        Core::build(paths, settings, events, services, false),
        export,
    )
}

struct RealFilesFakeClipboard {
    files: Arc<dyn ExportService>,
    fake: Arc<FakeExport>,
}

impl ExportService for RealFilesFakeClipboard {
    fn copy_image(
        &self,
        format: StillFormat,
        bytes: Arc<[u8]>,
        file: Option<PathBuf>,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        self.fake.copy_image(format, bytes, file)
    }
    fn save_new(
        &self,
        dir: PathBuf,
        format: StillFormat,
        bytes: Arc<[u8]>,
        created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        self.files.save_new(dir, format, bytes, created_unix_ms)
    }
    fn save_to(&self, path: PathBuf, bytes: Arc<[u8]>) -> BoxFuture<'_, Result<(), CoreError>> {
        self.files.save_to(path, bytes)
    }
    fn reveal(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        self.fake.reveal(path)
    }
    fn open(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        self.fake.open(path)
    }
}

async fn next_event(events: &mut broadcast::Receiver<Event>) -> Event {
    tokio::time::timeout(Duration::from_secs(10), events.recv())
        .await
        .expect("an event within 10 s")
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_real_library_stores_lists_exports_and_deletes() {
    let dir = tempfile::tempdir().unwrap();
    let (core, export) = with_real_library(&dir);
    let list = |query: Option<&str>, limit, offset| LibraryListRequest {
        query: query.map(str::to_owned),
        kind: None,
        limit,
        offset,
    };

    // Empty, and an unknown id is `not_found` everywhere, whatever it
    // looks like.
    let page = core.library_list(list(None, 10, 0)).await.unwrap();
    assert_eq!((page.items.len(), page.total), (0, 0));
    for id in ["01JDOESNOTEXIST0000000000", "no-such-id", "../etc", ""] {
        let not_found = ErrorCode::NotFound;
        assert_eq!(
            core.library_get(id.into()).await.unwrap_err().code,
            not_found,
            "{id:?}"
        );
        assert_eq!(
            core.library_delete(id.into()).await.unwrap_err().code,
            not_found
        );
        assert_eq!(
            core.library_reveal(id.into()).await.unwrap_err().code,
            not_found
        );
        let request = ExportRequest {
            id: id.into(),
            destination: ExportDestination::Clipboard,
            format: None,
            quality: None,
            path: None,
        };
        assert_eq!(core.export(request).await.unwrap_err().code, not_found);
    }

    // Three captures; saved as files too.
    let mut events = core.subscribe();
    let mut ids = Vec::new();
    for _ in 0..3 {
        let item = core
            .take(TakeRequest {
                target: region(),
                copy: None,
                save: Some(true),
                cursor: None,
                edit: None,
                copy_text: None,
            })
            .await
            .unwrap();
        // The reply is held until the thumbnail file exists.
        assert!(Path::new(&item.thumb_path).is_file());
        ids.push(item.id);
    }
    let library_dir = PathBuf::from(core.settings().library_dir);
    let export_dir = PathBuf::from(core.settings().export_dir);
    let first = core.library_get(ids[0].clone()).await.unwrap();
    assert_eq!(first.kind, CaptureKind::Still);
    assert_eq!((first.width_px, first.height_px, first.scale), (2, 1, 2.0));
    assert_eq!(first.source.kind, SourceKind::Region);
    assert_eq!(first.source.display, Some(1));
    assert!(Path::new(&first.bundle_path).starts_with(&library_dir));
    assert!(
        std::fs::read(&first.media_path)
            .unwrap()
            .starts_with(PNG_MAGIC)
    );
    assert!(first.created_unix_ms > 1_700_000_000_000);

    // The clipboard got each PNG with a reference to its saved file, which
    // is in the export directory under the template name.
    let copies = export.clipboard.lock().clone();
    assert_eq!(copies.len(), 3);
    for copy in &copies {
        let file = copy.file.as_ref().unwrap();
        assert_eq!(file.parent(), Some(export_dir.as_path()));
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("ShowOff ") && name.ends_with(".png"),
            "{name}"
        );
        assert_eq!(std::fs::read(file).unwrap(), copy.bytes.to_vec());
    }

    // Each thumbnail lands and is announced as `updated`.
    let mut updated = Vec::new();
    while updated.len() < 3 {
        if let Event::LibraryChanged {
            reason: LibraryChange::Updated,
            id: Some(id),
        } = next_event(&mut events).await
        {
            updated.push(id);
        }
    }
    updated.sort();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(updated, sorted);
    assert!(Path::new(&first.thumb_path).is_file());

    // Newest first; limit, offset and total.
    let page = core.library_list(list(None, 2, 0)).await.unwrap();
    assert_eq!(page.total, 3);
    let got: Vec<&str> = page.items.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(got, [ids[2].as_str(), ids[1].as_str()]);
    let page = core.library_list(list(None, 2, 2)).await.unwrap();
    assert_eq!((page.items.len(), page.total), (1, 3));
    let page = core.library_list(list(None, 2, 9)).await.unwrap();
    assert_eq!((page.items.len(), page.total), (0, 3));
    // Text search is case-insensitive on the title; a miss is an empty page.
    let title = first.title.to_uppercase();
    let page = core.library_list(list(Some(&title), 10, 0)).await.unwrap();
    assert_eq!(page.total, 3);
    let page = core
        .library_list(list(Some("zzz-nothing-matches"), 10, 0))
        .await
        .unwrap();
    assert_eq!((page.items.len(), page.total), (0, 0));
    let videos = LibraryListRequest {
        kind: Some(CaptureKind::Video),
        ..list(None, 10, 0)
    };
    assert_eq!(core.library_list(videos).await.unwrap().total, 0);

    // Export to a path writes a PNG exactly there.
    let out = dir.path().join("exports/out.png");
    let reply = core
        .export(ExportRequest {
            id: ids[0].clone(),
            destination: ExportDestination::File,
            format: None,
            quality: None,
            path: Some(out.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    assert_eq!(reply.path.as_deref().map(Path::new), Some(out.as_path()));
    assert_eq!(
        std::fs::read(&out).unwrap(),
        std::fs::read(&first.media_path).unwrap()
    );

    // Delete: gone from disk and from the list; twice is `not_found`.
    core.library_delete(ids[0].clone()).await.unwrap();
    assert!(!Path::new(&first.bundle_path).exists());
    assert_eq!(core.library_list(list(None, 10, 0)).await.unwrap().total, 2);
    assert_eq!(
        core.library_delete(ids[0].clone()).await.unwrap_err().code,
        ErrorCode::NotFound
    );

    // Everything is under the data root.
    assert!(dir.path().join("library-index.sqlite3").is_file());
    assert!(library_dir.starts_with(dir.path()));
}

#[tokio::test(flavor = "multi_thread")]
async fn moving_the_real_library_starts_an_empty_one_and_back_finds_the_old() {
    let dir = tempfile::tempdir().unwrap();
    let (core, _) = with_real_library(&dir);
    let all = LibraryListRequest {
        query: None,
        kind: None,
        limit: 10,
        offset: 0,
    };
    core.take(take(region())).await.unwrap();
    let original = core.settings().library_dir;
    let elsewhere = dir.path().join("Elsewhere");
    core.set_settings(&json!({"library_dir": elsewhere}))
        .await
        .unwrap();
    assert!(elsewhere.is_dir());
    assert_eq!(core.library_list(all.clone()).await.unwrap().total, 0);
    core.set_settings(&json!({"library_dir": original}))
        .await
        .unwrap();
    assert_eq!(core.library_list(all).await.unwrap().total, 1);

    // A place that cannot be a directory is refused and nothing changes.
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, b"").unwrap();
    let err = core
        .set_settings(&json!({"library_dir": blocker.join("Library")}))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Io);
    assert_eq!(core.settings().library_dir, original);
}

#[tokio::test]
async fn a_capture_opens_the_editor_when_asked_and_takes_the_pointer() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    // Defaults: no editor, no pointer.
    let first = fakes.core.take(take(region())).await.unwrap();
    assert!(!drain(&mut events).iter().any(|e| matches!(
        e,
        Event::UiRequested { .. }
            | Event::CaptureFinished {
                opened_editor: true,
                ..
            }
    )));

    // The setting.
    fakes
        .core
        .set_settings(&json!({"open_editor_after_still": true, "still_cursor": true}))
        .await
        .unwrap();
    drain(&mut events);
    let second = fakes.core.take(take(region())).await.unwrap();
    let seen = drain(&mut events);
    let n = seen.len();
    assert!(n >= 2, "{seen:?}");
    assert!(
        matches!(&seen[n - 2], Event::CaptureFinished { item, opened_editor: true, .. } if item.id == second.id),
        "{seen:?}"
    );
    assert_eq!(
        seen[n - 1],
        Event::UiRequested {
            action: "editor.open".into(),
            args: json!({"id": second.id}),
        }
    );

    // The request wins over the setting, both ways.
    let mut request = take(region());
    request.edit = Some(false);
    request.cursor = Some(false);
    fakes.core.take(request).await.unwrap();
    assert!(!drain(&mut events).iter().any(|e| matches!(
        e,
        Event::UiRequested { .. }
            | Event::CaptureFinished {
                opened_editor: true,
                ..
            }
    )));
    assert_eq!(*fakes.capture.cursors.lock(), [false, true, false]);
    assert_ne!(first.id, second.id);
}
