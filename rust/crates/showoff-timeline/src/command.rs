//! Commands: the only way a video document changes, and why one is refused.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use showoff_annot::{Color, Command as AnnotCommand, CommandError, Ease, Key, ObjectId, Rect};

use crate::angles::AngleRef;
use crate::model::{CameraKey, ClipId, Media, TrackId, ZoomOptions};
use crate::narration::NarrationTake;
use crate::take::ShowTake;

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

/// Reads a field that may be absent (`None`), `null` (`Some(None)`) or a
/// value (`Some(Some(v))`). Use with `#[serde(default)]`.
fn tri_state<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// Which edge of a clip a trim moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Edge {
    /// The start.
    In,
    /// The end.
    Out,
}

/// Whose keys a `keys` command replaces. JSON: `"camera"` or `{"annot": 3}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeysTarget {
    /// The camera's keys (every one, auto ones included).
    Camera,
    /// One prop of an annotation.
    Annot(ObjectId),
}

/// The key list of a `keys` command: numbers for an annotation prop,
/// rectangles for the camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum KeyList {
    /// Annotation keys `{t_us, value, ease}`.
    Values(Vec<Key>),
    /// Camera keys `{t_us, rect, ease, auto}`.
    Camera(Vec<CameraKey>),
}

/// One edit of a [`VideoDocument`](crate::VideoDocument). Tagged on `op`
/// in JSON, snake case. Timeline times are `…_us` of the output; annotation
/// timing, keys and markers are primary-recording source time. See the
/// package notes for the full semantics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum VideoCommand {
    /// Move one edge of a clip (and its linked partners) to `to_us`.
    Trim {
        /// The clip.
        clip: ClipId,
        /// Which edge.
        edge: Edge,
        /// Where the edge goes, timeline time. Clamped to what fits.
        to_us: i64,
        /// Later clips on the track follow the change in length.
        #[serde(default)]
        ripple: bool,
        /// Act on linked clips too.
        #[serde(default = "yes")]
        linked: bool,
    },
    /// Cut clips in two at `at_us`.
    Split {
        /// Timeline time.
        at_us: i64,
        /// The clips to cut; absent: every clip under `at_us`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clips: Option<Vec<ClipId>>,
        /// Cut linked clips too.
        #[serde(default = "yes")]
        linked: bool,
    },
    /// Remove clips.
    Delete {
        /// The clips.
        clips: Vec<ClipId>,
        /// Close the gaps.
        #[serde(default)]
        ripple: bool,
        /// Remove linked clips too.
        #[serde(default = "yes")]
        linked: bool,
    },
    /// Place a clip (and its linked partners) so it starts at `start_us`.
    /// Refused if anything would overlap.
    Move {
        /// The clip.
        clip: ClipId,
        /// Its new start, timeline time.
        start_us: i64,
        /// Move linked clips too.
        #[serde(default = "yes")]
        linked: bool,
    },
    /// Change the playback speed of clips.
    Speed {
        /// The clips.
        clips: Vec<ClipId>,
        /// 0.25 to 4.
        speed: f64,
        /// Later clips follow the change in length.
        #[serde(default = "yes")]
        ripple: bool,
        /// Change linked clips too.
        #[serde(default = "yes")]
        linked: bool,
    },
    /// Mute or set the gain of a track.
    Track {
        /// The track.
        track: TrackId,
        /// Silence it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        muted: Option<bool>,
        /// Gain, dB.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gain_db: Option<f32>,
    },
    /// Set the gain of clips.
    ClipGain {
        /// The clips.
        clips: Vec<ClipId>,
        /// Gain, dB.
        gain_db: f32,
    },
    /// An annotation command, as for stills. `set_crop` is refused.
    Annot {
        /// The command.
        command: AnnotCommand,
        /// For an `add`: the media the new object sits on (absent: the
        /// primary; required in a storyboard).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media: Option<String>,
        /// For an `add`: the new object's in point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        in_us: Option<i64>,
        /// For an `add`: the new object's out point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        out_us: Option<i64>,
        /// For an `add`: the new object's keys.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keys: Option<BTreeMap<String, Vec<Key>>>,
    },
    /// Set or clear an annotation's in and out points. Absent: unchanged;
    /// `null`: cleared.
    AnnotTime {
        /// The annotation.
        id: ObjectId,
        /// In point, source time.
        #[serde(
            default,
            deserialize_with = "tri_state",
            skip_serializing_if = "Option::is_none"
        )]
        in_us: Option<Option<i64>>,
        /// Out point, source time.
        #[serde(
            default,
            deserialize_with = "tri_state",
            skip_serializing_if = "Option::is_none"
        )]
        out_us: Option<Option<i64>>,
    },
    /// Replace the key list of an annotation prop, or every camera key.
    Keys {
        /// Whose keys.
        target: KeysTarget,
        /// For an annotation: `x`, `y`, `scale`, `rotation` or `opacity`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prop: Option<String>,
        /// The new keys.
        keys: KeyList,
    },
    /// Set the static crop.
    CameraBase {
        /// Source pixels.
        rect: Rect,
    },
    /// Add, change, move or remove the camera key at `t_us`.
    CameraKey {
        /// Source time of the key.
        t_us: i64,
        /// Its view; absent on add: the current view.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Rect>,
        /// Its ease.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ease: Option<Ease>,
        /// Remove the key.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove: bool,
        /// Move the key to this time.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        move_to_us: Option<i64>,
    },
    /// Regenerate the auto camera keys from the clicks.
    AutoZoom {
        /// Remove the old auto keys first.
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        replace: bool,
        /// Generator options.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        options: Option<ZoomOptions>,
    },
    /// Remove every auto camera key.
    ClearAutoZoom,
    /// Change cursor settings.
    Cursor {
        /// Draw the cursor.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        show: Option<bool>,
        /// Size factor, clamped to 0.5..3.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<f32>,
        /// Smoothing, clamped to 0..1.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        smoothing: Option<f32>,
        /// Idle hiding; `null` turns it off.
        #[serde(
            default,
            deserialize_with = "tri_state",
            skip_serializing_if = "Option::is_none"
        )]
        hide_idle_ms: Option<Option<u32>>,
        /// Click rings.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        click_rings: Option<bool>,
        /// Click sound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        click_sound: Option<bool>,
        /// Keystrokes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keystrokes: Option<bool>,
    },
    /// Set the output size.
    SetOutput {
        /// Width.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width_px: Option<u32>,
        /// Height.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height_px: Option<u32>,
    },
    /// Add, relabel or remove the marker at `t_us`.
    Marker {
        /// Source time.
        t_us: i64,
        /// Its text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// Remove it.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove: bool,
    },
    /// Move a clip to position `index` among its video track's clips; the
    /// clips in between close up, linked partners follow.
    Reorder {
        /// The clip (a slide).
        clip: ClipId,
        /// Its new position, clamped.
        index: u32,
    },
    /// Add media as slides on the first video track.
    AddMedia {
        /// The media, in order. A taken id becomes a new instance.
        media: Vec<Media>,
        /// Insert before the slide at this index; absent: at the end.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_index: Option<u32>,
        /// Length of an image slide; absent: 5 s.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image_us: Option<i64>,
    },
    /// Remove a slide and its linked clips; later slides close up.
    RemoveSlide {
        /// The clip.
        clip: ClipId,
    },
    /// Set an image (or hold) clip's length; later slides follow.
    SlideDuration {
        /// The clip.
        clip: ClipId,
        /// Its new timeline length, at least 1 000.
        duration_us: i64,
    },
    /// Set or clear a clip's speaker notes.
    Notes {
        /// The clip.
        clip: ClipId,
        /// The notes; absent or empty clears them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    /// Fit the clip's picture inside the frame, or crop it to fill.
    Fill {
        /// The clip.
        clip: ClipId,
        /// Fill instead of fit.
        fill: bool,
    },
    /// Set the colour behind fitted pictures.
    Background {
        /// The colour.
        color: Color,
    },
    /// Place a voice take on a voice track; overwrite, never ripple.
    PlaceVoice {
        /// The take's media (audio).
        media: Media,
        /// Timeline time of its first sample.
        at_us: i64,
        /// Cut away whatever lies under it on the track (else refuse an
        /// overlap).
        #[serde(default = "yes", skip_serializing_if = "is_true")]
        overwrite: bool,
        /// The audio track; absent: the first voice track, made if missing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        track: Option<TrackId>,
    },
    /// Replace the timeline with a narration pass (storyboards).
    Narration {
        /// The pass.
        take: NarrationTake,
    },
    /// Switch a program clip to another angle or scene, keeping its span
    /// (shows).
    SwitchAngle {
        /// The program clip.
        clip: ClipId,
        /// What it shows from now on.
        to: AngleRef,
    },
    /// Split the program clip under `at_us` there and switch the right part
    /// (shows).
    Cut {
        /// Timeline time.
        at_us: i64,
        /// What the right part shows.
        to: AngleRef,
    },
    /// Move the cut after a program clip to `edge_us`; both neighbours
    /// adjust, nothing ripples (shows).
    Roll {
        /// The clip before the cut.
        clip: ClipId,
        /// Where the cut goes, timeline time. Clamped to what fits.
        edge_us: i64,
    },
    /// Replace the timeline with a recorded take (shows).
    ShowTake {
        /// The take.
        take: Box<ShowTake>,
    },
    /// Add objects drawn live over the screen (M6), as one step: each is
    /// added like an `annot` `add` with its own `media`, `in_us`, `out_us`
    /// and keys, keeps its `live` mark and gets a new id (the given one is
    /// ignored). `showoff_timeline::place_live` makes them.
    LiveTake {
        /// The objects, in media pixels and source time.
        objects: Vec<showoff_annot::Object>,
    },
    /// Several commands as one step: all apply or none.
    Batch {
        /// In order.
        commands: Vec<VideoCommand>,
    },
}

/// What a command changed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Applied {
    /// Clip and annotation ids added or changed, each once, in the order
    /// first touched.
    pub touched: Vec<u64>,
}

impl Applied {
    pub(crate) fn touch(&mut self, id: u64) {
        if !self.touched.contains(&id) {
            self.touched.push(id);
        }
    }
}

/// Why a command was refused. The document is unchanged. JSON:
/// `{"code":"unknown_clip","id":7}`.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum TimelineError {
    /// No clip has this id.
    #[error("no clip with id {id}")]
    UnknownClip {
        /// The id asked for.
        id: ClipId,
    },
    /// No track has this id.
    #[error("no track with id {id}")]
    UnknownTrack {
        /// The id asked for.
        id: TrackId,
    },
    /// No annotation has this id.
    #[error("no annotation with id {}", .id.0)]
    UnknownAnnotation {
        /// The id asked for.
        id: ObjectId,
    },
    /// The annotation command was refused.
    #[error("annotation: {error}")]
    Annot {
        /// Why.
        error: CommandError,
    },
    /// A clip would overlap another, or start before 0.
    #[error("clip {clip} would overlap another clip")]
    Overlap {
        /// The clip that would.
        clip: ClipId,
    },
    /// A value is out of range or malformed.
    #[error("invalid: {reason}")]
    Invalid {
        /// What is wrong.
        reason: String,
    },
    /// No camera key at this time.
    #[error("no camera key at {t_us} us")]
    NoKey {
        /// The time asked for.
        t_us: i64,
    },
    /// The command needs something the caller did not supply.
    #[error("unavailable: {what}")]
    Unavailable {
        /// What is missing.
        what: String,
    },
}

impl TimelineError {
    pub(crate) fn invalid(reason: impl Into<String>) -> Self {
        TimelineError::Invalid {
            reason: reason.into(),
        }
    }
}

impl From<CommandError> for TimelineError {
    fn from(error: CommandError) -> Self {
        match error {
            CommandError::UnknownObject { id } => TimelineError::UnknownAnnotation { id },
            error => TimelineError::Annot { error },
        }
    }
}
