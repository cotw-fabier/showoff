//! The recording session over a fake recorder: no screen, no microphone.

use std::sync::atomic::AtomicU64;
use std::time::Duration;

use showoff_types::{
    AudioDevice, MicState, RecordEndReason, RecordMarkerRequest, RecordPrepareRequest,
    RecordSetMicRequest, RecordStartRequest, RecordedTracks, RecordingPhase,
};

use super::*;
use crate::recorder::{
    DevicesCallback, InputPlan, MicChoice, PreparedTake, RecorderService, Take, TakeEnd,
    TakeEvents, TakeFinished, TakeGeometry, TakeOptions, TakeStatus, WatchGuard,
};

pub(super) struct FakeRecorder {
    pub(super) mic: Mutex<Permission>,
    pub(super) input: Mutex<Permission>,
    pub(super) asked: Mutex<Vec<&'static str>>,
    pub(super) free: AtomicU64,
    pub(super) devices: Mutex<Vec<AudioDevice>>,
    pub(super) prepares: AtomicUsize,
    pub(super) fail_start: AtomicBool,
    pub(super) options: Mutex<Vec<TakeOptions>>,
    pub(super) take: Arc<Mutex<Option<Arc<FakeTake>>>>,
    pub(super) watch: Mutex<Option<DevicesCallback>>,
    pub(super) recovered: Mutex<Vec<PathBuf>>,
}

impl Default for FakeRecorder {
    fn default() -> Self {
        Self {
            mic: Mutex::new(Permission::Granted),
            input: Mutex::new(Permission::Granted),
            asked: Mutex::new(Vec::new()),
            free: AtomicU64::new(u64::MAX),
            devices: Mutex::new(vec![
                AudioDevice {
                    id: "built-in".into(),
                    name: "Built-in Microphone".into(),
                    default: true,
                    channels: 1,
                },
                AudioDevice {
                    id: "usb".into(),
                    name: "USB Microphone".into(),
                    default: false,
                    channels: 2,
                },
            ]),
            prepares: AtomicUsize::new(0),
            fail_start: AtomicBool::new(false),
            options: Mutex::new(Vec::new()),
            take: Arc::new(Mutex::new(None)),
            watch: Mutex::new(None),
            recovered: Mutex::new(Vec::new()),
        }
    }
}

impl FakeRecorder {
    fn take(&self) -> Arc<FakeTake> {
        self.take.lock().clone().expect("a take")
    }
}

impl RecorderService for FakeRecorder {
    fn mic_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(*self.mic.lock()) })
    }
    fn request_mic_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async {
            self.asked.lock().push("microphone");
            *self.mic.lock() = Permission::Granted;
            Ok(Permission::Granted)
        })
    }
    fn input_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(*self.input.lock()) })
    }
    fn request_input_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async {
            self.asked.lock().push("input_monitoring");
            *self.input.lock() = Permission::Granted;
            Ok(Permission::Granted)
        })
    }
    fn input_devices(&self) -> BoxFuture<'_, Result<Vec<AudioDevice>, CoreError>> {
        Box::pin(async { Ok(self.devices.lock().clone()) })
    }
    fn watch_devices(&self, callback: DevicesCallback) -> Result<WatchGuard, CoreError> {
        *self.watch.lock() = Some(callback);
        Ok(Box::new(()))
    }
    fn free_disk_bytes(&self, _path: PathBuf) -> Result<u64, CoreError> {
        Ok(self.free.load(Ordering::SeqCst))
    }
    fn prewarm(
        &self,
        _codec: showoff_types::RecordCodec,
        _dir: PathBuf,
    ) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async { Ok(()) })
    }
    fn prepare(
        &self,
        target: StillTarget,
        options: TakeOptions,
        path: PathBuf,
    ) -> BoxFuture<'_, Result<Box<dyn PreparedTake>, CoreError>> {
        Box::pin(async move {
            self.prepares.fetch_add(1, Ordering::SeqCst);
            self.options.lock().push(options.clone());
            std::fs::write(&path, b"staged").unwrap();
            let (width_px, height_px) = match target {
                StillTarget::Window { .. } => (640, 480),
                _ => (1280, 800),
            };
            Ok(Box::new(FakePrepared {
                path,
                options,
                geometry: TakeGeometry {
                    width_px,
                    height_px,
                    scale: 2.0,
                    source: CaptureSource {
                        kind: SourceKind::Display,
                        app: None,
                        window_title: None,
                        display: Some(1),
                        original_name: None,
                    },
                },
                fail: self.fail_start.load(Ordering::SeqCst),
                slot: self.take.clone(),
                plans: Arc::new(Mutex::new(Vec::new())),
            }) as Box<dyn PreparedTake>)
        })
    }
    fn recover(&self, bundle: PathBuf) -> BoxFuture<'_, Result<TakeFinished, CoreError>> {
        Box::pin(async move {
            self.recovered.lock().push(bundle);
            Ok(TakeFinished {
                duration_ms: 1_234,
                width_px: 0,
                height_px: 0,
                tracks: RecordedTracks {
                    system_audio: true,
                    mic: false,
                    input: true,
                },
                markers: vec![500],
                poster: Some(still_image()),
            })
        })
    }
}

struct FakePrepared {
    path: PathBuf,
    options: TakeOptions,
    geometry: TakeGeometry,
    fail: bool,
    slot: Arc<Mutex<Option<Arc<FakeTake>>>>,
    plans: Arc<Mutex<Vec<InputPlan>>>,
}

impl PreparedTake for FakePrepared {
    fn geometry(&self) -> TakeGeometry {
        self.geometry.clone()
    }
    fn relocate(&mut self, path: PathBuf) -> Result<(), CoreError> {
        std::fs::rename(&self.path, &path).unwrap();
        self.path = path;
        Ok(())
    }
    fn start(
        self: Box<Self>,
        input: InputPlan,
        events: Arc<dyn TakeEvents>,
    ) -> Result<Arc<dyn Take>, CoreError> {
        if self.fail {
            let _ = std::fs::remove_file(&self.path);
            return Err(CoreError::new(
                ErrorCode::Platform,
                "the stream did not start",
            ));
        }
        self.plans.lock().push(input.clone());
        let take = Arc::new(FakeTake {
            path: self.path.clone(),
            events,
            countdown: AtomicBool::new(!self.options.countdown.is_zero()),
            paused: AtomicBool::new(false),
            elapsed_ms: AtomicU64::new(0),
            markers: Mutex::new(Vec::new()),
            mic: Mutex::new(self.options.mic.clone()),
            system_audio: self.options.system_audio,
            clicks: input.clicks,
            input,
            size: (self.geometry.width_px, self.geometry.height_px),
        });
        *self.slot.lock() = Some(take.clone());
        Ok(take)
    }
}

pub(super) struct FakeTake {
    path: PathBuf,
    events: Arc<dyn TakeEvents>,
    pub(super) countdown: AtomicBool,
    paused: AtomicBool,
    pub(super) elapsed_ms: AtomicU64,
    markers: Mutex<Vec<u64>>,
    pub(super) mic: Mutex<MicChoice>,
    system_audio: bool,
    clicks: bool,
    pub(super) input: InputPlan,
    size: (u32, u32),
}

impl FakeTake {
    fn end(&self, end: TakeEnd) {
        self.events.ended(end);
    }
}

impl Take for FakeTake {
    fn status(&self) -> TakeStatus {
        let countdown = self.countdown.load(Ordering::SeqCst);
        TakeStatus {
            countdown,
            countdown_left: if countdown {
                Duration::from_millis(2_000)
            } else {
                Duration::ZERO
            },
            paused: self.paused.load(Ordering::SeqCst),
            elapsed: Duration::from_millis(self.elapsed_ms.load(Ordering::SeqCst)),
            bytes: 6,
        }
    }
    fn pause(&self) -> Result<bool, CoreError> {
        if self.countdown.load(Ordering::SeqCst) {
            return Ok(false);
        }
        Ok(!self.paused.swap(true, Ordering::SeqCst))
    }
    fn resume(&self) -> Result<bool, CoreError> {
        Ok(self.paused.swap(false, Ordering::SeqCst))
    }
    fn marker(&self, _label: Option<String>) -> u64 {
        let at = self.elapsed_ms.load(Ordering::SeqCst);
        self.markers.lock().push(at);
        at
    }
    fn set_mic(&self, mic: MicChoice) -> Result<(), CoreError> {
        *self.mic.lock() = mic;
        Ok(())
    }
    fn clicks_recorded(&self) -> bool {
        self.clicks
    }
    fn stop(&self) -> Result<Option<TakeFinished>, CoreError> {
        if self.countdown.load(Ordering::SeqCst) {
            let _ = std::fs::remove_file(&self.path);
            return Ok(None);
        }
        Ok(Some(TakeFinished {
            duration_ms: self.elapsed_ms.load(Ordering::SeqCst),
            width_px: self.size.0,
            height_px: self.size.1,
            tracks: RecordedTracks {
                system_audio: self.system_audio,
                mic: *self.mic.lock() != MicChoice::Off,
                input: true,
            },
            markers: self.markers.lock().clone(),
            poster: Some(still_image()),
        }))
    }
    fn discard(&self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn display() -> Target {
    Target::Display { display: 1 }
}

fn start_request(target: Target) -> RecordStartRequest {
    RecordStartRequest {
        target,
        mic: None,
        system_audio: None,
        countdown_s: None,
        cursor: None,
        edit: None,
    }
}

/// Events until one matches, within 5 s.
async fn until(
    events: &mut broadcast::Receiver<Event>,
    found: impl Fn(&Event) -> bool,
) -> Vec<Event> {
    let mut seen = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let event = tokio::time::timeout_at(deadline, events.recv())
            .await
            .expect("the event within 5 s")
            .unwrap();
        let done = found(&event);
        seen.push(event);
        if done {
            return seen;
        }
    }
}

fn no_levels(events: Vec<Event>) -> Vec<Event> {
    events
        .into_iter()
        .filter(|e| !matches!(e, Event::RecordLevels { .. }))
        .collect()
}

#[tokio::test]
async fn a_recording_starts_pauses_marks_and_stops_into_the_library() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    let started = fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    assert_eq!(started.state, RecordingPhase::Recording);
    assert_eq!(started.target, display());
    assert_eq!((started.width_px, started.height_px), (1280, 800));
    assert!(started.system_audio && started.clicks && !started.keys);
    assert_eq!(
        started.mic,
        MicState {
            enabled: false,
            device: None,
            device_name: None
        }
    );
    let take = fakes.recorder.take();
    let bundle = fakes
        .dir
        .path()
        .join(format!("bundles/{}.showoff", started.id));
    assert_eq!(take.input.path, bundle.join("input.soit"));
    assert!(bundle.join("recording.mp4").is_file());
    // Not listed while recording.
    let listed = fakes.core.library_list(LibraryListRequest {
        query: None,
        kind: None,
        limit: 10,
        offset: 0,
    });
    assert_eq!(listed.await.unwrap().total, 0);
    assert_eq!(
        drain(&mut events),
        [Event::RecordState {
            state: Some(started.clone())
        }]
    );
    assert_eq!(
        fakes.core.record_status().await.unwrap().state.unwrap().id,
        started.id
    );

    let busy = fakes.core.record_start(start_request(display())).await;
    assert_eq!(busy.unwrap_err().code, ErrorCode::Busy);
    assert!(matches!(
        drain(&mut events).as_slice(),
        [Event::RecordFailed {
            code: ErrorCode::Busy,
            id: None,
            ..
        }]
    ));

    take.elapsed_ms.store(700, Ordering::SeqCst);
    assert_eq!(
        fakes.core.record_pause().await.unwrap().state,
        RecordingPhase::Paused
    );
    // Pausing again changes nothing.
    assert_eq!(
        fakes.core.record_pause().await.unwrap().state,
        RecordingPhase::Paused
    );
    assert_eq!(
        fakes.core.record_resume().await.unwrap().state,
        RecordingPhase::Recording
    );
    let at = fakes
        .core
        .record_marker(RecordMarkerRequest {
            label: Some("x".into()),
        })
        .await
        .unwrap()
        .at_ms;
    assert_eq!(at, 700);
    assert_eq!(
        fakes
            .core
            .record_status()
            .await
            .unwrap()
            .state
            .unwrap()
            .markers,
        [700]
    );
    take.elapsed_ms.store(1_500, Ordering::SeqCst);
    drain(&mut events);

    let item = fakes.core.record_stop().await.unwrap();
    assert_eq!(item.id, started.id);
    assert_eq!(item.kind, CaptureKind::Video);
    assert_eq!(item.duration_ms, Some(1_500));
    assert_eq!(item.markers, Some(vec![700]));
    assert!(!item.recovered);
    assert_eq!(
        item.tracks,
        Some(RecordedTracks {
            system_audio: true,
            mic: false,
            input: true
        })
    );
    assert!(Path::new(&item.thumb_path).is_file());
    let seen = no_levels(drain(&mut events));
    assert!(
        matches!(&seen[0], Event::RecordState { state: Some(s) } if s.state == RecordingPhase::Stopping),
        "{seen:?}"
    );
    assert_eq!(
        seen[1..],
        [
            Event::LibraryChanged {
                reason: LibraryChange::Added,
                id: Some(item.id.clone())
            },
            Event::RecordFinished {
                item: item.clone(),
                copied: true,
                opened_editor: false,
                saved_path: None,
                reason: RecordEndReason::Stopped
            },
            Event::RecordState { state: None },
        ]
    );
    // copy_after_capture: the file itself on the clipboard.
    assert_eq!(
        *fakes.export.files.lock(),
        [PathBuf::from(&item.media_path)]
    );
    assert_eq!(fakes.core.record_status().await.unwrap().state, None);
    assert_eq!(
        fakes.core.record_stop().await.unwrap_err().code,
        ErrorCode::NotRecording
    );
}

#[tokio::test]
async fn options_follow_the_request_then_the_settings_and_the_permissions() {
    let fakes = with_fakes();
    fakes
        .core
        .set_settings(&json!({
            "record_mic": true, "record_codec": "h264", "record_fps": 30,
            "record_keys": true, "record_system_audio": false,
        }))
        .await
        .unwrap();
    // {"mic": false} wins over the setting; the target is echoed as given.
    let state = fakes
        .core
        .record_start(RecordStartRequest {
            mic: Some(false),
            ..start_request(Target::Window { window: 7 })
        })
        .await
        .unwrap();
    assert!(!state.mic.enabled);
    assert!(!state.system_audio && state.keys);
    assert_eq!(state.target, Target::Window { window: 7 });
    let options = fakes.recorder.options.lock().last().cloned().unwrap();
    assert_eq!(options.mic, MicChoice::Off);
    assert_eq!(options.codec, showoff_types::RecordCodec::H264);
    assert_eq!(options.fps, 30);
    assert!(!options.system_audio);
    fakes.core.record_discard().await.unwrap();

    // The mic from the setting, following the default device.
    let state = fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    assert!(state.mic.enabled);
    assert_eq!(state.mic.device, None);
    assert_eq!(
        state.mic.device_name.as_deref(),
        Some("Built-in Microphone")
    );
    assert_eq!(
        fakes.recorder.options.lock().last().unwrap().mic,
        MicChoice::Default
    );
    fakes.core.record_discard().await.unwrap();

    // Without the grants: mic off, no clicks, no keys; nobody is asked.
    *fakes.recorder.mic.lock() = Permission::Unknown;
    *fakes.recorder.input.lock() = Permission::Denied;
    let state = fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    assert!(!state.mic.enabled && !state.clicks && !state.keys);
    assert!(fakes.recorder.asked.lock().is_empty());
    let take = fakes.recorder.take();
    assert!(!take.input.clicks && !take.input.keys);
    // And the mic cannot be turned on.
    let err = fakes
        .core
        .record_set_mic(RecordSetMicRequest {
            enabled: Some(true),
            device: None,
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::PermissionDenied);
    fakes.core.record_discard().await.unwrap();
}

#[tokio::test]
async fn last_region_is_echoed_and_restart_keeps_the_target() {
    let fakes = with_fakes();
    let err = fakes
        .core
        .record_start(start_request(Target::LastRegion))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    fakes
        .core
        .set_settings(
            &json!({"last_region": {"display": 1, "rect": {"x": 0, "y": 0, "w": 100, "h": 50}}}),
        )
        .await
        .unwrap();
    let started = fakes
        .core
        .record_start(start_request(Target::LastRegion))
        .await
        .unwrap();
    assert_eq!(started.target, Target::LastRegion);
    let first_bundle = fakes
        .dir
        .path()
        .join(format!("bundles/{}.showoff", started.id));
    assert!(first_bundle.is_dir());

    let again = fakes.core.record_restart().await.unwrap();
    assert_ne!(again.id, started.id);
    assert_eq!(again.target, Target::LastRegion);
    assert!(!first_bundle.exists());
    assert_eq!(
        fakes.core.library_get(started.id).await.unwrap_err().code,
        ErrorCode::NotFound
    );

    let mut events = fakes.core.subscribe();
    fakes.core.record_discard().await.unwrap();
    assert_eq!(drain(&mut events), [Event::RecordState { state: None }]);
    assert_eq!(
        fakes.core.library_get(again.id).await.unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn a_refused_start_leaves_nothing_and_says_why() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    fakes.recorder.free.store(1_500_000_000, Ordering::SeqCst);
    let err = fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::DiskFull);
    assert!(matches!(
        drain(&mut events).as_slice(),
        [Event::RecordFailed {
            code: ErrorCode::DiskFull,
            ..
        }]
    ));

    fakes.recorder.free.store(u64::MAX, Ordering::SeqCst);
    fakes.recorder.fail_start.store(true, Ordering::SeqCst);
    let err = fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Platform);
    assert!(fakes.library.items.lock().is_empty());
    assert_eq!(fakes.core.record_status().await.unwrap().state, None);
    assert!(matches!(
        drain(&mut events).as_slice(),
        [Event::RecordFailed {
            code: ErrorCode::Platform,
            ..
        }]
    ));
}

#[tokio::test]
async fn stopping_during_the_countdown_keeps_nothing() {
    let fakes = with_fakes();
    let state = fakes
        .core
        .record_start(RecordStartRequest {
            countdown_s: Some(3),
            ..start_request(display())
        })
        .await
        .unwrap();
    assert_eq!(state.state, RecordingPhase::Countdown);
    assert_eq!(state.countdown_ms, Some(2_000));
    assert_eq!(
        fakes.recorder.options.lock().last().unwrap().countdown,
        Duration::from_secs(3)
    );
    // No marker yet, and pausing changes nothing.
    let err = fakes
        .core
        .record_marker(RecordMarkerRequest::default())
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert_eq!(
        fakes.core.record_pause().await.unwrap().state,
        RecordingPhase::Countdown
    );
    let err = fakes.core.record_stop().await.unwrap_err();
    assert_eq!(err.code, ErrorCode::Cancelled);
    assert!(fakes.library.items.lock().is_empty());
    assert_eq!(fakes.core.record_status().await.unwrap().state, None);
}

#[tokio::test]
async fn an_automatic_stop_saves_and_reports_the_reason_twice() {
    let fakes = with_fakes();
    fakes
        .core
        .set_settings(&json!({"copy_after_capture": false, "save_after_capture": true}))
        .await
        .unwrap();
    let mut events = fakes.core.subscribe();
    let started = fakes
        .core
        .record_start(start_request(Target::Window { window: 7 }))
        .await
        .unwrap();
    let take = fakes.recorder.take();
    take.elapsed_ms.store(900, Ordering::SeqCst);
    take.end(TakeEnd::WindowClosed);
    let seen = no_levels(
        until(&mut events, |e| {
            matches!(e, Event::RecordState { state: None })
        })
        .await,
    );
    let finished = seen
        .iter()
        .find_map(|e| match e {
            Event::RecordFinished {
                item,
                reason,
                saved_path,
                copied,
                ..
            } => Some((item.clone(), *reason, saved_path.clone(), *copied)),
            _ => None,
        })
        .unwrap();
    assert_eq!(finished.0.id, started.id);
    assert_eq!(finished.1, RecordEndReason::WindowClosed);
    assert!(!finished.3);
    let saved = finished.2.unwrap();
    assert!(saved.ends_with("saved.mp4"));
    assert!(seen.iter().any(|e| matches!(
        e,
        Event::RecordFailed { code: ErrorCode::WindowClosed, id: Some(id), .. } if *id == started.id
    )));
    assert_eq!(fakes.core.record_status().await.unwrap().state, None);
}

#[tokio::test]
async fn low_disk_stops_the_recording() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    fakes
        .recorder
        .take()
        .elapsed_ms
        .store(300, Ordering::SeqCst);
    fakes.recorder.free.store(500_000_000, Ordering::SeqCst);
    let seen = until(&mut events, |e| {
        matches!(
            e,
            Event::RecordFinished {
                reason: RecordEndReason::DiskLow,
                ..
            }
        )
    })
    .await;
    assert!(!seen.is_empty());
    until(&mut events, |e| {
        matches!(
            e,
            Event::RecordFailed {
                code: ErrorCode::DiskLow,
                id: Some(_),
                ..
            }
        )
    })
    .await;
}

#[tokio::test]
async fn the_mic_is_switched_and_devices_are_checked() {
    let fakes = with_fakes();
    fakes
        .core
        .set_settings(&json!({"record_mic": true}))
        .await
        .unwrap();
    fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    let take = fakes.recorder.take();
    let err = fakes
        .core
        .record_set_mic(RecordSetMicRequest {
            enabled: None,
            device: Some(Some("nope".into())),
        })
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    let state = fakes
        .core
        .record_set_mic(RecordSetMicRequest {
            enabled: None,
            device: Some(Some("usb".into())),
        })
        .await
        .unwrap();
    assert_eq!(state.mic.device.as_deref(), Some("usb"));
    assert_eq!(state.mic.device_name.as_deref(), Some("USB Microphone"));
    assert_eq!(*take.mic.lock(), MicChoice::Device("usb".into()));
    let state = fakes
        .core
        .record_set_mic(RecordSetMicRequest {
            enabled: Some(false),
            device: None,
        })
        .await
        .unwrap();
    assert!(!state.mic.enabled);
    assert_eq!(*take.mic.lock(), MicChoice::Off);
    // Back to the default device, on.
    let state = fakes
        .core
        .record_set_mic(RecordSetMicRequest {
            enabled: Some(true),
            device: Some(None),
        })
        .await
        .unwrap();
    assert!(state.mic.enabled);
    assert_eq!(state.mic.device, None);
    assert_eq!(*take.mic.lock(), MicChoice::Default);
    fakes.core.record_discard().await.unwrap();
}

#[tokio::test]
async fn devices_are_cached_and_changes_announced() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    let devices = fakes.core.audio_devices().await.unwrap().inputs;
    assert_eq!(devices.len(), 2);
    let callback = fakes.recorder.watch.lock().take().expect("a watch");
    let only = vec![devices[1].clone()];
    callback(only.clone(), true);
    assert_eq!(
        drain(&mut events),
        [Event::AudioDevices {
            inputs: only.clone()
        }]
    );
    assert_eq!(fakes.core.audio_devices().await.unwrap().inputs, only);
}

#[tokio::test]
async fn prepare_is_reused_by_the_start_that_matches() {
    let fakes = with_fakes();
    fakes
        .core
        .record_prepare(RecordPrepareRequest { target: None })
        .await
        .unwrap();
    assert_eq!(fakes.recorder.prepares.load(Ordering::SeqCst), 0);
    let prepare = || {
        fakes.core.record_prepare(RecordPrepareRequest {
            target: Some(display()),
        })
    };
    prepare().await.unwrap();
    prepare().await.unwrap();
    assert_eq!(fakes.recorder.prepares.load(Ordering::SeqCst), 1);
    assert_eq!(fakes.core.record_status().await.unwrap().state, None);
    fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    assert_eq!(fakes.recorder.prepares.load(Ordering::SeqCst), 1);
    fakes.core.record_discard().await.unwrap();
    // A start that does not match prepares its own writer.
    prepare().await.unwrap();
    fakes
        .core
        .record_start(start_request(Target::Window { window: 7 }))
        .await
        .unwrap();
    assert_eq!(fakes.recorder.prepares.load(Ordering::SeqCst), 3);
    fakes.core.record_discard().await.unwrap();
}

#[tokio::test]
async fn unfinished_recordings_are_recovered_once_the_library_opens() {
    let fakes = with_fakes();
    let (item, bundle) = fakes.library.add_video(crate::services::NewVideo {
        width_px: 640,
        height_px: 480,
        scale: 1.0,
        source: CaptureSource {
            kind: SourceKind::Display,
            app: None,
            window_title: None,
            display: Some(1),
            original_name: None,
        },
        created_unix_ms: 1,
    });
    std::fs::create_dir_all(fakes.core.settings().library_dir).unwrap();
    let mut events = fakes.core.subscribe();
    fakes.core.start_background().await;
    let seen = until(&mut events, |e| {
        matches!(
            e,
            Event::LibraryChanged {
                reason: LibraryChange::Recovered,
                ..
            }
        )
    })
    .await;
    assert!(seen.contains(&Event::LibraryChanged {
        reason: LibraryChange::Recovered,
        id: Some(item.id.clone())
    }));
    assert_eq!(*fakes.recorder.recovered.lock(), [bundle]);
    let recovered = fakes.core.library_get(item.id.clone()).await.unwrap();
    assert!(recovered.recovered);
    assert_eq!(recovered.duration_ms, Some(1_234));
    assert_eq!(recovered.markers, Some(vec![500]));

    let acked = fakes
        .core
        .library_ack_recovered(item.id.clone())
        .await
        .unwrap();
    assert!(!acked.recovered);
    assert!(drain(&mut events).contains(&Event::LibraryChanged {
        reason: LibraryChange::Updated,
        id: Some(item.id.clone())
    }));
    // Acknowledged: nothing more to say.
    fakes.core.library_ack_recovered(item.id).await.unwrap();
    assert!(drain(&mut events).is_empty());
}

#[tokio::test]
async fn a_recording_exports_as_its_file() {
    let fakes = with_fakes();
    fakes
        .core
        .set_settings(&json!({"copy_after_capture": false}))
        .await
        .unwrap();
    fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    fakes
        .recorder
        .take()
        .elapsed_ms
        .store(100, Ordering::SeqCst);
    let item = fakes.core.record_stop().await.unwrap();
    assert!(fakes.export.files.lock().is_empty());

    let request = |destination, path: Option<String>| ExportRequest {
        id: item.id.clone(),
        destination,
        format: None,
        quality: None,
        path,
    };
    let reply = fakes
        .core
        .export(request(ExportDestination::Clipboard, None))
        .await
        .unwrap();
    assert_eq!(reply.path, None);
    assert_eq!(
        *fakes.export.files.lock(),
        [PathBuf::from(&item.media_path)]
    );
    let target = fakes.dir.path().join("out.mp4");
    let reply = fakes
        .core
        .export(request(
            ExportDestination::File,
            Some(target.to_string_lossy().into_owned()),
        ))
        .await
        .unwrap();
    assert_eq!(reply.path.as_deref(), Some(target.to_str().unwrap()));
    assert_eq!(std::fs::read(&target).unwrap(), b"staged");
    let reply = fakes
        .core
        .export(request(ExportDestination::File, None))
        .await
        .unwrap();
    assert!(reply.path.unwrap().ends_with("saved.mp4"));
}

/// A microphone that counts what is opened and closed, and sends one
/// level when it opens.
#[derive(Default)]
struct CountingMic {
    opened: AtomicUsize,
    closed: Arc<AtomicUsize>,
    paused: Mutex<Vec<bool>>,
}

struct CountingTake(Arc<AtomicUsize>);

impl crate::mic::MicTake for CountingTake {
    fn resume_at(&self, _host_ns: u64) {}
    fn pause_at(&self, _host_ns: u64) {}
    fn recorded_us(&self) -> i64 {
        0
    }
    fn ended(&self) -> bool {
        false
    }
    fn stop(self: Box<Self>) -> Result<crate::mic::MicDone, CoreError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(CoreError::new(ErrorCode::Internal, "not for a meter"))
    }
    fn cancel(self: Box<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

impl crate::mic::MicService for CountingMic {
    fn start(
        &self,
        _device: Option<&str>,
        _path: &Path,
        paused: bool,
        levels: crate::mic::LevelSink,
    ) -> Result<Box<dyn crate::mic::MicTake>, CoreError> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        self.paused.lock().push(paused);
        levels(-20.0);
        Ok(Box::new(CountingTake(self.closed.clone())))
    }
}

#[tokio::test]
async fn the_meter_opens_the_mic_until_off_or_start() {
    let mic = Arc::new(CountingMic::default());
    let fakes = with_fakes_and_mic(mic.clone());
    let mut events = fakes.core.subscribe();
    let on = showoff_types::RecordMeterRequest { on: true };
    let off = showoff_types::RecordMeterRequest { on: false };

    fakes.core.record_meter(on).await.unwrap();
    assert_eq!(
        drain(&mut events),
        [Event::RecordLevels {
            mic_dbfs: Some(-20.0),
            system_dbfs: None
        }]
    );
    // Asked again: still the one device, opened paused.
    fakes.core.record_meter(on).await.unwrap();
    assert_eq!(mic.opened.load(Ordering::SeqCst), 1);
    assert_eq!(*mic.paused.lock(), [true]);
    fakes.core.record_meter(off).await.unwrap();
    assert_eq!(mic.closed.load(Ordering::SeqCst), 1);
    // Off when off is nothing.
    fakes.core.record_meter(off).await.unwrap();
    assert_eq!(mic.closed.load(Ordering::SeqCst), 1);

    // record.start closes it.
    fakes.core.record_meter(on).await.unwrap();
    assert!(fakes.core.hub.meter_open().await);
    fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    assert!(!fakes.core.hub.meter_open().await);
    assert_eq!(mic.closed.load(Ordering::SeqCst), 2);
    // While recording, on opens nothing.
    fakes.core.record_meter(on).await.unwrap();
    assert!(!fakes.core.hub.meter_open().await);
    assert_eq!(mic.opened.load(Ordering::SeqCst), 2);
    fakes.core.record_discard().await.unwrap();

    // Not allowed: refused, nothing opened.
    *fakes.recorder.mic.lock() = Permission::Denied;
    let err = fakes.core.record_meter(on).await.unwrap_err();
    assert_eq!(err.code, ErrorCode::PermissionDenied);
    assert!(!fakes.core.hub.meter_open().await);
    assert_eq!(mic.opened.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn the_meter_turns_itself_off_after_the_last_ask() {
    assert_eq!(crate::record::METER_TTL, Duration::from_secs(60));
    let mic = Arc::new(CountingMic::default());
    let fakes = with_fakes_and_mic(mic.clone());
    // 60 s scaled to 600 ms.
    fakes.core.hub.set_meter_ttl(Duration::from_millis(600));
    let on = showoff_types::RecordMeterRequest { on: true };
    fakes.core.record_meter(on).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    // Asked again at 400 ms: the first deadline passes, the meter stays.
    fakes.core.record_meter(on).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(fakes.core.hub.meter_open().await);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!fakes.core.hub.meter_open().await);
    assert_eq!(mic.closed.load(Ordering::SeqCst), 1);
    assert_eq!(mic.opened.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_recording_opens_the_editor_and_hides_the_pointer_when_asked() {
    let fakes = with_fakes();
    let mut events = fakes.core.subscribe();
    // Defaults: pointer drawn, no project written, no editor.
    fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    let plain = fakes.core.record_stop().await.unwrap();
    assert!(fakes.library.projects.lock().is_empty());
    assert!(!drain(&mut events).iter().any(|e| matches!(
        e,
        Event::UiRequested { .. }
            | Event::RecordFinished {
                opened_editor: true,
                ..
            }
    )));
    assert!(!plain.edited);

    let mut request = start_request(display());
    request.cursor = Some(false);
    request.edit = Some(true);
    fakes.core.record_start(request).await.unwrap();
    let item = fakes.core.record_stop().await.unwrap();
    let seen = no_levels(drain(&mut events));
    let at = seen
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::RecordFinished {
                    opened_editor: true,
                    ..
                }
            )
        })
        .expect("record.finished with the editor");
    assert_eq!(
        seen[at + 1],
        Event::UiRequested {
            action: "editor.open".into(),
            args: json!({"id": item.id}),
        }
    );
    let projects = fakes.library.projects.lock().clone();
    assert_eq!(projects.len(), 1);
    let (id, document, edited) = &projects[0];
    assert_eq!(id, &item.id);
    assert!(!edited);
    let document = showoff_timeline::VideoDocument::from_json(document).unwrap();
    assert!(!document.cursor.show);
    assert!(!item.edited);

    // The settings, when the request leaves them out.
    fakes
        .core
        .set_settings(&json!({"record_cursor": false, "open_editor_after_recording": true}))
        .await
        .unwrap();
    drain(&mut events);
    fakes
        .core
        .record_start(start_request(display()))
        .await
        .unwrap();
    fakes.core.record_stop().await.unwrap();
    assert_eq!(fakes.library.projects.lock().len(), 2);
    assert!(drain(&mut events).iter().any(|e| matches!(
        e,
        Event::UiRequested { action, .. } if action == "editor.open"
    )));
}
