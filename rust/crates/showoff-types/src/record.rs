//! Recording shapes (ops 90 to 100, `docs/notes/WAVE_20261130195709.md`).
//!
//! Times inside a recording (`elapsed_ms`, markers) are video time in
//! milliseconds: the first video frame is 0 and pauses are not counted.

use serde::{Deserialize, Deserializer, Serialize};

use crate::Target;

/// The video codec of a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RecordCodec {
    /// HEVC (H.265), the default.
    #[serde(rename = "hevc")]
    Hevc,
    /// H.264.
    #[serde(rename = "h264")]
    H264,
}

/// Which tracks a recording holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RecordedTracks {
    /// A system audio track.
    pub system_audio: bool,
    /// A microphone track.
    pub mic: bool,
    /// An input track (`input.soit`).
    pub input: bool,
}

/// An audio input device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDevice {
    /// The CoreAudio device UID; stable across launches.
    pub id: String,
    /// The device's name, for display.
    pub name: String,
    /// Whether it is the system's default input now.
    pub default: bool,
    /// Its input channel count.
    pub channels: u32,
}

/// Where a recording is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordingPhase {
    /// Counting down; nothing is written yet.
    Countdown,
    /// Writing.
    Recording,
    /// Paused: samples are dropped and later ones shifted back.
    Paused,
    /// Stopping: the file is being finished.
    Stopping,
}

/// The microphone side of a recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MicState {
    /// Whether the microphone is being recorded.
    pub enabled: bool,
    /// The device UID, when one was chosen; absent follows the system
    /// default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// The name of the device in use, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
}

/// The recording in progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordingState {
    /// The capture id of the recording's library item.
    pub id: String,
    /// Where it is in its life.
    pub state: RecordingPhase,
    /// What is being recorded.
    pub target: Target,
    /// Video width in pixels.
    pub width_px: u32,
    /// Video height in pixels.
    pub height_px: u32,
    /// When `record.start` was answered, milliseconds since the Unix epoch.
    pub started_unix_ms: u64,
    /// Video time recorded so far, pauses excluded.
    pub elapsed_ms: u64,
    /// Time left in the countdown, while counting down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_ms: Option<u64>,
    /// The microphone.
    pub mic: MicState,
    /// Whether system audio is recorded.
    pub system_audio: bool,
    /// Whether clicks and scrolls go into the input track.
    pub clicks: bool,
    /// Whether key presses go into the input track.
    pub keys: bool,
    /// Markers dropped so far, in video time.
    pub markers: Vec<u64>,
    /// Bytes written so far.
    pub bytes: u64,
}

/// Payload of `record.prepare`. An empty payload is the same as `{}`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct RecordPrepareRequest {
    /// The target that will probably be recorded, if known yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Target>,
}

/// Payload of `record.start`. Absent options take the settings' values.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RecordStartRequest {
    /// What to record. `last_region` is resolved as for stills.
    pub target: Target,
    /// Record the microphone; absent means `Settings::record_mic`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic: Option<bool>,
    /// Record system audio; absent means `Settings::record_system_audio`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_audio: Option<bool>,
    /// Countdown in seconds; absent means `Settings::record_countdown_s`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_s: Option<u32>,
    /// Draw the pointer in the recording's edit; absent means
    /// `Settings::record_cursor`. Its position is recorded either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<bool>,
    /// Open the recording in the editor when it finishes (`ui.requested
    /// editor.open`); absent means `Settings::open_editor_after_recording`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<bool>,
}

/// Payload of `record.meter`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordMeterRequest {
    /// Open the microphone and send its level (again within 60 s to keep
    /// it on), or close it.
    pub on: bool,
}

/// Payload of `record.marker`. An empty payload is the same as `{}`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RecordMarkerRequest {
    /// A label for the marker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Reply to `record.marker`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordMarkerReply {
    /// Where the marker is, in video time.
    pub at_ms: u64,
}

/// Reply to `record.status`, and the payload of the `record.state` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordStatusReply {
    /// The recording in progress, or `null` when there is none.
    pub state: Option<RecordingState>,
}

/// Payload of `record.set_mic`. A key left out is not changed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RecordSetMicRequest {
    /// Turn the microphone on or off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The device: a UID, or `null` to follow the system default. Absent
    /// (the outer `None`) leaves the device as it is.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub device: Option<Option<String>>,
}

/// Reads a key that is present, `null` included, as `Some`; with
/// `#[serde(default)]` an absent key stays `None`.
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

/// Reply to `audio.devices`, and the payload of the `audio.devices` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioDevicesReply {
    /// Every audio input device.
    pub inputs: Vec<AudioDevice>,
}

/// Why a recording ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordEndReason {
    /// `record.stop`.
    Stopped,
    /// The recorded window closed.
    WindowClosed,
    /// The recorded display went away.
    DisplayRemoved,
    /// Free disk space fell under 1 GB.
    DiskLow,
    /// The capture stream failed.
    StreamFailed,
}
