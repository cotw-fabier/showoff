//! The transport-neutral protocol: op dispatch over a [`CoreBackend`].
//!
//! `showoff-ffi` puts a C ABI on this; `showoff-cli` calls it in process. A
//! test backend can stand in for the real core.

use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::Value;
use showoff_core::{Core, CoreConfig, RetainedSurface};
use showoff_types::{
    AnglesAttachRequest, ShowAnnotRequest, ShowCreateRequest, ShowEditRequest, ShowHitTestRequest,
    ShowMarkerRequest, ShowSessionRef, ShowStartRequest, ShowStepRequest, ShowSwitchRequest,
};
use showoff_types::{
    CaptureTextRequest, CoreError, EditApplyRequest, EditAttachTextureRequest, EditHitTestRequest,
    EditSessionRef, Empty, Envelope, ErrorCode, Event, ExportRequest, HotkeyBinding, HotkeyId,
    ItemId, LibraryListRequest, Op, PermissionRequest, RecordMarkerRequest, RecordMeterRequest,
    RecordPrepareRequest, RecordSetMicRequest, RecordStartRequest, SnapshotRequest, TakeRequest,
    UiRequest,
};
use showoff_types::{
    ExportEnqueueRequest, ExportPreset, JobRef, PresetId, VideoApplyRequest,
    VideoAttachTextureRequest, VideoFilmstripRequest, VideoHitTestRequest, VideoPlayRequest,
    VideoSeekRequest, VideoSessionRef, VideoStepRequest, VideoWaveformRequest,
};
use showoff_types::{
    LibraryImportRequest, NarrateAnnotRequest, NarrateHitTestRequest, NarrateStartRequest,
    StoryboardCreateRequest, VideoAddMediaRequest, VoiceStartRequest,
};
use showoff_types::{
    LiveAnnotRequest, LiveGestureRequest, LiveHitTestRequest, LiveLensRequest, LiveModeRequest,
    LivePointerRequest, LiveStartRequest, LiveToolRequest,
};
use tokio::sync::broadcast;

pub use showoff_core::BoxFuture;

/// What the dispatcher needs from a core.
pub trait CoreBackend: Send + Sync + 'static {
    /// Perform one op.
    fn call(&self, op: Op, payload: Vec<u8>) -> BoxFuture<'_, Result<Value, CoreError>>;

    /// Listen for events.
    fn subscribe(&self) -> broadcast::Receiver<Event>;

    /// Redeem a surface token from a reply (`so_surface_take`). Tokens live
    /// 10 seconds and work once.
    fn take_surface(&self, token: u64) -> Option<Box<dyn RetainedSurface>>;
}

fn decode<T: DeserializeOwned>(op: Op, payload: &[u8]) -> Result<T, CoreError> {
    serde_json::from_slice(payload)
        .map_err(|e| CoreError::new(ErrorCode::InvalidArgument, format!("{}: {e}", op.name())))
}

/// Like [`decode`], but an empty payload (no bytes, only whitespace, or
/// `null`) is the default value: for ops whose payload is all optional keys.
fn decode_or_default<T: DeserializeOwned + Default>(
    op: Op,
    payload: &[u8],
) -> Result<T, CoreError> {
    if payload.trim_ascii().is_empty() || payload.trim_ascii() == b"null" {
        return Ok(T::default());
    }
    decode(op, payload)
}

fn encode<T: serde::Serialize>(value: &T) -> Result<Value, CoreError> {
    serde_json::to_value(value).map_err(|e| CoreError::new(ErrorCode::Internal, e.to_string()))
}

/// The reply of an op with nothing to say: `{}`.
fn empty() -> Result<Value, CoreError> {
    encode(&Empty {})
}

impl CoreBackend for Core {
    fn call(&self, op: Op, payload: Vec<u8>) -> BoxFuture<'_, Result<Value, CoreError>> {
        Box::pin(async move {
            match op {
                // Ops without a payload ignore whatever was sent.
                Op::CorePing => encode(&self.ping()),
                Op::CoreInfo => encode(&self.info()),
                Op::HotkeyRegister => {
                    let binding: HotkeyBinding = decode(op, &payload)?;
                    self.register_hotkey(binding).await?;
                    empty()
                }
                Op::HotkeyUnregister => {
                    let id: HotkeyId = decode(op, &payload)?;
                    self.unregister_hotkey(id.id).await?;
                    empty()
                }
                Op::SettingsGet => encode(&self.settings()),
                Op::SettingsSet => {
                    let patch: Value = decode(op, &payload)?;
                    encode(&self.set_settings(&patch).await?)
                }
                Op::PermissionStatus => encode(&self.permission_status().await?),
                Op::PermissionRequest => {
                    let request: PermissionRequest = decode(op, &payload)?;
                    encode(&self.request_permission(request.kind).await?)
                }
                Op::CaptureContent => encode(&self.content().await?),
                Op::CaptureSnapshot => {
                    let request: SnapshotRequest = decode(op, &payload)?;
                    encode(&self.snapshot(request.display).await?)
                }
                Op::CaptureTake => {
                    let request: TakeRequest = decode(op, &payload)?;
                    encode(&self.take(request).await?)
                }
                Op::CaptureText => {
                    let request: CaptureTextRequest = decode(op, &payload)?;
                    encode(&self.capture_text(request).await?)
                }
                Op::LibraryList => {
                    let request: LibraryListRequest = decode(op, &payload)?;
                    encode(&self.library_list(request).await?)
                }
                Op::LibraryGet => {
                    let id: ItemId = decode(op, &payload)?;
                    encode(&self.library_get(id.id).await?)
                }
                Op::LibraryDelete => {
                    let id: ItemId = decode(op, &payload)?;
                    self.library_delete(id.id).await?;
                    empty()
                }
                Op::LibraryReveal => {
                    let id: ItemId = decode(op, &payload)?;
                    self.library_reveal(id.id).await?;
                    empty()
                }
                Op::LibraryOpen => {
                    let id: ItemId = decode(op, &payload)?;
                    self.library_open(id.id).await?;
                    empty()
                }
                Op::LibraryAckRecovered => {
                    let id: ItemId = decode(op, &payload)?;
                    encode(&self.library_ack_recovered(id.id).await?)
                }
                Op::LibraryImport => {
                    let request: LibraryImportRequest = decode(op, &payload)?;
                    encode(&self.library_import(request).await?)
                }
                Op::ExportRun => {
                    let request: ExportRequest = decode(op, &payload)?;
                    encode(&self.export(request).await?)
                }
                Op::EditOpen => {
                    let id: ItemId = decode(op, &payload)?;
                    encode(&self.edit_open(id.id).await?)
                }
                Op::EditApply => {
                    let request: EditApplyRequest = decode(op, &payload)?;
                    encode(&self.edit_apply(request).await?)
                }
                Op::EditEndGesture => {
                    let request: EditSessionRef = decode(op, &payload)?;
                    encode(&self.edit_end_gesture(request.session).await?)
                }
                Op::EditUndo => {
                    let request: EditSessionRef = decode(op, &payload)?;
                    encode(&self.edit_undo(request.session).await?)
                }
                Op::EditRedo => {
                    let request: EditSessionRef = decode(op, &payload)?;
                    encode(&self.edit_redo(request.session).await?)
                }
                Op::EditAttachTexture => {
                    let request: EditAttachTextureRequest = decode(op, &payload)?;
                    self.edit_attach_texture(request.session, request.texture)
                        .await?;
                    empty()
                }
                Op::EditClose => {
                    let request: EditSessionRef = decode(op, &payload)?;
                    encode(&self.edit_close(request.session).await?)
                }
                Op::EditHitTest => {
                    let request: EditHitTestRequest = decode(op, &payload)?;
                    encode(&self.edit_hit_test(request).await?)
                }
                Op::EditRevert => {
                    let request: EditSessionRef = decode(op, &payload)?;
                    encode(&self.edit_revert(request.session).await?)
                }
                Op::UiRequest => {
                    let request: UiRequest = decode(op, &payload)?;
                    self.ui_request(request)?;
                    empty()
                }
                Op::RecordPrepare => {
                    let request: RecordPrepareRequest = decode_or_default(op, &payload)?;
                    self.record_prepare(request).await?;
                    empty()
                }
                Op::RecordStart => {
                    let request: RecordStartRequest = decode(op, &payload)?;
                    encode(&self.record_start(request).await?)
                }
                Op::RecordPause => encode(&self.record_pause().await?),
                Op::RecordResume => encode(&self.record_resume().await?),
                Op::RecordStop => encode(&self.record_stop().await?),
                Op::RecordDiscard => {
                    self.record_discard().await?;
                    empty()
                }
                Op::RecordRestart => encode(&self.record_restart().await?),
                Op::RecordMarker => {
                    let request: RecordMarkerRequest = decode_or_default(op, &payload)?;
                    encode(&self.record_marker(request).await?)
                }
                Op::RecordStatus => encode(&self.record_status().await?),
                Op::RecordSetMic => {
                    let request: RecordSetMicRequest = decode_or_default(op, &payload)?;
                    encode(&self.record_set_mic(request).await?)
                }
                Op::RecordMeter => {
                    let request: RecordMeterRequest = decode(op, &payload)?;
                    self.record_meter(request).await?;
                    empty()
                }
                Op::AudioDevices => encode(&self.audio_devices().await?),
                Op::VideoOpen => {
                    let id: ItemId = decode(op, &payload)?;
                    encode(&self.video_open(id.id).await?)
                }
                Op::VideoApply => {
                    let request: VideoApplyRequest = decode(op, &payload)?;
                    encode(&self.video_apply(request).await?)
                }
                Op::VideoEndGesture => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.video_end_gesture(request.session).await?)
                }
                Op::VideoUndo => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.video_undo(request.session).await?)
                }
                Op::VideoRedo => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.video_redo(request.session).await?)
                }
                Op::VideoAttachTexture => {
                    let request: VideoAttachTextureRequest = decode(op, &payload)?;
                    self.video_attach_texture(request.session, request.texture)
                        .await?;
                    empty()
                }
                Op::VideoClose => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.video_close(request.session).await?)
                }
                Op::VideoHitTest => {
                    let request: VideoHitTestRequest = decode(op, &payload)?;
                    encode(&self.video_hit_test(request).await?)
                }
                Op::VideoRevert => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.video_revert(request.session).await?)
                }
                Op::VideoPlay => {
                    let request: VideoPlayRequest = decode(op, &payload)?;
                    encode(&self.video_play(request.session, request.rate).await?)
                }
                Op::VideoPause => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.video_pause(request.session).await?)
                }
                Op::VideoSeek => {
                    let request: VideoSeekRequest = decode(op, &payload)?;
                    encode(&self.video_seek(request).await?)
                }
                Op::VideoStep => {
                    let request: VideoStepRequest = decode(op, &payload)?;
                    encode(&self.video_step(request).await?)
                }
                Op::VideoWaveform => {
                    let request: VideoWaveformRequest = decode(op, &payload)?;
                    encode(&self.video_waveform(request).await?)
                }
                Op::VideoFilmstrip => {
                    let request: VideoFilmstripRequest = decode(op, &payload)?;
                    encode(&self.video_filmstrip(request).await?)
                }
                Op::VideoAnglesAttach => {
                    let request: AnglesAttachRequest = decode(op, &payload)?;
                    encode(&self.video_angles_attach(request).await?)
                }
                Op::VideoAnglesDetach => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    self.video_angles_detach(request.session).await?;
                    empty()
                }
                Op::ExportPresets => encode(&self.export_presets().await?),
                Op::ExportPresetSave => {
                    let preset: ExportPreset = decode(op, &payload)?;
                    encode(&self.export_preset_save(preset).await?)
                }
                Op::ExportPresetDelete => {
                    let request: PresetId = decode(op, &payload)?;
                    self.export_preset_delete(request.id).await?;
                    empty()
                }
                Op::ExportEnqueue => {
                    let request: ExportEnqueueRequest = decode(op, &payload)?;
                    encode(&self.export_enqueue(request).await?)
                }
                Op::ExportJobs => encode(&self.export_jobs().await?),
                Op::ExportCancel => {
                    let request: JobRef = decode(op, &payload)?;
                    encode(&self.export_cancel(request.job).await?)
                }
                Op::ExportRetry => {
                    let request: JobRef = decode(op, &payload)?;
                    encode(&self.export_retry(request.job).await?)
                }
                Op::ExportRemove => {
                    let request: JobRef = decode(op, &payload)?;
                    self.export_remove(request.job).await?;
                    empty()
                }
                Op::StoryboardCreate => {
                    let request: StoryboardCreateRequest = decode(op, &payload)?;
                    encode(&self.storyboard_create(request).await?)
                }
                Op::VideoAddMedia => {
                    let request: VideoAddMediaRequest = decode(op, &payload)?;
                    encode(&self.video_add_media(request).await?)
                }
                Op::VoiceStart => {
                    let request: VoiceStartRequest = decode(op, &payload)?;
                    encode(&self.voice_start(request).await?)
                }
                Op::VoiceStop => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.voice_stop(request.session).await?)
                }
                Op::VoiceCancel => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.voice_cancel(request.session).await?)
                }
                Op::NarrateStart => {
                    let request: NarrateStartRequest = decode(op, &payload)?;
                    encode(&self.narrate_start(request).await?)
                }
                Op::NarrateNext => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.narrate_next(request.session).await?)
                }
                Op::NarratePrev => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.narrate_prev(request.session).await?)
                }
                Op::NarrateAnnot => {
                    let request: NarrateAnnotRequest = decode(op, &payload)?;
                    encode(&self.narrate_annot(request).await?)
                }
                Op::NarrateClear => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.narrate_clear(request.session).await?)
                }
                Op::NarratePause => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.narrate_pause(request.session).await?)
                }
                Op::NarrateResume => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.narrate_resume(request.session).await?)
                }
                Op::NarrateStop => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.narrate_stop(request.session).await?)
                }
                Op::NarrateCancel => {
                    let request: VideoSessionRef = decode(op, &payload)?;
                    encode(&self.narrate_cancel(request.session).await?)
                }
                Op::NarrateHitTest => {
                    let request: NarrateHitTestRequest = decode(op, &payload)?;
                    encode(&self.narrate_hit_test(request).await?)
                }
                Op::ShowCreate => {
                    let request: ShowCreateRequest = decode(op, &payload)?;
                    encode(&self.show_create(request).await?)
                }
                Op::ShowGet => {
                    let id: ItemId = decode(op, &payload)?;
                    encode(&self.show_get(id.id).await?)
                }
                Op::ShowEdit => {
                    let request: ShowEditRequest = decode(op, &payload)?;
                    encode(&self.show_edit(request).await?)
                }
                Op::ShowStart => {
                    let request: ShowStartRequest = decode(op, &payload)?;
                    encode(&self.show_start(request).await?)
                }
                Op::ShowSwitch => {
                    let request: ShowSwitchRequest = decode(op, &payload)?;
                    encode(&self.show_switch(request).await?)
                }
                Op::ShowNext | Op::ShowPrev => {
                    let request: ShowStepRequest = decode(op, &payload)?;
                    encode(&self.show_step(request, op == Op::ShowNext).await?)
                }
                Op::ShowAnnot => {
                    let request: ShowAnnotRequest = decode(op, &payload)?;
                    encode(&self.show_annot(request).await?)
                }
                Op::ShowClear => {
                    let request: ShowSessionRef = decode(op, &payload)?;
                    encode(&self.show_clear(request.show).await?)
                }
                Op::ShowPause => {
                    let request: ShowSessionRef = decode(op, &payload)?;
                    encode(&self.show_pause(request.show).await?)
                }
                Op::ShowResume => {
                    let request: ShowSessionRef = decode(op, &payload)?;
                    encode(&self.show_resume(request.show).await?)
                }
                Op::ShowMarker => {
                    let request: ShowMarkerRequest = decode(op, &payload)?;
                    encode(&self.show_marker(request).await?)
                }
                Op::ShowStop => {
                    let request: ShowSessionRef = decode(op, &payload)?;
                    encode(&self.show_stop(request.show).await?)
                }
                Op::ShowCancel => {
                    let request: ShowSessionRef = decode(op, &payload)?;
                    self.show_cancel(request.show).await?;
                    empty()
                }
                Op::ShowHitTest => {
                    let request: ShowHitTestRequest = decode(op, &payload)?;
                    encode(&self.show_hit_test(request).await?)
                }
                Op::LiveStart => {
                    let request: LiveStartRequest = decode_or_default(op, &payload)?;
                    encode(&self.live_start(request).await?)
                }
                Op::LiveMode => {
                    let request: LiveModeRequest = decode(op, &payload)?;
                    encode(&self.live_mode(request.mode).await?)
                }
                Op::LiveTool => {
                    let request: LiveToolRequest = decode_or_default(op, &payload)?;
                    encode(&self.live_tool(request).await?)
                }
                Op::LiveGesture => {
                    let request: LiveGestureRequest = decode(op, &payload)?;
                    encode(&self.live_gesture(request).await?)
                }
                Op::LiveAnnot => {
                    let request: LiveAnnotRequest = decode(op, &payload)?;
                    encode(&self.live_annot(request).await?)
                }
                Op::LiveClear => encode(&self.live_clear().await?),
                Op::LiveUndo | Op::LiveRedo => encode(&self.live_undo(op == Op::LiveRedo).await?),
                Op::LiveHitTest => {
                    let request: LiveHitTestRequest = decode(op, &payload)?;
                    encode(&self.live_hit_test(request).await?)
                }
                Op::LivePointer => {
                    let request: LivePointerRequest = decode(op, &payload)?;
                    self.live_pointer(request).await?;
                    empty()
                }
                Op::LiveStop => {
                    self.live_stop().await?;
                    empty()
                }
                Op::LiveSceneGet => encode(&self.live_scene().await?),
                Op::LiveLens => {
                    let request: LiveLensRequest = decode(op, &payload)?;
                    encode(&self.live_lens(request).await?)
                }
            }
        })
    }

    fn subscribe(&self) -> broadcast::Receiver<Event> {
        Core::subscribe(self)
    }

    fn take_surface(&self, token: u64) -> Option<Box<dyn RetainedSurface>> {
        Core::take_surface(self, token)
    }
}

/// One front-end's view of the core.
#[derive(Clone)]
pub struct Session {
    backend: Arc<dyn CoreBackend>,
}

impl Session {
    /// A session over a new real core.
    pub fn open(config: CoreConfig) -> Result<Self, CoreError> {
        Ok(Self::over(Arc::new(Core::open(config)?)))
    }

    /// A session over a core the caller keeps a handle on.
    pub fn over(core: Arc<Core>) -> Self {
        Self::with_backend(core)
    }

    /// A session over any backend.
    pub fn with_backend(backend: Arc<dyn CoreBackend>) -> Self {
        Self { backend }
    }

    /// Perform the op with this wire code and wrap the outcome for the wire.
    /// Never fails: an error is a response too.
    pub async fn call(&self, request_id: u64, op_code: u32, payload: Vec<u8>) -> Envelope {
        let result = match Op::from_code(op_code) {
            Some(op) => self.backend.call(op, payload).await,
            None => Err(CoreError::new(
                ErrorCode::UnknownOp,
                format!("op {op_code}"),
            )),
        };
        match result {
            Ok(value) => Envelope::Response {
                id: request_id,
                ok: Some(value),
                err: None,
            },
            Err(err) => Envelope::Response {
                id: request_id,
                ok: None,
                err: Some(err),
            },
        }
    }

    /// Listen for events.
    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.backend.subscribe()
    }

    /// Redeem a surface token from a reply.
    pub fn take_surface(&self, token: u64) -> Option<Box<dyn RetainedSurface>> {
        self.backend.take_surface(token)
    }
}

#[cfg(test)]
mod tests;
