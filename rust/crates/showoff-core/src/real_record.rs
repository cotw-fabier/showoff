//! [`RecorderService`] over `showoff-record`, `showoff-input`,
//! `showoff-audio` and `showoff-capture`.
//!
//! Every recorder call blocks (prepare 6 to 100 ms, start up to about 6 s,
//! stop about 0.1 s), so each runs in a blocking task or is called by the
//! session from one.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use showoff_dest::{AlphaMode, ColorProfile, Image, PixelFormat};
use showoff_input::{InputOptions, InputRecorder, Mark};
use showoff_record::{EndReason, Prepared, RecordError, RecordEvents, Recorder, Recording};
use showoff_types::{AudioDevice, CoreError, ErrorCode, Permission, RecordCodec, RecordedTracks};

use crate::real::{blocking, capture_error, capture_source, dest_error};
use crate::recorder::{
    DevicesCallback, InputPlan, MicChoice, PreparedTake, RecorderService, Take, TakeEnd,
    TakeEvents, TakeFinished, TakeGeometry, TakeOptions, TakeStatus, WatchGuard,
};
use crate::services::{BoxFuture, StillTarget};

/// Longest side of `poster.png`; the thumbnail is made from it.
const POSTER_MAX_PX: u32 = 1920;
/// How long `permission.request microphone` waits for the user.
const MIC_PROMPT_TIMEOUT: Duration = Duration::from_secs(120);

/// The contract's code for a recorder failure.
pub(crate) fn record_error(error: RecordError) -> CoreError {
    let code = match &error {
        RecordError::InvalidOptions(_) | RecordError::NotNow(_) => ErrorCode::InvalidArgument,
        RecordError::StartTimeout | RecordError::Stream(_) | RecordError::Writer(_) => {
            ErrorCode::Platform
        }
        RecordError::Io(_) | RecordError::Read(_) => ErrorCode::Io,
        RecordError::Empty => ErrorCode::Cancelled,
    };
    CoreError::new(code, error.to_string())
}

fn audio_permission(p: showoff_audio::Permission) -> Permission {
    match p {
        showoff_audio::Permission::Granted => Permission::Granted,
        showoff_audio::Permission::Denied => Permission::Denied,
        showoff_audio::Permission::Unknown => Permission::Unknown,
    }
}

fn input_permission(p: showoff_input::Permission) -> Permission {
    match p {
        showoff_input::Permission::Granted => Permission::Granted,
        showoff_input::Permission::Denied => Permission::Denied,
        showoff_input::Permission::Unknown => Permission::Unknown,
    }
}

fn audio_device(d: showoff_audio::AudioDevice) -> AudioDevice {
    AudioDevice {
        id: d.id,
        name: d.name,
        default: d.default,
        channels: d.channels,
    }
}

pub(crate) fn codec(codec: RecordCodec) -> showoff_record::Codec {
    match codec {
        RecordCodec::Hevc => showoff_record::Codec::Hevc,
        RecordCodec::H264 => showoff_record::Codec::H264,
    }
}

pub(crate) fn mic_choice(mic: &MicChoice) -> showoff_record::MicChoice {
    match mic {
        MicChoice::Off => showoff_record::MicChoice::Off,
        MicChoice::Default => showoff_record::MicChoice::Default,
        MicChoice::Device(uid) => showoff_record::MicChoice::Device(uid.clone()),
    }
}

pub(crate) fn capture_target(target: StillTarget) -> showoff_capture::Target {
    match target {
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
    }
}

fn poster_image(mp4: &Path, duration: Duration) -> Option<Image> {
    let at = (duration / 2).min(Duration::from_millis(500));
    let rgba = match showoff_record::poster_sized(mp4, at, Some(POSTER_MAX_PX)) {
        Ok(rgba) => rgba,
        Err(e) => {
            log::warn!("record: no poster for {}: {e}", mp4.display());
            return None;
        }
    };
    match Image::new(
        rgba.width,
        rgba.height,
        PixelFormat::Rgba8,
        AlphaMode::Opaque,
        rgba.data,
    ) {
        Ok(image) => Some(image.with_color(ColorProfile::Srgb)),
        Err(e) => {
            log::warn!("record: poster: {}", dest_error(e));
            None
        }
    }
}

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// The markers an input track holds, in video ms.
fn track_markers(track: &showoff_input::Track) -> Vec<u64> {
    let mut markers: Vec<u64> = track
        .records
        .iter()
        .filter(|r| matches!(r.event, showoff_input::Event::Mark(Mark::Marker(_))))
        .filter_map(|r| track.video_time_ns(r.t_host_ns))
        .filter_map(|ns| u64::try_from(ns).ok())
        .map(|ns| ns / 1_000_000)
        .collect();
    markers.sort_unstable();
    markers
}

/// The real recorder.
#[derive(Debug, Default)]
pub struct RealRecorder;

impl RecorderService for RealRecorder {
    fn mic_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(blocking(|| {
            Ok(audio_permission(showoff_audio::mic_permission()))
        }))
    }

    fn request_mic_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(blocking(|| {
            Ok(audio_permission(showoff_audio::request_mic_permission(
                MIC_PROMPT_TIMEOUT,
            )))
        }))
    }

    fn input_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(blocking(|| {
            Ok(input_permission(showoff_input::permission_status()))
        }))
    }

    fn request_input_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(blocking(|| {
            Ok(input_permission(showoff_input::request_permission()))
        }))
    }

    fn input_devices(&self) -> BoxFuture<'_, Result<Vec<AudioDevice>, CoreError>> {
        Box::pin(blocking(|| {
            showoff_audio::input_devices()
                .map(|list| list.into_iter().map(audio_device).collect())
                .map_err(|e| CoreError::new(ErrorCode::Platform, format!("audio devices: {e}")))
        }))
    }

    fn watch_devices(&self, callback: DevicesCallback) -> Result<WatchGuard, CoreError> {
        let watch = showoff_audio::watch_devices(move |change| {
            let inputs = change.inputs.iter().cloned().map(audio_device).collect();
            callback(inputs, change.default_changed);
        })
        .map_err(|e| CoreError::new(ErrorCode::Platform, format!("audio device watch: {e}")))?;
        Ok(Box::new(watch))
    }

    fn free_disk_bytes(&self, path: PathBuf) -> Result<u64, CoreError> {
        showoff_record::free_disk_bytes(&path).map_err(record_error)
    }

    fn prewarm(&self, codec_: RecordCodec, dir: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        Box::pin(async move {
            // The shareable-content cache makes the target's filter cheap.
            if let Err(e) = showoff_capture::content().await {
                log::debug!("record.prepare: content: {e}");
            }
            blocking(move || {
                std::fs::create_dir_all(&dir).map_err(|e| {
                    CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display()))
                })?;
                Recorder::prewarm(codec(codec_), &dir)
                    .map(|took| log::debug!("record: prewarm took {took:?}"))
                    .map_err(record_error)
            })
            .await
        })
    }

    fn prepare(
        &self,
        target: StillTarget,
        options: TakeOptions,
        path: PathBuf,
    ) -> BoxFuture<'_, Result<Box<dyn PreparedTake>, CoreError>> {
        Box::pin(async move {
            let filter = showoff_capture::stream_filter(&capture_target(target))
                .await
                .map_err(capture_error)?;
            let geometry = TakeGeometry {
                // The encoder needs even sizes; the recorder rounds down.
                width_px: filter.width_px & !1,
                height_px: filter.height_px & !1,
                scale: filter.scale,
                source: capture_source(filter.source.clone()),
            };
            blocking(move || {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| {
                        CoreError::new(ErrorCode::Io, format!("{}: {e}", dir.display()))
                    })?;
                }
                let prepared = Recorder::prepare(showoff_record::RecordOptions {
                    filter,
                    codec: codec(options.codec),
                    fps: options.fps,
                    system_audio: options.system_audio,
                    mic: mic_choice(&options.mic),
                    path,
                    countdown: options.countdown,
                })
                .map_err(record_error)?;
                Ok(Box::new(RealPrepared { prepared, geometry }) as Box<dyn PreparedTake>)
            })
            .await
        })
    }

    fn recover(&self, bundle: PathBuf) -> BoxFuture<'_, Result<TakeFinished, CoreError>> {
        Box::pin(blocking(move || Ok(recover_bundle(&bundle))))
    }
}

/// Recovery of one bundle; never fails (what cannot be read is reported
/// as missing).
fn recover_bundle(bundle: &Path) -> TakeFinished {
    let mp4 = bundle.join("recording.mp4");
    let (duration, audio_tracks) = match showoff_record::recover(&mp4) {
        Ok(r) => {
            if let Some(e) = &r.read_error {
                log::info!("recover {}: stopped at a read error: {e}", mp4.display());
            }
            (r.duration, r.audio_tracks)
        }
        Err(e) => {
            log::warn!("recover {}: {e}", mp4.display());
            (Duration::ZERO, 0)
        }
    };
    let input = bundle.join("input.soit");
    let (has_input, markers) = match showoff_input::repair(&input) {
        Ok(_) => match showoff_input::read(&input) {
            Ok(track) => (true, track_markers(&track)),
            Err(e) => {
                log::warn!("recover {}: {e}", input.display());
                (false, Vec::new())
            }
        },
        Err(e) => {
            log::info!("recover {}: no input track: {e}", input.display());
            (false, Vec::new())
        }
    };
    let duration_ms = ms(duration);
    let poster = if duration.is_zero() {
        None
    } else {
        poster_image(&mp4, duration)
    };
    TakeFinished {
        duration_ms,
        width_px: 0,
        height_px: 0,
        tracks: RecordedTracks {
            // Video, then system audio when it was on, then the mic (always
            // there, silent when unused: whether it holds sound is unknown).
            system_audio: audio_tracks >= 2,
            mic: false,
            input: has_input,
        },
        markers: markers.into_iter().filter(|m| *m <= duration_ms).collect(),
        poster,
    }
}

struct RealPrepared {
    prepared: Prepared,
    geometry: TakeGeometry,
}

impl PreparedTake for RealPrepared {
    fn geometry(&self) -> TakeGeometry {
        self.geometry.clone()
    }

    fn relocate(&mut self, path: PathBuf) -> Result<(), CoreError> {
        self.prepared.relocate(&path).map_err(record_error)
    }

    fn start(
        self: Box<Self>,
        input: InputPlan,
        events: Arc<dyn TakeEvents>,
    ) -> Result<Arc<dyn Take>, CoreError> {
        let options = InputOptions {
            clicks: input.clicks,
            keys: input.keys,
        };
        // The tap only when something needs it; it is never requested here.
        let started = if input.clicks || input.keys {
            InputRecorder::start(&input.path, options)
        } else {
            InputRecorder::start_without_tap(&input.path, options)
        };
        let recorder = match started {
            Ok(recorder) => Some(recorder),
            Err(e) => {
                log::warn!("record: no input track: {e}");
                None
            }
        };
        let input_track = Arc::new(Mutex::new(recorder));
        let forward = Forward {
            input: input_track.clone(),
            events,
        };
        let recording = match self.prepared.start(forward) {
            Ok(recording) => recording,
            Err(e) => {
                if let Some(recorder) = input_track.lock().take() {
                    let _ = recorder.stop();
                }
                let _ = std::fs::remove_file(&input.path);
                return Err(record_error(e));
            }
        };
        Ok(Arc::new(RealTake {
            recording: Mutex::new(Some(recording)),
            input: input_track,
        }))
    }
}

/// Recorder events: the first frame starts the input track's clock; the
/// rest goes to the session.
struct Forward {
    input: Arc<Mutex<Option<InputRecorder>>>,
    events: Arc<dyn TakeEvents>,
}

impl RecordEvents for Forward {
    fn first_video_frame(&self, host_ns: u64) {
        if let Some(input) = self.input.lock().as_ref() {
            input.video_start(host_ns);
        }
    }

    fn levels(&self, mic_dbfs: Option<f32>, system_dbfs: Option<f32>) {
        self.events.levels(mic_dbfs, system_dbfs);
    }

    fn capture_frame(&self, host_ns: u64, frame: showoff_record::CaptureFrame) {
        // What the frame shows, for mapping input points to video pixels
        // in the editor (wave 20261130221546, decision 7).
        if let Some(input) = self.input.lock().as_ref() {
            input.capture_frame(host_ns, frame);
        }
    }

    fn ended(&self, reason: EndReason) {
        self.events.ended(match reason {
            EndReason::WindowClosed => TakeEnd::WindowClosed,
            EndReason::DisplayRemoved => TakeEnd::DisplayRemoved,
            EndReason::StreamFailed(m) | EndReason::WriterFailed(m) => TakeEnd::StreamFailed(m),
        });
    }
}

struct RealTake {
    recording: Mutex<Option<Recording>>,
    input: Arc<Mutex<Option<InputRecorder>>>,
}

impl RealTake {
    fn mark_at(&self, mark: Mark, t: u64) {
        if let Some(input) = self.input.lock().as_ref() {
            input.mark_at(mark, t);
        }
    }

    /// Stop the input track; whether it holds anything.
    fn stop_input(&self) -> bool {
        let Some(input) = self.input.lock().take() else {
            return false;
        };
        match input.stop() {
            Ok(summary) => {
                if let Some(e) = &summary.write_error {
                    log::warn!("record: input track: {e}");
                }
                summary.records > 0
            }
            Err(e) => {
                log::warn!("record: input track: {e}");
                false
            }
        }
    }
}

impl Take for RealTake {
    fn status(&self) -> TakeStatus {
        match self.recording.lock().as_ref() {
            Some(r) => {
                let s = r.status();
                TakeStatus {
                    countdown: s.countdown,
                    countdown_left: s.countdown_left,
                    paused: s.paused,
                    elapsed: s.elapsed,
                    bytes: s.bytes,
                }
            }
            None => TakeStatus::default(),
        }
    }

    fn pause(&self) -> Result<bool, CoreError> {
        let t = showoff_input::host_ns();
        let result = match self.recording.lock().as_ref() {
            Some(r) => r.pause(),
            None => return Ok(false),
        };
        match result {
            Ok(_) => {
                self.mark_at(Mark::Pause, t);
                Ok(true)
            }
            Err(RecordError::NotNow(_)) => Ok(false),
            Err(e) => Err(record_error(e)),
        }
    }

    fn resume(&self) -> Result<bool, CoreError> {
        let t = showoff_input::host_ns();
        let result = match self.recording.lock().as_ref() {
            Some(r) => r.resume(),
            None => return Ok(false),
        };
        match result {
            Ok(_) => {
                self.mark_at(Mark::Resume, t);
                Ok(true)
            }
            Err(RecordError::NotNow(_)) => Ok(false),
            Err(e) => Err(record_error(e)),
        }
    }

    fn marker(&self, label: Option<String>) -> u64 {
        let at = match self.recording.lock().as_ref() {
            Some(r) => r.marker(),
            None => return 0,
        };
        if let Some(input) = self.input.lock().as_ref() {
            input.mark(Mark::Marker(label));
        }
        ms(at)
    }

    fn set_mic(&self, mic: MicChoice) -> Result<(), CoreError> {
        match self.recording.lock().as_mut() {
            Some(r) => r.set_mic(mic_choice(&mic)).map_err(record_error),
            None => Err(CoreError::new(
                ErrorCode::NotRecording,
                "record.set_mic: the recording has stopped",
            )),
        }
    }

    fn clicks_recorded(&self) -> bool {
        self.input
            .lock()
            .as_ref()
            .is_some_and(InputRecorder::has_tap)
    }

    fn stop(&self) -> Result<Option<TakeFinished>, CoreError> {
        let Some(recording) = self.recording.lock().take() else {
            return Err(CoreError::new(
                ErrorCode::NotRecording,
                "record.stop: already stopped",
            ));
        };
        let result = recording.stop();
        let has_input = self.stop_input();
        match result {
            Ok(finished) => {
                let poster = poster_image(&finished.path, finished.duration);
                Ok(Some(TakeFinished {
                    duration_ms: ms(finished.duration),
                    width_px: finished.width_px,
                    height_px: finished.height_px,
                    tracks: RecordedTracks {
                        system_audio: finished.tracks.system_audio,
                        mic: finished.tracks.mic,
                        input: has_input,
                    },
                    markers: finished.markers.into_iter().map(ms).collect(),
                    poster,
                }))
            }
            Err(RecordError::Empty) => Ok(None),
            Err(e) => Err(record_error(e)),
        }
    }

    fn discard(&self) {
        if let Some(recording) = self.recording.lock().take() {
            recording.discard();
        }
        self.stop_input();
    }
}

/// What [`probe_video`] learns about an MP4 file.
pub(crate) struct ProbedVideo {
    pub duration_ms: u64,
    pub width_px: u32,
    pub height_px: u32,
    pub audio_tracks: usize,
    pub poster: Option<Image>,
}

/// Decode an MP4 file through and take its poster (for
/// [`crate::Core::import_video`]). Blocks.
pub(crate) fn probe_video(mp4: &Path) -> Result<ProbedVideo, CoreError> {
    // Headers and index only (no frame decoded), so a long file imports
    // at disk speed.
    let probe = showoff_craft::probe_media(mp4).map_err(|e| {
        CoreError::new(
            ErrorCode::InvalidArgument,
            format!("{}: {e}", mp4.display()),
        )
    })?;
    let (Some(width_px), Some(height_px)) = (probe.width_px, probe.height_px) else {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("{}: no video frames", mp4.display()),
        ));
    };
    if probe.kind != showoff_craft::ProbeKind::Video || width_px == 0 || probe.duration_us <= 0 {
        return Err(CoreError::new(
            ErrorCode::InvalidArgument,
            format!("{}: no video frames", mp4.display()),
        ));
    }
    let duration = std::time::Duration::from_micros(u64::try_from(probe.duration_us).unwrap_or(0));
    Ok(ProbedVideo {
        duration_ms: u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
        width_px,
        height_px,
        audio_tracks: probe.audio_channels.len(),
        poster: poster_image(mp4, duration),
    })
}
