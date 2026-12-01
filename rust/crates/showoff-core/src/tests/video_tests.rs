//! The video sessions and the export queue over the real library and a
//! fake engine (no GPU, no media decoding). The "recording" is stand-in
//! bytes in a temporary library.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use showoff_timeline::VideoDocument;
use showoff_types::{
    ExportEnqueueRequest, ExportPreset, JobDestination, JobState, RecordedTracks,
    VideoApplyRequest, VideoFilmstripRequest, VideoHitTestRequest, VideoSeekRequest,
    VideoStepRequest, VideoWaveformRequest,
};

use super::*;
use crate::services::{NewVideo, VideoMeta};
use crate::video_backend::{ExportProgressFn, PlayheadSink, VideoBackend, VideoPreview};
use crate::video_fx::FxLayers;

/// What the fake engine was asked to do.
#[derive(Default)]
struct Calls {
    opened: AtomicU64,
    syncs: AtomicU64,
    frames: AtomicU64,
    exports: Mutex<Vec<(PathBuf, String, i64)>>,
    /// Exports wait while this is set.
    hold: AtomicBool,
}

#[derive(Default, Clone)]
struct FakeVideo {
    calls: Arc<Calls>,
}

struct FakePreview {
    calls: Arc<Calls>,
    duration: i64,
    at: i64,
    playing: bool,
    playhead: PlayheadSink,
}

impl VideoPreview for FakePreview {
    fn sync(&mut self, document: &VideoDocument, _fx: &FxLayers) -> Result<(), CoreError> {
        self.calls.syncs.fetch_add(1, Ordering::SeqCst);
        self.duration = document.duration_us();
        self.at = self.at.min(self.duration);
        Ok(())
    }
    fn attach(
        &mut self,
        _texture: i64,
        _presenter: Option<crate::SurfacePresenter>,
    ) -> Result<(), CoreError> {
        Ok(())
    }
    fn play(&mut self, _rate: f64) -> Result<(), CoreError> {
        self.playing = true;
        (self.playhead)(self.at, true);
        Ok(())
    }
    fn pause(&mut self) -> Result<(), CoreError> {
        self.playing = false;
        Ok(())
    }
    fn seek(&mut self, at_us: i64, _scrub: bool) -> Result<(), CoreError> {
        self.at = at_us;
        (self.playhead)(self.at, self.playing);
        Ok(())
    }
    fn step(&mut self, frames: i32) -> Result<(), CoreError> {
        self.at = (self.at + i64::from(frames) * 16_667).clamp(0, self.duration);
        Ok(())
    }
    fn position(&self) -> (i64, bool) {
        (self.at, self.playing)
    }
    fn waveform(&mut self, _track: u64, buckets: u32) -> Result<Vec<f32>, CoreError> {
        Ok(vec![0.5; buckets as usize])
    }
    fn filmstrip(
        &mut self,
        count: u32,
        _height_px: u32,
        dir: &Path,
    ) -> Result<Vec<(i64, PathBuf)>, CoreError> {
        (0..count)
            .map(|i| {
                let path = dir.join(format!("{i}.png"));
                std::fs::write(&path, b"png").unwrap();
                Ok((i64::from(i) * self.duration / i64::from(count), path))
            })
            .collect()
    }
}

impl VideoBackend for FakeVideo {
    fn open(
        &self,
        _bundle: &Path,
        document: &VideoDocument,
        _fx: &FxLayers,
        playhead: PlayheadSink,
    ) -> Result<Box<dyn VideoPreview>, CoreError> {
        self.calls.opened.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(FakePreview {
            calls: self.calls.clone(),
            duration: document.duration_us(),
            at: 0,
            playing: false,
            playhead,
        }))
    }
    fn frame(
        &self,
        _bundle: &Path,
        _document: &VideoDocument,
        _fx: &FxLayers,
        _at_us: i64,
    ) -> Result<Image, CoreError> {
        self.calls.frames.fetch_add(1, Ordering::SeqCst);
        Ok(still_image())
    }
    fn export(
        &self,
        _bundle: &Path,
        document: &VideoDocument,
        _fx: &FxLayers,
        preset: &ExportPreset,
        path: &Path,
        progress: ExportProgressFn<'_>,
        cancel: &AtomicBool,
    ) -> Result<PathBuf, CoreError> {
        for i in 0..1000 {
            if cancel.load(Ordering::SeqCst) {
                return Err(CoreError::new(ErrorCode::Cancelled, "cancelled"));
            }
            if !self.calls.hold.load(Ordering::SeqCst) && i > 3 {
                break;
            }
            progress(f64::from(i) / 1000.0, Some(1.0));
            std::thread::sleep(Duration::from_millis(5));
        }
        std::fs::write(path, b"exported").unwrap();
        self.calls.exports.lock().push((
            path.to_path_buf(),
            preset.id.clone(),
            document.duration_us(),
        ));
        Ok(path.to_path_buf())
    }
}

struct Fixture {
    core: Core,
    video: FakeVideo,
    export: Arc<CopyCounter>,
    dir: tempfile::TempDir,
}

/// Counts clipboard file copies; everything else is the real export.
#[derive(Default)]
struct CopyCounter {
    copied: Mutex<Vec<PathBuf>>,
}

impl ExportService for CopyCounter {
    fn copy_image(
        &self,
        _format: StillFormat,
        _bytes: Arc<[u8]>,
        _file: Option<PathBuf>,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
    fn save_new(
        &self,
        _dir: PathBuf,
        _format: StillFormat,
        _bytes: Arc<[u8]>,
        _created_unix_ms: u64,
    ) -> BoxFuture<'_, Result<PathBuf, CoreError>> {
        Box::pin(async { Err(CoreError::new(ErrorCode::Unsupported, "no")) })
    }
    fn save_to(&self, _path: PathBuf, _bytes: Arc<[u8]>) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
    fn reveal(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
    fn open(&self, _path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
    fn copy_file(&self, path: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        self.copied.lock().push(path);
        Box::pin(async { Ok(()) })
    }
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir);
    let (events, _) = broadcast::channel(64);
    let mut services = crate::real::services(&paths, paths.default_library_dir(), false, events);
    let video = FakeVideo::default();
    let export = Arc::new(CopyCounter::default());
    services.video = Arc::new(video.clone());
    services.export = export.clone();
    let core = Core::open_at(paths, services);
    Fixture {
        core,
        video,
        export,
        dir,
    }
}

/// A finished 10 s recording with system audio and mic.
async fn recording(core: &Core) -> CaptureItem {
    core.library_ready().await;
    let library = &core.services.library;
    let (item, bundle) = library
        .begin_video(NewVideo {
            width_px: 1920,
            height_px: 1080,
            scale: 2.0,
            source: CaptureSource {
                kind: SourceKind::Display,
                app: None,
                window_title: None,
                display: Some(1),
                original_name: None,
            },
            created_unix_ms: 1_796_053_507_000,
        })
        .await
        .unwrap();
    std::fs::write(bundle.join("recording.mp4"), vec![7u8; 4096]).unwrap();
    library
        .finish_video(
            item.id,
            VideoMeta {
                duration_ms: 10_000,
                tracks: RecordedTracks {
                    system_audio: true,
                    mic: true,
                    input: false,
                },
                markers: vec![2_000],
                poster: Some(still_image()),
                size_px: None,
            },
        )
        .await
        .unwrap()
}

fn apply(session: u64, command: serde_json::Value, gesture: Option<u64>) -> VideoApplyRequest {
    VideoApplyRequest {
        session,
        command,
        gesture,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_opens_edits_undoes_saves_and_reopens() {
    let f = fixture();
    let item = recording(&f.core).await;
    let mut events = f.core.subscribe();

    let state = f.core.video_open(item.id.clone()).await.unwrap();
    assert_eq!(state.revision, 0);
    assert_eq!(state.duration_us, 10_000_000);
    assert_eq!(
        (state.output_width_px, state.output_height_px),
        (1920, 1080)
    );
    assert!(!state.can_undo);
    assert!(!state.cursor_available);
    assert!(state.cursor_note.is_some());
    let document = state.document.unwrap();
    assert_eq!(document["kind"], "video");
    assert_eq!(document["tracks"].as_array().unwrap().len(), 3);
    assert_eq!(document["markers"][0]["t_us"], 2_000_000);
    // Opening again: the same session.
    let again = f.core.video_open(item.id.clone()).await.unwrap();
    assert_eq!(again.session, state.session);
    let session = state.session;

    // Split at 4 s: one more clip per track; touched names the new ones.
    let split = f
        .core
        .video_apply(apply(
            session,
            json!({"op": "split", "at_us": 4_000_000}),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(split.revision, 1);
    assert!(split.can_undo);
    // Both halves of the three clips.
    assert_eq!(split.touched.as_ref().unwrap().len(), 6);
    assert!(split.bounds.is_some());
    // Ripple delete the second half: the timeline is 4 s.
    let right = split.document.unwrap()["tracks"][0]["clips"][1]["id"]
        .as_u64()
        .unwrap();
    let deleted = f
        .core
        .video_apply(apply(
            session,
            json!({"op": "delete", "clips": [right], "ripple": true}),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(deleted.duration_us, 4_000_000);

    // A gesture: no document in the replies, one undo step.
    for (i, x) in [10, 20, 30].into_iter().enumerate() {
        let command = if i == 0 {
            json!({"op": "annot", "command": {"kind": "add", "shape": {"kind": "rectangle", "rect": {"x": x, "y": 10, "w": 100, "h": 50}}}, "in_us": 1_000_000})
        } else {
            json!({"op": "annot", "command": {"kind": "move", "id": deleted.revision + 100, "dx": 1, "dy": 0}})
        };
        let reply = f.core.video_apply(apply(session, command, Some(7))).await;
        if i == 0 {
            let reply = reply.unwrap();
            assert!(reply.document.is_none() && reply.bounds.is_none());
            assert_eq!(reply.touched.as_ref().unwrap().len(), 1);
        } else {
            // A move of an unknown id is refused with the model's message.
            assert_eq!(reply.unwrap_err().code, ErrorCode::InvalidArgument);
        }
    }
    let ended = f.core.video_end_gesture(session).await.unwrap();
    assert_eq!(ended.revision, 3);
    // The rectangle is visible from 1 s (source); bounds at the playhead
    // (0) leave it out, at 1.5 s they hold it.
    assert!(ended.bounds.as_ref().unwrap().is_empty());
    let seeked = f
        .core
        .video_seek(VideoSeekRequest {
            session,
            at_us: 1_500_000,
            scrub: None,
        })
        .await
        .unwrap();
    assert_eq!(seeked.playhead_us, 1_500_000);
    assert!(seeked.document.is_none());
    let hits = f
        .core
        .video_hit_test(VideoHitTestRequest {
            session,
            point: showoff_types::PixelPoint::new(10.0, 30.0),
            tolerance: 2.0,
        })
        .await
        .unwrap();
    assert_eq!(hits.ids.len(), 1);
    let state = f.core.video_undo(session).await.unwrap();
    assert_eq!(state.revision, 4);
    assert_eq!(state.document.unwrap()["annotations"]["objects"], json!([]));
    let state = f.core.video_redo(session).await.unwrap();
    assert_eq!(
        state.document.unwrap()["annotations"]["objects"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // A refused command, a bad payload.
    let err = f
        .core
        .video_apply(apply(
            session,
            json!({"op": "speed", "clips": [9999], "speed": 2.0}),
            None,
        ))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = f
        .core
        .video_apply(apply(session, json!({"op": "nope"}), None))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    // video.changed went out.
    let mut changed = 0;
    while let Ok(event) = events.try_recv() {
        if matches!(event, Event::VideoChanged { .. }) {
            changed += 1;
        }
    }
    assert!(changed >= 3, "{changed}");

    // Close: saved, poster rendered, edited.
    let closed = f.core.video_close(session).await.unwrap();
    assert!(closed.edited);
    assert!(closed.edited_unix_ms.is_some());
    let bundle = PathBuf::from(&closed.bundle_path);
    assert!(bundle.join("project.json").is_file());
    assert_eq!(f.video.calls.frames.load(Ordering::SeqCst), 1);
    assert_eq!(closed.media_path, item.media_path);
    let err = f.core.video_undo(session).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);

    // Reopen: the saved document, no history.
    let reopened = f.core.video_open(item.id.clone()).await.unwrap();
    assert_ne!(reopened.session, session);
    assert_eq!(reopened.duration_us, 4_000_000);
    assert!(!reopened.can_undo);
    // Revert: the fresh document, one undoable step.
    let reverted = f.core.video_revert(reopened.session).await.unwrap();
    assert_eq!(reverted.duration_us, 10_000_000);
    assert!(reverted.can_undo);
    let closed = f.core.video_close(reopened.session).await.unwrap();
    assert!(!closed.edited);
}

#[tokio::test(flavor = "multi_thread")]
async fn playback_routes_to_the_preview() {
    let f = fixture();
    let item = recording(&f.core).await;
    let session = f.core.video_open(item.id).await.unwrap().session;
    let mut events = f.core.subscribe();
    assert_eq!(f.video.calls.opened.load(Ordering::SeqCst), 0);
    let playing = f.core.video_play(session, Some(2.0)).await.unwrap();
    assert!(playing.playing);
    assert_eq!(playing.rate, 2.0);
    assert_eq!(f.video.calls.opened.load(Ordering::SeqCst), 1);
    let paused = f.core.video_pause(session).await.unwrap();
    assert!(!paused.playing);
    let err = f.core.video_play(session, Some(0.0)).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = f.core.video_play(session, Some(9.0)).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    // Seeks clamp to the timeline.
    let end = f
        .core
        .video_seek(VideoSeekRequest {
            session,
            at_us: 99_000_000,
            scrub: Some(true),
        })
        .await
        .unwrap();
    assert_eq!(end.playhead_us, 10_000_000);
    let stepped = f
        .core
        .video_step(VideoStepRequest {
            session,
            frames: -1,
        })
        .await
        .unwrap();
    assert_eq!(stepped.playhead_us, 10_000_000 - 16_667);
    let mut playheads = 0;
    while let Ok(event) = events.try_recv() {
        if let Event::VideoPlayhead { session: s, .. } = event {
            assert_eq!(s, session);
            playheads += 1;
        }
    }
    assert!(playheads >= 2);
    // An edit after the preview opened is synced once.
    let before = f.video.calls.syncs.load(Ordering::SeqCst);
    f.core
        .video_apply(apply(
            session,
            json!({"op": "split", "at_us": 3_000_000}),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(f.video.calls.syncs.load(Ordering::SeqCst), before + 1);
    let peaks = f
        .core
        .video_waveform(VideoWaveformRequest {
            session,
            track: 2,
            buckets: 10,
        })
        .await
        .unwrap();
    assert_eq!(peaks.peaks.len(), 10);
    let strip = f
        .core
        .video_filmstrip(VideoFilmstripRequest {
            session,
            count: 4,
            height_px: 48,
        })
        .await
        .unwrap();
    assert_eq!(strip.frames.len(), 4);
    let cache = Path::new(&strip.frames[0].path)
        .parent()
        .unwrap()
        .to_owned();
    assert!(cache.is_dir());
    f.core.video_attach_texture(session, 5).await.unwrap();
    f.core.video_close(session).await.unwrap();
    assert!(!cache.exists(), "the filmstrip cache goes with the session");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_still_is_not_a_video_and_a_deleted_recording_closes_its_session() {
    let f = fixture();
    let still = f
        .core
        .import_still(
            {
                let mut png = Vec::new();
                let mut encoder = png::Encoder::new(&mut png, 2, 1);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let mut writer = encoder.write_header().unwrap();
                writer.write_image_data(&[255; 8]).unwrap();
                drop(writer);
                png
            },
            1.0,
        )
        .await
        .unwrap();
    let err = f.core.video_open(still.id.clone()).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    let err = f
        .core
        .export_enqueue(ExportEnqueueRequest {
            id: still.id,
            preset_id: None,
            preset: None,
            destination: None,
            path: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);

    let item = recording(&f.core).await;
    let session = f.core.video_open(item.id.clone()).await.unwrap().session;
    let mut events = f.core.subscribe();
    f.core.library_delete(item.id.clone()).await.unwrap();
    let mut closed = false;
    while let Ok(event) = events.try_recv() {
        if let Event::VideoClosed { session: s, id } = event {
            assert_eq!((s, id.as_str()), (session, item.id.as_str()));
            closed = true;
        }
    }
    assert!(closed);
    let err = f.core.video_pause(session).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test(flavor = "multi_thread")]
async fn presets_are_saved_listed_and_deleted() {
    let f = fixture();
    let presets = f.core.export_presets().await.unwrap().presets;
    assert_eq!(presets.len(), 7);
    let mine: ExportPreset = serde_json::from_value(
        json!({"name": " Small GIF ", "format": "gif", "max_height_px": 240, "fps": 8, "audio": false}),
    )
    .unwrap();
    let saved = f.core.export_preset_save(mine).await.unwrap();
    assert!(saved.id.starts_with("user-"));
    assert_eq!(saved.name, "Small GIF");
    assert!(!saved.builtin);
    let mut renamed = saved.clone();
    renamed.name = "Tiny GIF".into();
    assert_eq!(
        f.core.export_preset_save(renamed).await.unwrap().id,
        saved.id
    );
    // Kept across launches.
    let reopened = Core::open_at(paths(&f.dir), Services::unsupported());
    let presets = reopened.export_presets().await.unwrap().presets;
    assert_eq!(presets.len(), 8);
    assert_eq!(presets[7].name, "Tiny GIF");
    // Refusals.
    let mut builtin = ExportPreset::builtins().remove(1);
    builtin.name = "x".into();
    assert_eq!(
        f.core.export_preset_save(builtin).await.unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        f.core
            .export_preset_delete("mp4-source".into())
            .await
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    f.core.export_preset_delete(saved.id.clone()).await.unwrap();
    assert_eq!(
        f.core
            .export_preset_delete(saved.id)
            .await
            .unwrap_err()
            .code,
        ErrorCode::NotFound
    );
    assert_eq!(f.core.export_presets().await.unwrap().presets.len(), 7);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_queue_runs_jobs_in_order_with_progress_cancel_retry_and_remove() {
    let f = fixture();
    let item = recording(&f.core).await;
    let mut events = f.core.subscribe();
    f.video.calls.hold.store(true, Ordering::SeqCst);
    let request = |preset: &str, destination| ExportEnqueueRequest {
        id: item.id.clone(),
        preset_id: Some(preset.into()),
        preset: None,
        destination: Some(destination),
        path: None,
    };
    let first = f
        .core
        .export_enqueue(request("mp4-720p", JobDestination::File))
        .await
        .unwrap();
    let second = f
        .core
        .export_enqueue(request("gif-480p", JobDestination::Both))
        .await
        .unwrap();
    let third = f
        .core
        .export_enqueue(request("webp-720p", JobDestination::File))
        .await
        .unwrap();
    assert_eq!(second.state, JobState::Queued);
    assert!(
        second.label.ends_with("GIF – 480p 10 fps"),
        "{}",
        second.label
    );
    // A queued job is cancelled at once and can be removed; then retried.
    let cancelled = f.core.export_cancel(third.id).await.unwrap();
    assert_eq!(cancelled.state, JobState::Cancelled);
    // The running one: cancel waits for it to stop.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let running = f.core.export_jobs().await.unwrap().jobs[0].clone();
    assert_eq!(running.state, JobState::Running);
    assert_eq!(
        f.core.export_remove(first.id).await.unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    let stopped = f.core.export_cancel(first.id).await.unwrap();
    assert_eq!(stopped.state, JobState::Cancelled);
    f.video.calls.hold.store(false, Ordering::SeqCst);
    let done = f.core.export_wait(second.id).await.unwrap();
    assert_eq!(done.state, JobState::Done, "{:?}", done.error);
    let path = PathBuf::from(done.path.clone().unwrap());
    assert_eq!(path.extension().unwrap(), "gif");
    assert!(path.starts_with(f.dir.path()));
    assert_eq!(*f.export.copied.lock(), vec![path.clone()]);
    // The item knows its latest export.
    let after = f.core.library_get(item.id.clone()).await.unwrap();
    assert_eq!(after.exported_path.as_deref(), done.path.as_deref());
    // Retry makes a new job with the same preset.
    let again = f.core.export_retry(third.id).await.unwrap();
    assert!(again.id > third.id);
    assert_eq!(again.preset_id, "webp-720p");
    let again = f.core.export_wait(again.id).await.unwrap();
    assert_eq!(again.state, JobState::Done);
    assert_ne!(again.path, done.path, "a second export gets a new name");
    assert_eq!(
        f.core.export_retry(again.id).await.unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    f.core.export_remove(third.id).await.unwrap();
    assert_eq!(
        f.core.export_remove(third.id).await.unwrap_err().code,
        ErrorCode::JobNotFound
    );
    let exports = f.video.calls.exports.lock().clone();
    assert_eq!(
        exports.iter().map(|e| e.1.as_str()).collect::<Vec<_>>(),
        ["gif-480p", "webp-720p"]
    );
    let mut states = Vec::new();
    let mut exported = false;
    while let Ok(event) = events.try_recv() {
        match event {
            Event::ExportProgress { job } if job.id == second.id => states.push(job.state),
            Event::LibraryChanged {
                reason: LibraryChange::Exported,
                ..
            } => exported = true,
            _ => {}
        }
    }
    assert_eq!(states.first(), Some(&JobState::Queued));
    assert!(states.contains(&JobState::Running));
    assert_eq!(states.last(), Some(&JobState::Done));
    assert!(exported);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edited_recording_exports_through_the_queue_and_reuses_a_current_export() {
    let f = fixture();
    let item = recording(&f.core).await;
    // Unedited: a plain file copy, no render.
    let session = f.core.video_open(item.id.clone()).await.unwrap().session;
    f.core
        .video_apply(apply(
            session,
            json!({"op": "trim", "clip": 4, "edge": "out", "to_us": 6_000_000, "ripple": true}),
            None,
        ))
        .await
        .unwrap();
    // The open session's document is what renders, saved first.
    let reply = f
        .core
        .export(showoff_types::ExportRequest {
            id: item.id.clone(),
            destination: ExportDestination::Clipboard,
            format: None,
            quality: None,
            path: None,
        })
        .await
        .unwrap();
    assert_eq!(reply.path, None);
    let exports = f.video.calls.exports.lock().clone();
    assert_eq!(exports.len(), 1);
    assert_eq!(exports[0].1, "mp4-source");
    assert_eq!(exports[0].2, 6_000_000);
    assert_eq!(f.export.copied.lock().len(), 1);
    // Copy again with no change: the export is current, no new render.
    f.core
        .export(showoff_types::ExportRequest {
            id: item.id.clone(),
            destination: ExportDestination::Clipboard,
            format: None,
            quality: None,
            path: None,
        })
        .await
        .unwrap();
    assert_eq!(f.video.calls.exports.lock().len(), 1);
    assert_eq!(f.export.copied.lock().len(), 2);
    // A file export to a path renders there.
    let out = f.dir.path().join("out.mp4");
    let reply = f
        .core
        .export(showoff_types::ExportRequest {
            id: item.id.clone(),
            destination: ExportDestination::File,
            format: None,
            quality: None,
            path: Some(out.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    assert_eq!(reply.path.as_deref(), Some(out.to_str().unwrap()));
    assert!(out.is_file());
    f.core.video_close(session).await.unwrap();
}

/// A storyboard has no primary recording: hit test and bounds must use the
/// slide's own media time (regression found in M4 integration).
#[tokio::test(flavor = "multi_thread")]
async fn a_storyboard_annotation_is_hit_and_measured_on_its_slide() {
    let f = fixture();
    f.core.library_ready().await;
    // Two generated 400x300 images.
    let mut paths = Vec::new();
    for (i, colour) in [[255u8, 0, 0, 255], [0, 0, 255, 255]]
        .into_iter()
        .enumerate()
    {
        let data: Vec<u8> = (0..400 * 300).flat_map(|_| colour).collect();
        let image = Image::new(400, 300, PixelFormat::Rgba8, AlphaMode::Opaque, data)
            .unwrap()
            .with_color(ColorProfile::Srgb);
        let png = showoff_dest::encode(image.as_ref(), showoff_dest::Format::Png, 90).unwrap();
        let path = f.dir.path().join(format!("slide{i}.png"));
        std::fs::write(&path, png).unwrap();
        paths.push(path.to_string_lossy().into_owned());
    }
    let imported = f
        .core
        .library_import(showoff_types::LibraryImportRequest {
            paths,
            open_in: None,
        })
        .await
        .unwrap();
    assert_eq!(imported.items.len(), 2, "{:?}", imported.failed);
    let board = f
        .core
        .storyboard_create(showoff_types::StoryboardCreateRequest {
            ids: imported.items.iter().map(|i| i.id.clone()).collect(),
            title: None,
        })
        .await
        .unwrap();
    let state = f.core.video_open(board.id.clone()).await.unwrap();
    let session = state.session;
    let document = state.document.unwrap();
    let second = document["tracks"][0]["clips"][1].clone();
    let media = second["media"].as_str().unwrap().to_owned();
    let start = second["start_us"].as_i64().unwrap();
    let source_in = second["source_in_us"].as_i64().unwrap();
    // A rectangle on the second slide, for its whole span.
    f.core
        .video_apply(apply(
            session,
            json!({"op": "annot", "media": media, "command": {"kind": "add", "shape": {"kind": "rectangle", "rect": {"x": 20, "y": 20, "w": 100, "h": 60}}}, "in_us": source_in}),
            None,
        ))
        .await
        .unwrap();
    // On the first slide: nothing to hit.
    let miss = f
        .core
        .video_hit_test(VideoHitTestRequest {
            session,
            point: showoff_types::PixelPoint::new(20.0, 40.0),
            tolerance: 2.0,
        })
        .await
        .unwrap();
    assert!(miss.ids.is_empty());
    let seeked = f
        .core
        .video_seek(VideoSeekRequest {
            session,
            at_us: start + 500_000,
            scrub: None,
        })
        .await
        .unwrap();
    assert!(seeked.playhead_us >= start);
    let hits = f
        .core
        .video_hit_test(VideoHitTestRequest {
            session,
            point: showoff_types::PixelPoint::new(20.0, 40.0),
            tolerance: 2.0,
        })
        .await
        .unwrap();
    assert_eq!(hits.ids.len(), 1);
    let full = f.core.video_end_gesture(session).await.unwrap();
    assert_eq!(full.bounds.unwrap().len(), 1);
}
