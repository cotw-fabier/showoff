import 'annot.dart';
import 'dto.dart';

/// The ShowOff core, as a front-end sees it.
///
/// Every method is asynchronous and none blocks the UI thread. Failures are
/// [CoreException]s. The op each method maps to is named in its comment; the
/// tables are in `docs/notes/WAVE_20261130153507.md` and, for recording,
/// `docs/notes/WAVE_20261130195709.md`, for the video editor and export
/// `docs/notes/WAVE_20261130221546.md`.
///
/// `capture.snapshot` (41) is not here on purpose: its reply is an IOSurface
/// token only Swift can redeem.
abstract interface class CoreApi {
  /// `core.ping`: liveness and version check.
  Future<PingReply> ping();

  /// `core.info`: version and the directories in use.
  Future<CoreInfo> info();

  /// `hotkey.register`: registers a global shortcut. Presses arrive on
  /// [events] as [HotkeyPressed].
  Future<void> registerHotkey(HotkeyBinding binding);

  /// `hotkey.unregister`: removes a global shortcut.
  Future<void> unregisterHotkey(String id);

  /// `settings.get`.
  Future<Settings> getSettings();

  /// `settings.set`: replaces the fields [patch] gives and returns the result.
  /// Every front-end then receives [SettingsChanged].
  Future<Settings> setSettings(SettingsPatch patch);

  /// `permission.status`.
  Future<PermissionStatus> permissionStatus();

  /// `permission.request`: asks macOS for [kind] and returns the state after.
  Future<PermissionStatus> requestPermission(PermissionKind kind);

  /// `capture.content`: the displays and windows that can be captured.
  Future<CaptureContent> captureContent();

  /// `capture.take`: captures [target] into the library. [copy] and [save]
  /// override the after-capture settings when given. Every front-end then
  /// receives [CaptureFinished] and [LibraryChanged], or [CaptureFailed].
  Future<CaptureItem> take(CaptureTarget target, {bool? copy, bool? save});

  /// `library.list`: a page of the library, newest first.
  Future<LibraryPage> libraryList(LibraryQuery query);

  /// `library.get`. `not_found` for an unknown id.
  Future<CaptureItem> libraryGet(String id);

  /// `library.delete`. `not_found` for an unknown id. Every front-end then
  /// receives [LibraryChanged].
  Future<void> libraryDelete(String id);

  /// `library.reveal`: shows the item in Finder.
  Future<void> libraryReveal(String id);

  /// `library.open` (54): opens the item's media in the default app (a
  /// recording in the default player). `not_found` for an unknown id.
  Future<void> libraryOpen(String id);

  /// `library.ack_recovered` (55): clears [CaptureItem.recovered] and returns
  /// the item. Every front-end then receives [LibraryChanged] `updated`.
  /// `not_found` for an unknown id.
  Future<CaptureItem> libraryAckRecovered(String id);

  /// `export.run`: sends an item to the clipboard or a file. For a video,
  /// `clipboard` puts the file (not its bytes) on the pasteboard and `file`
  /// copies the MP4; [ExportRequest.format] and quality do not apply.
  Future<ExportResult> export(ExportRequest request);

  /// `record.prepare` (90): warms the shareable content and the writer so a
  /// following [recordStart] is quick. Idempotent; dropped after 30 s unused.
  Future<void> recordPrepare({CaptureTarget? target});

  /// `record.start` (91): starts recording [target]. [mic], [systemAudio]
  /// and [countdownS] override the settings when given. Every front-end
  /// then receives [RecordStateChanged]; if it cannot start, [RecordFailed].
  /// `busy` while one is running, `disk_full` under 2 GB free,
  /// `permission_denied` without Screen Recording.
  Future<RecordingState> recordStart(
    CaptureTarget target, {
    bool? mic,
    bool? systemAudio,
    int? countdownS,
  });

  /// `record.pause` (92). `not_recording` with none running.
  Future<RecordingState> recordPause();

  /// `record.resume` (93). `not_recording` with none running.
  Future<RecordingState> recordResume();

  /// `record.stop` (94): finishes the file and indexes it. Every front-end
  /// then receives [LibraryChanged] `added`, [RecordFinished] and
  /// [RecordStateChanged] with no state. `not_recording` with none running.
  Future<CaptureItem> recordStop();

  /// `record.discard` (95): ends the recording and removes its bundle (not
  /// to the Trash). `not_recording` with none running.
  Future<void> recordDiscard();

  /// `record.restart` (96): discards and starts again on the same target
  /// and options. `not_recording` with none running.
  Future<RecordingState> recordRestart();

  /// `record.marker` (97): drops a marker now and returns its video time in
  /// ms. `not_recording` with none running.
  Future<int> recordMarker({String? label});

  /// `record.status` (98): the recording, or null when none is running.
  Future<RecordingState?> recordStatus();

  /// `record.set_mic` (99): turns the mic on or off and picks its device
  /// (`Change(null)` follows the system default), while recording.
  /// `not_recording` with none running.
  Future<RecordingState> recordSetMic({bool? enabled, Change<String?>? device});

  /// `audio.devices` (100): the audio inputs. Changes arrive as
  /// [AudioDevicesChanged].
  Future<List<AudioDevice>> audioDevices();

  /// `edit.open` (70): opens the capture [id] for editing, or returns the
  /// session already open on it. The reply is full. `not_found` for an
  /// unknown id, `unsupported` for a video; `engine` if the editing engine
  /// cannot start.
  Future<EditState> editOpen(String id);

  /// `edit.apply` (71): applies [command]. Calls with the same [gesture]
  /// number, one after another, share one undo step and their replies leave
  /// out the document. `invalid_argument` for a command the document
  /// refuses (an unknown object, an index out of range, a crop off the
  /// image); `not_found` for an unknown session.
  Future<EditState> editApply(int session, EditCommand command, {int? gesture});

  /// `edit.end_gesture` (72): ends the current gesture. The reply is full.
  Future<EditState> editEndGesture(int session);

  /// `edit.undo` (73). The reply is full.
  Future<EditState> editUndo(int session);

  /// `edit.redo` (74). The reply is full.
  Future<EditState> editRedo(int session);

  /// `edit.attach_texture` (75): presents the session's picture into the
  /// external texture [texture] (from the `showoff/texture` channel), now and
  /// after every change.
  Future<void> editAttachTexture(int session, int texture);

  /// `edit.close` (76): flushes the document, renders the edited image and
  /// thumbnail, and returns the item as it is now. Every front-end then
  /// receives [EditClosed] and, for an edited capture, [LibraryChanged].
  Future<CaptureItem> editClose(int session);

  /// `edit.hit_test` (77): the objects under [point] (base-image pixels),
  /// topmost first, with [tolerance] pixels of slack.
  Future<List<int>> editHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  });

  /// `edit.revert` (78): back to the capture as taken (no objects, no crop),
  /// as one undoable step. The reply is full.
  Future<EditState> editRevert(int session);

  /// `video.open` (110): opens the recording [id] in a video edit session,
  /// or returns the session already open on it. The reply is full.
  /// `not_found` for an unknown id, `invalid_argument` for a still.
  Future<VideoState> videoOpen(String id);

  /// `video.apply` (111): applies [command]. Calls with the same [gesture]
  /// number, one after another, share one undo step and their replies leave
  /// out the document. `invalid_argument` for a command the document
  /// refuses; `not_found` for an unknown session.
  Future<VideoState> videoApply(
    int session,
    VideoCommand command, {
    int? gesture,
  });

  /// `video.end_gesture` (112). The reply is full.
  Future<VideoState> videoEndGesture(int session);

  /// `video.undo` (113). The reply is full.
  Future<VideoState> videoUndo(int session);

  /// `video.redo` (114). The reply is full.
  Future<VideoState> videoRedo(int session);

  /// `video.attach_texture` (115): presents the session's frames into the
  /// external texture [texture], now and on every change and frame.
  Future<void> videoAttachTexture(int session, int texture);

  /// `video.close` (116): flushes the document, renders a poster and
  /// thumbnail, and returns the item. Every front-end then receives
  /// [VideoClosed] and [LibraryChanged] `updated`.
  Future<CaptureItem> videoClose(int session);

  /// `video.hit_test` (117): the annotations visible at the playhead under
  /// [point] (source pixels), topmost first.
  Future<List<int>> videoHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  });

  /// `video.revert` (118): back to the fresh document, as one undoable step.
  Future<VideoState> videoRevert(int session);

  /// `video.play` (119): plays at [rate] (1; -8 to 8). [VideoPlayhead]
  /// events follow, about 30 a second.
  Future<VideoState> videoPlay(int session, {double? rate});

  /// `video.pause` (120).
  Future<VideoState> videoPause(int session);

  /// `video.seek` (121): replies once the frame at [atUs] is on screen.
  /// [scrub] allows a nearby key frame while dragging.
  Future<VideoState> videoSeek(int session, int atUs, {bool scrub = false});

  /// `video.step` (122): moves the playhead by [frames] (negative: back).
  Future<VideoState> videoStep(int session, int frames);

  /// `video.waveform` (123): [buckets] peaks (0 to 1) over [track]'s
  /// timeline length.
  Future<List<double>> videoWaveform(int session, int track, int buckets);

  /// `video.filmstrip` (124): [count] frames over the timeline, PNGs
  /// [heightPx] high in a cache directory.
  Future<List<FilmstripFrame>> videoFilmstrip(
    int session,
    int count,
    int heightPx,
  );

  /// `export.presets` (130): the built-in presets, then the user's.
  Future<List<ExportPreset>> exportPresets();

  /// `export.preset_save` (131): saves [preset] (a new one when it has no
  /// id) and returns it with its id.
  Future<ExportPreset> exportPresetSave(ExportPreset preset);

  /// `export.preset_delete` (132). Built-ins refuse with `invalid_argument`;
  /// `not_found` for an unknown id.
  Future<void> exportPresetDelete(String id);

  /// `export.enqueue` (133): queues an export. [ExportProgress] events
  /// follow.
  Future<ExportJob> exportEnqueue(ExportEnqueue request);

  /// `export.jobs` (134): this launch's jobs, oldest first.
  Future<List<ExportJob>> exportJobs();

  /// `export.cancel` (135). `job_not_found` for an unknown job.
  Future<ExportJob> exportCancel(int job);

  /// `export.retry` (136): queues a failed or cancelled job again, as a new
  /// job.
  Future<ExportJob> exportRetry(int job);

  /// `export.remove` (137): removes a queued or finished job; a running one
  /// must be cancelled first (`invalid_argument`).
  Future<void> exportRemove(int job);

  /// `ui.request`: asks whichever front-end handles [action] to act. Arrives
  /// at every front-end, this one included, as [UiRequested].
  Future<void> uiRequest(String action, {Map<String, Object?>? args});

  /// Everything the core announces. A broadcast stream.
  Stream<CoreEvent> get events;

  /// Detaches from the core. The instance is unusable afterwards.
  Future<void> close();
}
