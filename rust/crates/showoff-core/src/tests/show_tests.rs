//! The live show over the real library, a fake screen and a fake
//! multi-source recorder (nothing is captured or encoded; "recordings" are
//! stand-in bytes in a temporary library).

use std::path::PathBuf;
use std::sync::atomic::AtomicU64;

use showoff_timeline::VideoDocument;
use showoff_types::{
    Display, ShowCreateRequest, ShowEditRequest, ShowHitTestRequest, ShowInfo, ShowMarkerRequest,
    ShowPhase, ShowStartRequest, ShowStepRequest, ShowSwitchRequest, StageVisibility, Window,
};

use super::*;
use crate::show_backend::{
    PreparedShowTake, RecoveredSourceFile, ShowRecorderService, ShowSourceDone, ShowSourcePlan,
    ShowSourceState, ShowTake, ShowTakeDone, ShowTakeEvents, ShowTakeOptions, ShowTakeStatus,
    SourceFile, show_time_us,
};

/// A screen with display 1 and a Safari window 77 (pid 500).
#[derive(Default)]
struct Screen;

impl CaptureService for Screen {
    fn permission_status(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(Permission::Granted) })
    }
    fn request_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(Permission::Granted) })
    }
    fn content(&self) -> BoxFuture<'_, Result<ContentReply, CoreError>> {
        Box::pin(async {
            Ok(ContentReply {
                displays: vec![Display {
                    id: 1,
                    name: "Built-in".into(),
                    frame: Rect {
                        x: 0.0,
                        y: 0.0,
                        w: 1512.0,
                        h: 982.0,
                    },
                    scale: 2.0,
                    main: true,
                }],
                windows: vec![Window {
                    id: 77,
                    title: "Docs".into(),
                    app: "Safari".into(),
                    bundle_id: "com.apple.Safari".into(),
                    pid: 500,
                    frame: Rect {
                        x: 10.0,
                        y: 10.0,
                        w: 800.0,
                        h: 600.0,
                    },
                    layer: 0,
                    z: 0,
                    display: 1,
                }],
            })
        })
    }
    fn snapshot(&self, _display: u32) -> BoxFuture<'_, Result<Snapshot, CoreError>> {
        Box::pin(async { Err(CoreError::new(ErrorCode::Unsupported, "no")) })
    }
    fn still(
        &self,
        _target: StillTarget,
        _cursor: bool,
    ) -> BoxFuture<'_, Result<Still, CoreError>> {
        Box::pin(async { Err(CoreError::new(ErrorCode::Unsupported, "no")) })
    }
}

/// How far in the past the fake recorder puts show time 0, so scripted
/// switches have room before the stop.
const BACKDATE_NS: u64 = 20_000_000_000;

#[derive(Default)]
struct FakeShows {
    origin: AtomicU64,
    started: Mutex<Vec<ShowSourcePlan>>,
    options: Mutex<Option<ShowTakeOptions>>,
    discarded: AtomicBool,
}

struct Prepared {
    shows: Arc<FakeShows>,
    sources: Vec<ShowSourcePlan>,
}

struct Running {
    shows: Arc<FakeShows>,
    sources: Vec<ShowSourcePlan>,
    origin: u64,
    pauses: Mutex<Vec<(u64, u64)>>,
    markers: Mutex<u32>,
}

impl ShowRecorderService for Arc<FakeShows> {
    fn prepare(
        &self,
        sources: Vec<ShowSourcePlan>,
        options: ShowTakeOptions,
    ) -> BoxFuture<'_, Result<Box<dyn PreparedShowTake>, CoreError>> {
        *self.options.lock() = Some(options);
        let shows = self.clone();
        Box::pin(
            async move { Ok(Box::new(Prepared { shows, sources }) as Box<dyn PreparedShowTake>) },
        )
    }
    fn recover_source(
        &self,
        dir: PathBuf,
    ) -> BoxFuture<'_, Result<RecoveredSourceFile, CoreError>> {
        let origin = self.origin.load(Ordering::SeqCst);
        Box::pin(async move {
            let path = dir.join("recording.mp4");
            Ok(RecoveredSourceFile {
                file: path.is_file().then_some(SourceFile {
                    path: path.clone(),
                    duration_us: 30_000_000,
                    width_px: 1920,
                    height_px: 1080,
                    system_audio: false,
                    mic: false,
                }),
                audio_tracks: 1,
                first_frame_host_ns: Some(origin + 10_000_000),
            })
        })
    }
}

impl PreparedShowTake for Prepared {
    fn sizes(&self) -> Vec<(u32, u32)> {
        vec![(1920, 1080); self.sources.len()]
    }
    fn start(
        self: Box<Self>,
        _events: Arc<dyn ShowTakeEvents>,
    ) -> Result<Arc<dyn ShowTake>, (usize, CoreError)> {
        let origin = showoff_audio::host_time_ns() - BACKDATE_NS;
        self.shows.origin.store(origin, Ordering::SeqCst);
        *self.shows.started.lock() = self.sources.clone();
        for source in &self.sources {
            std::fs::create_dir_all(&source.dir).unwrap();
            std::fs::write(source.dir.join("recording.mp4"), b"mp4").unwrap();
        }
        Ok(Arc::new(Running {
            shows: self.shows,
            sources: self.sources,
            origin,
            pauses: Mutex::new(Vec::new()),
            markers: Mutex::new(0),
        }))
    }
}

impl ShowTake for Running {
    fn origin_host_ns(&self) -> u64 {
        self.origin
    }
    fn show_time_us(&self, host_ns: u64) -> i64 {
        show_time_us(self.origin, &self.pauses.lock(), host_ns)
    }
    fn pause_at(&self, host_ns: u64) -> Result<u64, CoreError> {
        self.pauses.lock().push((host_ns, u64::MAX));
        Ok(host_ns)
    }
    fn resume_at(&self, host_ns: u64) -> Result<u64, CoreError> {
        if let Some(p) = self.pauses.lock().last_mut() {
            p.1 = host_ns;
        }
        Ok(host_ns)
    }
    fn marker(&self, _label: Option<String>) -> i64 {
        *self.markers.lock() += 1;
        self.show_time_us(showoff_audio::host_time_ns())
    }
    fn pauses(&self) -> Vec<(u64, u64)> {
        self.pauses.lock().clone()
    }
    fn status(&self) -> ShowTakeStatus {
        ShowTakeStatus {
            countdown_left: Duration::ZERO,
            sources: vec![
                ShowSourceState {
                    fps: 60.0,
                    dropped: 0,
                    ok: true,
                };
                self.sources.len()
            ],
        }
    }
    fn offsets_us(&self) -> Vec<Option<i64>> {
        vec![Some(10_000); self.sources.len()]
    }
    fn stop(&self) -> Result<ShowTakeDone, CoreError> {
        let duration_us = self.show_time_us(showoff_audio::host_time_ns());
        Ok(ShowTakeDone {
            duration_us,
            sources: self
                .sources
                .iter()
                .enumerate()
                .map(|(i, s)| ShowSourceDone {
                    file: Some(SourceFile {
                        path: s.dir.join("recording.mp4"),
                        duration_us: duration_us - 10_000,
                        width_px: 1920,
                        height_px: 1080,
                        system_audio: i == 0,
                        mic: false,
                    }),
                    offset_us: Some(10_000),
                })
                .collect(),
        })
    }
    fn discard(&self) {
        self.shows.discarded.store(true, Ordering::SeqCst);
        for s in &self.sources {
            let _ = std::fs::remove_dir_all(&s.dir);
        }
    }
}

struct Fixture {
    core: Core,
    shows: Arc<FakeShows>,
    _dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let paths = paths(&dir);
    let (events, _) = broadcast::channel(64);
    let mut services = crate::real::services(&paths, paths.default_library_dir(), false, events);
    let shows = Arc::new(FakeShows::default());
    services.capture = Arc::new(Screen);
    services.show = Arc::new(shows.clone());
    services.video = Arc::new(crate::video_backend::UnsupportedVideo);
    services.mic = Arc::new(crate::mic::ToneMic);
    let core = Core::open_at(paths, services);
    Fixture {
        core,
        shows,
        _dir: dir,
    }
}

async fn still(core: &Core) -> CaptureItem {
    let png = showoff_dest::encode(still_image().as_ref(), showoff_dest::Format::Png, 0).unwrap();
    core.import_still(png, 2.0).await.unwrap()
}

async fn edit(core: &Core, id: &str, command: serde_json::Value) -> ShowInfo {
    core.show_edit(ShowEditRequest {
        id: id.into(),
        command,
    })
    .await
    .unwrap()
}

/// A show of two slides plus display 1 and the Safari window.
async fn show(core: &Core) -> (CaptureItem, ShowInfo) {
    let a = still(core).await;
    let b = still(core).await;
    let item = core
        .show_create(ShowCreateRequest {
            ids: vec![a.id, b.id],
            title: Some("Demo".into()),
        })
        .await
        .unwrap();
    let info = edit(
        core,
        &item.id,
        json!({"op": "add_scenes", "live": [
            {"kind": "display", "display": 1},
            {"kind": "window", "window": 9999, "app_bundle_id": "com.apple.Safari", "title": "Docs"}
        ]}),
    )
    .await;
    (item, info)
}

fn scene_ids(info: &ShowInfo) -> Vec<String> {
    info.plan["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_show_is_created_edited_and_its_scenes_resolved() {
    let f = fixture();
    let (item, info) = show(&f.core).await;
    assert_eq!(item.kind, CaptureKind::Show);
    assert_eq!(item.scenes, Some(2));
    // The output is the stage display's pixels.
    assert_eq!(info.plan["output"], json!({"width": 3024, "height": 1964}));
    assert_eq!(scene_ids(&info).len(), 4);
    assert!(info.scenes.iter().all(|s| s.available), "{:?}", info.scenes);
    assert!(!info.recorded);
    // Both stills are one file: one media id, copied once.
    let media: Vec<&str> = info.plan["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|s| s["source"]["media"]["id"].as_str())
        .collect();
    assert_eq!(media, ["m1", "m1"]);
    // A display that is gone is unavailable, with a reason.
    let info = edit(
        &f.core,
        &item.id,
        json!({"op": "add_scenes", "live": [{"kind": "display", "display": 9}]}),
    )
    .await;
    let gone = info.scenes.last().unwrap();
    assert!(!gone.available && gone.reason.as_deref().unwrap().contains("display 9"));
    // `ids` add library items.
    let c = still(&f.core).await;
    let info = edit(
        &f.core,
        &item.id,
        json!({"op": "add_scenes", "ids": [c.id], "at_index": 0}),
    )
    .await;
    assert_eq!(scene_ids(&info).len(), 6);
    let again = f.core.show_get(item.id.clone()).await.unwrap();
    assert_eq!(again.plan, info.plan);
    assert_eq!(
        f.core.library_get(item.id.clone()).await.unwrap().scenes,
        Some(6)
    );
    // A refused command changes nothing.
    let err = f
        .core
        .show_edit(ShowEditRequest {
            id: item.id.clone(),
            command: json!({"op": "remove", "scene": "scene-99"}),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn a_show_records_switches_and_becomes_a_timeline_with_angles() {
    let f = fixture();
    let (item, info) = show(&f.core).await;
    let ids = scene_ids(&info);
    let mut events = f.core.subscribe();
    let state = f
        .core
        .show_start(ShowStartRequest {
            id: item.id.clone(),
            texture: 0,
            countdown_s: Some(0),
            scene: None,
        })
        .await
        .unwrap();
    assert_eq!(state.state, ShowPhase::Live);
    assert_eq!(state.scene, ids[0]);
    assert_eq!(state.stage, StageVisibility::Shown);
    assert_eq!(state.sources.len(), 2);
    // Two live sources, the display first, each in its own directory.
    let started = f.shows.started.lock().clone();
    assert_eq!(started.len(), 2);
    assert_eq!(started[0].target, StillTarget::Display { display: 1 });
    assert_eq!(started[1].target, StillTarget::Window { window: 77 });
    assert!(started[0].dir.ends_with("sources/1"));
    // Busy while it runs.
    let busy = f
        .core
        .show_start(ShowStartRequest {
            id: item.id.clone(),
            texture: 0,
            countdown_s: Some(0),
            scene: None,
        })
        .await
        .unwrap_err();
    assert_eq!(busy.code, ErrorCode::Busy);

    let origin = f.shows.origin.load(Ordering::SeqCst);
    // Key times a little before now (the core takes key times within 1 s);
    // `stamps` keeps them to check where the cuts land.
    let mut stamps = Vec::new();
    let mut at = |back_ms: u64| {
        let t = showoff_audio::host_time_ns() - back_ms * 1_000_000;
        stamps.push(i64::try_from((t - origin) / 1000).unwrap());
        Some(t)
    };
    let s = state.show;
    let live = f
        .core
        .show_switch(ShowSwitchRequest {
            show: s,
            scene: ids[2].clone(),
            host_ns: at(300),
        })
        .await
        .unwrap();
    assert_eq!(live.stage, StageVisibility::Hidden);
    assert_eq!(live.activate_pid, None);
    // Annotating a live scene is refused.
    let refused = f
        .core
        .show_annot(showoff_types::ShowAnnotRequest {
            show: s,
            command: serde_json::from_value(json!({"kind": "clear"})).unwrap(),
            gesture: None,
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidArgument);
    let window = f
        .core
        .show_step(
            ShowStepRequest {
                show: s,
                host_ns: at(200),
            },
            true,
        )
        .await
        .unwrap();
    assert_eq!(window.scene, ids[3]);
    assert_eq!(window.activate_pid, Some(500));
    f.core
        .show_marker(ShowMarkerRequest {
            show: s,
            label: Some("good".into()),
        })
        .await
        .unwrap();
    f.core
        .show_switch(ShowSwitchRequest {
            show: s,
            scene: ids[1].clone(),
            host_ns: at(100),
        })
        .await
        .unwrap();
    // A rectangle on the second slide, drawn now (after the scripted
    // switches, which are stamped in the past).
    let annot = f
        .core
        .show_annot(showoff_types::ShowAnnotRequest {
            show: s,
            command: serde_json::from_value(json!({"kind": "add", "shape": {"kind": "rectangle",
                "rect": {"x": 0, "y": 0, "w": 1, "h": 1}}}))
            .unwrap(),
            gesture: None,
        })
        .await
        .unwrap();
    assert_eq!(annot.touched.len(), 1);
    let hit = f
        .core
        .show_hit_test(ShowHitTestRequest {
            show: s,
            point: showoff_types::PixelPoint { x: 0.5, y: 0.5 },
            tolerance: 1.0,
        })
        .await
        .unwrap();
    assert_eq!(hit.ids, annot.touched);
    let paused = f.core.show_pause(s).await.unwrap();
    assert_eq!(paused.state, ShowPhase::Paused);
    let resumed = f.core.show_resume(s).await.unwrap();
    assert_eq!(resumed.state, ShowPhase::Live);

    let result = f.core.show_stop(s).await.unwrap();
    assert_eq!(result.sources, 2);
    assert!(result.duration_us >= 20_000_000, "{}", result.duration_us);
    assert_eq!(result.item.kind, CaptureKind::Show);
    assert!(result.item.duration_ms.is_some());
    let seen = drain(&mut events);
    assert!(seen.contains(&Event::ShowState { state: None }));
    assert!(seen.contains(&Event::LibraryChanged {
        reason: LibraryChange::ShowRecorded,
        id: Some(item.id.clone()),
    }));

    let bundle = PathBuf::from(&item.bundle_path);
    let doc =
        VideoDocument::from_json(&std::fs::read_to_string(bundle.join("project.json")).unwrap())
            .unwrap();
    assert!(doc.is_show());
    assert_eq!(doc.angles.len(), 2);
    let program = doc.program().unwrap();
    let scenes: Vec<&str> = program
        .clips
        .iter()
        .filter_map(|c| c.scene.as_deref())
        .collect();
    assert_eq!(&scenes[..4], [&ids[0], &ids[2], &ids[3], &ids[1]]);
    assert_eq!(program.clips[1].start_us, stamps[0]);
    assert_eq!(program.clips[2].start_us, stamps[1]);
    assert_eq!(doc.annotations.objects.len(), 1);
    assert_eq!(doc.markers.len(), 1);
    // System audio rides on the display's source.
    assert!(
        doc.tracks
            .iter()
            .any(|t| t.role == Some(showoff_timeline::AudioRole::System))
    );
    // The log ends with the take safe.
    let log = std::fs::read_to_string(bundle.join("show.log")).unwrap();
    assert!(log.trim_end().ends_with("\"stopped\""), "{log}");
    assert!(log.lines().next().unwrap().starts_with("{\"take\""));
    let info = f.core.show_get(item.id.clone()).await.unwrap();
    assert!(info.recorded);
    // Recording again replaces the timeline and keeps the new sources.
    let again = f
        .core
        .show_start(ShowStartRequest {
            id: item.id.clone(),
            texture: 0,
            countdown_s: Some(0),
            scene: Some(ids[2].clone()),
        })
        .await
        .unwrap();
    assert_eq!(again.scene, ids[2]);
    assert!(f.shows.started.lock()[0].dir.ends_with("sources/3"));
    f.core.show_stop(again.show).await.unwrap();
    assert!(!bundle.join("sources/1").exists());
    assert!(bundle.join("sources/3").exists());
}

#[tokio::test]
async fn a_cancelled_show_keeps_only_its_plan() {
    let f = fixture();
    let (item, _) = show(&f.core).await;
    let state = f
        .core
        .show_start(ShowStartRequest {
            id: item.id.clone(),
            texture: 0,
            countdown_s: Some(0),
            scene: None,
        })
        .await
        .unwrap();
    let bundle = PathBuf::from(&item.bundle_path);
    assert!(bundle.join("sources/1/recording.mp4").exists());
    f.core.show_cancel(state.show).await.unwrap();
    assert!(f.shows.discarded.load(Ordering::SeqCst));
    assert!(!bundle.join("sources/1").exists());
    assert!(!bundle.join("show.log").exists());
    assert!(bundle.join("show.json").exists());
    assert!(!f.core.show_get(item.id).await.unwrap().recorded);
    assert_eq!(
        f.core.show_stop(state.show).await.unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn a_show_of_slides_records_the_mic_alone() {
    let f = fixture();
    let a = still(&f.core).await;
    let item = f
        .core
        .show_create(ShowCreateRequest {
            ids: vec![a.id],
            title: None,
        })
        .await
        .unwrap();
    f.core
        .set_settings(&json!({"record_mic": true}))
        .await
        .unwrap();
    let state = f
        .core
        .show_start(ShowStartRequest {
            id: item.id.clone(),
            texture: 0,
            countdown_s: Some(0),
            scene: None,
        })
        .await
        .unwrap();
    assert!(state.sources.is_empty());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let result = f.core.show_stop(state.show).await.unwrap();
    assert_eq!(result.sources, 0);
    let doc = VideoDocument::from_json(
        &std::fs::read_to_string(PathBuf::from(&item.bundle_path).join("project.json")).unwrap(),
    )
    .unwrap();
    assert!(doc.media.iter().any(|m| m.id.starts_with("voice-")));
    assert!(f.shows.started.lock().is_empty());
}

#[tokio::test]
async fn a_show_cut_off_by_a_crash_is_rebuilt_from_its_log() {
    let f = fixture();
    let (item, _) = show(&f.core).await;
    let state = f
        .core
        .show_start(ShowStartRequest {
            id: item.id.clone(),
            texture: 0,
            countdown_s: Some(0),
            scene: None,
        })
        .await
        .unwrap();
    let origin = f.shows.origin.load(Ordering::SeqCst);
    let info = f.core.show_get(item.id.clone()).await;
    // A live show refuses plan edits.
    assert!(info.is_ok());
    assert_eq!(
        f.core
            .show_edit(ShowEditRequest {
                id: item.id.clone(),
                command: json!({"op": "title", "title": "x"}),
            })
            .await
            .unwrap_err()
            .code,
        ErrorCode::Busy
    );
    let ids = scene_ids(&f.core.show_get(item.id.clone()).await.unwrap());
    let switch_at = showoff_audio::host_time_ns() - 100_000_000;
    f.core
        .show_switch(ShowSwitchRequest {
            show: state.show,
            scene: ids[2].clone(),
            host_ns: Some(switch_at),
        })
        .await
        .unwrap();
    // "Crash": the session vanishes without a stop; the log stays open.
    let run = f.core.shows.current.lock().take().unwrap();
    if let Some(ticker) = run.lock().ticker.take() {
        ticker.abort();
    }
    drop(run);
    f.core.shows.recover().await;
    let bundle = PathBuf::from(&item.bundle_path);
    let doc =
        VideoDocument::from_json(&std::fs::read_to_string(bundle.join("project.json")).unwrap())
            .unwrap();
    assert!(doc.is_show());
    let program = doc.program().unwrap();
    assert_eq!(program.clips[0].scene.as_deref(), Some(ids[0].as_str()));
    assert_eq!(program.clips[1].scene.as_deref(), Some(ids[2].as_str()));
    assert_eq!(
        program.clips[1].start_us,
        i64::try_from((switch_at - origin) / 1000).unwrap()
    );
    let log = std::fs::read_to_string(bundle.join("show.log")).unwrap();
    assert!(log.trim_end().ends_with("\"stopped\""), "{log}");
    // A second launch has nothing to do.
    f.core.shows.recover().await;
}

#[test]
fn show_shortcuts_are_valid_accelerators() {
    let bindings = crate::show_session::show_bindings("ctrl+alt");
    assert_eq!(bindings.len(), 13);
    for (id, accelerator) in bindings {
        assert!(id.starts_with("show."));
        showoff_hotkey::validate_accelerator(&accelerator)
            .unwrap_or_else(|e| panic!("{accelerator}: {e}"));
    }
}

#[test]
fn key_times_off_our_clock_fall_back_to_now() {
    use crate::show_session::key_time;
    let now = showoff_audio::host_time_ns();
    let recent = now - 100_000_000;
    assert_eq!(key_time(Some(recent)), recent);
    // Seconds since boot as another clock, or far in the past: now.
    assert!(key_time(Some(now - 5_000_000_000)) >= now);
    assert!(key_time(Some(now + 10_000_000_000)) < now + 1_000_000_000);
    assert!(key_time(None) >= now);
}
