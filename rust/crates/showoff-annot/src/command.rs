//! Commands: the only way a document changes.

use serde::{Deserialize, Serialize};

use crate::geom::Rect;
use crate::object::{ObjectId, Shape};

/// One edit. Tagged on `kind` in JSON:
///
/// ```json
/// {"kind":"add","shape":{"kind":"arrow","from":{"x":0,"y":0},"to":{"x":9,"y":9}}}
/// {"kind":"update","id":3,"shape":{...}}
/// {"kind":"move","id":3,"dx":4,"dy":-2}
/// {"kind":"remove","id":3}
/// {"kind":"reorder","id":3,"index":0}
/// {"kind":"set_crop","crop":{"x":0,"y":0,"w":100,"h":50}}
/// {"kind":"clear"}
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Command {
    /// Add an object. It goes to the front unless `index` places it.
    Add {
        /// Kind, geometry and style of the new object.
        shape: Shape,
        /// Position in paint order; absent means the front.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    /// Replace an object's shape; its id and position stay.
    Update {
        /// The object.
        id: ObjectId,
        /// Its new kind, geometry and style.
        shape: Shape,
    },
    /// Move an object.
    Move {
        /// The object.
        id: ObjectId,
        /// Pixels to the right.
        dx: f64,
        /// Pixels down.
        dy: f64,
    },
    /// Delete an object. Step badges behind it keep their numbers, those in
    /// front count down by one.
    Remove {
        /// The object.
        id: ObjectId,
    },
    /// Move an object to `index` in paint order (0 is the back).
    Reorder {
        /// The object.
        id: ObjectId,
        /// Its new position.
        index: usize,
    },
    /// Set or clear the crop. The rectangle is rounded to whole pixels and
    /// clipped to the image.
    SetCrop {
        /// The exported area, or `null` for the whole image.
        crop: Option<Rect>,
    },
    /// Delete every object. The crop stays.
    Clear,
}

/// Why a command was refused. The document is unchanged. JSON:
/// `{"code":"unknown_object","id":7}`.
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum CommandError {
    /// No object has this id.
    #[error("no object with id {}", .id.0)]
    UnknownObject {
        /// The id asked for.
        id: ObjectId,
    },
    /// The index is past the end of the object list.
    #[error("index {index} is out of range for {len} objects")]
    IndexOutOfRange {
        /// The index asked for.
        index: usize,
        /// How many objects there are.
        len: usize,
    },
    /// The shape holds a number that cannot be stored.
    #[error("invalid shape: {reason}")]
    InvalidShape {
        /// What is wrong with it.
        reason: String,
    },
    /// The crop does not overlap the image.
    #[error("the crop does not overlap the image")]
    InvalidCrop,
}
