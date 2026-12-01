//! Screen recording for ShowOff: `SCStream` into our own `AVAssetWriter`.
//!
//! Spec section 5.2, wave 20261130195709 decisions 1 to 4, 8 to 10, 13 and
//! 14. What was measured is in `docs/notes/20261130195709-2.md`.
//!
//! - Video: hardware HEVC (H.264 on request) from ScreenCaptureKit's
//!   IOSurface-backed buffers, appended by reference (no pixel copy), no
//!   system cursor, key frame every second, no frame reordering, BT.709.
//!   Variable frame rate with exact timestamps.
//! - Audio: system audio (stereo AAC 48 kHz) and microphone (mono AAC 48
//!   kHz) as separate tracks, both from the same `SCStream`. The mic is
//!   normalised by [`showoff_audio::MicNormalizer`] because its format
//!   follows the device. Gaps are silence, never jumps.
//! - File: `.mp4`, fragmented while recording (`movieFragmentInterval` 1 s,
//!   initial 0.25 s), consolidated to a plain MP4 by [`Recording::stop`]. A
//!   crash loses at most the open fragment; [`recover`] turns what is left
//!   into a plain MP4.
//! - Time: the first video frame is file time zero and audio shares that
//!   origin. Pauses are cut out by shifting later timestamps.
//!
//! The flow is [`Recorder::prepare`] (writer created before the user
//! confirms) then [`Prepared::start`] then [`Recording::stop`]. All calls
//! block (at most a few hundred milliseconds, `startCapture` at most about
//! 6 s); call them off the async runtime (`spawn_blocking`).
//!
//! Every final binary linking this crate needs `-Wl,-rpath,/usr/lib/swift`
//! (see `build.rs`).

mod av;
#[deny(unsafe_code)]
mod multi;
#[deny(unsafe_code)]
mod recover;
#[deny(unsafe_code)]
mod session;
mod sys;
#[deny(unsafe_code)]
mod timeline;

use std::path::{Path, PathBuf};
use std::time::Duration;

pub use multi::{
    AudioOptions, DEFAULT_SHOW_FPS, MAX_SOURCES, MultiRecorder, PreparedShow, RecoveredSource,
    SHOW_PIXELS_AT_60, SOURCE_INPUT_FILE, SOURCE_VIDEO_FILE, ShowEvents, ShowFinished, ShowOptions,
    ShowRecording, ShowStartError, ShowStatus, SourceFinished, SourceOptions, SourceStatus,
    recover_dir, show_fps_for, show_time_us,
};
pub use recover::{Recovered, poster, poster_sized, recover, verify};
pub use session::{Prepared, Recorder, Recording, RecordingStatus};
pub use showoff_capture::StreamFilter;
pub use showoff_input::CaptureFrame;
pub use showoff_input::{InputOptions, InputSummary};

/// Video codec. Both use the hardware encoder; recording fails rather than
/// fall back to software.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Codec {
    /// HEVC Main (the default).
    #[default]
    Hevc,
    /// H.264 High.
    H264,
}

impl Codec {
    /// The contract's string: `"hevc"` or `"h264"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hevc => "hevc",
            Self::H264 => "h264",
        }
    }
}

/// Longest distance between key frames in a recording. Decides how far a
/// seek has to decode (wave 20261130221546 decision 9; measured in
/// `docs/notes/20261130221546-4.md`).
pub const KEY_FRAME_INTERVAL: Duration = Duration::from_secs(1);

/// Encoder settings that are not options of a recording; for
/// measurements. [`Recorder::prepare`] uses the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    /// Longest distance between key frames (at least 50 ms).
    pub key_frame_interval: Duration,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            key_frame_interval: KEY_FRAME_INTERVAL,
        }
    }
}

/// Which microphone to record.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum MicChoice {
    /// No microphone. The mic track still exists in the file (silent) so
    /// the mic can be turned on mid-take; [`Tracks::mic`] says whether any
    /// mic sound was recorded.
    #[default]
    Off,
    /// The system default input. At start ScreenCaptureKit picks it; when
    /// the default changes mid-take the caller calls
    /// [`Recording::set_mic`] with `Default` again, which re-targets the
    /// stream at the new default explicitly.
    Default,
    /// A CoreAudio device UID (`AudioDevice.id`).
    Device(String),
}

/// What to record and how.
#[derive(Debug)]
pub struct RecordOptions {
    /// What to capture, from [`showoff_capture::stream_filter`].
    pub filter: StreamFilter,
    /// Video codec.
    pub codec: Codec,
    /// Frames per second asked of ScreenCaptureKit: 60 (the default) or
    /// 30. A 120 or 144 Hz panel delivers about 57 at 60 (M0).
    pub fps: u32,
    /// Record system audio (this process's own sound excluded).
    pub system_audio: bool,
    /// Record the microphone.
    pub mic: MicChoice,
    /// The `.mp4` to write. Created by [`Recorder::prepare`]; can be moved
    /// before start with [`Prepared::relocate`].
    pub path: PathBuf,
    /// Countdown: the stream starts at once and samples are kept from its
    /// end, so the countdown hides the start latency. Zero for none.
    pub countdown: Duration,
}

/// Receives what happens during a recording. Called from capture threads:
/// keep it short (send on a channel). Every method has an empty default.
pub trait RecordEvents: Send + Sync + 'static {
    /// The first video frame was written; `host_ns` (mach absolute time in
    /// ns) is file time zero. The input track's `video_start` is this.
    fn first_video_frame(&self, host_ns: u64) {
        let _ = host_ns;
    }
    /// Peak levels in dBFS since the last call, about 15 times a second
    /// while recording, paused or counting down. `None` for a source that
    /// is off.
    fn levels(&self, mic_dbfs: Option<f32>, system_dbfs: Option<f32>) {
        let _ = (mic_dbfs, system_dbfs);
    }
    /// What part of the screen the video shows from `host_ns` on (see
    /// [`CaptureFrame`]): once at file time zero, right after
    /// [`RecordEvents::first_video_frame`], and for a window recording
    /// again whenever the window moves or is resized (stamped with the
    /// first frame that shows it so). Pass it to the input track's
    /// `InputRecorder::capture_frame`.
    fn capture_frame(&self, host_ns: u64, frame: CaptureFrame) {
        let _ = (host_ns, frame);
    }
    /// The recording cannot go on (reported once). The file is intact up to
    /// now: call [`Recording::stop`] to finish and keep it.
    fn ended(&self, reason: EndReason) {
        let _ = reason;
    }
}

/// Events that go nowhere.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoEvents;
impl RecordEvents for NoEvents {}

/// Why a recording ended on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EndReason {
    /// The recorded window was closed.
    WindowClosed,
    /// The recorded display went away.
    DisplayRemoved,
    /// ScreenCaptureKit stopped the stream with an error.
    StreamFailed(String),
    /// The writer failed (disk full, encoder lost).
    WriterFailed(String),
}

impl EndReason {
    /// The contract's `record.finished.reason`: `"window_closed"`,
    /// `"display_removed"` or `"stream_failed"` (writer failures too).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::WindowClosed => "window_closed",
            Self::DisplayRemoved => "display_removed",
            Self::StreamFailed(_) | Self::WriterFailed(_) => "stream_failed",
        }
    }
}

/// Which tracks hold something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tracks {
    /// System audio was recorded (track 2 in the file when present).
    pub system_audio: bool,
    /// Microphone sound was recorded at some point.
    pub mic: bool,
}

/// A finished recording.
#[derive(Debug, Clone)]
pub struct Finished {
    /// The plain MP4.
    pub path: PathBuf,
    /// File duration (pauses excluded).
    pub duration: Duration,
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// Video frames written.
    pub frames: u64,
    /// Frames lost in our pipeline (writer not ready, or refused).
    pub dropped: u64,
    /// Gaps between delivered frames of more than 1.5 frame intervals. Only
    /// meaningful while the content changes every frame: a still screen
    /// makes ScreenCaptureKit send nothing, which counts here.
    pub late: u64,
    /// Which tracks hold something. Track order in the file: video, system
    /// audio (if [`RecordOptions::system_audio`]), microphone (always).
    pub tracks: Tracks,
    /// Markers, in file time.
    pub markers: Vec<Duration>,
    /// Size of the file.
    pub bytes: u64,
    /// From the start call to the first frame written, countdown excluded.
    pub start_latency: Option<Duration>,
}

/// Why a recorder call failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    /// Bad options (size zero, fps not 30 or 60, a path with no parent).
    #[error("invalid options: {0}")]
    InvalidOptions(String),
    /// ScreenCaptureKit did not answer `startCapture` in 3 s, twice.
    #[error("the screen stream did not start (timed out twice)")]
    StartTimeout,
    /// ScreenCaptureKit refused to create or start the stream.
    #[error("screen stream: {0}")]
    Stream(String),
    /// AVAssetWriter failed.
    #[error("writer: {0}")]
    Writer(String),
    /// Stopped before any frame was written (during the countdown): there
    /// is no file.
    #[error("nothing was recorded")]
    Empty,
    /// The call needs a running recording (pause during the countdown,
    /// resume when not paused).
    #[error("not possible now: {0}")]
    NotNow(&'static str),
    /// File system error.
    #[error("io: {0}")]
    Io(String),
    /// Reading a file back failed.
    #[error("reading the file: {0}")]
    Read(String),
}

/// Bytes free for this user on the volume holding `path` (the disk guard:
/// refuse to start under 2 GB, stop under 1 GB).
///
/// # Errors
/// [`RecordError::Io`] if the volume cannot be queried.
pub fn free_disk_bytes(path: &Path) -> Result<u64, RecordError> {
    sys::free_bytes(path).map_err(|e| RecordError::Io(e.to_string()))
}

/// Host time now (mach absolute time in ns), the clock of every timestamp
/// here.
#[must_use]
pub fn host_time_ns() -> u64 {
    sys::host_ns()
}

/// An RGBA image: straight alpha, 8 bits per channel, top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// `width * height * 4` bytes.
    pub data: Vec<u8>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send<T: Send>() {}

    #[test]
    fn handles_can_move_between_threads() {
        assert_send::<Prepared>();
        assert_send::<Recording>();
        assert_send::<Finished>();
    }

    #[test]
    fn contract_strings() {
        assert_eq!(Codec::Hevc.as_str(), "hevc");
        assert_eq!(Codec::H264.as_str(), "h264");
        assert_eq!(EndReason::WindowClosed.as_str(), "window_closed");
        assert_eq!(EndReason::DisplayRemoved.as_str(), "display_removed");
        assert_eq!(
            EndReason::WriterFailed("x".into()).as_str(),
            "stream_failed"
        );
    }
}
