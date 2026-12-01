import 'annot.dart';
import 'dto.dart';

/// The ShowOff core, as a front-end sees it.
///
/// Every method is asynchronous and none blocks the UI thread. Failures are
/// [CoreException]s. The op each method maps to is named in its comment; the
/// tables are in `docs/notes/WAVE_20261130153507.md` and, for recording,
/// `docs/notes/WAVE_20261130195709.md`.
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

  /// `ui.request`: asks whichever front-end handles [action] to act. Arrives
  /// at every front-end, this one included, as [UiRequested].
  Future<void> uiRequest(String action, {Map<String, Object?>? args});

  /// Everything the core announces. A broadcast stream.
  Stream<CoreEvent> get events;

  /// Detaches from the core. The instance is unusable afterwards.
  Future<void> close();
}
