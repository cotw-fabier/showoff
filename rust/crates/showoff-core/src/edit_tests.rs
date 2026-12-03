//! Edit sessions over the real library and the real engine, in a temporary
//! directory. Capture and the clipboard are faked: nothing here looks at the
//! screen or touches the pasteboard.

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;
use showoff_annot::{Command, Document};
use showoff_dest::{AlphaMode, ColorProfile, Image, PixelFormat};
use showoff_types::{
    EditApplyRequest, EditHitTestRequest, EditState, ExportDestination, ExportRequest, Permission,
    PixelPoint, PixelRect, Rect,
};

use super::*;
use crate::services::{CaptureService, ExportService, Snapshot, Still};

const WIDTH: u32 = 400;
const HEIGHT: u32 = 300;

/// A capture service that hands out one fixed picture: light grey with a
/// darker band, so edits show up against it.
struct Canned;

fn canned_image() -> Image {
    let mut data = Vec::with_capacity((WIDTH * HEIGHT * 4) as usize);
    for y in 0..HEIGHT {
        for _ in 0..WIDTH {
            let v = if (100..140).contains(&y) { 90 } else { 230 };
            data.extend_from_slice(&[v, v, v, 255]);
        }
    }
    Image::new(WIDTH, HEIGHT, PixelFormat::Bgra8, AlphaMode::Opaque, data)
        .unwrap()
        .with_color(ColorProfile::Srgb)
}

impl CaptureService for Canned {
    fn permission_status(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(Permission::Granted) })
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
    fn snapshot(&self, _display: u32) -> BoxFuture<'_, Result<Snapshot, CoreError>> {
        Box::pin(async { Err(CoreError::new(ErrorCode::Unsupported, "no snapshots here")) })
    }
    fn still(
        &self,
        _target: StillTarget,
        _cursor: bool,
    ) -> BoxFuture<'_, Result<Still, CoreError>> {
        Box::pin(async {
            Ok(Still {
                image: canned_image(),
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

/// Remembers what was "copied"; writes files for real.
#[derive(Default)]
struct Clipboard {
    copied: Mutex<Vec<Arc<[u8]>>>,
}

impl ExportService for Clipboard {
    fn copy_image(
        &self,
        _format: StillFormat,
        bytes: Arc<[u8]>,
        _file: Option<PathBuf>,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            self.copied.lock().push(bytes);
            Ok(())
        })
    }
    fn save_new(
        &self,
        dir: PathBuf,
        _format: StillFormat,
        bytes: Arc<[u8]>,
        _created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        Box::pin(async move {
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("saved.png");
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
    fn reveal(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
    fn open(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
}

struct Rig {
    core: Arc<Core>,
    clipboard: Arc<Clipboard>,
    dir: tempfile::TempDir,
}

/// A core over the real library and engine under a fresh directory.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let paths = DataPaths::resolve_with(Some(dir.path()), None, None).unwrap();
    let (events, _) = broadcast::channel(16);
    let mut services = real::services(&paths, paths.default_library_dir(), false, events);
    let clipboard = Arc::new(Clipboard::default());
    services.capture = Arc::new(Canned);
    services.export = clipboard.clone();
    Rig {
        core: Arc::new(Core::open_at(paths, services)),
        clipboard,
        dir,
    }
}

impl Rig {
    async fn capture(&self) -> CaptureItem {
        self.core
            .take(TakeRequest {
                target: Target::Region {
                    display: 1,
                    rect: Rect {
                        x: 0.0,
                        y: 0.0,
                        w: 200.0,
                        h: 150.0,
                    },
                },
                copy: Some(false),
                save: Some(false),
                cursor: None,
                edit: None,
                copy_text: None,
            })
            .await
            .unwrap()
    }

    async fn apply(&self, session: u64, command: serde_json::Value) -> EditState {
        self.apply_in(session, command, None).await
    }

    async fn apply_in(
        &self,
        session: u64,
        command: serde_json::Value,
        gesture: Option<u64>,
    ) -> EditState {
        let command: Command = serde_json::from_value(command).unwrap();
        self.core
            .edit_apply(EditApplyRequest {
                session,
                command,
                gesture,
            })
            .await
            .unwrap()
    }

    async fn export_png(&self, id: &str, name: &str) -> Image {
        let path = self.dir.path().join(name);
        self.core
            .export(ExportRequest {
                id: id.to_owned(),
                destination: ExportDestination::File,
                format: None,
                quality: None,
                path: Some(path.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        codec::decode_png(&std::fs::read(path).unwrap()).unwrap()
    }
}

fn drain(events: &mut broadcast::Receiver<Event>) -> Vec<Event> {
    std::iter::from_fn(|| events.try_recv().ok()).collect()
}

fn red_rectangle() -> serde_json::Value {
    json!({"kind": "add", "shape": {
        "kind": "rectangle",
        "rect": {"x": 40, "y": 30, "w": 120, "h": 80},
        "stroke": {"color": "#ff0000ff", "width": 6},
        "fill": "#ff0000ff",
    }})
}

fn pixel(image: &Image, x: u32, y: u32) -> [u8; 4] {
    let at = (y * image.width_px + x) as usize * 4;
    let px = &image.data[at..at + 4];
    [px[0], px[1], px[2], px[3]]
}

fn decoded(path: &str) -> Image {
    codec::decode_png(&std::fs::read(path).unwrap()).unwrap()
}

#[tokio::test]
async fn a_session_applies_undoes_and_reports_what_the_contract_says() {
    let rig = rig();
    let item = rig.capture().await;
    assert!(!rig.core.engine_started());
    let mut events = rig.core.subscribe();

    // Open: a full state over an empty document of the capture's size.
    let opened = rig.core.edit_open(item.id.clone()).await.unwrap();
    assert!(rig.core.engine_started());
    assert_eq!(opened.id, item.id);
    assert_eq!(opened.revision, 0);
    assert_eq!(
        opened.document,
        Some(Document::new(WIDTH, HEIGHT, 2.0)),
        "an empty document over the source"
    );
    assert_eq!(opened.bounds, Some(Default::default()));
    assert_eq!(opened.step_numbers, Some(Default::default()));
    assert_eq!(
        (opened.output_width_px, opened.output_height_px),
        (WIDTH, HEIGHT)
    );
    assert!(!opened.can_undo && !opened.can_redo);
    assert_eq!((opened.touched, opened.touched_bounds), (None, None));
    let session = opened.session;

    // Opening it again is the same session.
    let again = rig.core.edit_open(item.id.clone()).await.unwrap();
    assert_eq!(again, opened);

    // A plain apply: full reply, and the id of what was added.
    let added = rig.apply(session, red_rectangle()).await;
    assert_eq!(added.revision, 1);
    assert_eq!(added.touched, Some(1));
    let document = added.document.as_ref().unwrap();
    assert_eq!(document.objects.len(), 1);
    let bounds = added.bounds.as_ref().unwrap();
    // The stroke is centred on the edge: half its width outside.
    assert_eq!(bounds[&1], PixelRect::new(37.0, 27.0, 126.0, 86.0));
    assert_eq!(added.touched_bounds, Some(bounds[&1]));
    assert!(added.can_undo && !added.can_redo);

    // A drag: slim replies, one undo step.
    for step in 1..=3u64 {
        let moved = rig
            .apply_in(
                session,
                json!({"kind": "move", "id": 1, "dx": 10, "dy": 5}),
                Some(7),
            )
            .await;
        assert_eq!(moved.revision, 1 + step);
        assert_eq!(
            (&moved.document, &moved.bounds, &moved.step_numbers),
            (&None, &None, &None)
        );
        assert_eq!(moved.touched, Some(1));
        let d = step as f64;
        assert_eq!(
            moved.touched_bounds,
            Some(PixelRect::new(37.0 + 10.0 * d, 27.0 + 5.0 * d, 126.0, 86.0))
        );
    }
    let ended = rig.core.edit_end_gesture(session).await.unwrap();
    assert_eq!(ended.revision, 4, "ending a gesture changes nothing");
    assert_eq!(
        ended.bounds.as_ref().unwrap()[&1],
        PixelRect::new(67.0, 42.0, 126.0, 86.0)
    );

    // Step badges are numbered in the reply.
    let step = json!({"kind": "add", "shape": {"kind": "step", "center": {"x": 300, "y": 200}}});
    let first = rig.apply(session, step.clone()).await;
    let second = rig.apply(session, step).await;
    assert_eq!(first.step_numbers, Some([(2, 1)].into()));
    assert_eq!(second.step_numbers, Some([(2, 1), (3, 2)].into()));

    // Hit testing: topmost first, and nothing where nothing is.
    let hit = |x: f64, y: f64| {
        let core = rig.core.clone();
        async move {
            core.edit_hit_test(EditHitTestRequest {
                session,
                point: PixelPoint::new(x, y),
                tolerance: 4.0,
            })
            .await
            .unwrap()
            .ids
        }
    };
    assert_eq!(hit(100.0, 80.0).await, [1]);
    assert_eq!(hit(300.0, 200.0).await, [3, 2]);
    assert_eq!(hit(390.0, 10.0).await, [] as [u64; 0]);

    // Undo: the two badges, then the whole drag in one step, then the add.
    rig.core.edit_undo(session).await.unwrap();
    rig.core.edit_undo(session).await.unwrap();
    let undone = rig.core.edit_undo(session).await.unwrap();
    assert_eq!(
        undone.bounds.as_ref().unwrap()[&1],
        PixelRect::new(37.0, 27.0, 126.0, 86.0)
    );
    assert!(undone.can_undo && undone.can_redo);
    let empty = rig.core.edit_undo(session).await.unwrap();
    assert!(empty.document.as_ref().unwrap().objects.is_empty());
    assert!(!empty.can_undo && empty.can_redo);
    // Nothing left to undo: the state comes back as it is.
    let same = rig.core.edit_undo(session).await.unwrap();
    assert_eq!(same.revision, empty.revision);

    // Redo everything, then revert in one step and undo that.
    for _ in 0..4 {
        rig.core.edit_redo(session).await.unwrap();
    }
    rig.apply(
        session,
        json!({"kind": "set_crop", "crop": {"x": 10, "y": 10, "w": 100, "h": 50}}),
    )
    .await;
    let before = rig.core.edit_redo(session).await.unwrap();
    assert_eq!(before.document.as_ref().unwrap().objects.len(), 3);
    assert_eq!((before.output_width_px, before.output_height_px), (100, 50));
    let reverted = rig.core.edit_revert(session).await.unwrap();
    assert_eq!(
        reverted.document.as_ref().unwrap().objects.len()
            + usize::from(reverted.document.as_ref().unwrap().crop.is_some()),
        0
    );
    assert_eq!(
        (reverted.output_width_px, reverted.output_height_px),
        (WIDTH, HEIGHT)
    );
    let back = rig.core.edit_undo(session).await.unwrap();
    assert_eq!(back.document, before.document);

    // Every change was announced, in order, with nothing else in between.
    let revisions: Vec<u64> = drain(&mut events)
        .into_iter()
        .map(|event| match event {
            Event::EditChanged {
                session: s,
                revision,
                ..
            } => {
                assert_eq!(s, session);
                revision
            }
            other => panic!("unexpected {other:?}"),
        })
        .collect();
    assert!(revisions.is_sorted() && revisions.last() == Some(&back.revision));
}

#[tokio::test]
async fn refused_calls_say_why_and_change_nothing() {
    let rig = rig();
    let item = rig.capture().await;

    // No engine yet: closing an unknown session does not start one.
    let err = rig.core.edit_close(1).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert!(!rig.core.engine_started());

    let err = rig.core.edit_open("nope".into()).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);

    let session = rig.core.edit_open(item.id.clone()).await.unwrap().session;
    let unknown = session + 100;
    let apply = EditApplyRequest {
        session: unknown,
        command: Command::Clear,
        gesture: None,
    };
    assert_eq!(
        rig.core.edit_apply(apply).await.unwrap_err().code,
        ErrorCode::NotFound
    );
    for err in [
        rig.core.edit_undo(unknown).await.unwrap_err(),
        rig.core.edit_redo(unknown).await.unwrap_err(),
        rig.core.edit_revert(unknown).await.unwrap_err(),
        rig.core.edit_end_gesture(unknown).await.unwrap_err(),
        rig.core.edit_close(unknown).await.unwrap_err(),
        rig.core.edit_attach_texture(unknown, 1).await.unwrap_err(),
    ] {
        assert_eq!(err.code, ErrorCode::NotFound, "{err}");
    }

    // A command the model refuses is the caller's mistake.
    let mut events = rig.core.subscribe();
    for bad in [
        json!({"kind": "remove", "id": 99}),
        json!({"kind": "set_crop", "crop": {"x": 5000, "y": 0, "w": 10, "h": 10}}),
        json!({"kind": "reorder", "id": 99, "index": 0}),
    ] {
        let err = rig
            .core
            .edit_apply(EditApplyRequest {
                session,
                command: serde_json::from_value(bad).unwrap(),
                gesture: None,
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{err}");
    }
    // A command that changes nothing is fine and is not a change.
    let same = rig.apply(session, json!({"kind": "clear"})).await;
    assert_eq!(same.revision, 0);
    assert!(!same.can_undo);
    assert!(drain(&mut events).is_empty());

    // Closing an untouched session leaves the bundle alone.
    let closed = rig.core.edit_close(session).await.unwrap();
    assert_eq!(closed, item);
    assert_eq!(
        drain(&mut events),
        [Event::EditClosed {
            session,
            id: item.id.clone()
        }]
    );
    assert_eq!(
        rig.core.edit_undo(session).await.unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn closing_renders_the_edit_into_the_bundle_and_reopening_restores_it() {
    let rig = rig();
    let item = rig.capture().await;
    let source = std::fs::read(&item.media_path).unwrap();
    let thumb_before = std::fs::read(&item.thumb_path).unwrap();
    let mut events = rig.core.subscribe();

    let session = rig.core.edit_open(item.id.clone()).await.unwrap().session;
    rig.apply(session, red_rectangle()).await;
    let cropped = rig
        .apply(
            session,
            json!({"kind": "set_crop", "crop": {"x": 20, "y": 10, "w": 200, "h": 150}}),
        )
        .await;
    let document = cropped.document.clone().unwrap();
    drain(&mut events);

    let closed = rig.core.edit_close(session).await.unwrap();
    assert!(closed.edited);
    assert_eq!(closed.source_path, item.media_path);
    assert_eq!(
        Path::new(&closed.media_path),
        Path::new(&item.bundle_path).join("edited.png")
    );
    assert_eq!((closed.width_px, closed.height_px), (200, 150));
    assert_eq!(closed.bytes, item.bytes);
    assert_eq!(
        drain(&mut events),
        [
            Event::LibraryChanged {
                reason: LibraryChange::Updated,
                id: Some(item.id.clone()),
            },
            Event::EditClosed {
                session,
                id: item.id.clone(),
            },
        ]
    );
    // The source is untouched; the edited image is the crop with the
    // rectangle in it; the thumbnail is of the edited image.
    assert_eq!(std::fs::read(&closed.source_path).unwrap(), source);
    let edited = decoded(&closed.media_path);
    assert_eq!((edited.width_px, edited.height_px), (200, 150));
    assert_eq!(edited.alpha, AlphaMode::Opaque);
    assert_eq!(
        pixel(&edited, 60, 40),
        [255, 0, 0, 255],
        "inside the rectangle"
    );
    assert_eq!(pixel(&edited, 190, 140), [230, 230, 230, 255], "outside it");
    let thumb = decoded(&closed.thumb_path);
    assert_eq!((thumb.width_px, thumb.height_px), (200, 150));
    assert_ne!(std::fs::read(&closed.thumb_path).unwrap(), thumb_before);
    // The library agrees.
    assert_eq!(rig.core.library_get(item.id.clone()).await.unwrap(), closed);

    // Reopening restores the document; the history starts again.
    let reopened = rig.core.edit_open(item.id.clone()).await.unwrap();
    assert_ne!(reopened.session, session);
    assert_eq!(reopened.document, Some(document));
    assert_eq!(reopened.revision, 0);
    assert!(!reopened.can_undo && !reopened.can_redo);
    let same = rig.core.edit_undo(reopened.session).await.unwrap();
    assert_eq!(same.document, reopened.document);

    // Emptying the document again makes the capture unedited.
    rig.apply(reopened.session, json!({"kind": "remove", "id": 1}))
        .await;
    rig.apply(reopened.session, json!({"kind": "set_crop", "crop": null}))
        .await;
    let cleared = rig.core.edit_close(reopened.session).await.unwrap();
    assert!(!cleared.edited);
    assert_eq!(cleared.media_path, cleared.source_path);
    assert_eq!((cleared.width_px, cleared.height_px), (WIDTH, HEIGHT));
    assert!(!Path::new(&item.bundle_path).join("edited.png").exists());
    assert!(!Path::new(&item.bundle_path).join("document.json").exists());
    assert_eq!(std::fs::read(&cleared.thumb_path).unwrap(), thumb_before);
    assert_eq!(cleared, item);
}

#[tokio::test]
async fn the_document_is_saved_shortly_after_a_change() {
    let rig = rig();
    let item = rig.capture().await;
    let document_file = Path::new(&item.bundle_path).join("document.json");
    let session = rig.core.edit_open(item.id.clone()).await.unwrap().session;
    let state = rig.apply(session, red_rectangle()).await;
    assert!(!document_file.exists(), "saving is debounced");

    let deadline = Instant::now() + Duration::from_secs(5);
    while !document_file.exists() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let saved = std::fs::read_to_string(&document_file).unwrap();
    assert_eq!(
        Document::from_json(&saved).unwrap(),
        state.document.unwrap()
    );
    // Marked edited at once, so retention leaves it alone; the picture
    // follows when the session closes.
    let now = rig.core.library_get(item.id.clone()).await.unwrap();
    assert!(now.edited);
    assert_eq!(now.media_path, now.source_path);

    // A second core on the same directory (a restart after a crash) finds
    // the document.
    let paths = DataPaths::resolve_with(Some(rig.dir.path()), None, None).unwrap();
    let (events, _) = broadcast::channel(16);
    let other = Core::open_at(
        paths.clone(),
        real::services(&paths, paths.default_library_dir(), false, events),
    );
    let restored = other.edit_open(item.id.clone()).await.unwrap();
    assert_eq!(restored.document.unwrap().objects.len(), 1);
}

#[tokio::test]
async fn exports_render_edited_captures_and_copy_unedited_ones() {
    let rig = rig();
    let item = rig.capture().await;
    let source = std::fs::read(&item.media_path).unwrap();

    // Unedited: the stored bytes, and the engine is never started.
    let path = rig.dir.path().join("plain.png");
    let request = |destination, path: Option<&Path>| ExportRequest {
        id: item.id.clone(),
        destination,
        format: None,
        quality: None,
        path: path.map(|p| p.to_string_lossy().into_owned()),
    };
    rig.core
        .export(request(ExportDestination::File, Some(&path)))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), source);
    assert!(!rig.core.engine_started());

    // An open session with unsaved changes: the export flushes it and
    // renders what the session holds.
    let session = rig.core.edit_open(item.id.clone()).await.unwrap().session;
    // Still nothing to render: an open session with an empty document.
    rig.core
        .export(request(ExportDestination::File, Some(&path)))
        .await
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), source);

    rig.apply(session, red_rectangle()).await;
    rig.apply(
        session,
        json!({"kind": "set_crop", "crop": {"x": 20, "y": 10, "w": 200, "h": 150}}),
    )
    .await;
    let document_file = Path::new(&item.bundle_path).join("document.json");
    assert!(!document_file.exists());
    let open_export = rig.export_png(&item.id, "open.png").await;
    assert!(document_file.exists(), "the export flushed the session");
    assert_eq!((open_export.width_px, open_export.height_px), (200, 150));
    assert_eq!(pixel(&open_export, 60, 40), [255, 0, 0, 255]);
    assert_eq!(pixel(&open_export, 190, 140), [230, 230, 230, 255]);

    // To the clipboard too.
    rig.core
        .export(request(ExportDestination::Clipboard, None))
        .await
        .unwrap();
    let copied = rig.clipboard.copied.lock().last().cloned().unwrap();
    assert_eq!(codec::decode_png(&copied).unwrap().data, open_export.data);

    // Closed: the same picture, rendered from the stored document, and it
    // is the picture in the bundle.
    let closed = rig.core.edit_close(session).await.unwrap();
    let closed_export = rig.export_png(&item.id, "closed.png").await;
    assert_eq!(closed_export.data, open_export.data);
    assert_eq!(decoded(&closed.media_path).data, open_export.data);

    // JPEG goes through the same render.
    let jpeg = rig.dir.path().join("edited.jpg");
    rig.core
        .export(request(ExportDestination::File, Some(&jpeg)))
        .await
        .unwrap();
    assert!(std::fs::read(&jpeg).unwrap().starts_with(b"\xff\xd8\xff"));

    // Reopen, remove the rectangle, and the export changes with it.
    let session = rig.core.edit_open(item.id.clone()).await.unwrap().session;
    rig.apply(session, json!({"kind": "remove", "id": 1})).await;
    let without = rig.export_png(&item.id, "without.png").await;
    assert_eq!((without.width_px, without.height_px), (200, 150));
    assert_eq!(pixel(&without, 60, 40), [230, 230, 230, 255]);
    rig.core.edit_close(session).await.unwrap();
}

#[tokio::test]
async fn deleting_a_capture_ends_its_session() {
    let rig = rig();
    let item = rig.capture().await;
    let session = rig.core.edit_open(item.id.clone()).await.unwrap().session;
    rig.apply(session, red_rectangle()).await;
    let mut events = rig.core.subscribe();
    rig.core.library_delete(item.id.clone()).await.unwrap();
    let events = drain(&mut events);
    assert!(
        events.contains(&Event::EditClosed {
            session,
            id: item.id.clone()
        }),
        "{events:?}"
    );
    assert_eq!(
        rig.core.edit_undo(session).await.unwrap_err().code,
        ErrorCode::NotFound
    );
    assert!(!Path::new(&item.bundle_path).exists());
}

/// What the presenter saw.
#[derive(Default)]
struct Screen {
    presents: AtomicUsize,
    last: Mutex<Option<(i64, bool)>>,
}

/// A core whose frames go to a counting presenter, with a texture attached
/// to a session on a fresh capture. `None` on a machine with no Metal
/// device, where there is nothing to test.
async fn with_texture(rig: &Rig) -> Option<(u64, Arc<Screen>)> {
    let screen = Arc::new(Screen::default());
    let seen = screen.clone();
    rig.core
        .set_surface_presenter(Some(Arc::new(move |texture, surface| {
            seen.presents.fetch_add(1, Ordering::SeqCst);
            *seen.last.lock() = Some((texture, !surface.is_null()));
        })));
    let item = rig.capture().await;
    let session = rig.core.edit_open(item.id).await.unwrap().session;
    match rig.core.edit_attach_texture(session, 42).await {
        Ok(()) => Some((session, screen)),
        Err(err) if err.code == ErrorCode::Engine => {
            eprintln!("skipped: no preview on this machine ({err})");
            None
        }
        Err(err) => panic!("{err}"),
    }
}

#[tokio::test]
async fn every_frame_is_presented_to_the_attached_texture() {
    let rig = rig();
    let Some((session, screen)) = with_texture(&rig).await else {
        return;
    };
    // Attaching presents the current frame before it replies.
    assert_eq!(screen.presents.load(Ordering::SeqCst), 1);
    assert_eq!(*screen.last.lock(), Some((42, true)));

    // Each change is on screen when its reply arrives. (Counts are compared
    // with "more than before": a session left alone for a quarter of a
    // second settles, which presents once more.)
    let shown = || screen.presents.load(Ordering::SeqCst);
    let before = shown();
    rig.apply(session, red_rectangle()).await;
    assert!(shown() > before);
    let before = shown();
    rig.core.edit_undo(session).await.unwrap();
    assert!(shown() > before);
    // Ending a gesture settles the preview and shows that frame.
    let before = shown();
    rig.core.edit_end_gesture(session).await.unwrap();
    assert_eq!(shown(), before + 1);
    // Settled, and nothing changes: nothing is drawn.
    rig.core.edit_undo(session).await.unwrap();
    assert_eq!(shown(), before + 1);

    let latency = rig.core.take_edit_latency();
    assert_eq!((latency.calls, latency.frames), (2, 2));
    assert!(latency.apply_to_present_ms.iter().all(|ms| *ms > 0.0));
    assert_eq!(rig.core.take_edit_latency(), EditLatency::default());

    // After the close nothing is presented any more.
    rig.core.edit_close(session).await.unwrap();
    let after = screen.presents.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(screen.presents.load(Ordering::SeqCst), after);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flood_of_calls_is_drawn_in_few_frames_and_every_call_is_answered() {
    let rig = rig();
    let Some((session, screen)) = with_texture(&rig).await else {
        return;
    };
    rig.apply(session, red_rectangle()).await;
    // Settle now, so no idle settle lands in the middle of the count.
    rig.core.edit_end_gesture(session).await.unwrap();
    let before = screen.presents.load(Ordering::SeqCst);
    rig.core.take_edit_latency();

    // 500 moves sent without waiting for any reply.
    const CALLS: u64 = 500;
    let calls: Vec<_> = (0..CALLS)
        .map(|_| {
            let core = rig.core.clone();
            tokio::spawn(async move {
                core.edit_apply(EditApplyRequest {
                    session,
                    command: serde_json::from_value(
                        json!({"kind": "move", "id": 1, "dx": 0.25, "dy": 0.125}),
                    )
                    .unwrap(),
                    gesture: Some(1),
                })
                .await
            })
        })
        .collect();
    let mut revisions = Vec::new();
    for call in calls {
        revisions.push(call.await.unwrap().unwrap().revision);
    }
    revisions.sort_unstable();
    assert_eq!(revisions, (2..2 + CALLS).collect::<Vec<u64>>());

    let frames = screen.presents.load(Ordering::SeqCst) - before;
    let latency = rig.core.take_edit_latency();
    assert_eq!(latency.calls, CALLS);
    assert!(latency.frames as usize <= frames && latency.frames > 0);
    assert!(
        (frames as u64) < CALLS,
        "{frames} frames for {CALLS} calls: nothing was coalesced"
    );
    eprintln!(
        "{CALLS} calls at once: {frames} frames, worst call to present {:.1} ms",
        latency
            .apply_to_present_ms
            .iter()
            .copied()
            .fold(0.0, f64::max)
    );

    // All of it is one undo step, and it all happened.
    let ended = rig.core.edit_end_gesture(session).await.unwrap();
    assert_eq!(
        ended.bounds.unwrap()[&1],
        PixelRect::new(
            37.0 + 0.25 * CALLS as f64,
            27.0 + 0.125 * CALLS as f64,
            126.0,
            86.0
        )
    );
    let undone = rig.core.edit_undo(session).await.unwrap();
    assert_eq!(
        undone.bounds.unwrap()[&1],
        PixelRect::new(37.0, 27.0, 126.0, 86.0)
    );
}
