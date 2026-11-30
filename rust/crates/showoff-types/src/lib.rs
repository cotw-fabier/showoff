//! Ids, DTOs, errors, and the op and event tables shared by every front-end.
//!
//! The wire format is JSON. Control traffic is small and infrequent, the
//! FilmCraft command façade already speaks JSON, and both Dart and Swift
//! decode it without a code generator. Pixels and audio never travel this way
//! (spec section 4.1).

use serde::{Deserialize, Serialize};

mod dto;
mod edit;

pub use dto::*;
pub use edit::*;

/// Version of the C ABI, the op table and the DTO shapes. Bump on any change
/// an older front-end cannot read.
pub const ABI_VERSION: u32 = 3;

macro_rules! ops {
    ($( $(#[$doc:meta])* $variant:ident = $code:literal, $name:literal; )+) => {
        /// An operation a front-end can ask the core to perform.
        ///
        /// Codes are stable. Never reuse a retired code. 70 to 79 belong to
        /// the edit session; 79 is free.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u32)]
        pub enum Op {
            $( $(#[$doc])* $variant = $code, )+
        }

        impl Op {
            /// Every op, in code order, for listings and tests.
            pub const ALL: &'static [Op] = &[$(Op::$variant),+];

            /// The op's stable name, as used in logs and the CLI.
            pub fn name(self) -> &'static str {
                match self {
                    $( Op::$variant => $name, )+
                }
            }
        }
    };
}

ops! {
    /// Liveness and version check. No payload. Replies with [`PingReply`].
    CorePing = 1, "core.ping";
    /// Version and locations. No payload. Replies with [`CoreInfo`].
    CoreInfo = 2, "core.info";
    /// Register a global shortcut. Payload: [`HotkeyBinding`]. Replies `{}`.
    HotkeyRegister = 10, "hotkey.register";
    /// Remove a global shortcut. Payload: [`HotkeyId`]. Replies `{}`.
    HotkeyUnregister = 11, "hotkey.unregister";
    /// Read the settings. No payload. Replies with [`Settings`].
    SettingsGet = 20, "settings.get";
    /// Change settings. Payload: a partial [`Settings`] object; the keys
    /// given replace. Replies with the new [`Settings`].
    SettingsSet = 21, "settings.set";
    /// Read permissions without prompting. Replies with [`PermissionReply`].
    PermissionStatus = 30, "permission.status";
    /// Ask for a permission. Payload: [`PermissionRequest`]. Replies with
    /// [`PermissionReply`].
    PermissionRequest = 31, "permission.request";
    /// List displays and windows. No payload. Replies with [`ContentReply`].
    CaptureContent = 40, "capture.content";
    /// A still of a display as a surface, not stored. Payload:
    /// [`SnapshotRequest`]. Replies with [`SnapshotReply`].
    CaptureSnapshot = 41, "capture.snapshot";
    /// Take a screenshot into the library. Payload: [`TakeRequest`]. Replies
    /// with the new [`CaptureItem`].
    CaptureTake = 42, "capture.take";
    /// Page through the library, newest first. Payload:
    /// [`LibraryListRequest`]. Replies with [`LibraryListReply`].
    LibraryList = 50, "library.list";
    /// One capture. Payload: [`ItemId`]. Replies with [`CaptureItem`].
    LibraryGet = 51, "library.get";
    /// Delete a capture. Payload: [`ItemId`]. Replies `{}`.
    LibraryDelete = 52, "library.delete";
    /// Show a capture in Finder. Payload: [`ItemId`]. Replies `{}`.
    LibraryReveal = 53, "library.reveal";
    /// Export a capture. Payload: [`ExportRequest`]. Replies with
    /// [`ExportReply`].
    ExportRun = 60, "export.run";
    /// Open a capture for editing. Payload: [`ItemId`]. Replies with a full
    /// [`EditState`]; opening a capture that is open returns its session.
    EditOpen = 70, "edit.open";
    /// Apply one command. Payload: [`EditApplyRequest`]. Replies with an
    /// [`EditState`], without the document when the call names a gesture.
    EditApply = 71, "edit.apply";
    /// End the current gesture. Payload: [`EditSessionRef`]. Replies with a
    /// full [`EditState`].
    EditEndGesture = 72, "edit.end_gesture";
    /// Undo one step. Payload: [`EditSessionRef`]. Replies with a full
    /// [`EditState`].
    EditUndo = 73, "edit.undo";
    /// Redo one step. Payload: [`EditSessionRef`]. Replies with a full
    /// [`EditState`].
    EditRedo = 74, "edit.redo";
    /// Show the session's picture in a texture. Payload:
    /// [`EditAttachTextureRequest`]. Replies `{}`.
    EditAttachTexture = 75, "edit.attach_texture";
    /// Close a session. Payload: [`EditSessionRef`]. Replies with the
    /// capture's [`CaptureItem`].
    EditClose = 76, "edit.close";
    /// The objects under a point. Payload: [`EditHitTestRequest`]. Replies
    /// with [`EditHitTestReply`].
    EditHitTest = 77, "edit.hit_test";
    /// Back to the original picture, as one undoable step. Payload:
    /// [`EditSessionRef`]. Replies with a full [`EditState`].
    EditRevert = 78, "edit.revert";
    /// Ask another front-end to do something. Payload: [`UiRequest`].
    /// Replies `{}` and is re-broadcast as [`Event::UiRequested`].
    UiRequest = 80, "ui.request";
}

impl Op {
    /// The op for a wire code, if there is one.
    pub fn from_code(code: u32) -> Option<Op> {
        Op::ALL.iter().copied().find(|op| *op as u32 == code)
    }

    /// The op with this name, if there is one.
    pub fn from_name(name: &str) -> Option<Op> {
        Op::ALL.iter().copied().find(|op| op.name() == name)
    }
}

/// Why a call failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// The op code is not in the table.
    UnknownOp,
    /// The payload did not decode, or a field was out of range.
    InvalidArgument,
    /// The thing asked for is not available on this platform.
    Unsupported,
    /// The thing named already exists (for example a shortcut id).
    AlreadyExists,
    /// The thing named does not exist.
    NotFound,
    /// The operating system refused (for example a shortcut already taken).
    Platform,
    /// A bug in the core. The message says where.
    Internal,
    /// A macOS privacy permission is missing. The message names it.
    PermissionDenied,
    /// The user, or a newer request, cancelled the work.
    Cancelled,
    /// Reading or writing a file failed.
    Io,
    /// The editing engine failed. The message says where.
    Engine,
}

/// An error returned to a front-end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code:?}: {message}")]
pub struct CoreError {
    /// Machine-readable reason.
    pub code: ErrorCode,
    /// Human-readable detail, for logs. Not shown to users as is.
    pub message: String,
}

impl CoreError {
    /// Build an error.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Reply to [`Op::CorePing`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingReply {
    /// The core's crate version.
    pub version: String,
    /// [`ABI_VERSION`].
    pub abi: u32,
}

/// A global shortcut to register.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyBinding {
    /// The caller's name for the action, for example `capture.overlay`.
    pub id: String,
    /// The key combination, for example `cmd+shift+2`.
    pub accelerator: String,
}

/// Names a registered shortcut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyId {
    /// The id given at registration.
    pub id: String,
}

/// Something the core tells every attached front-end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", content = "v")]
pub enum Event {
    /// A registered global shortcut was pressed.
    #[serde(rename = "hotkey.pressed")]
    HotkeyPressed {
        /// The id given at registration.
        id: String,
        /// Wall-clock time the core saw the press, microseconds since the
        /// Unix epoch.
        at_unix_us: u64,
    },
    /// A capture is in the library and its destinations have run.
    #[serde(rename = "capture.finished")]
    CaptureFinished {
        /// The new capture.
        item: CaptureItem,
        /// Whether it was copied to the clipboard.
        copied: bool,
        /// The file it was saved as, if it was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saved_path: Option<String>,
    },
    /// A capture did not happen.
    #[serde(rename = "capture.failed")]
    CaptureFailed {
        /// Machine-readable reason.
        code: ErrorCode,
        /// Detail, for logs.
        message: String,
    },
    /// The library's contents changed.
    #[serde(rename = "library.changed")]
    LibraryChanged {
        /// What happened.
        reason: LibraryChange,
        /// The capture concerned; absent for `rebuilt`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// The settings changed.
    #[serde(rename = "settings.changed")]
    SettingsChanged {
        /// The settings now.
        settings: Settings,
    },
    /// An edit session's document changed. For windows other than the one
    /// that made the change, which has the reply. During a drag, one event
    /// may stand for several commands.
    #[serde(rename = "edit.changed")]
    EditChanged {
        /// The session.
        session: u64,
        /// The session's revision now.
        revision: u64,
        /// Whether there is a step to undo.
        can_undo: bool,
        /// Whether there is a step to redo.
        can_redo: bool,
    },
    /// An edit session ended: it was closed, or its capture was deleted.
    #[serde(rename = "edit.closed")]
    EditClosed {
        /// The session.
        session: u64,
        /// The capture it was editing.
        id: String,
    },
    /// A front-end asked for a UI action through `ui.request`.
    #[serde(rename = "ui.requested")]
    UiRequested {
        /// The action, for example `overlay.open`.
        action: String,
        /// The action's arguments; `{}` when the request gave none.
        args: serde_json::Value,
    },
}

/// What crosses to a front-end: the reply to one call, or an event.
// An envelope lives for one encode or decode; boxing the event would buy
// nothing and change every construction site.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "k")]
pub enum Envelope {
    /// The reply to the call with this request id.
    #[serde(rename = "res")]
    Response {
        /// The request id the caller chose.
        id: u64,
        /// The result on success.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        ok: Option<serde_json::Value>,
        /// The error on failure.
        #[serde(skip_serializing_if = "Option::is_none", default)]
        err: Option<CoreError>,
    },
    /// An unsolicited event.
    #[serde(rename = "evt")]
    Event {
        /// The event.
        #[serde(flatten)]
        event: Event,
    },
}

impl Envelope {
    /// Encode for the wire. Falls back to a fixed internal-error response if
    /// encoding fails, so a sink always has bytes to deliver.
    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).unwrap_or_else(|_| {
            br#"{"k":"res","id":0,"err":{"code":"internal","message":"envelope encode failed"}}"#
                .to_vec()
        })
    }
}

#[cfg(test)]
mod tests;
