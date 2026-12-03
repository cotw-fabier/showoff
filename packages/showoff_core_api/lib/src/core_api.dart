import 'annot.dart';
import 'dto.dart';

/// The ShowOff core, as a front-end sees it.
///
/// Every method is asynchronous and none blocks the UI thread. Failures are
/// [CoreException]s. The op each method maps to is named in its comment; the
/// tables are in `docs/notes/WAVE_20261130153507.md` and, for recording,
/// `docs/notes/WAVE_20261130195709.md`, for the video editor and export
/// `docs/notes/WAVE_20261130221546.md`, for import, storyboards, voiceover
/// and narration `docs/notes/WAVE_20261201002821.md`, for shows and angles
/// `docs/notes/WAVE_20261201054417.md`, for live annotation
/// `docs/notes/WAVE_20261201065826.md`.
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
  /// override the after-capture settings when given, [cursor] overrides
  /// [Settings.stillCursor] (the system pointer in the picture), [edit]
  /// [Settings.openEditorAfterStill] and [copyText]
  /// [Settings.stillCopyText] (the text read from the picture goes on the
  /// clipboard in place of the picture when some is found, whatever
  /// [copy] says; with none found [copy] applies as usual). Every
  /// front-end then receives [LibraryChanged] and [CaptureFinished] (then
  /// [UiRequested] `editor.open` when [edit] resolves true), or
  /// [CaptureFailed].
  Future<CaptureItem> take(
    CaptureTarget target, {
    bool? copy,
    bool? save,
    bool? cursor,
    bool? edit,
    bool? copyText,
  });

  /// `capture.text`: reads the text in a fresh capture of [target] (not
  /// kept: nothing goes into the library, no file is saved, no capture
  /// event is sent; a region is remembered as the last region) or in the
  /// library still [id]. Give exactly one of them, else `invalid_argument`.
  /// With [copy] (the default) the text is put on the clipboard when some
  /// is found. `unsupported` where the platform cannot read text,
  /// `not_found` for an unknown [id], `invalid_argument` for an item that
  /// is not a still.
  Future<CaptureTextResult> captureText({
    CaptureTarget? target,
    String? id,
    bool copy = true,
  });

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

  /// `record.start` (91): starts recording [target]. [mic], [systemAudio],
  /// [countdownS], [cursor] ([Settings.recordCursor]: whether the edit draws
  /// the pointer) and [edit] ([Settings.openEditorAfterRecording]) override
  /// the settings when given. Every front-end then receives
  /// [RecordStateChanged]; if it cannot start, [RecordFailed]. `busy` while
  /// one is running, `disk_full` under 2 GB free, `permission_denied`
  /// without Screen Recording. It turns [recordMeter] off.
  Future<RecordingState> recordStart(
    CaptureTarget target, {
    bool? mic,
    bool? systemAudio,
    int? countdownS,
    bool? cursor,
    bool? edit,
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

  /// `record.meter` (101): with [on], opens the chosen microphone (nothing
  /// is kept) and sends its level as [RecordLevels]; ask again within 60 s
  /// to keep it on. Off with `on: false`, at [recordStart], or 60 s after
  /// the last ask. `permission_denied`, with nothing opened, when the
  /// microphone is not allowed. While a recording runs it opens nothing.
  Future<void> recordMeter({required bool on});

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

  /// `library.import` (56): copies image and video files at [paths] into
  /// the library, off the core's request thread, and replies once all are
  /// done. [ImportProgress] events follow the copy; every front-end then
  /// receives [LibraryChanged] `imported` per item. Files that cannot be
  /// imported are listed in [ImportResult.failed] (`unsupported_format`,
  /// `too_large`, `not_found`, `io`), not thrown. With [openIn] the items
  /// are also added to that video session, as [videoAddMedia].
  Future<ImportResult> libraryImport(List<String> paths, {int? openIn});

  /// `storyboard.create` (140): a storyboard of the library items [ids]
  /// (stills and videos) as slides in order, their files copied into its
  /// bundle. Open it with [videoOpen]. `not_found` for an unknown id,
  /// `invalid_argument` for a storyboard among [ids] or none at all.
  Future<CaptureItem> storyboardCreate(List<String> ids, {String? title});

  /// `video.add_media` (141): adds the library items [ids] to the session:
  /// as slides at [atIndex] (the end when null) of a storyboard, copied into
  /// its bundle; at the end of a recording's timeline. One undo step.
  Future<VideoState> videoAddMedia(
    int session,
    List<String> ids, {
    int? atIndex,
  });

  /// `voice.start` (145): plays the program from [atUs] (the playhead when
  /// null) less [prerollMs] (the setting when null) and records the mic from
  /// [atUs]; it stops by itself at [outUs]. [VoiceStateChanged] events
  /// follow. `busy` while a take or a pass runs, `permission_denied`
  /// without the Microphone permission, `no_microphone` with no input.
  Future<VoiceState> voiceStart(
    int session, {
    int? atUs,
    int? outUs,
    int? prerollMs,
  });

  /// `voice.stop` (146): ends the take and places it on the voice track
  /// (overwrite, one undo step). The reply is full.
  Future<VideoState> voiceStop(int session);

  /// `voice.cancel` (147): ends the take and places nothing.
  Future<VideoState> voiceCancel(int session);

  /// `narrate.start` (150): starts a narration pass over the storyboard
  /// session, presenting into the external texture [texture], after
  /// [countdownS] seconds (3 when null; 0 at once). [NarrateStateChanged]
  /// events follow. `invalid_argument` for a recording's session or a
  /// storyboard with no slides; `busy`, `permission_denied`,
  /// `no_microphone` as [voiceStart].
  Future<NarrateState> narrateStart(
    int session,
    int texture, {
    int? countdownS,
  });

  /// `narrate.next` (151): the next slide; at the last slide it ends the
  /// pass as [narrateStop] does (the reply's state is then `stopping`).
  Future<NarrateState> narrateNext(int session);

  /// `narrate.prev` (152): the slide before (a revisit; the first stays).
  Future<NarrateState> narratePrev(int session);

  /// `narrate.annot` (153): a drawing command on the current slide, in its
  /// pixels. Calls with the same [gesture] number are one stroke.
  Future<NarrateAnnotReply> narrateAnnot(
    int session,
    EditCommand command, {
    int? gesture,
  });

  /// `narrate.clear` (154): every live annotation leaves now.
  Future<NarrateState> narrateClear(int session);

  /// `narrate.pause` (155): stops the mic and the clock; no gap is left.
  Future<NarrateState> narratePause(int session);

  /// `narrate.resume` (156).
  Future<NarrateState> narrateResume(int session);

  /// `narrate.stop` (157): ends the pass and replaces the timeline with it
  /// as one undo step (a pass under 1 s is discarded). The reply is full.
  Future<VideoState> narrateStop(int session);

  /// `narrate.cancel` (158): ends the pass, changes nothing and deletes the
  /// mic file.
  Future<VideoState> narrateCancel(int session);

  /// `narrate.hit_test` (159): the live annotations under [point] on the
  /// current slide (its pixels), topmost first.
  Future<List<int>> narrateHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  });

  /// `video.angles_attach` (125): renders every angle of a show at the
  /// playhead into the external texture [texture], as a grid [width]
  /// pixels wide (960 when null), on seek and up to 15 times a second while
  /// playing. A show with no live source gets an empty grid;
  /// `invalid_argument` for a document that is not a show.
  Future<AnglesInfo> videoAnglesAttach(int session, int texture, {int? width});

  /// `video.angles_detach` (126): stops the angle grid.
  Future<void> videoAnglesDetach(int session);

  /// `show.create` (160): a show whose scenes are the library items [ids]
  /// (stills become slide scenes, videos clip scenes; their files copied
  /// into its bundle). [ids] may be empty. `not_found` for an unknown id,
  /// `invalid_argument` for a storyboard or show among them.
  Future<CaptureItem> showCreate(List<String> ids, {String? title});

  /// `show.get` (161): the plan, with each scene's availability resolved
  /// now. `not_found` for an unknown id, `invalid_argument` for an item
  /// that is not a show.
  Future<ShowInfo> showGet(String id);

  /// `show.edit` (162): applies [command] to the plan and saves it.
  /// `invalid_argument` for a command the plan refuses (an unknown scene, a
  /// key taken or out of 1 to 9).
  Future<ShowInfo> showEdit(String id, PlanCommand command);

  /// `show.start` (163): counts down [countdownS] seconds (the setting when
  /// null; 0 at once), then records every live source of the show [id] and
  /// the audio, presenting slide and clip scenes into the external texture
  /// [texture], from [scene] (the first when null). [ShowStateChanged]
  /// events follow. `busy` while a recording, show or narration runs;
  /// `source_unavailable` names a live scene that cannot be shown;
  /// `too_many_sources`; `invalid_argument` for a show with no scenes.
  Future<ShowState> showStart(
    String id,
    int texture, {
    int? countdownS,
    String? scene,
  });

  /// `show.switch` (164): puts [scene] on. [hostNs] is the host time of the
  /// key that caused it, which the cut is stamped with.
  Future<ShowState> showSwitch(int show, String scene, {int? hostNs});

  /// `show.next` (165): the next scene (the last stays).
  Future<ShowState> showNext(int show, {int? hostNs});

  /// `show.prev` (166): the scene before (the first stays).
  Future<ShowState> showPrev(int show, {int? hostNs});

  /// `show.annot` (167): a drawing command on the slide or clip scene on
  /// the stage, in its media's pixels. Calls with the same [gesture] number
  /// are one stroke. Refused while a live scene is on.
  Future<ShowAnnotReply> showAnnot(
    int show,
    EditCommand command, {
    int? gesture,
  });

  /// `show.clear` (168): every live annotation leaves now.
  Future<ShowState> showClear(int show);

  /// `show.pause` (169): pauses every source and the clock (no gap is left).
  Future<ShowState> showPause(int show);

  /// `show.resume` (170).
  Future<ShowState> showResume(int show);

  /// `show.marker` (171): drops a marker at the show time now.
  Future<ShowState> showMarker(int show, {String? label});

  /// `show.stop` (172): finishes every source, builds the timeline (one undo
  /// step, replacing an earlier take's) and saves it. Open the item with
  /// [videoOpen]. Every front-end then receives [ShowStateChanged] with no
  /// state and [LibraryChanged] `show_recorded`.
  Future<ShowResult> showStop(int show);

  /// `show.cancel` (173): ends the show, deletes what it recorded and keeps
  /// the plan.
  Future<void> showCancel(int show);

  /// `show.hit_test` (174): the live annotations under [point] on the stage
  /// scene (its media's pixels), topmost first.
  Future<List<int>> showHitTest(
    int show,
    PixelPoint point, {
    double tolerance = 4,
  });

  /// `live.start` (180): starts live annotation over the screen in [mode]
  /// (drawing when null) with [pointer] on, or returns the session already
  /// running. [LiveStateChanged] and [LiveSceneChanged] events follow. Runs
  /// alongside recordings, shows and narration.
  Future<LiveState> liveStart({LiveMode? mode, LivePointer? pointer});

  /// `live.mode` (181): drawing or click-through. Pointing with nothing on
  /// screen and no pointer tool ends the session ([LiveStateChanged] null).
  Future<LiveState> liveMode(LiveMode mode);

  /// `live.tool` (182): changes the given fields: the drawing [tool]
  /// ([LiveTool]), [color], [width], [fade] and the [pointer] tool.
  Future<LiveState> liveTool({
    String? tool,
    AnnotColor? color,
    double? width,
    bool? fade,
    LivePointer? pointer,
  });

  /// `live.gesture` (183): one pointer event of a drawing gesture; the core
  /// builds the object with the current tool (one undo step per gesture).
  Future<LiveGestureReply> liveGesture(LiveGesture gesture);

  /// `live.annot` (184): an annotation command on the live document, in
  /// global points (select, move, remove, a text edit, reorder). Calls
  /// with the same [gesture] number are one undo step.
  Future<LiveAnnotReply> liveAnnot(EditCommand command, {int? gesture});

  /// `live.clear` (185): removes everything on screen.
  Future<LiveState> liveClear();

  /// `live.undo` (186).
  Future<LiveState> liveUndo();

  /// `live.redo` (187).
  Future<LiveState> liveRedo();

  /// `live.hit_test` (188): the objects under [point] (global points),
  /// topmost first.
  Future<List<int>> liveHitTest(PixelPoint point, {double tolerance = 4});

  /// `live.pointer` (189): a laser or spotlight sample while a recording or
  /// show keeps them (at most 60 a second).
  Future<void> livePointer(PixelPoint point, int hostNs);

  /// `live.stop` (190): clears the screen, releases the session's keys and
  /// ends live annotation.
  Future<void> liveStop();

  /// `live.scene` (191): everything on screen, for a fresh panel.
  Future<LiveScene> liveScene();

  /// `live.lens` (192): starts or stops the zoom lens's display stream
  /// (on [display], the one under the pointer when null). Frames arrive
  /// through the surface presenter on the reply's token.
  Future<LiveLens> liveLens({required bool on, int? display, int? token});

  /// `ui.request`: asks whichever front-end handles [action] to act. Arrives
  /// at every front-end, this one included, as [UiRequested].
  Future<void> uiRequest(String action, {Map<String, Object?>? args});

  /// Everything the core announces. A broadcast stream.
  Stream<CoreEvent> get events;

  /// Detaches from the core. The instance is unusable afterwards.
  Future<void> close();
}
