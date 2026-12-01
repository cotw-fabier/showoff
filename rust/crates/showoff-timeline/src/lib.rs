//! The video document: timeline, annotations, camera (crop and zoom),
//! cursor settings and markers, with commands, undo and the time maps.
//!
//! Pure Rust: no engine, no `unsafe`, no I/O. Spec sections 2.4, 2.5 and
//! 5.5; the JSON is the contract of wave 20261130221546, and
//! `docs/notes/20261130221546-3.md` holds samples and the full semantics.
//!
//! - [`VideoDocument`]: the document. Build one with
//!   [`VideoDocument::new_for_recording`], change it only with
//!   [`VideoCommand`]s through [`VideoDocument::apply`] or a [`History`].
//! - Times are integer microseconds. Timeline time is the output's;
//!   annotation timing, every keyframe and markers are the primary
//!   recording's source time, so no timeline edit moves them.
//! - Shows (M5): [`ShowPlan`] and [`PlanCommand`] for the plan,
//!   [`VideoDocument::new_show`] / [`VideoCommand::ShowTake`] for a take,
//!   [`VideoCommand::SwitchAngle`], [`VideoCommand::Cut`] and
//!   [`VideoCommand::Roll`] for angle edits; `docs/notes/20261201054417-3.md`.
//! - Live annotation (M6): [`place_live`] maps [`LiveObject`]s (global
//!   points, host time) onto a recording through a [`LiveMap`];
//!   [`ShowAnnotation::source`] puts one on a show's live source;
//!   [`VideoCommand::LiveTake`] adds placed objects in one step.
//! - Lookups: [`VideoDocument::clip_at`], [`VideoDocument::timeline_to_source`],
//!   [`VideoDocument::source_to_timeline`], [`VideoDocument::duration_us`],
//!   [`VideoDocument::visible_annotations`], [`VideoDocument::camera_at`].
//!
//! ```
//! use showoff_timeline::*;
//! let media = Media::recording("recording.mp4", 10_000_000, 1920, 1080, true, true);
//! let doc = VideoDocument::new_for_recording(media, RecordingTracks::default(), CursorSettings::default());
//! let mut h = History::new(doc);
//! let split: VideoCommand = serde_json::from_str(r#"{"op":"split","at_us":4000000}"#).unwrap();
//! h.apply(&split).unwrap();
//! assert_eq!(h.document().tracks[0].clips.len(), 2);
//! assert_eq!(h.document().duration_us(), 10_000_000);
//! assert!(h.undo());
//! assert_eq!(h.document().tracks[0].clips.len(), 1);
//! ```

mod angles;
mod apply;
mod command;
mod document;
mod history;
mod live;
mod lock;
mod model;
mod narration;
pub mod show;
mod slides;
mod take;
mod voice;

pub use angles::AngleRef;
pub use apply::{Effects, NoEffects};
pub use command::{Applied, Edge, KeyList, KeysTarget, TimelineError, VideoCommand};
pub use document::{DOCUMENT_VERSION, DocKind, DocumentError, VideoDocument};
pub use history::{DEFAULT_UNDO_LIMIT, History};
pub use live::{LiveMap, LiveObject, place_live};
pub use model::{
    AudioRole, Camera, CameraKey, Clip, ClipId, CursorSettings, MAX_GAIN_DB, MAX_OUTPUT_PX,
    MAX_SPEED, MIN_CLIP_US, MIN_GAIN_DB, MIN_OUTPUT_PX, MIN_SPEED, Marker, Media, MediaKind,
    Output, RECORDING_MEDIA_ID, RecordingTracks, Stream, StreamKind, Track, TrackId, TrackKind,
    ZoomOptions, timeline_len,
};
pub use narration::{LiveAnnotation, NarrationTake, Shown};
pub use show::{
    Angle, LiveSource, MAX_SCENE_KEY, PlanApplied, PlanCommand, PlanError, PlanOutput,
    SHOW_PLAN_VERSION, Scene, SceneInfo, SceneKind, SceneSource, ShowPlan,
};
pub use showoff_annot::{
    self as annot, ANIMATED_PROPS, Color, Ease, Key, ObjectId, Point, Rect, Transform, evaluate,
};
pub use slides::{DEFAULT_IMAGE_US, MAX_STORYBOARD_OUTPUT, StoryboardDefaults, storyboard_output};
pub use take::{ShowAnnotation, ShowTake, Switch, TakeSource};
