//! M6's shapes: live annotation over the screen (ops 180 to 192,
//! `docs/notes/WAVE_20261201065826.md`).
//!
//! Every point is in **global points**: top-left origin, the coordinate
//! space of `CaptureTarget` rects. Host times are mach absolute time in
//! nanoseconds (`host_ns`), the clock of recordings and shows.
//!
//! The display-list primitives of [`LiveSceneObject::prims`] belong to
//! `showoff-annot` (`outline`); they cross this crate as JSON, like the
//! video document.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Command, PixelPoint};
use showoff_annot::Color;

/// Whether the overlay takes the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveMode {
    /// The pointer draws with the current tool; the overlay takes clicks.
    #[default]
    Drawing,
    /// Click-through: drawings stay on screen, the apps get the pointer.
    Pointing,
}

/// The pointer tool, which runs in either mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LivePointer {
    /// None.
    #[default]
    None,
    /// A glowing dot with a short fading trail.
    Laser,
    /// Everything dimmed except a circle around the pointer.
    Spotlight,
    /// A live magnified circle of the screen under the pointer.
    Lens,
}

/// Live annotation now. Reply of most `live.*` ops and the `live.state`
/// event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveState {
    /// Drawing or click-through.
    pub state: LiveMode,
    /// The drawing tool: `select`, `arrow`, `line`, `rectangle`, `ellipse`,
    /// `pen`, `text`, `callout`, `step`, `highlight`, `spotlight`.
    pub tool: String,
    /// The current colour.
    pub color: Color,
    /// The current stroke width, in points.
    pub width: f64,
    /// Whether new strokes fade by themselves.
    pub fade: bool,
    /// The pointer tool.
    pub pointer: LivePointer,
    /// How many objects are on screen.
    pub objects: u32,
    /// Whether `live.undo` would do anything.
    pub can_undo: bool,
    /// Whether `live.redo` would do anything.
    pub can_redo: bool,
    /// Whether a recording or show is keeping the strokes.
    pub recording: bool,
    /// Global shortcuts that could not be registered, as accelerators.
    pub hotkeys_failed: Vec<String>,
    /// The text or callout object being typed into, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editing_text: Option<u64>,
}

/// What a live object belongs to: it follows a window, or stays on a
/// display. JSON: `{"window":812}` or `{"display":1}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveOwner {
    /// A window (CG window id).
    Window(u32),
    /// A display (CG display id).
    Display(u32),
}

/// A fading object's times (wave decision 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveFade {
    /// When it appeared, ms on the core's monotonic clock (compare with
    /// other `start_ms` values only; Swift animates from its own receipt).
    pub start_ms: u64,
    /// Fully opaque for this long.
    pub hold_ms: u32,
    /// Then fades out over this long and is removed.
    pub out_ms: u32,
}

/// One object of the live scene, as display-list primitives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveSceneObject {
    /// The object's id.
    pub id: u64,
    /// What it belongs to; absent while that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<LiveOwner>,
    /// `showoff-annot` outline primitives, in global points, as their JSON
    /// (`{"kind":"polygon"|"ellipse"|"text"|"matte"|"dot", …}`).
    pub prims: Vec<Value>,
    /// Set when the object fades by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<LiveFade>,
}

/// Everything on screen. Reply of `live.scene` and the `live.scene` event.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LiveScene {
    /// Every object, back to front.
    pub objects: Vec<LiveSceneObject>,
    /// The selected objects.
    pub selection: Vec<u64>,
}

/// A rectangle in global points, `{x, y, width, height}`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LiveRect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

/// Where a window's objects are drawn now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveWindowGeometry {
    /// The window.
    pub window: u32,
    /// Offset from where its objects were drawn, in points.
    pub dx: f64,
    /// Offset down.
    pub dy: f64,
    /// False while the window is minimised or on another Space.
    pub visible: bool,
    /// The window's visible parts (not covered by windows in front), in
    /// global points; the objects are masked to them.
    pub clip: Vec<LiveRect>,
}

/// The `live.geometry` event.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LiveGeometry {
    /// Every window that owns objects.
    pub windows: Vec<LiveWindowGeometry>,
}

/// Payload of `live.start`. Every key is optional.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LiveStartRequest {
    /// The mode to start in (or switch to); absent means drawing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<LiveMode>,
    /// A pointer tool to turn on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<LivePointer>,
}

/// Payload of `live.mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveModeRequest {
    /// The mode.
    pub mode: LiveMode,
}

/// Payload of `live.tool`. The keys given change.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LiveToolRequest {
    /// The drawing tool (see [`LiveState::tool`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The colour; also applied to the selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
    /// The stroke width in points, 1 to 64; also applied to the selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    /// Whether new strokes fade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<bool>,
    /// The pointer tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<LivePointer>,
}

/// A step of a drawing gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GesturePhase {
    /// The pointer went down.
    Begin,
    /// It moved while down.
    Move,
    /// It went up.
    End,
    /// The gesture is abandoned: whatever it drew goes.
    Cancel,
}

/// Payload of `live.gesture`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LiveGestureRequest {
    /// Which step.
    pub phase: GesturePhase,
    /// The pointer, in global points.
    pub point: PixelPoint,
    /// Host time of the pointer event.
    pub host_ns: u64,
    /// Shift held: constrain (square, circle, 45° lines).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shift: bool,
    /// Option held: draw from the centre.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub alt: bool,
}

/// Reply to `live.gesture`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveGestureReply {
    /// Live annotation now.
    pub state: LiveState,
    /// Whether the scene changed (a `live.scene` event follows).
    pub scene_changed: bool,
}

/// `kind` of [`LiveSetText`]: always `"set_text"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetTextKind {
    /// `"set_text"`.
    #[default]
    SetText,
}

/// Replace the text of a text or callout object, keeping the rest of its
/// shape: `{"kind":"set_text","id":7,"text":"Hello"}`. One undo step; an
/// empty (or blank) text removes the object. Ends typing into it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveSetText {
    /// Always `set_text`.
    pub kind: SetTextKind,
    /// The text or callout object.
    pub id: u64,
    /// Its new text.
    pub text: String,
}

/// `kind` of [`LiveEditText`]: always `"edit_text"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EditTextKind {
    /// `"edit_text"`.
    #[default]
    EditText,
}

/// Open an existing text or callout for typing again (`Return` on the
/// selection): `{"kind":"edit_text","id":7}`. Changes nothing by itself;
/// the typing ends with `set_text` as for a new one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveEditText {
    /// Always `edit_text`.
    pub kind: EditTextKind,
    /// The text or callout object.
    pub id: u64,
}

/// A `live.annot` command: `set_text`, `edit_text`, or any `showoff-annot`
/// command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LiveCommand {
    /// See [`LiveSetText`].
    SetText(LiveSetText),
    /// See [`LiveEditText`].
    EditText(LiveEditText),
    /// A `showoff-annot` command in global points (a window's objects in
    /// its anchored space).
    Annot(Command),
}

impl From<Command> for LiveCommand {
    fn from(command: Command) -> Self {
        LiveCommand::Annot(command)
    }
}

/// Payload of `live.annot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveAnnotRequest {
    /// `set_text`, or a `showoff-annot` command in global points (select is
    /// done by the front-end with `live.hit_test`; move, remove, update,
    /// reorder, clear).
    pub command: LiveCommand,
    /// Calls carrying the same number, one after another, are one undo step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture: Option<u64>,
}

/// Reply to `live.annot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveAnnotReply {
    /// Live annotation now.
    pub state: LiveState,
    /// The objects the command added or changed.
    pub touched: Vec<u64>,
}

/// Payload of `live.hit_test`. The reply is [`crate::EditHitTestReply`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LiveHitTestRequest {
    /// Where, in global points.
    pub point: PixelPoint,
    /// Slack around thin shapes, in points.
    pub tolerance: f64,
}

/// Payload of `live.pointer`: a laser or spotlight sample.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LivePointerRequest {
    /// The pointer, in global points.
    pub point: PixelPoint,
    /// Host time of the sample.
    pub host_ns: u64,
}

/// Payload of `live.lens`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveLensRequest {
    /// Turn the lens stream on or off.
    pub on: bool,
    /// The display under the pointer; absent means the main display.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<u32>,
    /// The token frames are presented with (from the front-end's texture
    /// registry, as editor textures); absent lets the core pick one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<i64>,
}

/// Reply to `live.lens`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveLensReply {
    /// The token frames arrive with through the surface presenter.
    pub token: i64,
    /// The frames' width in pixels (0 when off).
    pub width: u32,
    /// Their height in pixels.
    pub height: u32,
}
