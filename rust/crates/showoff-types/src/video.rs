//! The video editor's and the export queue's shapes (ops 110 to 124 and 130
//! to 137, `docs/notes/WAVE_20261130221546.md`).
//!
//! Times are integer microseconds named `…_us`. The video document and its
//! commands belong to `showoff-timeline`; they cross this crate as JSON
//! values, unchanged, so that this crate does not depend on the model and
//! the core decodes them with the model's own messages.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{PixelPoint, PixelRect, RecordCodec};

/// The state of a video edit session, as every `video.*` op replies it.
///
/// "Full" replies carry `document` and `bounds`; replies to `video.apply`
/// calls made with a `gesture` leave both out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoState {
    /// The session.
    pub session: u64,
    /// The capture being edited.
    pub id: String,
    /// Counts the changes made to the document in this session, from 0.
    pub revision: u64,
    /// The `showoff-timeline` document, as its JSON. Absent in replies to
    /// gesture calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<Value>,
    /// The timeline's length.
    pub duration_us: i64,
    /// The playhead, in timeline time.
    pub playhead_us: i64,
    /// Whether the preview is playing.
    pub playing: bool,
    /// The play rate (1 forward, negative backward); the last asked for
    /// while paused.
    pub rate: f64,
    /// Width of the output.
    pub output_width_px: u32,
    /// Height of the output.
    pub output_height_px: u32,
    /// Bounds of the annotations visible at the playhead, in source pixels,
    /// by object id. Present exactly when `document` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BTreeMap<u64, PixelRect>>,
    /// In replies to `video.apply` only: the ids (clips, annotations) the
    /// command added or changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touched: Option<Vec<u64>>,
    /// Whether the cursor can be drawn from the input track (decision 7).
    pub cursor_available: bool,
    /// Why not, when it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_note: Option<String>,
    /// Whether `video.undo` would do anything.
    pub can_undo: bool,
    /// Whether `video.redo` would do anything.
    pub can_redo: bool,
}

/// Payload of `video.apply`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoApplyRequest {
    /// The session.
    pub session: u64,
    /// The `showoff-timeline` command, as its JSON (`{"op": …}`).
    pub command: Value,
    /// Calls carrying the same number, one after another, share one undo
    /// step, and their replies leave out the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture: Option<u64>,
}

/// Names a video session. Payload of `video.end_gesture`, `video.undo`,
/// `video.redo`, `video.close`, `video.revert` and `video.pause`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoSessionRef {
    /// The session.
    pub session: u64,
}

/// Payload of `video.attach_texture`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoAttachTextureRequest {
    /// The session.
    pub session: u64,
    /// The texture id the front-end's texture registry gave; passed back to
    /// the surface presenter with every frame.
    pub texture: i64,
}

/// Payload of `video.hit_test`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VideoHitTestRequest {
    /// The session.
    pub session: u64,
    /// Where, in source pixels of the primary video.
    pub point: PixelPoint,
    /// Slack around thin shapes, in source pixels.
    pub tolerance: f64,
}

/// Payload of `video.play`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VideoPlayRequest {
    /// The session.
    pub session: u64,
    /// Play rate, -8 to 8 and not 0; absent means 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
}

/// Payload of `video.seek`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoSeekRequest {
    /// The session.
    pub session: u64,
    /// Where, in timeline time; clamped to the timeline.
    pub at_us: i64,
    /// While dragging: a nearby key frame may be shown instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrub: Option<bool>,
}

/// Payload of `video.step`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoStepRequest {
    /// The session.
    pub session: u64,
    /// Frames to move; negative is backward.
    pub frames: i32,
}

/// Payload of `video.waveform`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoWaveformRequest {
    /// The session.
    pub session: u64,
    /// The audio track's id in the document.
    pub track: u64,
    /// How many peaks to return over the track's timeline length.
    pub buckets: u32,
}

/// Reply to `video.waveform`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoWaveformReply {
    /// Peak levels, 0 to 1, one per bucket.
    pub peaks: Vec<f32>,
}

/// Payload of `video.filmstrip`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFilmstripRequest {
    /// The session.
    pub session: u64,
    /// How many frames, spread over the timeline.
    pub count: u32,
    /// Their height in pixels; the width follows the output's aspect.
    pub height_px: u32,
}

/// One picture of a filmstrip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilmstripFrame {
    /// Its timeline time.
    pub t_us: i64,
    /// A PNG in a cache directory.
    pub path: String,
}

/// Reply to `video.filmstrip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoFilmstripReply {
    /// The frames, in time order.
    pub frames: Vec<FilmstripFrame>,
}

/// The file format of a video export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// MPEG-4 video (HEVC or H.264, AAC audio).
    Mp4,
    /// Animated GIF.
    Gif,
    /// Animated WebP (lossless frames).
    Webp,
    /// Audio only, AAC in an MPEG-4 container.
    M4a,
    /// Audio only, PCM WAV.
    Wav,
}

impl ExportFormat {
    /// The file extension, without a dot.
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Mp4 => "mp4",
            ExportFormat::Gif => "gif",
            ExportFormat::Webp => "webp",
            ExportFormat::M4a => "m4a",
            ExportFormat::Wav => "wav",
        }
    }

    /// Whether the format has pictures.
    pub fn is_video(self) -> bool {
        matches!(
            self,
            ExportFormat::Mp4 | ExportFormat::Gif | ExportFormat::Webp
        )
    }
}

/// An export preset: built in, or saved by the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportPreset {
    /// Stable id, for example `mp4-source`. Empty (or absent) in
    /// `export.preset_save` means a new preset.
    #[serde(default)]
    pub id: String,
    /// The name shown.
    pub name: String,
    /// Built in (cannot be changed or deleted).
    #[serde(default)]
    pub builtin: bool,
    /// The file format.
    pub format: ExportFormat,
    /// Video codec, for MP4; absent means HEVC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<RecordCodec>,
    /// Maximum width; the output keeps the camera's aspect and never scales
    /// up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width_px: Option<u32>,
    /// Maximum height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height_px: Option<u32>,
    /// Frame rate; absent means the source's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    /// Quality, 0 to 100; absent means the encoder's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<u32>,
    /// Whether the output has sound (ignored for GIF and WebP).
    pub audio: bool,
}

impl ExportPreset {
    /// The id of the default preset.
    pub const DEFAULT_ID: &'static str = "mp4-source";

    /// The built-in presets (decision 11), the default first.
    pub fn builtins() -> Vec<ExportPreset> {
        let preset = |id: &str,
                      name: &str,
                      format: ExportFormat,
                      codec: Option<RecordCodec>,
                      height: Option<u32>,
                      fps: Option<f64>,
                      audio: bool| ExportPreset {
            id: id.to_owned(),
            name: name.to_owned(),
            builtin: true,
            format,
            codec,
            max_width_px: height.map(|h| h * 16 / 9),
            max_height_px: height,
            fps,
            quality: None,
            audio,
        };
        vec![
            preset(
                "mp4-source",
                "MP4 – source",
                ExportFormat::Mp4,
                Some(RecordCodec::Hevc),
                None,
                None,
                true,
            ),
            preset(
                "mp4-1080p",
                "MP4 – 1080p",
                ExportFormat::Mp4,
                Some(RecordCodec::H264),
                Some(1080),
                None,
                true,
            ),
            preset(
                "mp4-720p",
                "MP4 – 720p",
                ExportFormat::Mp4,
                Some(RecordCodec::H264),
                Some(720),
                None,
                true,
            ),
            preset(
                "gif-720p",
                "GIF – 720p 15 fps",
                ExportFormat::Gif,
                None,
                Some(720),
                Some(15.0),
                false,
            ),
            preset(
                "gif-480p",
                "GIF – 480p 10 fps",
                ExportFormat::Gif,
                None,
                Some(480),
                Some(10.0),
                false,
            ),
            preset(
                "webp-720p",
                "WebP – 720p 15 fps",
                ExportFormat::Webp,
                None,
                Some(720),
                Some(15.0),
                false,
            ),
            preset(
                "audio-m4a",
                "Audio – M4A",
                ExportFormat::M4a,
                None,
                None,
                None,
                true,
            ),
        ]
    }

    /// Check the ranges serde cannot express.
    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("preset name is empty".to_owned());
        }
        if self.max_width_px == Some(0) || self.max_height_px == Some(0) {
            return Err("preset sizes must be above 0".to_owned());
        }
        if let Some(fps) = self.fps
            && !(fps.is_finite() && fps > 0.0 && fps <= 240.0)
        {
            return Err("preset fps must be above 0 and at most 240".to_owned());
        }
        if self.quality.is_some_and(|q| q > 100) {
            return Err("preset quality must be 0 to 100".to_owned());
        }
        if self.codec.is_some() && self.format != ExportFormat::Mp4 {
            return Err("only an MP4 preset has a codec".to_owned());
        }
        Ok(())
    }
}

/// Reply to `export.presets`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportPresetsReply {
    /// Built-in presets first, then the user's, oldest first.
    pub presets: Vec<ExportPreset>,
}

/// Names a preset. Payload of `export.preset_delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetId {
    /// The preset's id.
    pub id: String,
}

/// Where a finished export job goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobDestination {
    /// A file only (the default).
    #[default]
    File,
    /// The file, put on the clipboard.
    Clipboard,
    /// Both.
    Both,
}

/// Payload of `export.enqueue`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportEnqueueRequest {
    /// The capture to export.
    pub id: String,
    /// A preset by id; absent (and no `preset`) means the
    /// `export_preset` setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<String>,
    /// A preset given in full, not saved; wins over `preset_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<ExportPreset>,
    /// Where it goes; absent means `file`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<JobDestination>,
    /// The file to write; absent means a new name in the export folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Where an export job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Waiting for the job before it.
    Queued,
    /// Rendering.
    Running,
    /// Finished; `path` is the file.
    Done,
    /// Failed; `error` says why.
    Failed,
    /// Cancelled before it finished.
    Cancelled,
}

impl JobState {
    /// Whether the job has ended.
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            JobState::Done | JobState::Failed | JobState::Cancelled
        )
    }
}

/// One export in the render queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportJob {
    /// The job, unique for this launch.
    pub id: u64,
    /// The capture.
    pub item_id: String,
    /// The preset's id (empty for a preset given in full with none).
    pub preset_id: String,
    /// What to show: the capture's title and the preset's name.
    pub label: String,
    /// The file: where it will be written, then where it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Where it goes when done.
    pub destination: JobDestination,
    /// Where it is.
    pub state: JobState,
    /// 0 to 1.
    pub progress: f64,
    /// Seconds left, while running and once it can be told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_s: Option<f64>,
    /// Why it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When it was queued, milliseconds since the Unix epoch.
    pub created_unix_ms: u64,
    /// When it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_unix_ms: Option<u64>,
}

/// Reply to `export.jobs`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportJobsReply {
    /// This launch's jobs, oldest first.
    pub jobs: Vec<ExportJob>,
}

/// Names a job. Payload of `export.cancel`, `export.retry` and
/// `export.remove`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRef {
    /// The job.
    pub job: u64,
}
