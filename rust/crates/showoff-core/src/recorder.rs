//! The seam between the recording session (`record.rs`) and the crates that
//! record: `showoff-record` (screen and audio to MP4), `showoff-input` (the
//! input track) and `showoff-audio` (devices, microphone permission).
//!
//! [`crate::real_record`] implements it over those crates; [`Unsupported`]
//! stands in where there is nothing; tests plug in a fake. Calls marked
//! "blocks" are made from `spawn_blocking`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use showoff_dest::Image;
use showoff_types::{
    AudioDevice, CaptureSource, CoreError, ErrorCode, Permission, RecordCodec, RecordedTracks,
};

use crate::services::{BoxFuture, StillTarget};

/// Which microphone to record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicChoice {
    /// None.
    Off,
    /// The system default input, followed when it changes.
    Default,
    /// A CoreAudio device UID.
    Device(String),
}

/// How to record, with the settings already applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeOptions {
    /// Video codec.
    pub codec: RecordCodec,
    /// 30 or 60.
    pub fps: u32,
    /// Record system audio.
    pub system_audio: bool,
    /// The microphone.
    pub mic: MicChoice,
    /// Countdown before samples are kept.
    pub countdown: Duration,
}

/// What a prepared take will record.
#[derive(Debug, Clone, PartialEq)]
pub struct TakeGeometry {
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// Pixels per point.
    pub scale: f64,
    /// What is recorded, for the library.
    pub source: CaptureSource,
}

/// The input track to write beside the video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputPlan {
    /// `input.soit` in the bundle.
    pub path: PathBuf,
    /// Clicks and scrolls (needs Input Monitoring).
    pub clicks: bool,
    /// Keys (needs Input Monitoring).
    pub keys: bool,
}

/// A running take, as `record.state` needs it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TakeStatus {
    /// Counting down: nothing is written yet.
    pub countdown: bool,
    /// Countdown left.
    pub countdown_left: Duration,
    /// Paused.
    pub paused: bool,
    /// Video time so far, pauses excluded.
    pub elapsed: Duration,
    /// Bytes written so far.
    pub bytes: u64,
}

/// A finished (or recovered) recording.
#[derive(Debug, Clone)]
pub struct TakeFinished {
    /// Length in ms.
    pub duration_ms: u64,
    /// Video size in pixels (0 when nothing is decodable).
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// Which tracks hold something.
    pub tracks: RecordedTracks,
    /// Markers, video time in ms.
    pub markers: Vec<u64>,
    /// A frame for `poster.png` and the thumbnail.
    pub poster: Option<Image>,
}

/// Why a take ended on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakeEnd {
    /// The recorded window closed.
    WindowClosed,
    /// The recorded display went away.
    DisplayRemoved,
    /// The stream or the writer failed.
    StreamFailed(String),
}

/// What a running take reports. Called from capture threads: keep it short.
pub trait TakeEvents: Send + Sync + 'static {
    /// Peak levels in dBFS, about 15 a second; `None` for a source that is
    /// off.
    fn levels(&self, mic_dbfs: Option<f32>, system_dbfs: Option<f32>);
    /// The take cannot go on (reported once). The file is intact up to now.
    fn ended(&self, end: TakeEnd);
}

/// Keeps a device watch alive; dropping it stops the callbacks.
pub type WatchGuard = Box<dyn Send + Sync>;

/// Called on a device change with every input device now and whether the
/// default input changed.
pub type DevicesCallback = Box<dyn Fn(Vec<AudioDevice>, bool) + Send + Sync>;

/// What the session needs from the recording crates.
pub trait RecorderService: Send + Sync + 'static {
    /// Microphone permission, without prompting.
    fn mic_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>>;
    /// Ask for the microphone (may wait for the user).
    fn request_mic_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>>;
    /// Input Monitoring, without prompting.
    fn input_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>>;
    /// Ask for Input Monitoring.
    fn request_input_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>>;
    /// Every audio input device.
    fn input_devices(&self) -> BoxFuture<'_, Result<Vec<AudioDevice>, CoreError>>;
    /// Watch the devices: `callback` runs on another thread on each change.
    fn watch_devices(&self, callback: DevicesCallback) -> Result<WatchGuard, CoreError>;
    /// Bytes free on the volume holding `path`.
    fn free_disk_bytes(&self, path: PathBuf) -> Result<u64, CoreError>;
    /// Load the encoders before the target is known.
    fn prewarm(&self, codec: RecordCodec, dir: PathBuf) -> BoxFuture<'_, Result<(), CoreError>>;
    /// Create the writer for a take of `target` at `path`.
    fn prepare(
        &self,
        target: StillTarget,
        options: TakeOptions,
        path: PathBuf,
    ) -> BoxFuture<'_, Result<Box<dyn PreparedTake>, CoreError>>;
    /// Finish a bundle a crash left in state `recording`: the MP4 trimmed and
    /// remuxed, the input track repaired, a poster.
    fn recover(&self, bundle: PathBuf) -> BoxFuture<'_, Result<TakeFinished, CoreError>>;
}

/// A writer ready to record. Dropping it deletes its file.
pub trait PreparedTake: Send {
    /// What it will record.
    fn geometry(&self) -> TakeGeometry;
    /// Move the file (same volume) before starting. Blocks briefly.
    fn relocate(&mut self, path: PathBuf) -> Result<(), CoreError>;
    /// Start the stream, the countdown and the input track. Blocks.
    fn start(
        self: Box<Self>,
        input: InputPlan,
        events: Arc<dyn TakeEvents>,
    ) -> Result<Arc<dyn Take>, CoreError>;
}

/// A running take. Every method may be called from any thread.
pub trait Take: Send + Sync {
    /// The state now.
    fn status(&self) -> TakeStatus;
    /// Pause. `NotNow` (counting down, already paused) is `Ok(false)`.
    fn pause(&self) -> Result<bool, CoreError>;
    /// Resume. Not paused is `Ok(false)`.
    fn resume(&self) -> Result<bool, CoreError>;
    /// Drop a marker; returns its video time in ms.
    fn marker(&self, label: Option<String>) -> u64;
    /// Change the microphone. Blocks (up to about 0.4 s).
    fn set_mic(&self, mic: MicChoice) -> Result<(), CoreError>;
    /// Whether clicks are really being recorded (the tap exists).
    fn clicks_recorded(&self) -> bool;
    /// Stop and finish the file. `Ok(None)`: nothing was recorded (stopped
    /// during the countdown) and the file is gone. Blocks.
    fn stop(&self) -> Result<Option<TakeFinished>, CoreError>;
    /// Stop and delete the file. Blocks.
    fn discard(&self);
}

/// Every call fails with `unsupported`; permissions read `unknown`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Unsupported;

fn unsupported<T: Send + 'static>(what: &'static str) -> BoxFuture<'static, Result<T, CoreError>> {
    Box::pin(async move {
        Err(CoreError::new(
            ErrorCode::Unsupported,
            format!("{what} is not available in this build"),
        ))
    })
}

impl RecorderService for Unsupported {
    fn mic_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(Permission::Unknown) })
    }
    fn request_mic_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        unsupported("the microphone")
    }
    fn input_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        Box::pin(async { Ok(Permission::Unknown) })
    }
    fn request_input_permission(&self) -> BoxFuture<'_, Result<Permission, CoreError>> {
        unsupported("input monitoring")
    }
    fn input_devices(&self) -> BoxFuture<'_, Result<Vec<AudioDevice>, CoreError>> {
        unsupported("audio.devices")
    }
    fn watch_devices(&self, _callback: DevicesCallback) -> Result<WatchGuard, CoreError> {
        Err(CoreError::new(
            ErrorCode::Unsupported,
            "audio device watch is not available in this build",
        ))
    }
    fn free_disk_bytes(&self, _path: PathBuf) -> Result<u64, CoreError> {
        Ok(u64::MAX)
    }
    fn prewarm(&self, _codec: RecordCodec, _dir: PathBuf) -> BoxFuture<'_, Result<(), CoreError>> {
        unsupported("recording")
    }
    fn prepare(
        &self,
        _target: StillTarget,
        _options: TakeOptions,
        _path: PathBuf,
    ) -> BoxFuture<'_, Result<Box<dyn PreparedTake>, CoreError>> {
        unsupported("recording")
    }
    fn recover(&self, _bundle: PathBuf) -> BoxFuture<'_, Result<TakeFinished, CoreError>> {
        unsupported("recovery")
    }
}
