//! The edit session's shapes (ops 70 to 78, `docs/notes/WAVE_20261130164613.md`).
//!
//! [`Document`] and [`Command`] are `showoff-annot`'s own types, so their
//! JSON crosses unchanged: this crate adds nothing to them and takes nothing
//! away. Coordinates are base-image pixels. Object ids are integers; as the
//! keys of [`EditState::bounds`] and [`EditState::step_numbers`] they are
//! written as JSON object keys, that is as decimal strings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub use showoff_annot::{Command, Document, Point as PixelPoint, Rect as PixelRect};

/// The state of an edit session, as every edit op replies it.
///
/// "Full" replies carry `document`, `bounds` and `step_numbers`; replies to
/// `edit.apply` calls made with a `gesture` leave those three out, because a
/// drag sends such calls at up to 120 Hz.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditState {
    /// The session.
    pub session: u64,
    /// The capture being edited.
    pub id: String,
    /// Counts the changes made to the document in this session, from 0.
    pub revision: u64,
    /// The document. Absent in replies to gesture calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document: Option<Document>,
    /// Every object's bounds in base-image pixels, by object id. Present
    /// exactly when `document` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bounds: Option<BTreeMap<u64, PixelRect>>,
    /// The number each step badge shows, by object id. Present exactly when
    /// `document` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_numbers: Option<BTreeMap<u64, u32>>,
    /// Width of the exported image: the crop's, or the base image's.
    pub output_width_px: u32,
    /// Height of the exported image.
    pub output_height_px: u32,
    /// Whether `edit.undo` would do anything.
    pub can_undo: bool,
    /// Whether `edit.redo` would do anything.
    pub can_redo: bool,
    /// In replies to `edit.apply` only: the object the command added or
    /// changed (absent for `set_crop` and `clear`). This is how a front-end
    /// learns the id of an object it has just added.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touched: Option<u64>,
    /// In replies to `edit.apply` only: the bounds of `touched` after the
    /// command, when it still exists. Lets a drag keep its selection frame
    /// in step without the whole document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub touched_bounds: Option<PixelRect>,
}

/// Payload of `edit.apply`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditApplyRequest {
    /// The session.
    pub session: u64,
    /// The edit.
    pub command: Command,
    /// Calls carrying the same number, one after another, share one undo
    /// step, and their replies leave out the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gesture: Option<u64>,
}

/// Names a session. Payload of `edit.end_gesture`, `edit.undo`, `edit.redo`,
/// `edit.close` and `edit.revert`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditSessionRef {
    /// The session.
    pub session: u64,
}

/// Payload of `edit.attach_texture`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditAttachTextureRequest {
    /// The session.
    pub session: u64,
    /// The texture id the front-end's texture registry gave
    /// (`showoff/texture` `create`). It is passed back to the surface
    /// presenter with every frame.
    pub texture: i64,
}

/// Payload of `edit.hit_test`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EditHitTestRequest {
    /// The session.
    pub session: u64,
    /// Where, in base-image pixels.
    pub point: PixelPoint,
    /// Slack around thin shapes, in base-image pixels.
    pub tolerance: f64,
}

/// Reply to `edit.hit_test`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditHitTestReply {
    /// The objects under the point, topmost first.
    pub ids: Vec<u64>,
}
