//! M4's shapes: import, storyboards, voiceover and the narration pass (op 56,
//! 140, 141, 145 to 147 and 150 to 159, `docs/notes/WAVE_20261201002821.md`).
//!
//! Times are integer microseconds named `…_us`, or milliseconds named
//! `…_ms` for elapsed clocks. Voice and narration sessions are named by the
//! video session they work on.

use serde::{Deserialize, Serialize};

use crate::{CaptureItem, Command, ErrorCode, PixelPoint};

/// Payload of `library.import`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryImportRequest {
    /// Absolute paths of image and video files.
    pub paths: Vec<String>,
    /// A video session to add the imported items to, at the end (as
    /// `video.add_media`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_in: Option<u64>,
}

/// A file `library.import` could not import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportFailure {
    /// The path as given.
    pub path: String,
    /// Why: `unsupported_format`, `too_large`, `not_found`, `io`, …
    pub code: ErrorCode,
    /// Detail, for logs.
    pub message: String,
}

/// Reply to `library.import`, once every file is copied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportResult {
    /// The new library items, in the order of the paths.
    pub items: Vec<CaptureItem>,
    /// The files that failed, in the order of the paths.
    pub failed: Vec<ImportFailure>,
}

/// Payload of `storyboard.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoryboardCreateRequest {
    /// Library items (stills, videos), in slide order.
    pub ids: Vec<String>,
    /// The storyboard's title; absent means a generated one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Payload of `video.add_media`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VideoAddMediaRequest {
    /// The video session.
    pub session: u64,
    /// Library items (stills, videos) to add, in order.
    pub ids: Vec<String>,
    /// Where among the slides; absent means at the end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_index: Option<u32>,
}

/// Payload of `voice.start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceStartRequest {
    /// The video session.
    pub session: u64,
    /// Where the take starts, in timeline time; absent means the playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_us: Option<i64>,
    /// Where it stops by itself (punch-in); absent means at `voice.stop`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_us: Option<i64>,
    /// Pre-roll; absent means the `voice_preroll_ms` setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preroll_ms: Option<u32>,
}

/// Where a voiceover take is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoicePhase {
    /// The program plays before `at_us`; the mic is not recorded yet.
    Preroll,
    /// Recording.
    Recording,
    /// Finishing the file and placing the take.
    Stopping,
}

/// A voiceover take in progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VoiceState {
    /// The video session.
    pub session: u64,
    /// Where it is.
    pub state: VoicePhase,
    /// Where the take starts, in timeline time.
    pub at_us: i64,
    /// Where it stops by itself, when a range was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out_us: Option<i64>,
    /// The program's playhead.
    pub playhead_us: i64,
    /// How long the mic has recorded.
    pub elapsed_ms: u64,
    /// The mic's level, while recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_dbfs: Option<f32>,
}

/// Payload of `narrate.start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct NarrateStartRequest {
    /// The storyboard's video session.
    pub session: u64,
    /// The presenter's texture (from the front-end's texture registry).
    pub texture: i64,
    /// Countdown before the pass starts; absent means 3, 0 starts at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_s: Option<u32>,
}

/// Where a narration pass is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NarratePhase {
    /// Counting down; nothing is recorded.
    Countdown,
    /// Recording.
    Live,
    /// Paused: the mic and the clock stopped.
    Paused,
    /// Finishing the file and building the timeline.
    Stopping,
}

/// A narration pass in progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NarrateState {
    /// The storyboard's video session.
    pub session: u64,
    /// Where it is.
    pub state: NarratePhase,
    /// The slide shown, from 0.
    pub slide: u32,
    /// How many slides there are.
    pub slides: u32,
    /// The pass's clock (pauses excluded).
    pub elapsed_ms: u64,
    /// How long the current slide has been shown (pauses excluded).
    pub slide_elapsed_ms: u64,
    /// The current slide's speaker notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// The next slide's speaker notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_notes: Option<String>,
    /// How many annotations are live on the current slide.
    pub annotations: u32,
    /// The mic's level, while live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_dbfs: Option<f32>,
    /// Time left in the countdown, while counting down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_ms: Option<u64>,
}

/// Payload of `narrate.annot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NarrateAnnotRequest {
    /// The storyboard's video session.
    pub session: u64,
    /// The drawing command, in the current slide's pixels.
    pub command: Command,
    /// Calls carrying the same number, one after another, are one stroke.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture: Option<u64>,
}

/// Reply to `narrate.annot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NarrateAnnotReply {
    /// The pass now.
    pub state: NarrateState,
    /// The live annotations the command added or changed.
    pub touched: Vec<u64>,
}

/// Payload of `narrate.hit_test`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NarrateHitTestRequest {
    /// The storyboard's video session.
    pub session: u64,
    /// Where, in the current slide's pixels.
    pub point: PixelPoint,
    /// Slack around thin shapes, in the slide's pixels.
    pub tolerance: f64,
}
