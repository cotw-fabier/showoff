//! M5's shapes: the live show (op 125, 126 and 160 to 174,
//! `docs/notes/WAVE_20261201054417.md`).
//!
//! The plan (`ShowPlan`) and its commands (`PlanCommand`) belong to
//! `showoff-timeline`; they cross this crate as JSON, like the video
//! document. Show time is microseconds from the end of the countdown; host
//! times are mach absolute time in nanoseconds (`host_ns`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{CaptureItem, Command, PixelPoint};

/// Payload of `show.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowCreateRequest {
    /// Library items (stills, videos) that become slide and clip scenes, in
    /// order. May be empty.
    pub ids: Vec<String>,
    /// The show's title; absent means a generated one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Payload of `show.edit`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowEditRequest {
    /// The show's library id.
    pub id: String,
    /// The `showoff-timeline` `PlanCommand`, as its JSON (`{"op": …}`).
    pub command: Value,
}

/// Whether one scene of a plan can be shown now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneAvailability {
    /// The scene id.
    pub scene: String,
    /// Whether it can be shown (window open, display connected, file
    /// present).
    pub available: bool,
    /// Why not, when it cannot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Reply to `show.get` and `show.edit`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowInfo {
    /// The show's library id.
    pub id: String,
    /// The `showoff-timeline` `ShowPlan`, as its JSON.
    pub plan: Value,
    /// Every scene's availability, resolved at the call, in plan order.
    pub scenes: Vec<SceneAvailability>,
    /// Whether the show has been recorded (it has a timeline).
    pub recorded: bool,
    /// The recorded timeline's length, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_us: Option<i64>,
}

/// Payload of `show.start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowStartRequest {
    /// The show's library id.
    pub id: String,
    /// The stage window's texture (from the front-end's texture registry).
    pub texture: i64,
    /// Countdown before the show starts; absent means the
    /// `show_countdown_s` setting, 0 starts at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_s: Option<u32>,
    /// The scene to start on; absent means the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scene: Option<String>,
}

/// Names a running show: `{show}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowSessionRef {
    /// The show session, from [`ShowState::show`].
    pub show: u64,
}

/// Payload of `show.switch`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowSwitchRequest {
    /// The show session.
    pub show: u64,
    /// The scene id to switch to.
    pub scene: String,
    /// Host time of the key event that asked for it; absent means now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_ns: Option<u64>,
}

/// Payload of `show.next` and `show.prev`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowStepRequest {
    /// The show session.
    pub show: u64,
    /// Host time of the key event that asked for it; absent means now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_ns: Option<u64>,
}

/// Payload of `show.annot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowAnnotRequest {
    /// The show session.
    pub show: u64,
    /// The drawing command, in the current scene's media pixels.
    pub command: Command,
    /// Calls carrying the same number, one after another, are one stroke.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture: Option<u64>,
}

/// Reply to `show.annot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowAnnotReply {
    /// The show now.
    pub state: ShowState,
    /// The live annotations the command added or changed.
    pub touched: Vec<u64>,
}

/// Payload of `show.marker`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShowMarkerRequest {
    /// The show session.
    pub show: u64,
    /// The marker's label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Payload of `show.hit_test`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ShowHitTestRequest {
    /// The show session.
    pub show: u64,
    /// Where, in the current scene's media pixels.
    pub point: PixelPoint,
    /// Slack around thin shapes, in the media's pixels.
    pub tolerance: f64,
}

/// Where a show is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShowPhase {
    /// Counting down; nothing is recorded yet.
    Countdown,
    /// Recording.
    Live,
    /// Paused: every source and the clock stopped.
    Paused,
    /// Finishing the files and building the timeline.
    Stopping,
}

/// What a scene shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneKind {
    /// An image, on the stage.
    Slide,
    /// A video, playing on the stage.
    Clip,
    /// A live display.
    Display,
    /// A live window.
    Window,
    /// A live region of a display.
    Region,
}

impl SceneKind {
    /// Whether the scene is a live source (the stage hides for it).
    pub fn is_live(self) -> bool {
        matches!(
            self,
            SceneKind::Display | SceneKind::Window | SceneKind::Region
        )
    }
}

/// Whether the stage window should be on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageVisibility {
    /// A slide or clip scene: the stage is in front, focused.
    Shown,
    /// A live scene: the stage is ordered out.
    Hidden,
}

/// One live source being recorded.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowSourceStatus {
    /// The angle id the source becomes in the edit.
    pub angle: String,
    /// The source's label (its first scene's).
    pub label: String,
    /// Frames a second over the last second.
    pub fps: f32,
    /// Frames dropped so far.
    pub dropped: u64,
    /// False once the source has ended (window closed, display gone).
    pub ok: bool,
}

/// A show in progress.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowState {
    /// The show session.
    pub show: u64,
    /// The show's library id.
    pub id: String,
    /// Where it is.
    pub state: ShowPhase,
    /// The current scene's id.
    pub scene: String,
    /// The current scene's index in the plan, from 0.
    pub scene_index: u32,
    /// How many scenes the plan has.
    pub scenes: u32,
    /// What the current scene shows.
    pub scene_kind: SceneKind,
    /// Whether the stage window should be on screen.
    pub stage: StageVisibility,
    /// The app to bring to the front, for a window scene.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activate_pid: Option<i32>,
    /// The show's clock (pauses excluded).
    pub elapsed_ms: u64,
    /// How long the current scene has been on (pauses excluded).
    pub scene_elapsed_ms: u64,
    /// Time left in the countdown, while counting down.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub countdown_ms: Option<u64>,
    /// Every live source being recorded.
    pub sources: Vec<ShowSourceStatus>,
    /// How many annotations are live on the current scene.
    pub annotations: u32,
    /// The mic's level, while live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level_dbfs: Option<f32>,
    /// The current scene's notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    /// The next scene's label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_scene: Option<String>,
    /// Global shortcuts that could not be registered (taken by another
    /// app), as accelerators.
    pub hotkeys_failed: Vec<String>,
}

/// Reply to `show.stop`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowResult {
    /// The show's library item, now recorded.
    pub item: CaptureItem,
    /// The show's length (pauses excluded).
    pub duration_us: i64,
    /// How many live sources were recorded.
    pub sources: u32,
}

/// Payload of `video.angles_attach`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnglesAttachRequest {
    /// The video session (a show).
    pub session: u64,
    /// The texture the angle grid is drawn into.
    pub texture: i64,
    /// The grid's width in pixels; absent means 960.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
}

/// A rectangle in a texture, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextureRect {
    /// Left edge.
    pub x: u32,
    /// Top edge.
    pub y: u32,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
}

/// One angle's tile in the angle grid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AngleTile {
    /// The angle id.
    pub angle: String,
    /// Its label.
    pub label: String,
    /// Where it is drawn in the texture.
    pub rect: TextureRect,
}

/// Reply to `video.angles_attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnglesInfo {
    /// Every angle, in the document's order.
    pub angles: Vec<AngleTile>,
    /// The texture's width in pixels.
    pub width: u32,
    /// The texture's height in pixels.
    pub height: u32,
}
