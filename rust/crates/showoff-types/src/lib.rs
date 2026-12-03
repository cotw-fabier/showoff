//! Ids, DTOs, errors, and the op and event tables shared by every front-end.
//!
//! The wire format is JSON. Control traffic is small and infrequent, the
//! FilmCraft command façade already speaks JSON, and both Dart and Swift
//! decode it without a code generator. Pixels and audio never travel this way
//! (spec section 4.1).

use serde::{Deserialize, Serialize};

mod dto;
mod edit;
mod live;
mod narrate;
mod record;
mod show;
mod video;

pub use dto::*;
pub use edit::*;
pub use live::*;
pub use narrate::*;
pub use record::*;
pub use show::*;
pub use video::*;

/// Version of the C ABI, the op table and the DTO shapes. Bump on any change
/// an older front-end cannot read.
pub const ABI_VERSION: u32 = 8;

macro_rules! ops {
    ($( $(#[$doc:meta])* $variant:ident = $code:literal, $name:literal; )+) => {
        /// An operation a front-end can ask the core to perform.
        ///
        /// Codes are stable. Never reuse a retired code. 70 to 79 belong to
        /// the edit session (79 is free); 90 to 99 to recording; 110 to 129 to
        /// the video editor; 130 to 139 to the export queue; 140 to 144 to
        /// storyboards; 145 to 149 to voiceover; 150 to 159 to narration;
        /// 160 to 179 to the live show; 180 to 199 to live annotation.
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
    /// Read the text in a fresh capture (not kept) or in a library still.
    /// Payload: [`CaptureTextRequest`]. Replies with [`CaptureTextReply`].
    /// `unsupported` where the platform has no text recognition.
    CaptureText = 43, "capture.text";
    /// Page through the library, newest first. Payload:
    /// [`LibraryListRequest`]. Replies with [`LibraryListReply`].
    LibraryList = 50, "library.list";
    /// One capture. Payload: [`ItemId`]. Replies with [`CaptureItem`].
    LibraryGet = 51, "library.get";
    /// Delete a capture. Payload: [`ItemId`]. Replies `{}`.
    LibraryDelete = 52, "library.delete";
    /// Show a capture in Finder. Payload: [`ItemId`]. Replies `{}`.
    LibraryReveal = 53, "library.reveal";
    /// Open a capture's media in its default app. Payload: [`ItemId`].
    /// Replies `{}`.
    LibraryOpen = 54, "library.open";
    /// The user has seen a recovered recording. Payload: [`ItemId`].
    /// Replies with the [`CaptureItem`], `recovered` now false.
    LibraryAckRecovered = 55, "library.ack_recovered";
    /// Import image and video files. Payload: [`LibraryImportRequest`].
    /// Replies with [`ImportResult`] once all are copied; progress comes as
    /// [`Event::LibraryImportProgress`].
    LibraryImport = 56, "library.import";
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
    /// Warm what a recording needs before the user confirms. Payload:
    /// [`RecordPrepareRequest`]. Replies `{}`; idempotent.
    RecordPrepare = 90, "record.prepare";
    /// Start recording. Payload: [`RecordStartRequest`]. Replies with the
    /// [`RecordingState`].
    RecordStart = 91, "record.start";
    /// Pause. No payload. Replies with the [`RecordingState`].
    RecordPause = 92, "record.pause";
    /// Resume. No payload. Replies with the [`RecordingState`].
    RecordResume = 93, "record.resume";
    /// Stop and save. No payload. Replies with the finished
    /// [`CaptureItem`].
    RecordStop = 94, "record.stop";
    /// Stop and throw the recording away. No payload. Replies `{}`.
    RecordDiscard = 95, "record.discard";
    /// Discard and start again with the same target and options. No
    /// payload. Replies with the new [`RecordingState`].
    RecordRestart = 96, "record.restart";
    /// Drop a marker. Payload: [`RecordMarkerRequest`]. Replies with
    /// [`RecordMarkerReply`].
    RecordMarker = 97, "record.marker";
    /// The recording in progress. No payload. Replies with
    /// [`RecordStatusReply`].
    RecordStatus = 98, "record.status";
    /// Change the microphone, also while recording. Payload:
    /// [`RecordSetMicRequest`]. Replies with the [`RecordingState`].
    RecordSetMic = 99, "record.set_mic";
    /// The audio input devices. No payload. Replies with
    /// [`AudioDevicesReply`].
    AudioDevices = 100, "audio.devices";
    /// Show the microphone's level before a recording. Payload:
    /// [`RecordMeterRequest`]. Replies `{}`. While on, the chosen microphone
    /// is open and its level comes as `record.levels`; it turns off at
    /// `record.start`, on `{on: false}`, and 60 s after the last
    /// `{on: true}`. Refused with `permission_denied` (nothing opened) when
    /// the microphone is not allowed.
    RecordMeter = 101, "record.meter";
    /// Open a recording in the video editor. Payload: [`ItemId`]. Replies
    /// with a full [`VideoState`]; an open capture returns its session.
    VideoOpen = 110, "video.open";
    /// Apply one video command. Payload: [`VideoApplyRequest`]. Replies with
    /// a [`VideoState`], without the document when the call names a gesture.
    VideoApply = 111, "video.apply";
    /// End the current gesture. Payload: [`VideoSessionRef`]. Replies with a
    /// full [`VideoState`].
    VideoEndGesture = 112, "video.end_gesture";
    /// Undo one step. Payload: [`VideoSessionRef`]. Replies with a full
    /// [`VideoState`].
    VideoUndo = 113, "video.undo";
    /// Redo one step. Payload: [`VideoSessionRef`]. Replies with a full
    /// [`VideoState`].
    VideoRedo = 114, "video.redo";
    /// Show the session's preview in a texture. Payload:
    /// [`VideoAttachTextureRequest`]. Replies `{}`.
    VideoAttachTexture = 115, "video.attach_texture";
    /// Close a session. Payload: [`VideoSessionRef`]. Replies with the
    /// capture's [`CaptureItem`].
    VideoClose = 116, "video.close";
    /// The annotations under a point at the playhead. Payload:
    /// [`VideoHitTestRequest`]. Replies with [`EditHitTestReply`].
    VideoHitTest = 117, "video.hit_test";
    /// Back to the fresh document, as one undoable step. Payload:
    /// [`VideoSessionRef`]. Replies with a full [`VideoState`].
    VideoRevert = 118, "video.revert";
    /// Play. Payload: [`VideoPlayRequest`]. Replies with a [`VideoState`].
    VideoPlay = 119, "video.play";
    /// Pause. Payload: [`VideoSessionRef`]. Replies with a [`VideoState`].
    VideoPause = 120, "video.pause";
    /// Move the playhead. Payload: [`VideoSeekRequest`]. Replies with a
    /// [`VideoState`] once the frame is on screen.
    VideoSeek = 121, "video.seek";
    /// Move the playhead by frames. Payload: [`VideoStepRequest`]. Replies
    /// with a [`VideoState`].
    VideoStep = 122, "video.step";
    /// An audio track's peaks. Payload: [`VideoWaveformRequest`]. Replies
    /// with [`VideoWaveformReply`].
    VideoWaveform = 123, "video.waveform";
    /// Pictures along the timeline. Payload: [`VideoFilmstripRequest`].
    /// Replies with [`VideoFilmstripReply`].
    VideoFilmstrip = 124, "video.filmstrip";
    /// Draw every angle of a show at the playhead into a texture, on seek
    /// and up to 15 a second while playing. Payload:
    /// [`AnglesAttachRequest`]. Replies with [`AnglesInfo`].
    VideoAnglesAttach = 125, "video.angles_attach";
    /// Stop drawing the angle grid. Payload: [`VideoSessionRef`]. Replies
    /// `{}`.
    VideoAnglesDetach = 126, "video.angles_detach";
    /// The export presets. No payload. Replies with [`ExportPresetsReply`].
    ExportPresets = 130, "export.presets";
    /// Save a user preset. Payload: [`ExportPreset`] (no id: a new one).
    /// Replies with the saved [`ExportPreset`].
    ExportPresetSave = 131, "export.preset_save";
    /// Delete a user preset. Payload: [`PresetId`]. Replies `{}`.
    ExportPresetDelete = 132, "export.preset_delete";
    /// Queue an export. Payload: [`ExportEnqueueRequest`]. Replies with the
    /// new [`ExportJob`].
    ExportEnqueue = 133, "export.enqueue";
    /// This launch's export jobs. No payload. Replies with
    /// [`ExportJobsReply`].
    ExportJobs = 134, "export.jobs";
    /// Cancel a job. Payload: [`JobRef`]. Replies with the [`ExportJob`].
    ExportCancel = 135, "export.cancel";
    /// Run a failed or cancelled job again. Payload: [`JobRef`]. Replies
    /// with the new [`ExportJob`].
    ExportRetry = 136, "export.retry";
    /// Forget a queued or finished job. Payload: [`JobRef`]. Replies `{}`.
    ExportRemove = 137, "export.remove";
    /// Make a storyboard of library items. Payload:
    /// [`StoryboardCreateRequest`]. Replies with its [`CaptureItem`] (kind
    /// `storyboard`); `video.open` opens it.
    StoryboardCreate = 140, "storyboard.create";
    /// Add library items to a video session's timeline. Payload:
    /// [`VideoAddMediaRequest`]. Replies with a full [`VideoState`].
    VideoAddMedia = 141, "video.add_media";
    /// Start a voiceover take. Payload: [`VoiceStartRequest`]. Replies with
    /// the [`VoiceState`].
    VoiceStart = 145, "voice.start";
    /// Stop and place the take (one undo step). Payload:
    /// [`VideoSessionRef`]. Replies with a full [`VideoState`].
    VoiceStop = 146, "voice.stop";
    /// Stop and place nothing. Payload: [`VideoSessionRef`]. Replies with a
    /// full [`VideoState`].
    VoiceCancel = 147, "voice.cancel";
    /// Start a narration pass over a storyboard. Payload:
    /// [`NarrateStartRequest`]. Replies with the [`NarrateState`].
    NarrateStart = 150, "narrate.start";
    /// Next slide (at the last one, ends the pass as `narrate.stop`).
    /// Payload: [`VideoSessionRef`]. Replies with the [`NarrateState`].
    NarrateNext = 151, "narrate.next";
    /// Previous slide. Payload: [`VideoSessionRef`]. Replies with the
    /// [`NarrateState`].
    NarratePrev = 152, "narrate.prev";
    /// Draw on the current slide. Payload: [`NarrateAnnotRequest`]. Replies
    /// with [`NarrateAnnotReply`].
    NarrateAnnot = 153, "narrate.annot";
    /// Every live annotation leaves now. Payload: [`VideoSessionRef`].
    /// Replies with the [`NarrateState`].
    NarrateClear = 154, "narrate.clear";
    /// Pause the mic and the clock. Payload: [`VideoSessionRef`]. Replies
    /// with the [`NarrateState`].
    NarratePause = 155, "narrate.pause";
    /// Resume. Payload: [`VideoSessionRef`]. Replies with the
    /// [`NarrateState`].
    NarrateResume = 156, "narrate.resume";
    /// End the pass: the timeline is replaced (one undo step). Payload:
    /// [`VideoSessionRef`]. Replies with a full [`VideoState`].
    NarrateStop = 157, "narrate.stop";
    /// End the pass and change nothing. Payload: [`VideoSessionRef`].
    /// Replies with a full [`VideoState`].
    NarrateCancel = 158, "narrate.cancel";
    /// The live annotations under a point on the current slide. Payload:
    /// [`NarrateHitTestRequest`]. Replies with [`EditHitTestReply`].
    NarrateHitTest = 159, "narrate.hit_test";
    /// Make a show of library items. Payload: [`ShowCreateRequest`].
    /// Replies with its [`CaptureItem`] (kind `show`).
    ShowCreate = 160, "show.create";
    /// A show's plan with every scene's availability now. Payload:
    /// [`ItemId`]. Replies with [`ShowInfo`].
    ShowGet = 161, "show.get";
    /// Change a show's plan and save it. Payload: [`ShowEditRequest`].
    /// Replies with [`ShowInfo`].
    ShowEdit = 162, "show.edit";
    /// Go live. Payload: [`ShowStartRequest`]. Replies with the
    /// [`ShowState`]; `busy` while a recording, show or narration runs,
    /// `source_unavailable` naming the scene.
    ShowStart = 163, "show.start";
    /// Switch to a scene. Payload: [`ShowSwitchRequest`]. Replies with the
    /// [`ShowState`].
    ShowSwitch = 164, "show.switch";
    /// Next scene. Payload: [`ShowStepRequest`]. Replies with the
    /// [`ShowState`].
    ShowNext = 165, "show.next";
    /// Previous scene. Payload: [`ShowStepRequest`]. Replies with the
    /// [`ShowState`].
    ShowPrev = 166, "show.prev";
    /// Draw on the current slide or clip scene. Payload:
    /// [`ShowAnnotRequest`]. Replies with [`ShowAnnotReply`].
    ShowAnnot = 167, "show.annot";
    /// Every live annotation leaves now. Payload: [`ShowSessionRef`].
    /// Replies with the [`ShowState`].
    ShowClear = 168, "show.clear";
    /// Pause every source and the clock. Payload: [`ShowSessionRef`].
    /// Replies with the [`ShowState`].
    ShowPause = 169, "show.pause";
    /// Resume. Payload: [`ShowSessionRef`]. Replies with the [`ShowState`].
    ShowResume = 170, "show.resume";
    /// Drop a marker. Payload: [`ShowMarkerRequest`]. Replies with the
    /// [`ShowState`].
    ShowMarker = 171, "show.marker";
    /// Stop: the timeline is built and saved. Payload: [`ShowSessionRef`].
    /// Replies with [`ShowResult`].
    ShowStop = 172, "show.stop";
    /// Stop and keep nothing but the plan. Payload: [`ShowSessionRef`].
    /// Replies `{}`.
    ShowCancel = 173, "show.cancel";
    /// The live annotations under a point on the current scene. Payload:
    /// [`ShowHitTestRequest`]. Replies with [`EditHitTestReply`].
    ShowHitTest = 174, "show.hit_test";
    /// Start live annotation, or change its mode (idempotent). Payload:
    /// [`LiveStartRequest`] (all optional). Replies with the [`LiveState`].
    LiveStart = 180, "live.start";
    /// Drawing or click-through. Payload: [`LiveModeRequest`]. Replies with
    /// the [`LiveState`].
    LiveMode = 181, "live.mode";
    /// Change the tool, colour, width, fade or pointer tool. Payload:
    /// [`LiveToolRequest`]. Replies with the [`LiveState`].
    LiveTool = 182, "live.tool";
    /// A step of a drawing gesture; the core builds the object. Payload:
    /// [`LiveGestureRequest`]. Replies with [`LiveGestureReply`].
    LiveGesture = 183, "live.gesture";
    /// Apply an annotation command in global points. Payload:
    /// [`LiveAnnotRequest`]. Replies with [`LiveAnnotReply`].
    LiveAnnot = 184, "live.annot";
    /// Remove every drawing. No payload. Replies with the [`LiveState`].
    LiveClear = 185, "live.clear";
    /// Undo one step. No payload. Replies with the [`LiveState`].
    LiveUndo = 186, "live.undo";
    /// Redo one step. No payload. Replies with the [`LiveState`].
    LiveRedo = 187, "live.redo";
    /// The live objects under a point. Payload: [`LiveHitTestRequest`].
    /// Replies with [`EditHitTestReply`].
    LiveHitTest = 188, "live.hit_test";
    /// A laser or spotlight sample. Payload: [`LivePointerRequest`].
    /// Replies `{}`.
    LivePointer = 189, "live.pointer";
    /// End live annotation: clears and releases its keys. No payload.
    /// Replies `{}`.
    LiveStop = 190, "live.stop";
    /// The whole scene, for a fresh panel. No payload. Replies with
    /// [`LiveScene`].
    LiveSceneGet = 191, "live.scene";
    /// Turn the zoom lens stream on or off. Payload: [`LiveLensRequest`].
    /// Replies with [`LiveLensReply`].
    LiveLens = 192, "live.lens";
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
    /// A recording is already running.
    Busy,
    /// Not enough free disk space.
    DiskFull,
    /// The op needs a recording and there is none.
    NotRecording,
    /// `record.failed` after an automatic stop: the recorded window closed.
    WindowClosed,
    /// `record.failed` after an automatic stop: the recorded display went
    /// away.
    DisplayRemoved,
    /// `record.failed` after an automatic stop: free disk space fell under
    /// 1 GB.
    DiskLow,
    /// `record.failed` after an automatic stop, or a writer failure: the
    /// screen stream failed.
    StreamFailed,
    /// The export job named does not exist.
    JobNotFound,
    /// The file is not an image or video ShowOff can import.
    UnsupportedFormat,
    /// The file is over 20 GB, or an image over 16384 px a side.
    TooLarge,
    /// There is no microphone to record from.
    NoMicrophone,
    /// A live scene's source cannot be recorded now (window closed,
    /// display gone). The message names the scene.
    SourceUnavailable,
    /// The show has more live sources than can be recorded at once.
    TooManySources,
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
        /// Whether the core asked for the editor (`ui.requested
        /// editor.open`, sent right after this event); a front-end then
        /// shows no thumbnail.
        #[serde(default)]
        opened_editor: bool,
        /// Absent when text was not asked for (`copy_text`), or when it could
        /// not be read; otherwise the number of lines put on the clipboard
        /// in place of the picture, 0 when none was found (then `copied`
        /// says whether the picture was copied).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text_lines: Option<u32>,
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
    /// The recording's state changed; also once a second while recording.
    #[serde(rename = "record.state")]
    RecordState {
        /// The recording now, or `null` when it has ended.
        state: Option<RecordingState>,
    },
    /// Audio levels, about 15 a second while recording or paused, and
    /// (the microphone alone) while `record.meter` is on.
    #[serde(rename = "record.levels")]
    RecordLevels {
        /// The microphone's level in dBFS, when it is recorded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mic_dbfs: Option<f32>,
        /// System audio's level in dBFS, when it is recorded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        system_dbfs: Option<f32>,
    },
    /// A recording is in the library and its destinations have run.
    #[serde(rename = "record.finished")]
    RecordFinished {
        /// The recording.
        item: CaptureItem,
        /// Whether the file was put on the clipboard.
        copied: bool,
        /// Whether the core asked for the editor (`ui.requested
        /// editor.open`, sent right after this event); a front-end then
        /// shows no thumbnail.
        #[serde(default)]
        opened_editor: bool,
        /// The file it was saved as, if it was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        saved_path: Option<String>,
        /// Why it ended.
        reason: RecordEndReason,
    },
    /// A recording could not start, or ended with an error.
    #[serde(rename = "record.failed")]
    RecordFailed {
        /// Machine-readable reason.
        code: ErrorCode,
        /// Detail, for logs.
        message: String,
        /// The capture, when something was saved.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// An audio input device was added or removed, or the default changed.
    #[serde(rename = "audio.devices")]
    AudioDevices {
        /// Every audio input device now.
        inputs: Vec<AudioDevice>,
    },
    /// A video session's document changed. For windows other than the one
    /// that made the change.
    #[serde(rename = "video.changed")]
    VideoChanged {
        /// The session.
        session: u64,
        /// The session's revision now.
        revision: u64,
        /// Whether there is a step to undo.
        can_undo: bool,
        /// Whether there is a step to redo.
        can_redo: bool,
    },
    /// The playhead moved: about 30 a second while playing, once after a
    /// seek.
    #[serde(rename = "video.playhead")]
    VideoPlayhead {
        /// The session.
        session: u64,
        /// The playhead, in timeline time.
        at_us: i64,
        /// Whether it is playing.
        playing: bool,
    },
    /// A video session ended: it was closed, or its capture was deleted.
    #[serde(rename = "video.closed")]
    VideoClosed {
        /// The session.
        session: u64,
        /// The capture it was editing.
        id: String,
    },
    /// An export job changed state, or made progress (about 4 a second
    /// while running).
    #[serde(rename = "export.progress")]
    ExportProgress {
        /// The job now.
        job: ExportJob,
    },
    /// An import made progress: after every file, and about 4 a second
    /// while a large file is copied.
    #[serde(rename = "library.import_progress")]
    LibraryImportProgress {
        /// Files finished.
        done: u32,
        /// Files in the import.
        total: u32,
        /// The file being copied (or just finished).
        path: String,
        /// Bytes of that file copied.
        bytes_done: u64,
        /// That file's size.
        bytes_total: u64,
    },
    /// A voiceover take changed state; 4 a second while recording.
    #[serde(rename = "voice.state")]
    VoiceState {
        /// The take now, or `null` when it has ended.
        state: Option<VoiceState>,
    },
    /// A narration pass changed state; once a second while live.
    #[serde(rename = "narrate.state")]
    NarrateState {
        /// The pass now, or `null` when it has ended.
        state: Option<NarrateState>,
    },
    /// A show changed state; once a second while live.
    #[serde(rename = "show.state")]
    ShowState {
        /// The show now, or `null` when it has ended.
        state: Option<ShowState>,
    },
    /// Live annotation changed state.
    #[serde(rename = "live.state")]
    LiveState {
        /// Live annotation now, or `null` when it has ended.
        state: Option<LiveState>,
    },
    /// The live scene changed; at most 60 a second.
    #[serde(rename = "live.scene")]
    LiveScene(LiveScene),
    /// A window owning live objects moved, or its clip or visibility
    /// changed.
    #[serde(rename = "live.geometry")]
    LiveGeometry(LiveGeometry),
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
