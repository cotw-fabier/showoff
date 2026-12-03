/// An in-memory [CoreApi] for widget tests and UI work.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:showoff_core_api/showoff_core_api.dart';

import 'src/edit_session.dart';
import 'src/png.dart';
import 'src/video_session.dart';

export 'src/edit_session.dart' show EditCall, FakeEditSession;
export 'src/video_session.dart'
    show
        FakeVideoSession,
        VideoCall,
        applyVideoCommand,
        fakeFrameUs,
        fakeVideoFps,
        freshShowDocument,
        freshStoryboardDocument,
        freshVideoDocument,
        showSceneMedia;

part 'src/m4.dart';
part 'src/m5.dart';
part 'src/m6.dart';
part 'src/recording.dart';

/// A core that lives in Dart.
///
/// It keeps a library of small real PNG files in a temp directory (so
/// thumbnails load as files, as they do from the real core), settings, and
/// permissions tests can set. Tests drive it with [press], [addItem],
/// [addRecovered], [advanceRecording], [endRecording], [setAudioInputs] and
/// the public fields, and read back what the UI asked for from [clipboard],
/// [revealed], [opened], [exported] and [uiRequests].
///
/// A fake recording does not capture anything: it keeps time, announces its
/// state and made-up levels, and finishes into a video item whose
/// `recording.mp4` is an empty file.
class FakeCore implements CoreApi {
  /// Creates a core with an empty library.
  ///
  /// Files go under [dataDir], or a new temp directory that [close] removes.
  /// With [recordTimers] a recording advances by itself on real timers
  /// (levels about 15 times a second, state once a second), as for UI work;
  /// without, tests move it on with [advanceRecording].
  FakeCore({
    Directory? dataDir,
    DateTime Function()? clock,
    this.recordTimers = false,
    this.videoTimers = false,
  }) : _ownsDir = dataDir == null,
       _dir = dataDir ?? Directory.systemTemp.createTempSync('showoff-fake-'),
       _clock = clock ?? DateTime.now {
    _settings = Settings(
      primaryShortcut: 'cmd+shift+2',
      copyAfterCapture: true,
      saveAfterCapture: false,
      showThumbnail: true,
      stillFormat: StillFormat.png,
      jpegQuality: 90,
      exportDir: '${_dir.path}/Exports',
      libraryDir: '${_dir.path}/Library',
      retentionDays: null,
    );
  }

  /// Creates a core whose library already holds [count] captures, the newest
  /// an hour old and each an hour older than the one before. Every fifth is a
  /// video.
  factory FakeCore.seeded({
    int count = 12,
    Directory? dataDir,
    DateTime Function()? clock,
  }) {
    final core = FakeCore(dataDir: dataDir, clock: clock);
    final now = core._clock();
    for (var i = count - 1; i >= 0; i--) {
      final (app, title) = _seedSources[i % _seedSources.length];
      final video = i % 5 == 4;
      core._insert(
        title: '$app: $title',
        kind: video ? CaptureKind.video : CaptureKind.still,
        source: CaptureSource(kind: 'window', app: app, windowTitle: title),
        created: now.subtract(Duration(hours: i + 1)),
        durationMs: video ? 7000 + i * 9000 : null,
      );
    }
    return core;
  }

  static const _seedSources = [
    ('Safari', 'Flutter documentation'),
    ('Xcode', 'AppDelegate.swift'),
    ('Terminal', 'cargo test'),
    ('Finder', 'Pictures'),
    ('Keynote', 'Quarterly review'),
    ('Mail', 'Inbox'),
    ('Preview', 'Floor plan.pdf'),
  ];

  static const _colours = [
    0x4f6bed, 0x2d9d78, 0xd9730d, 0xb5446e, 0x6b5fc7, 0x2a8fb5, 0x8a8f98, //
  ];

  final bool _ownsDir;
  final Directory _dir;
  final DateTime Function() _clock;
  final _events = StreamController<CoreEvent>.broadcast();
  final _hotkeys = <String, String>{};
  final _items = <CaptureItem>[]; // newest first
  late Settings _settings;
  var _nextId = 1;

  /// The Screen Recording permission. `take` and `record.start` fail with
  /// `permission_denied` unless it is granted.
  Permission screenRecording = Permission.granted;

  /// The Microphone permission. Unless it is granted a recording runs
  /// without the mic.
  Permission microphone = Permission.granted;

  /// The Input Monitoring permission. Unless it is granted a recording
  /// writes the cursor only: no clicks and no keys.
  Permission inputMonitoring = Permission.granted;

  /// What [requestPermission] changes the permission asked for to, as if the
  /// user had answered the system prompt that way.
  Permission permissionAfterRequest = Permission.granted;

  /// Every `permission.request`, oldest first.
  final permissionRequests = <PermissionKind>[];

  /// Whether a recording runs on real timers (see the constructor).
  final bool recordTimers;

  /// Whether playback and exports run on real timers: the playhead moves
  /// about 30 times a second while playing and export jobs progress about 4
  /// times a second, as for UI work. Without, tests move them on with
  /// [advanceVideo] and [advanceExports].
  final bool videoTimers;

  /// When set, `record.start` fails with `disk_full`.
  bool diskFull = false;

  /// Ids opened in the default app by `library.open`, oldest first.
  final opened = <String>[];

  /// The target of every `record.prepare` (null when none was given).
  final prepared = <CaptureTarget?>[];

  _FakeRecording? _recording;
  Timer? _recordTimer;
  var _levelTick = 0;
  var _audioInputs = const [
    AudioDevice(
      id: 'BuiltInMicrophoneDevice',
      name: 'MacBook Pro Microphone',
      isDefault: true,
      channels: 1,
    ),
    AudioDevice(
      id: 'AppleUSBAudioEngine:Fake:USB Microphone:1',
      name: 'USB Microphone',
      isDefault: false,
      channels: 2,
    ),
  ];

  /// Ids copied to the clipboard by `export.run`, oldest first.
  final clipboard = <String>[];

  /// Ids shown in Finder by `library.reveal`, oldest first.
  final revealed = <String>[];

  /// Paths written by `export.run` to a file, oldest first.
  final exported = <String>[];

  /// Every `ui.request` made, oldest first.
  final uiRequests = <UiRequested>[];

  /// The pointer setting each `capture.take` resolved to, oldest first.
  final stillCursors = <bool>[];

  /// The lines the fake's text recognition finds in any picture.
  List<TextLine> textFound = const [];

  /// Whether this fake platform can read text; when false, `copyText` reads
  /// nothing and `capture.text` is `unsupported`.
  bool textSupported = true;

  /// Text put on the clipboard (`copyText`, `capture.text`), oldest first.
  final copiedTexts = <String>[];

  /// Whether each finished recording's edit draws the pointer, by id.
  final recordingCursors = <String, bool>{};

  /// How many times `record.meter` opened the microphone.
  int meterOpens = 0;

  Timer? _meterTimer;
  bool _meterOn = false;

  /// Whether `record.meter` has the microphone open.
  bool get meterOn => _meterOn;

  /// If set, the next call (of any op but `ping`) fails with it, once.
  CoreException? failNext;

  /// Every edit op received (70 to 78), oldest first.
  final editCalls = <EditCall>[];

  /// The open edit sessions, by session number.
  final sessions = <int, FakeEditSession>{};

  /// Each capture's saved document, by capture id, as `edit.close` (and the
  /// autosave of the real core) leaves it.
  final savedDocuments = <String, AnnotDocument>{};

  var _nextSession = 1;

  /// Every video op received (110 to 124), oldest first.
  final videoCalls = <VideoCall>[];

  /// The open video edit sessions, by session number.
  final videoSessions = <int, FakeVideoSession>{};

  /// Each recording's saved project, by capture id, as `video.close` leaves
  /// it.
  final savedProjects = <String, VideoDocument>{};

  /// The commands applied with `video.apply`, oldest first.
  List<VideoCommand> get appliedVideoCommands => [
    for (final c in videoCalls)
      if (c.command != null) c.command!,
  ];

  /// How long a fake export takes to render.
  Duration exportDuration = const Duration(seconds: 2);

  /// If set, the next export job to start fails with this message.
  String? failNextExport;

  /// Whether recordings opened from now on report a drawable cursor. When
  /// false, or when the recording has no input track, `cursor_available` is
  /// false with a note.
  bool cursorGeometry = true;

  final _userPresets = <ExportPreset>[];
  var _nextPreset = 1;
  final _jobs = <ExportJob>[];
  var _nextJob = 1;
  final _jobElapsed = <int, Duration>{};
  final _editedAt = <String, DateTime>{};
  Timer? _playTimer;
  Timer? _exportTimer;

  /// How long an imported video is taken to be (the fake cannot probe).
  int importVideoMs = 10000;

  /// A pause between imported files, so progress can be seen in UI work.
  Duration importStepDelay = Duration.zero;

  /// What the last kept narration pass recorded, for tests.
  NarrationTake? lastNarration;

  final _storyboards = <String, VideoDocument>{};
  _FakeVoice? _voice;
  _FakeNarration? _narration;
  var _voiceTakes = 0;
  Timer? _m4Timer;

  final _shows = <String, ShowPlan>{};
  final _showFresh = <String, VideoDocument>{};
  _FakeShow? _show;
  var _nextShow = 1;
  Timer? _m5Timer;
  _FakeLive? _live;

  /// Window ids taken as closed: a window scene on one is unavailable.
  final closedWindows = <int>{};

  /// Display ids taken as disconnected.
  final removedDisplays = <int>{};

  /// The global shortcuts a show reports it could not register.
  List<String> showHotkeysFailed = const [];

  /// What the last stopped show recorded, for tests.
  ShowTake? lastShowTake;

  /// The texture each session's angle grid renders into.
  final anglesTextures = <int, int>{};

  /// The show session in progress, as `show.state` reports it.
  ShowState? get showState => _show == null ? null : _showState(_show!);

  /// The texture the running show presents into.
  int? get showTexture => _show?.texture;

  /// The live annotations on the running show's stage.
  AnnotDocument? get showLive => _show?.live;

  /// Each show's plan, by id.
  Map<String, ShowPlan> get showPlans => Map.unmodifiable(_shows);

  /// Moves a show on by [elapsed]: the countdown runs down, then the clock
  /// runs (not while paused), announcing `show.state` at each change and
  /// once a second.
  void advanceShow(Duration elapsed) {
    if (_events.isClosed) return;
    _advanceShow(elapsed);
  }

  /// The voiceover take in progress, as `voice.state` reports it.
  VoiceState? get voice => _voice?.state();

  /// The narration pass in progress, as `narrate.state` reports it.
  NarrateState? get narration => _narration?.state();

  /// The texture the running pass presents into.
  int? get narrationTexture => _narration?.texture;

  /// The live annotations of the running pass.
  AnnotDocument? get narrationLive => _narration?.live;

  /// Moves a voiceover take on by [elapsed]: the pre-roll runs down, then
  /// the take records (and stops by itself at its out point), announcing
  /// `voice.state` at each change and 4 times a second.
  void advanceVoice(Duration elapsed) {
    if (_events.isClosed) return;
    _advanceVoice(elapsed);
  }

  /// Moves a narration pass on by [elapsed]: the countdown runs down, then
  /// the clock runs (not while paused), announcing `narrate.state` at each
  /// change and once a second.
  void advanceNarration(Duration elapsed) {
    if (_events.isClosed) return;
    _advanceNarration(elapsed);
  }

  /// The commands applied with `edit.apply`, oldest first.
  List<EditCommand> get appliedCommands => [
    for (final c in editCalls)
      if (c.command != null) c.command!,
  ];

  /// The shortcuts currently registered, id to accelerator.
  Map<String, String> get hotkeys => Map.unmodifiable(_hotkeys);

  /// The library, newest first.
  List<CaptureItem> get items => List.unmodifiable(_items);

  /// The settings now.
  Settings get settings => _settings;

  /// Simulates the user pressing the shortcut registered as [id].
  void press(String id) {
    if (!_hotkeys.containsKey(id)) {
      throw StateError('no shortcut registered as $id');
    }
    _emit(HotkeyPressed(id: id, at: _clock()));
  }

  /// Adds a capture as if another front-end had taken it, and announces
  /// `library.changed`. Newer than everything already there unless [created]
  /// says otherwise.
  CaptureItem addItem({
    String title = 'Display capture',
    CaptureKind kind = CaptureKind.still,
    CaptureSource source = const CaptureSource(kind: 'display', display: 1),
    DateTime? created,
    int? durationMs,
  }) {
    final item = _insert(
      title: title,
      kind: kind,
      source: source,
      created: created ?? _newest(),
      durationMs: durationMs ?? (kind == CaptureKind.video ? 30000 : null),
    );
    _emit(LibraryChanged(reason: LibraryChangeReason.added, id: item.id));
    return item;
  }

  /// Adds a recording as crash recovery at launch leaves it: a video with
  /// `recovered: true`, announced as `library.changed {recovered}`. A
  /// [durationMs] of 0 is a bundle with nothing decodable.
  CaptureItem addRecovered({
    String title = 'Display recording',
    int durationMs = 12000,
    DateTime? created,
  }) {
    final item = _insert(
      title: title,
      kind: CaptureKind.video,
      source: const CaptureSource(kind: 'display', display: 1),
      created: created ?? _newest(),
      durationMs: durationMs,
      recovered: true,
    );
    _emit(LibraryChanged(reason: LibraryChangeReason.recovered, id: item.id));
    return item;
  }

  /// The audio inputs `audio.devices` reports.
  List<AudioDevice> get audioInputs => List.unmodifiable(_audioInputs);

  /// Replaces the audio inputs, as if a device had been plugged in or out or
  /// the default had changed, and announces `audio.devices`.
  void setAudioInputs(List<AudioDevice> inputs) {
    _audioInputs = List.of(inputs);
    _emit(AudioDevicesChanged(audioInputs));
  }

  DateTime _newest() {
    final now = _clock();
    if (_items.isEmpty || now.isAfter(_items.first.created)) return now;
    return _items.first.created.add(const Duration(milliseconds: 1));
  }

  String _newId() => 'fake-${(_nextId++).toString().padLeft(4, '0')}';

  CaptureItem _insert({
    required String title,
    required CaptureKind kind,
    required CaptureSource source,
    required DateTime created,
    String? id,
    int widthPx = 320,
    int heightPx = 200,
    double scale = 2,
    int? durationMs,
    bool recovered = false,
    RecordTracks? tracks,
    List<int>? markers,
    List<int>? mediaBytes,
    String? mediaName,
    (String, List<int>)? original,
    int? slides,
    int? scenes,
    String? thumbFrom,
  }) {
    id ??= _newId();
    final n = int.tryParse(id.split('-').last) ?? 0;
    final bundle = Directory('${_settings.libraryDir}/$id.showoff')
      ..createSync(recursive: true);
    final colour = _colours[n % _colours.length];
    final media = mediaBytes ?? encodePng(width: 320, height: 200, rgb: colour);
    final still = kind == CaptureKind.still;
    final storyboard =
        kind == CaptureKind.storyboard || kind == CaptureKind.show;
    final mediaPath =
        '${bundle.path}/${mediaName ?? switch (kind) {
              CaptureKind.still => 'capture.png',
              CaptureKind.video => 'recording.mp4',
              CaptureKind.storyboard || CaptureKind.show => 'poster.png',
            }}';
    // A fake video has no real media; its thumbnail is all there is to see.
    File(mediaPath).writeAsBytesSync(
      still || storyboard || mediaBytes != null ? media : const [],
    );
    if (original case (final ext, final bytes)) {
      File('${bundle.path}/original.$ext').writeAsBytesSync(bytes);
    }
    final thumb = thumbFrom != null && File(thumbFrom).existsSync()
        ? File(thumbFrom).readAsBytesSync()
        : encodePng(width: 96, height: 60, rgb: colour);
    File('${bundle.path}/thumb.png').writeAsBytesSync(thumb);
    final item = CaptureItem(
      id: id,
      kind: kind,
      // Whole milliseconds, as the wire carries.
      created: DateTime.fromMillisecondsSinceEpoch(
        created.millisecondsSinceEpoch,
      ),
      widthPx: widthPx,
      heightPx: heightPx,
      scale: scale,
      title: title,
      source: source,
      bundlePath: bundle.path,
      mediaPath: mediaPath,
      sourcePath: mediaPath,
      thumbPath: '${bundle.path}/thumb.png',
      edited: false,
      bytes: media.length + thumb.length,
      durationMs: still || (kind == CaptureKind.show && durationMs == null)
          ? null
          : durationMs ?? 0,
      recovered: recovered,
      tracks: still || storyboard
          ? null
          : tracks ??
                const RecordTracks(systemAudio: true, mic: false, input: true),
      markers: still || storyboard ? null : markers ?? const [],
      slides: kind == CaptureKind.storyboard ? slides ?? 0 : null,
      scenes: kind == CaptureKind.show ? scenes ?? 0 : null,
    );
    _items
      ..add(item)
      ..sort((a, b) => b.created.compareTo(a.created));
    return item;
  }

  void _emit(CoreEvent event) {
    if (!_events.isClosed) _events.add(event);
  }

  void _enter() {
    if (_events.isClosed) {
      throw const CoreException(CoreErrorCode.internal, 'core is closed');
    }
    final fail = failNext;
    if (fail != null) {
      failNext = null;
      throw fail;
    }
  }

  CaptureItem _find(String id) => _items.firstWhere(
    (i) => i.id == id,
    orElse: () => throw CoreException(CoreErrorCode.notFound, 'item $id'),
  );

  static final _key = RegExp(
    r'^[a-z0-9]$|^f([1-9]|1[0-9]|2[0-4])$|^(space|tab|enter|escape|esc|'
    r'backspace|delete|up|down|left|right|home|end|pageup|pagedown)$',
  );
  static const _modifiers = {
    'cmd', 'command', 'super', 'ctrl', 'control', 'alt', 'option', 'shift', //
    'opt', 'meta', //
  };

  static void _checkAccelerator(String accelerator) {
    final parts = accelerator.toLowerCase().split('+');
    final valid =
        parts.isNotEmpty &&
        _key.hasMatch(parts.last) &&
        parts.take(parts.length - 1).every(_modifiers.contains);
    if (!valid) {
      throw CoreException(
        CoreErrorCode.invalidArgument,
        'accelerator "$accelerator"',
      );
    }
  }

  @override
  Future<PingReply> ping() async =>
      const PingReply(version: 'fake', abi: showoffAbiVersion);

  @override
  Future<CoreInfo> info() async {
    _enter();
    return CoreInfo(
      version: 'fake',
      abi: showoffAbiVersion,
      dataDir: _dir.path,
      libraryDir: _settings.libraryDir,
    );
  }

  @override
  Future<void> registerHotkey(HotkeyBinding binding) async {
    _enter();
    _checkAccelerator(binding.accelerator);
    if (_hotkeys.containsKey(binding.id)) {
      throw CoreException(CoreErrorCode.alreadyExists, binding.id);
    }
    _hotkeys[binding.id] = binding.accelerator;
  }

  @override
  Future<void> unregisterHotkey(String id) async {
    _enter();
    if (_hotkeys.remove(id) == null) {
      throw CoreException(CoreErrorCode.notFound, id);
    }
  }

  @override
  Future<Settings> getSettings() async {
    _enter();
    return _settings;
  }

  @override
  Future<Settings> setSettings(SettingsPatch patch) async {
    _enter();
    if (patch.primaryShortcut != null) {
      _checkAccelerator(patch.primaryShortcut!);
    }
    final quality = patch.jpegQuality;
    if (quality != null && (quality < 1 || quality > 100)) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'jpeg_quality');
    }
    final days = patch.retentionDays;
    if (days != null && days < 1) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'retention_days',
      );
    }
    if (patch.exportDir?.isEmpty ?? false) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'export_dir');
    }
    if (patch.libraryDir?.isEmpty ?? false) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'library_dir');
    }
    if (patch.recordFps case final fps? when fps != 30 && fps != 60) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'record_fps');
    }
    if (patch.recordCountdownS case final s? when ![0, 3, 5, 10].contains(s)) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'record_countdown_s',
      );
    }
    if (patch.stillDelayS case final s? when ![0, 3, 5, 10].contains(s)) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'still_delay_s');
    }
    for (final shortcut in [
      patch.shortcutRecordStop,
      patch.shortcutRecordPause,
      patch.shortcutRecordMarker,
      patch.shortcutScreenshotOpen,
      patch.shortcutRecordOpen,
      patch.shortcutTextOpen,
    ]) {
      if (shortcut?.value case final accelerator?) {
        _checkAccelerator(accelerator);
      }
    }
    if (patch.editorCursorSize case final v? when !(v >= 0.5 && v <= 3)) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'editor_cursor_size',
      );
    }
    if (patch.editorCursorSmoothing case final v? when !(v >= 0 && v <= 1)) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'editor_cursor_smoothing',
      );
    }
    if (patch.exportPreset case final id?
        when !_allPresets.any((p) => p.id == id)) {
      throw CoreException(CoreErrorCode.invalidArgument, 'export_preset $id');
    }
    if (patch.slideImageMs case final v? when v < 100 || v > 600000) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'slide_image_ms',
      );
    }
    if (patch.voicePrerollMs case final v? when v < 0 || v > 10000) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'voice_preroll_ms',
      );
    }
    if (patch.showSourceFps case final v? when v < 1 || v > 60) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'show_source_fps',
      );
    }
    if (patch.showCountdownS case final v? when v < 0 || v > 10) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'show_countdown_s',
      );
    }
    if (patch.showHotkeyMods case final m?) {
      final parts = m.toLowerCase().split('+');
      if (m.isEmpty || !parts.every(_modifiers.contains)) {
        throw CoreException(
          CoreErrorCode.invalidArgument,
          'show_hotkey_mods "$m"',
        );
      }
    }
    _checkLiveSettings(patch);
    if (patch.recordMicDevice?.value?.isEmpty ?? false) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'record_mic_device',
      );
    }
    _settings = _withSettings(patch);
    _emit(SettingsChanged(_settings));
    return _settings;
  }

  PermissionStatus get _permissions => PermissionStatus(
    screenRecording: screenRecording,
    microphone: microphone,
    inputMonitoring: inputMonitoring,
  );

  @override
  Future<PermissionStatus> permissionStatus() async {
    _enter();
    return _permissions;
  }

  @override
  Future<PermissionStatus> requestPermission(PermissionKind kind) async {
    _enter();
    permissionRequests.add(kind);
    switch (kind) {
      case PermissionKind.screenRecording:
        screenRecording = permissionAfterRequest;
      case PermissionKind.microphone:
        microphone = permissionAfterRequest;
      case PermissionKind.inputMonitoring:
        inputMonitoring = permissionAfterRequest;
    }
    return _permissions;
  }

  @override
  Future<CaptureContent> captureContent() async {
    _enter();
    return const CaptureContent(
      displays: [
        CaptureDisplay(
          id: 1,
          name: 'Fake Display',
          frame: CoreRect(x: 0, y: 0, w: 1512, h: 982),
          scale: 2,
          main: true,
        ),
      ],
      windows: [
        CaptureWindow(
          id: 100,
          title: 'Flutter documentation',
          app: 'Safari',
          bundleId: 'com.apple.Safari',
          pid: 500,
          frame: CoreRect(x: 120, y: 80, w: 1100, h: 760),
          layer: 0,
          z: 0,
          display: 1,
        ),
      ],
    );
  }

  @override
  Future<CaptureItem> take(
    CaptureTarget target, {
    bool? copy,
    bool? save,
    bool? cursor,
    bool? edit,
    bool? copyText,
  }) async {
    _enter();
    try {
      final (title, source) = _stillSource(target);
      final item = _insert(
        title: title,
        kind: CaptureKind.still,
        source: source,
        created: _newest(),
      );
      stillCursors.add(cursor ?? _settings.stillCursor);
      // The order the real core announces things in: added, the remembered
      // region, then finished.
      _emit(LibraryChanged(reason: LibraryChangeReason.added, id: item.id));
      if (target is RegionTarget) _rememberRegion(target);
      var copied = false;
      int? textLines;
      if ((copyText ?? _settings.stillCopyText) && textSupported) {
        textLines = textFound.length;
        if (textFound.isNotEmpty) {
          copiedTexts.add(_joined(textFound));
          copied = true;
        }
      }
      if (!copied && (copy ?? _settings.copyAfterCapture)) {
        copied = true;
        clipboard.add(item.id);
      }
      String? saved;
      if (save ?? _settings.saveAfterCapture) saved = _exportFile(item, null);
      final openEditor = edit ?? _settings.openEditorAfterStill;
      _emit(
        CaptureFinished(
          item: item,
          copied: copied,
          openedEditor: openEditor,
          textLines: textLines,
          savedPath: saved,
        ),
      );
      if (openEditor) _emitEditorOpen(item.id);
      return item;
    } on CoreException catch (e) {
      _emit(CaptureFailed(code: e.code, message: e.message));
      rethrow;
    }
  }

  @override
  Future<CaptureTextResult> captureText({
    CaptureTarget? target,
    String? id,
    bool copy = true,
  }) async {
    _enter();
    if ((target == null) == (id == null)) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'capture.text: give exactly one of target and id',
      );
    }
    if (target != null) {
      _stillSource(target);
      if (!textSupported) {
        throw const CoreException(CoreErrorCode.unsupported, 'capture.text');
      }
      if (target is RegionTarget) _rememberRegion(target);
    } else {
      final item = _find(id!);
      if (item.kind != CaptureKind.still) {
        throw CoreException(
          CoreErrorCode.invalidArgument,
          'capture.text: $id is not a still',
        );
      }
      if (!textSupported) {
        throw const CoreException(CoreErrorCode.unsupported, 'capture.text');
      }
    }
    final text = _joined(textFound);
    final copied = copy && text.isNotEmpty;
    if (copied) copiedTexts.add(text);
    return CaptureTextResult(
      text: text,
      lines: List.unmodifiable(textFound),
      copied: copied,
    );
  }

  static String _joined(List<TextLine> lines) =>
      lines.map((line) => line.text).join('\n');

  /// What a still of [target] would be, or the error the core gives.
  (String, CaptureSource) _stillSource(CaptureTarget target) {
    if (screenRecording != Permission.granted) {
      throw const CoreException(
        CoreErrorCode.permissionDenied,
        'Screen Recording',
      );
    }
    return switch (target) {
      DisplayTarget(:final display) => (
        'Display capture',
        CaptureSource(kind: 'display', display: display),
      ),
      RegionTarget(:final rect) when rect.w <= 0 || rect.h <= 0 =>
        throw const CoreException(
          CoreErrorCode.invalidArgument,
          'empty region',
        ),
      RegionTarget(:final display, :final rect) => (
        'Region ${rect.w.round()} × ${rect.h.round()}',
        CaptureSource(kind: 'region', display: display),
      ),
      WindowTarget(:final window) when window == 100 => (
        'Safari: Flutter documentation',
        const CaptureSource(
          kind: 'window',
          app: 'Safari',
          windowTitle: 'Flutter documentation',
          display: 1,
        ),
      ),
      WindowTarget(:final window) => throw CoreException(
        CoreErrorCode.notFound,
        'window $window',
      ),
      LastRegionTarget() when _settings.lastRegion == null =>
        throw const CoreException(CoreErrorCode.notFound, 'no last region'),
      LastRegionTarget() => (
        'Region',
        CaptureSource(kind: 'region', display: _settings.lastRegion!.display),
      ),
    };
  }

  /// What the core sends after a capture whose `edit` resolved true.
  void _emitEditorOpen(String id) =>
      _emit(UiRequested(action: UiAction.editorOpen, args: {'id': id}));

  void _rememberRegion(RegionTarget target) {
    final last = _settings.lastRegion;
    if (last != null &&
        last.display == target.display &&
        last.rect == target.rect) {
      return;
    }
    _settings = _withSettings(
      const SettingsPatch(),
      lastRegion: LastRegion(display: target.display, rect: target.rect),
    );
    _emit(SettingsChanged(_settings));
  }

  Settings _withSettings(SettingsPatch patch, {LastRegion? lastRegion}) {
    final s = _settings;
    return Settings(
      primaryShortcut: patch.primaryShortcut ?? s.primaryShortcut,
      copyAfterCapture: patch.copyAfterCapture ?? s.copyAfterCapture,
      saveAfterCapture: patch.saveAfterCapture ?? s.saveAfterCapture,
      showThumbnail: patch.showThumbnail ?? s.showThumbnail,
      stillFormat: patch.stillFormat ?? s.stillFormat,
      jpegQuality: patch.jpegQuality ?? s.jpegQuality,
      exportDir: patch.exportDir ?? s.exportDir,
      libraryDir: patch.libraryDir ?? s.libraryDir,
      retentionDays: patch.keepForever
          ? null
          : patch.retentionDays ?? s.retentionDays,
      lastRegion: lastRegion ?? s.lastRegion,
      recordCodec: patch.recordCodec ?? s.recordCodec,
      recordFps: patch.recordFps ?? s.recordFps,
      recordMic: patch.recordMic ?? s.recordMic,
      recordMicDevice: patch.recordMicDevice == null
          ? s.recordMicDevice
          : patch.recordMicDevice!.value,
      recordSystemAudio: patch.recordSystemAudio ?? s.recordSystemAudio,
      recordCountdownS: patch.recordCountdownS ?? s.recordCountdownS,
      recordClicks: patch.recordClicks ?? s.recordClicks,
      recordKeys: patch.recordKeys ?? s.recordKeys,
      shortcutRecordStop: patch.shortcutRecordStop == null
          ? s.shortcutRecordStop
          : patch.shortcutRecordStop!.value,
      shortcutRecordPause: patch.shortcutRecordPause == null
          ? s.shortcutRecordPause
          : patch.shortcutRecordPause!.value,
      shortcutRecordMarker: patch.shortcutRecordMarker == null
          ? s.shortcutRecordMarker
          : patch.shortcutRecordMarker!.value,
      shortcutScreenshotOpen: patch.shortcutScreenshotOpen == null
          ? s.shortcutScreenshotOpen
          : patch.shortcutScreenshotOpen!.value,
      shortcutRecordOpen: patch.shortcutRecordOpen == null
          ? s.shortcutRecordOpen
          : patch.shortcutRecordOpen!.value,
      shortcutTextOpen: patch.shortcutTextOpen == null
          ? s.shortcutTextOpen
          : patch.shortcutTextOpen!.value,
      stillCopyText: patch.stillCopyText ?? s.stillCopyText,
      openEditorAfterStill:
          patch.openEditorAfterStill ?? s.openEditorAfterStill,
      openEditorAfterRecording:
          patch.openEditorAfterRecording ?? s.openEditorAfterRecording,
      stillDelayS: patch.stillDelayS ?? s.stillDelayS,
      stillCursor: patch.stillCursor ?? s.stillCursor,
      recordCursor: patch.recordCursor ?? s.recordCursor,
      editorCursorSize: patch.editorCursorSize ?? s.editorCursorSize,
      editorCursorSmoothing:
          patch.editorCursorSmoothing ?? s.editorCursorSmoothing,
      editorClickRings: patch.editorClickRings ?? s.editorClickRings,
      editorHideIdleCursor:
          patch.editorHideIdleCursor ?? s.editorHideIdleCursor,
      exportPreset: patch.exportPreset ?? s.exportPreset,
      slideImageMs: patch.slideImageMs ?? s.slideImageMs,
      voicePrerollMs: patch.voicePrerollMs ?? s.voicePrerollMs,
      voiceMuteTrack: patch.voiceMuteTrack ?? s.voiceMuteTrack,
      narrateDisplay: patch.narrateDisplay == null
          ? s.narrateDisplay
          : patch.narrateDisplay!.value,
      showStageDisplay: patch.showStageDisplay == null
          ? s.showStageDisplay
          : patch.showStageDisplay!.value,
      showSourceFps: patch.showSourceFps ?? s.showSourceFps,
      showCountdownS: patch.showCountdownS ?? s.showCountdownS,
      showHotkeyMods: patch.showHotkeyMods ?? s.showHotkeyMods,
      liveDrawShortcut: patch.liveDrawShortcut ?? s.liveDrawShortcut,
      liveFade: patch.liveFade ?? s.liveFade,
      liveFadeHoldMs: patch.liveFadeHoldMs ?? s.liveFadeHoldMs,
      liveFadeOutMs: patch.liveFadeOutMs ?? s.liveFadeOutMs,
      liveColor: patch.liveColor ?? s.liveColor,
      liveWidth: patch.liveWidth ?? s.liveWidth,
      liveLensZoom: patch.liveLensZoom ?? s.liveLensZoom,
      liveLensSize: patch.liveLensSize ?? s.liveLensSize,
      liveSpotlightSize: patch.liveSpotlightSize ?? s.liveSpotlightSize,
      liveKeepInRecording: patch.liveKeepInRecording ?? s.liveKeepInRecording,
    );
  }

  @override
  Future<LibraryPage> libraryList(LibraryQuery query) async {
    _enter();
    final needle = query.query?.trim().toLowerCase() ?? '';
    bool matches(CaptureItem i) {
      if (query.kind != null && i.kind != query.kind) return false;
      if (needle.isEmpty) return true;
      return [
        i.title,
        i.source.app,
        i.source.windowTitle,
      ].any((s) => s != null && s.toLowerCase().contains(needle));
    }

    final all = _items.where(matches).toList();
    return LibraryPage(
      items: all.skip(query.offset).take(query.limit).toList(),
      total: all.length,
    );
  }

  @override
  Future<CaptureItem> libraryGet(String id) async {
    _enter();
    return _find(id);
  }

  @override
  Future<void> libraryDelete(String id) async {
    _enter();
    final item = _find(id);
    _items.remove(item);
    savedDocuments.remove(id);
    for (final s in [...sessions.values.where((s) => s.id == id)]) {
      sessions.remove(s.session);
      _emit(EditClosed(session: s.session, id: id));
    }
    savedProjects.remove(id);
    _storyboards.remove(id);
    for (final s in [...videoSessions.values.where((s) => s.id == id)]) {
      _endM4(s.session);
      videoSessions.remove(s.session);
      _emit(VideoClosed(session: s.session, id: id));
    }
    final bundle = Directory(item.bundlePath);
    if (bundle.existsSync()) bundle.deleteSync(recursive: true);
    _emit(LibraryChanged(reason: LibraryChangeReason.removed, id: id));
  }

  @override
  Future<void> libraryReveal(String id) async {
    _enter();
    revealed.add(_find(id).id);
  }

  @override
  Future<void> libraryOpen(String id) async {
    _enter();
    opened.add(_find(id).id);
  }

  @override
  Future<CaptureItem> libraryAckRecovered(String id) async {
    _enter();
    final before = _find(id);
    if (!before.recovered) return before;
    final item = before.copyWith(recovered: false);
    _items[_items.indexOf(before)] = item;
    _emit(LibraryChanged(reason: LibraryChangeReason.updated, id: id));
    return item;
  }

  String _exportFile(CaptureItem item, ExportRequest? request) {
    final extension = item.kind == CaptureKind.video
        ? 'mp4'
        : (request?.format ?? _settings.stillFormat).name;
    final safe = item.title.replaceAll(RegExp(r'[/:]'), '-');
    final path =
        request?.path ?? '${_settings.exportDir}/$safe ${item.id}.$extension';
    // The fake does not transcode: the bytes are the PNG whatever the format.
    File(path)
      ..parent.createSync(recursive: true)
      ..writeAsBytesSync(File(item.mediaPath).readAsBytesSync());
    exported.add(path);
    return path;
  }

  @override
  Future<ExportResult> export(ExportRequest request) async {
    _enter();
    final item = _find(request.id);
    final quality = request.quality;
    if (quality != null && (quality < 1 || quality > 100)) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'quality');
    }
    final current = _currentExport(item);
    switch (request.destination) {
      case ExportDestination.clipboard
          when item.kind == CaptureKind.video && item.edited && current == null:
        // Decision 12: render with the default preset, then copy.
        _enqueue(
          ExportEnqueue(id: item.id, destination: JobDestination.clipboard),
        );
        return const ExportResult();
      case ExportDestination.clipboard:
        clipboard.add(item.id);
        return const ExportResult();
      case ExportDestination.file when current != null:
        final path =
            request.path ??
            '${_settings.exportDir}/${File(current).uri.pathSegments.last}';
        if (path != current) File(current).copySync(path);
        exported.add(path);
        return ExportResult(path: path);
      case ExportDestination.file:
        return ExportResult(path: _exportFile(item, request));
    }
  }

  FakeEditSession _session(int session) =>
      sessions[session] ??
      (throw CoreException(CoreErrorCode.notFound, 'no edit session $session'));

  EditState _record(
    String op,
    int session,
    EditState Function(FakeEditSession s) run, {
    EditCommand? command,
    int? gesture,
  }) {
    _enter();
    editCalls.add((
      op: op,
      session: session,
      command: command,
      gesture: gesture,
    ));
    final s = _session(session);
    final before = s.revision;
    final state = run(s);
    if (s.revision != before) {
      _emit(
        EditChanged(
          session: session,
          revision: s.revision,
          canUndo: s.canUndo,
          canRedo: s.canRedo,
        ),
      );
    }
    return state;
  }

  @override
  Future<EditState> editOpen(String id) async {
    _enter();
    editCalls.add((op: 'edit.open', session: 0, command: null, gesture: null));
    final item = _find(id);
    if (item.kind != CaptureKind.still) {
      throw CoreException(CoreErrorCode.unsupported, '$id is a video');
    }
    final open = sessions.values.where((s) => s.id == id).firstOrNull;
    if (open != null) return open.state();
    final session = FakeEditSession(
      _nextSession++,
      id,
      savedDocuments[id] ??
          AnnotDocument.empty(item.widthPx, item.heightPx, item.scale),
    );
    sessions[session.session] = session;
    return session.state();
  }

  @override
  Future<EditState> editApply(
    int session,
    EditCommand command, {
    int? gesture,
  }) async => _record(
    'edit.apply',
    session,
    (s) => s.apply(command, gesture),
    command: command,
    gesture: gesture,
  );

  @override
  Future<EditState> editEndGesture(int session) async =>
      _record('edit.end_gesture', session, (s) => s.endGesture());

  @override
  Future<EditState> editUndo(int session) async =>
      _record('edit.undo', session, (s) => s.undo());

  @override
  Future<EditState> editRedo(int session) async =>
      _record('edit.redo', session, (s) => s.redo());

  @override
  Future<EditState> editRevert(int session) async =>
      _record('edit.revert', session, (s) => s.revert());

  @override
  Future<void> editAttachTexture(int session, int texture) async {
    _record('edit.attach_texture', session, (s) {
      s.texture = texture;
      return s.state(full: false);
    });
  }

  @override
  Future<List<int>> editHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    _enter();
    if (!point.x.isFinite || !point.y.isFinite || !tolerance.isFinite) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'edit.hit_test: the point and the tolerance must be finite',
      );
    }
    editCalls.add((
      op: 'edit.hit_test',
      session: session,
      command: null,
      gesture: null,
    ));
    return _session(session).hitTest(point, tolerance < 0 ? 0 : tolerance);
  }

  @override
  Future<CaptureItem> editClose(int session) async {
    _enter();
    editCalls.add((
      op: 'edit.close',
      session: session,
      command: null,
      gesture: null,
    ));
    final s = _session(session);
    sessions.remove(session);
    final before = _find(s.id);
    final edited = s.document.hasEdits;
    savedDocuments[s.id] = s.document;
    if (s.revision == 0 && !before.edited) {
      _emit(EditClosed(session: session, id: s.id));
      return before;
    }
    File(
      '${before.bundlePath}/document.json',
    ).writeAsStringSync(jsonEncode(s.document.toJson()));
    // The fake cannot render: the "edited image" is a copy of the source.
    final editedPath = '${before.bundlePath}/edited.png';
    if (edited) {
      File(before.sourcePath).copySync(editedPath);
    } else if (File(editedPath).existsSync()) {
      File(editedPath).deleteSync();
    }
    final item = before.copyWith(
      mediaPath: edited ? editedPath : before.sourcePath,
      edited: edited,
    );
    _items[_items.indexOf(before)] = item;
    _emit(LibraryChanged(reason: LibraryChangeReason.updated, id: item.id));
    _emit(EditClosed(session: session, id: s.id));
    return item;
  }

  // Recording.

  /// The recording in progress, as `record.status` would report it.
  RecordingState? get recording => _recording?.state(_audioInputs);

  _FakeRecording _running() =>
      _recording ??
      (throw const CoreException(
        CoreErrorCode.notRecording,
        'no recording is running',
      ));

  RecordingState _announce() {
    final state = _running().state(_audioInputs);
    _emit(RecordStateChanged(state));
    return state;
  }

  @override
  Future<void> recordPrepare({CaptureTarget? target}) async {
    _enter();
    prepared.add(target);
  }

  @override
  Future<RecordingState> recordStart(
    CaptureTarget target, {
    bool? mic,
    bool? systemAudio,
    int? countdownS,
    bool? cursor,
    bool? edit,
  }) async {
    _enter();
    _meterOff();
    try {
      return _start(target, (
        mic: mic,
        systemAudio: systemAudio,
        countdownS: countdownS,
        cursor: cursor,
        edit: edit,
      ));
    } on CoreException catch (e) {
      _emit(RecordFailed(code: e.code, message: e.message));
      rethrow;
    }
  }

  RecordingState _start(
    CaptureTarget target,
    ({bool? mic, bool? systemAudio, int? countdownS, bool? cursor, bool? edit})
    options,
  ) {
    if (_recording != null || _show != null) {
      throw const CoreException(CoreErrorCode.busy, 'already recording');
    }
    if (screenRecording != Permission.granted) {
      throw const CoreException(
        CoreErrorCode.permissionDenied,
        'Screen Recording',
      );
    }
    if (diskFull) {
      throw const CoreException(CoreErrorCode.diskFull, 'under 2 GB free');
    }
    final countdown = options.countdownS ?? _settings.recordCountdownS;
    if (countdown < 0 || countdown > 60) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'countdown_s');
    }
    final (title, source, rect) = switch (target) {
      DisplayTarget(:final display) => (
        'Display recording',
        CaptureSource(kind: 'display', display: display),
        const CoreRect(x: 0, y: 0, w: 1512, h: 982),
      ),
      RegionTarget(:final rect) when rect.w <= 0 || rect.h <= 0 =>
        throw const CoreException(
          CoreErrorCode.invalidArgument,
          'empty region',
        ),
      RegionTarget(:final display, :final rect) => (
        'Region recording ${rect.w.round()} × ${rect.h.round()}',
        CaptureSource(kind: 'region', display: display),
        rect,
      ),
      WindowTarget(:final window) when window == 100 => (
        'Safari: Flutter documentation',
        const CaptureSource(
          kind: 'window',
          app: 'Safari',
          windowTitle: 'Flutter documentation',
          display: 1,
        ),
        const CoreRect(x: 120, y: 80, w: 1100, h: 760),
      ),
      WindowTarget(:final window) => throw CoreException(
        CoreErrorCode.notFound,
        'window $window',
      ),
      LastRegionTarget() when _settings.lastRegion == null =>
        throw const CoreException(CoreErrorCode.notFound, 'no last region'),
      LastRegionTarget() => (
        'Region recording',
        CaptureSource(kind: 'region', display: _settings.lastRegion!.display),
        _settings.lastRegion!.rect,
      ),
    };
    final id = _newId();
    final bundle = Directory('${_settings.libraryDir}/$id.showoff')
      ..createSync(recursive: true);
    File('${bundle.path}/recording.mp4').writeAsBytesSync(const []);
    final wantMic = options.mic ?? _settings.recordMic;
    final clicks =
        _settings.recordClicks && inputMonitoring == Permission.granted;
    _recording = _FakeRecording(
      id: id,
      target: target,
      title: title,
      source: source,
      widthPx: (rect.w * 2).round(),
      heightPx: (rect.h * 2).round(),
      started: _clock(),
      bundle: bundle,
      micEnabled: wantMic && microphone == Permission.granted,
      micDevice: _settings.recordMicDevice,
      systemAudio: options.systemAudio ?? _settings.recordSystemAudio,
      clicks: clicks,
      keys: _settings.recordKeys && inputMonitoring == Permission.granted,
      countdownS: countdown,
      options: options,
    );
    if (recordTimers) {
      _recordTimer = Timer.periodic(
        _levelInterval,
        (_) => advanceRecording(_levelInterval),
      );
    }
    return _announce();
  }

  static const _levelInterval = Duration(milliseconds: 66);

  /// Moves the recording on by [time]: the countdown runs down, then
  /// recorded time adds up (not while paused). Announces `record.levels`
  /// while recording or paused, and `record.state` when the phase changes or
  /// a whole second of recorded time passes. Does nothing with no recording.
  void advanceRecording(Duration time) {
    final r = _recording;
    if (r == null || _events.isClosed) return;
    var ms = time.inMilliseconds;
    var changed = false;
    if (r.phase == RecordingPhase.countdown) {
      final left = r.countdownMs! - ms;
      if (left > 0) {
        final second = (r.countdownMs! + 999) ~/ 1000 != (left + 999) ~/ 1000;
        r.countdownMs = left;
        if (second) _announce();
        return;
      }
      r
        ..phase = RecordingPhase.recording
        ..countdownMs = null;
      ms = -left;
      changed = true;
    }
    if (r.phase == RecordingPhase.recording) {
      final before = r.elapsedMs ~/ 1000;
      r
        ..elapsedMs += ms
        ..bytes += ms * 1200;
      changed = changed || r.elapsedMs ~/ 1000 != before;
    }
    if (r.phase == RecordingPhase.recording ||
        r.phase == RecordingPhase.paused) {
      final t = _levelTick++;
      _emit(
        RecordLevels(
          micDbfs: r.micEnabled ? -30.0 + (t * 7 % 24) : null,
          systemDbfs: r.systemAudio ? -24.0 + (t * 5 % 18) : null,
        ),
      );
    }
    if (changed) _announce();
  }

  /// Ends the recording on its own, as when the recorded window closes, the
  /// display goes away, the disk runs low or the stream fails. The item is
  /// saved as by `record.stop`; [RecordFinished] carries [reason].
  CaptureItem endRecording(RecordEndReason reason) {
    _running();
    return _finish(reason);
  }

  CaptureItem _finish(RecordEndReason reason) {
    final r = _running();
    _recordTimer?.cancel();
    _recordTimer = null;
    r.phase = RecordingPhase.stopping;
    _announce();
    _recording = null;
    final item = _insert(
      id: r.id,
      title: r.title,
      kind: CaptureKind.video,
      source: r.source,
      created: _newest(),
      widthPx: r.widthPx,
      heightPx: r.heightPx,
      durationMs: r.elapsedMs,
      tracks: RecordTracks(
        systemAudio: r.systemAudio,
        mic: r.hadMic,
        input: true,
      ),
      markers: List.unmodifiable(r.markers),
    );
    _emit(LibraryChanged(reason: LibraryChangeReason.added, id: item.id));
    final copied = _settings.copyAfterCapture;
    if (copied) clipboard.add(item.id);
    final saved = _settings.saveAfterCapture ? _exportFile(item, null) : null;
    recordingCursors[item.id] = r.options.cursor ?? _settings.recordCursor;
    final openEditor = r.options.edit ?? _settings.openEditorAfterRecording;
    _emit(
      RecordFinished(
        item: item,
        copied: copied,
        openedEditor: openEditor,
        savedPath: saved,
        reason: reason,
      ),
    );
    if (openEditor) _emitEditorOpen(item.id);
    _emit(const RecordStateChanged(null));
    return item;
  }

  void _drop() {
    final r = _running();
    _recordTimer?.cancel();
    _recordTimer = null;
    _recording = null;
    if (r.bundle.existsSync()) r.bundle.deleteSync(recursive: true);
  }

  @override
  Future<RecordingState> recordPause() async {
    _enter();
    final r = _running();
    if (r.phase != RecordingPhase.recording) return r.state(_audioInputs);
    r.phase = RecordingPhase.paused;
    return _announce();
  }

  @override
  Future<RecordingState> recordResume() async {
    _enter();
    final r = _running();
    if (r.phase != RecordingPhase.paused) return r.state(_audioInputs);
    r.phase = RecordingPhase.recording;
    return _announce();
  }

  @override
  Future<CaptureItem> recordStop() async {
    _enter();
    return _finish(RecordEndReason.stopped);
  }

  @override
  Future<void> recordDiscard() async {
    _enter();
    _drop();
    _emit(const RecordStateChanged(null));
  }

  @override
  Future<RecordingState> recordRestart() async {
    _enter();
    final r = _running();
    _drop();
    return _start(r.target, r.options);
  }

  @override
  Future<int> recordMarker({String? label}) async {
    _enter();
    final r = _running();
    if (r.phase == RecordingPhase.countdown) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'no marker during the countdown',
      );
    }
    r.markers.add(r.elapsedMs);
    _announce();
    return r.elapsedMs;
  }

  @override
  Future<RecordingState?> recordStatus() async {
    _enter();
    return recording;
  }

  @override
  Future<RecordingState> recordSetMic({
    bool? enabled,
    Change<String?>? device,
  }) async {
    _enter();
    final r = _running();
    final uid = device?.value;
    if (uid != null && !_audioInputs.any((d) => d.id == uid)) {
      throw CoreException(CoreErrorCode.notFound, 'audio device $uid');
    }
    if (enabled == true && microphone != Permission.granted) {
      throw const CoreException(CoreErrorCode.permissionDenied, 'Microphone');
    }
    if (enabled != null) r.micEnabled = enabled;
    if (device != null) r.micDevice = uid;
    if (r.micEnabled) r.hadMic = true;
    return _announce();
  }

  @override
  Future<void> recordMeter({required bool on}) async {
    _enter();
    if (!on) {
      _meterOff();
      return;
    }
    if (!_meterOn) {
      if (_recording != null) return;
      if (microphone != Permission.granted) {
        throw const CoreException(
          CoreErrorCode.permissionDenied,
          'record.meter: microphone',
        );
      }
      _meterOn = true;
      meterOpens++;
      _emit(const RecordLevels(micDbfs: -30));
    }
    _meterTimer?.cancel();
    _meterTimer = Timer(const Duration(seconds: 60), _meterOff);
  }

  void _meterOff() {
    _meterTimer?.cancel();
    _meterTimer = null;
    _meterOn = false;
  }

  @override
  Future<List<AudioDevice>> audioDevices() async {
    _enter();
    return audioInputs;
  }

  // Video editing.

  FakeVideoSession _video(int session) =>
      videoSessions[session] ??
      (throw CoreException(
        CoreErrorCode.notFound,
        'no video session $session',
      ));

  VideoState _videoOp(
    String op,
    int session,
    VideoState Function(FakeVideoSession s) run, {
    VideoCommand? command,
    int? gesture,
  }) {
    _enter();
    videoCalls.add((
      op: op,
      session: session,
      command: command,
      gesture: gesture,
    ));
    final s = _video(session);
    final before = s.revision;
    final state = run(s);
    if (s.revision != before) {
      _emit(
        VideoChanged(
          session: session,
          revision: s.revision,
          canUndo: s.canUndo,
          canRedo: s.canRedo,
        ),
      );
    }
    return state;
  }

  @override
  Future<VideoState> videoOpen(String id) async {
    _enter();
    videoCalls.add((
      op: 'video.open',
      session: 0,
      command: null,
      gesture: null,
    ));
    final item = _find(id);
    if (item.kind == CaptureKind.still) {
      throw CoreException(CoreErrorCode.invalidArgument, '$id is a still');
    }
    final open = videoSessions.values.where((s) => s.id == id).firstOrNull;
    if (open != null) return open.state();
    if (item.kind == CaptureKind.show) {
      final saved = savedProjects[id];
      if (saved == null || !saved.isShow) {
        throw CoreException(
          CoreErrorCode.invalidArgument,
          '$id has not been recorded',
        );
      }
      final session = FakeVideoSession(
        _nextSession++,
        id,
        saved,
        fresh: _showFresh[id] ?? saved,
        cursorAvailable: cursorGeometry,
        cursorNote: cursorGeometry
            ? null
            : 'This recording has no capture geometry.',
      );
      videoSessions[session.session] = session;
      return session.state();
    }
    if (item.kind == CaptureKind.storyboard) {
      final fresh =
          _storyboards[id] ??
          freshStoryboardDocument(
            const [],
            imageUs: _settings.slideImageMs * 1000,
          );
      final session = FakeVideoSession(
        _nextSession++,
        id,
        savedProjects[id] ?? fresh,
        fresh: fresh,
        cursorAvailable: false,
        cursorNote: 'Cursor effects need a ShowOff recording.',
      );
      videoSessions[session.session] = session;
      return session.state();
    }
    final fresh = freshVideoDocument(item, _settings);
    final input = item.tracks?.input ?? false;
    final session = FakeVideoSession(
      _nextSession++,
      id,
      savedProjects[id] ?? fresh,
      fresh: fresh,
      cursorAvailable: input && cursorGeometry,
      cursorNote: item.source.isImport
          ? 'Cursor effects need a ShowOff recording.'
          : !input
          ? 'This recording has no input track.'
          : cursorGeometry
          ? null
          : 'This recording has no capture geometry.',
    );
    videoSessions[session.session] = session;
    return session.state();
  }

  @override
  Future<VideoState> videoApply(
    int session,
    VideoCommand command, {
    int? gesture,
  }) async => _videoOp(
    'video.apply',
    session,
    (s) => s.apply(command, gesture),
    command: command,
    gesture: gesture,
  );

  @override
  Future<VideoState> videoEndGesture(int session) async =>
      _videoOp('video.end_gesture', session, (s) => s.endGesture());

  @override
  Future<VideoState> videoUndo(int session) async =>
      _videoOp('video.undo', session, (s) => s.undo());

  @override
  Future<VideoState> videoRedo(int session) async =>
      _videoOp('video.redo', session, (s) => s.redo());

  @override
  Future<VideoState> videoRevert(int session) async =>
      _videoOp('video.revert', session, (s) => s.revert());

  @override
  Future<void> videoAttachTexture(int session, int texture) async {
    _videoOp('video.attach_texture', session, (s) {
      s.texture = texture;
      return s.state(full: false);
    });
  }

  @override
  Future<List<int>> videoHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    _enter();
    if (!point.x.isFinite || !point.y.isFinite || !tolerance.isFinite) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'video.hit_test: the point and the tolerance must be finite',
      );
    }
    videoCalls.add((
      op: 'video.hit_test',
      session: session,
      command: null,
      gesture: null,
    ));
    return _video(session).hitTest(point, tolerance < 0 ? 0 : tolerance);
  }

  @override
  Future<CaptureItem> videoClose(int session) async {
    _enter();
    videoCalls.add((
      op: 'video.close',
      session: session,
      command: null,
      gesture: null,
    ));
    final s = _video(session);
    _endM4(session);
    videoSessions.remove(session);
    _syncPlayTimer();
    final before = _find(s.id);
    // Ids only count up, so compare without them.
    final n = s.fresh.nextId;
    final edited =
        s.document.copyWith(
          nextId: n,
          annotations: s.document.annotations.copyWith(nextId: n),
        ) !=
        s.fresh;
    savedProjects[s.id] = s.document;
    if (s.revision == 0 && !before.edited) {
      _emit(VideoClosed(session: session, id: s.id));
      return before;
    }
    File(
      '${before.bundlePath}/project.json',
    ).writeAsStringSync(jsonEncode(s.document.toJson()));
    if (s.revision > 0) _editedAt[s.id] = _clock();
    var item = before.copyWith(edited: edited, editedAt: _editedAt[s.id]);
    if (before.kind == CaptureKind.show) {
      item = item.copyWith(durationMs: s.document.durationUs ~/ 1000);
    }
    if (before.kind == CaptureKind.storyboard) {
      item = item.copyWith(
        slides: s.document.slides.length,
        durationMs: s.document.durationUs ~/ 1000,
      );
    }
    _items[_items.indexOf(before)] = item;
    _emit(LibraryChanged(reason: LibraryChangeReason.updated, id: item.id));
    _emit(VideoClosed(session: session, id: s.id));
    return item;
  }

  void _announcePlayhead(FakeVideoSession s) => _emit(
    VideoPlayhead(session: s.session, atUs: s.playheadUs, playing: s.playing),
  );

  @override
  Future<VideoState> videoPlay(int session, {double? rate}) async {
    final r = rate ?? 1;
    if (!r.isFinite || r < -8 || r > 8 || r == 0) {
      _enter();
      throw const CoreException(CoreErrorCode.invalidArgument, 'rate');
    }
    final state = _videoOp('video.play', session, (s) {
      // At the end, play starts again from the beginning.
      if (r > 0 && s.playheadUs >= s.durationUs) s.seek(0);
      s
        ..playing = true
        ..rate = r;
      return s.state(full: false);
    });
    _syncPlayTimer();
    return state;
  }

  @override
  Future<VideoState> videoPause(int session) async {
    final state = _videoOp('video.pause', session, (s) {
      final was = s.playing;
      s.playing = false;
      if (was) _announcePlayhead(s);
      return s.state(full: false);
    });
    _syncPlayTimer();
    return state;
  }

  @override
  Future<VideoState> videoSeek(
    int session,
    int atUs, {
    bool scrub = false,
  }) async => _videoOp('video.seek', session, (s) {
    s.seek(atUs);
    _announcePlayhead(s);
    return s.state(full: false);
  });

  @override
  Future<VideoState> videoStep(int session, int frames) async =>
      _videoOp('video.step', session, (s) {
        s
          ..playing = false
          ..seek(s.playheadUs + frames * fakeFrameUs);
        _announcePlayhead(s);
        return s.state(full: false);
      });

  @override
  Future<List<double>> videoWaveform(
    int session,
    int track,
    int buckets,
  ) async {
    _enter();
    final s = _video(session);
    final t = s.document.track(track);
    if (t == null || !t.isAudio) {
      throw CoreException(CoreErrorCode.notFound, 'no audio track $track');
    }
    if (buckets < 0 || buckets > 100000) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'buckets');
    }
    // Made up: a slow swell with a faster ripple, a little different per
    // track, and silence while muted.
    return [
      for (var i = 0; i < buckets; i++)
        t.muted
            ? 0.0
            : (0.35 +
                      0.3 * math.sin(i / 7 + track) +
                      0.2 * math.sin(i * 1.7 + track * 3))
                  .clamp(0.0, 1.0),
    ];
  }

  @override
  Future<List<FilmstripFrame>> videoFilmstrip(
    int session,
    int count,
    int heightPx,
  ) async {
    _enter();
    final s = _video(session);
    if (count < 0 || count > 1000 || heightPx < 1 || heightPx > 1024) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'count or height_px',
      );
    }
    final doc = s.document;
    final width = math.max(
      1,
      (heightPx * doc.outputWidthPx / math.max(1, doc.outputHeightPx)).round(),
    );
    final dir = Directory('${_dir.path}/Cache/filmstrip')
      ..createSync(recursive: true);
    final duration = s.durationUs;
    return [
      for (var i = 0; i < count; i++)
        () {
          final path = '${dir.path}/${s.session}-$heightPx-$i.png';
          File(path).writeAsBytesSync(
            encodePng(
              width: width,
              height: heightPx,
              rgb: _colours[i % _colours.length],
            ),
          );
          return FilmstripFrame(
            tUs: duration * i ~/ math.max(1, count),
            path: path,
          );
        }(),
    ];
  }

  /// Moves playback on by [elapsed] in every playing session, announcing
  /// `video.playhead` (and stopping at either end).
  void advanceVideo(Duration elapsed) {
    if (_events.isClosed) return;
    for (final s in videoSessions.values) {
      if (!s.playing) continue;
      s.advance(elapsed);
      _announcePlayhead(s);
    }
    _syncPlayTimer();
  }

  static const _playInterval = Duration(milliseconds: 33);

  void _syncPlayTimer() {
    final any = videoSessions.values.any((s) => s.playing);
    if (!videoTimers || !any) {
      _playTimer?.cancel();
      _playTimer = null;
      return;
    }
    _playTimer ??= Timer.periodic(
      _playInterval,
      (_) => advanceVideo(_playInterval),
    );
  }

  // Export queue.

  /// The built-in presets (the contract's list, decision 11).
  static const builtinPresets = [
    ExportPreset(
      id: 'mp4-source',
      name: 'MP4 – source',
      builtin: true,
      format: ExportFormat.mp4,
      codec: ExportCodec.hevc,
    ),
    ExportPreset(
      id: 'mp4-1080p',
      name: 'MP4 – 1080p',
      builtin: true,
      format: ExportFormat.mp4,
      codec: ExportCodec.h264,
      maxWidthPx: 1920,
      maxHeightPx: 1080,
    ),
    ExportPreset(
      id: 'mp4-720p',
      name: 'MP4 – 720p',
      builtin: true,
      format: ExportFormat.mp4,
      codec: ExportCodec.h264,
      maxWidthPx: 1280,
      maxHeightPx: 720,
    ),
    ExportPreset(
      id: 'gif-720p',
      name: 'GIF – 720p 15 fps',
      builtin: true,
      format: ExportFormat.gif,
      maxWidthPx: 1280,
      maxHeightPx: 720,
      fps: 15,
      audio: false,
    ),
    ExportPreset(
      id: 'gif-480p',
      name: 'GIF – 480p 10 fps',
      builtin: true,
      format: ExportFormat.gif,
      maxWidthPx: 853,
      maxHeightPx: 480,
      fps: 10,
      audio: false,
    ),
    ExportPreset(
      id: 'webp-720p',
      name: 'WebP – 720p 15 fps',
      builtin: true,
      format: ExportFormat.webp,
      maxWidthPx: 1280,
      maxHeightPx: 720,
      fps: 15,
      audio: false,
    ),
    ExportPreset(
      id: 'audio-m4a',
      name: 'Audio – M4A',
      builtin: true,
      format: ExportFormat.m4a,
    ),
  ];

  List<ExportPreset> get _allPresets => [...builtinPresets, ..._userPresets];

  /// The export jobs of this launch, oldest first.
  List<ExportJob> get jobs => List.unmodifiable(_jobs);

  /// The path of [item]'s latest export if it is newer than its last edit.
  String? _currentExport(CaptureItem item) {
    final path = item.exportedPath;
    if (!item.exportIsCurrent || !File(path!).existsSync()) return null;
    return path;
  }

  @override
  Future<List<ExportPreset>> exportPresets() async {
    _enter();
    return _allPresets;
  }

  @override
  Future<ExportPreset> exportPresetSave(ExportPreset preset) async {
    _enter();
    if (preset.name.trim().isEmpty) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'name');
    }
    final id = preset.id;
    if (builtinPresets.any((p) => p.id == id)) {
      throw CoreException(CoreErrorCode.invalidArgument, '$id is built in');
    }
    if (preset.quality case final q? when q < 0 || q > 100) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'quality');
    }
    if (preset.fps case final f? when !(f > 0 && f <= 240)) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'fps');
    }
    final at = id == null ? -1 : _userPresets.indexWhere((p) => p.id == id);
    if (id != null && at < 0) {
      throw CoreException(CoreErrorCode.notFound, 'preset $id');
    }
    final saved = preset.copyWith(
      id: Change(id ?? 'user-${_nextPreset++}'),
      builtin: false,
    );
    if (at < 0) {
      _userPresets.add(saved);
    } else {
      _userPresets[at] = saved;
    }
    return saved;
  }

  @override
  Future<void> exportPresetDelete(String id) async {
    _enter();
    if (builtinPresets.any((p) => p.id == id)) {
      throw CoreException(CoreErrorCode.invalidArgument, '$id is built in');
    }
    final at = _userPresets.indexWhere((p) => p.id == id);
    if (at < 0) throw CoreException(CoreErrorCode.notFound, 'preset $id');
    _userPresets.removeAt(at);
    if (_settings.exportPreset == id) {
      _settings = _withSettings(
        SettingsPatch(exportPreset: builtinPresets.first.id),
      );
      _emit(SettingsChanged(_settings));
    }
  }

  @override
  Future<ExportJob> exportEnqueue(ExportEnqueue request) async {
    _enter();
    return _enqueue(request);
  }

  ExportJob _enqueue(ExportEnqueue request) {
    final item = _find(request.id);
    if (item.kind != CaptureKind.video) {
      throw CoreException(
        CoreErrorCode.invalidArgument,
        '${item.id} is a still: use export.run',
      );
    }
    final ExportPreset preset;
    if (request.preset case final p?) {
      preset = p;
    } else {
      final id = request.presetId ?? _settings.exportPreset;
      preset =
          _allPresets.where((p) => p.id == id).firstOrNull ??
          (throw CoreException(CoreErrorCode.notFound, 'preset $id'));
    }
    final safe = item.title.replaceAll(RegExp(r'[/:]'), '-');
    final job = ExportJob(
      id: _nextJob++,
      itemId: item.id,
      presetId: preset.id ?? '',
      label: '${item.title} · ${preset.name}',
      path:
          request.path ??
          '${_settings.exportDir}/$safe ${item.id}.${preset.format.extension}',
      destination: request.destination ?? JobDestination.file,
      state: ExportJobState.queued,
      created: _clock(),
    );
    _jobs.add(job);
    _emit(ExportProgress(job));
    _startNextJob();
    return _jobs.firstWhere((j) => j.id == job.id);
  }

  ExportJob _job(int id) =>
      _jobs.where((j) => j.id == id).firstOrNull ??
      (throw CoreException(CoreErrorCode.jobNotFound, 'job $id'));

  void _put(ExportJob job) {
    _jobs[_jobs.indexWhere((j) => j.id == job.id)] = job;
    _emit(ExportProgress(job));
  }

  void _startNextJob() {
    if (_jobs.any((j) => j.state == ExportJobState.running)) return;
    final next = _jobs
        .where((j) => j.state == ExportJobState.queued)
        .firstOrNull;
    if (next == null) {
      _exportTimer?.cancel();
      _exportTimer = null;
      return;
    }
    final fail = failNextExport;
    if (fail != null) {
      failNextExport = null;
      _put(
        next.copyWith(
          state: ExportJobState.failed,
          error: Change(fail),
          finished: Change(_clock()),
        ),
      );
      _startNextJob();
      return;
    }
    _jobElapsed[next.id] = Duration.zero;
    _put(
      next.copyWith(
        state: ExportJobState.running,
        etaS: Change(exportDuration.inMilliseconds / 1000),
      ),
    );
    if (videoTimers) {
      _exportTimer ??= Timer.periodic(
        _exportInterval,
        (_) => advanceExports(_exportInterval),
      );
    }
  }

  static const _exportInterval = Duration(milliseconds: 250);

  /// Moves the running export on by [elapsed], announcing
  /// `export.progress`; a finished job writes its file, runs its
  /// destination and starts the next.
  void advanceExports(Duration elapsed) {
    if (_events.isClosed) return;
    final job = _jobs
        .where((j) => j.state == ExportJobState.running)
        .firstOrNull;
    if (job == null) return;
    final spent = (_jobElapsed[job.id] ?? Duration.zero) + elapsed;
    _jobElapsed[job.id] = spent;
    final total = exportDuration.inMicroseconds;
    final progress = total <= 0 ? 1.0 : spent.inMicroseconds / total;
    if (progress < 1) {
      _put(
        job.copyWith(
          progress: progress,
          etaS: Change((total - spent.inMicroseconds) / 1e6),
        ),
      );
      return;
    }
    _finishJob(job);
    _startNextJob();
  }

  void _finishJob(ExportJob job) {
    _jobElapsed.remove(job.id);
    final path = job.path!;
    // The fake cannot render: the "export" is an empty file.
    File(path)
      ..parent.createSync(recursive: true)
      ..writeAsBytesSync(const []);
    exported.add(path);
    if (job.destination != JobDestination.file) clipboard.add(job.itemId);
    final now = _clock();
    _put(
      job.copyWith(
        state: ExportJobState.done,
        progress: 1,
        etaS: const Change(null),
        finished: Change(now),
      ),
    );
    final at = _items.indexWhere((i) => i.id == job.itemId);
    if (at >= 0 && _items[at].edited) {
      _items[at] = _items[at].copyWith(exportedPath: path, exported: now);
      _emit(
        LibraryChanged(reason: LibraryChangeReason.exported, id: job.itemId),
      );
    }
  }

  @override
  Future<List<ExportJob>> exportJobs() async {
    _enter();
    return jobs;
  }

  @override
  Future<ExportJob> exportCancel(int job) async {
    _enter();
    final j = _job(job);
    if (j.state.isFinished) return j;
    final cancelled = j.copyWith(
      state: ExportJobState.cancelled,
      etaS: const Change(null),
      finished: Change(_clock()),
    );
    _jobElapsed.remove(job);
    _put(cancelled);
    _startNextJob();
    return cancelled;
  }

  @override
  Future<ExportJob> exportRetry(int job) async {
    _enter();
    final j = _job(job);
    if (!j.state.isFinished) {
      throw CoreException(
        CoreErrorCode.invalidArgument,
        'job $job is ${j.state.name}',
      );
    }
    return _enqueue(
      ExportEnqueue(
        id: j.itemId,
        presetId: j.presetId,
        destination: j.destination,
        path: j.path,
      ),
    );
  }

  @override
  Future<void> exportRemove(int job) async {
    _enter();
    final j = _job(job);
    if (j.state == ExportJobState.running) {
      throw CoreException(
        CoreErrorCode.invalidArgument,
        'job $job is running: cancel it first',
      );
    }
    _jobs.remove(j);
  }

  /// Ends a take or a pass on [session] without keeping it (its session is
  /// closing).
  void _endM4(int session) {
    if (_voice?.session == session) _stopVoice(session, place: false);
    if (_narration?.session == session) _endNarration(session, keep: false);
  }

  @override
  Future<ImportResult> libraryImport(List<String> paths, {int? openIn}) {
    _enter();
    return _import(paths, openIn);
  }

  @override
  Future<CaptureItem> storyboardCreate(
    List<String> ids, {
    String? title,
  }) async {
    _enter();
    return _createStoryboard(ids, title);
  }

  @override
  Future<VideoState> videoAddMedia(
    int session,
    List<String> ids, {
    int? atIndex,
  }) async {
    _enter();
    return _addMedia(session, ids, atIndex);
  }

  @override
  Future<VoiceState> voiceStart(
    int session, {
    int? atUs,
    int? outUs,
    int? prerollMs,
  }) async {
    _enter();
    return _startVoice(session, atUs, outUs, prerollMs);
  }

  @override
  Future<VideoState> voiceStop(int session) async {
    _enter();
    return _stopVoice(session, place: true);
  }

  @override
  Future<VideoState> voiceCancel(int session) async {
    _enter();
    return _stopVoice(session, place: false);
  }

  @override
  Future<NarrateState> narrateStart(
    int session,
    int texture, {
    int? countdownS,
  }) async {
    _enter();
    return _startNarration(session, texture, countdownS);
  }

  @override
  Future<NarrateState> narrateNext(int session) async {
    _enter();
    return _moveSlide(session, 1);
  }

  @override
  Future<NarrateState> narratePrev(int session) async {
    _enter();
    return _moveSlide(session, -1);
  }

  @override
  Future<NarrateAnnotReply> narrateAnnot(
    int session,
    EditCommand command, {
    int? gesture,
  }) async {
    _enter();
    return _narrateAnnot(session, command);
  }

  @override
  Future<NarrateState> narrateClear(int session) async {
    _enter();
    return _clearLive(_livePass(session));
  }

  @override
  Future<NarrateState> narratePause(int session) async {
    _enter();
    return _pauseNarration(session, pause: true);
  }

  @override
  Future<NarrateState> narrateResume(int session) async {
    _enter();
    return _pauseNarration(session, pause: false);
  }

  @override
  Future<VideoState> narrateStop(int session) async {
    _enter();
    return _endNarration(session, keep: true);
  }

  @override
  Future<VideoState> narrateCancel(int session) async {
    _enter();
    return _endNarration(session, keep: false);
  }

  @override
  Future<List<int>> narrateHitTest(
    int session,
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    _enter();
    if (!point.x.isFinite || !point.y.isFinite || !tolerance.isFinite) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'narrate.hit_test: the point and the tolerance must be finite',
      );
    }
    return _narrateHitTest(session, point, tolerance < 0 ? 0 : tolerance);
  }

  @override
  Future<AnglesInfo> videoAnglesAttach(
    int session,
    int texture, {
    int? width,
  }) async {
    _enter();
    videoCalls.add((
      op: 'video.angles_attach',
      session: session,
      command: null,
      gesture: null,
    ));
    return _anglesAttach(session, texture, width);
  }

  @override
  Future<void> videoAnglesDetach(int session) async {
    _enter();
    videoCalls.add((
      op: 'video.angles_detach',
      session: session,
      command: null,
      gesture: null,
    ));
    _video(session);
    anglesTextures.remove(session);
  }

  @override
  Future<CaptureItem> showCreate(List<String> ids, {String? title}) async {
    _enter();
    return _createShow(ids, title);
  }

  @override
  Future<ShowInfo> showGet(String id) async {
    _enter();
    return _showInfo(id);
  }

  @override
  Future<ShowInfo> showEdit(String id, PlanCommand command) async {
    _enter();
    return _editShow(id, command);
  }

  @override
  Future<ShowState> showStart(
    String id,
    int texture, {
    int? countdownS,
    String? scene,
  }) async {
    _enter();
    return _startShow(id, texture, countdownS, scene);
  }

  @override
  Future<ShowState> showSwitch(int show, String scene, {int? hostNs}) async {
    _enter();
    final s = _showSession(show);
    final index = s.plan.scenes.indexWhere((x) => x.id == scene);
    if (index < 0) {
      throw CoreException(CoreErrorCode.invalidArgument, 'no scene $scene');
    }
    return _switchTo(show, index);
  }

  @override
  Future<ShowState> showNext(int show, {int? hostNs}) async {
    _enter();
    return _switchTo(show, _showSession(show).sceneIndex + 1);
  }

  @override
  Future<ShowState> showPrev(int show, {int? hostNs}) async {
    _enter();
    return _switchTo(show, _showSession(show).sceneIndex - 1);
  }

  @override
  Future<ShowAnnotReply> showAnnot(
    int show,
    EditCommand command, {
    int? gesture,
  }) async {
    _enter();
    return _showAnnot(show, command);
  }

  @override
  Future<ShowState> showClear(int show) async {
    _enter();
    return _clearShow(_liveSession(show));
  }

  @override
  Future<ShowState> showPause(int show) async {
    _enter();
    return _pauseShow(show, pause: true);
  }

  @override
  Future<ShowState> showResume(int show) async {
    _enter();
    return _pauseShow(show, pause: false);
  }

  @override
  Future<ShowState> showMarker(int show, {String? label}) async {
    _enter();
    final s = _liveSession(show);
    s.markers.add(s.elapsedUs);
    return _showState(s);
  }

  @override
  Future<ShowResult> showStop(int show) async {
    _enter();
    return _stopShow(show);
  }

  @override
  Future<void> showCancel(int show) async {
    _enter();
    _cancelShow(show);
  }

  @override
  Future<List<int>> showHitTest(
    int show,
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    _enter();
    if (!point.x.isFinite || !point.y.isFinite || !tolerance.isFinite) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'show.hit_test: the point and the tolerance must be finite',
      );
    }
    return _showHitTest(show, point, tolerance < 0 ? 0 : tolerance);
  }

  @override
  Future<LiveState> liveStart({LiveMode? mode, LivePointer? pointer}) async {
    _enter();
    return _startLive(mode, pointer);
  }

  @override
  Future<LiveState> liveMode(LiveMode mode) async {
    _enter();
    final l = _liveOn();
    l.mode = mode;
    final s = _liveChanged(l, scene: false);
    _maybeEndLive(l);
    return s;
  }

  @override
  Future<LiveState> liveTool({
    String? tool,
    AnnotColor? color,
    double? width,
    bool? fade,
    LivePointer? pointer,
  }) async {
    _enter();
    return _liveTool(
      tool: tool,
      color: color,
      width: width,
      fade: fade,
      pointer: pointer,
    );
  }

  @override
  Future<LiveGestureReply> liveGesture(LiveGesture gesture) async {
    _enter();
    return _gesture(gesture);
  }

  @override
  Future<LiveAnnotReply> liveAnnot(EditCommand command, {int? gesture}) async {
    _enter();
    return _liveAnnot(command, gesture);
  }

  @override
  Future<LiveState> liveClear() async {
    _enter();
    return _liveClear();
  }

  @override
  Future<LiveState> liveUndo() async {
    _enter();
    return _liveUndoRedo(undo: true);
  }

  @override
  Future<LiveState> liveRedo() async {
    _enter();
    return _liveUndoRedo(undo: false);
  }

  @override
  Future<List<int>> liveHitTest(
    PixelPoint point, {
    double tolerance = 4,
  }) async {
    _enter();
    return _liveHits(_liveOn(), point, tolerance);
  }

  @override
  Future<void> livePointer(PixelPoint point, int hostNs) async {
    _enter();
    _liveOn();
    livePointerSamples.add((point: point, hostNs: hostNs));
  }

  @override
  Future<void> liveStop() async {
    _enter();
    _endLive();
  }

  @override
  Future<LiveScene> liveScene() async {
    _enter();
    final l = _live;
    return l == null ? const LiveScene() : _liveSceneOf(l);
  }

  @override
  Future<LiveLens> liveLens({
    required bool on,
    int? display,
    int? token,
  }) async {
    _enter();
    final l = _liveOn();
    if (!on) {
      l.lensToken = null;
      return LiveLens(token: token ?? 0);
    }
    if (screenRecording != Permission.granted) {
      throw const CoreException(
        CoreErrorCode.permissionDenied,
        'Screen Recording',
      );
    }
    if (display != null && display != 1) {
      throw CoreException(CoreErrorCode.invalidArgument, 'display $display');
    }
    final t = l.lensToken = token ?? 9001;
    return LiveLens(token: t, width: 3024, height: 1964);
  }

  /// The live annotation session, as `live.state` reports it; null when
  /// none runs.
  LiveState? get liveState => _live == null ? null : _liveState(_live!);

  /// The live document (global points), or null.
  AnnotDocument? get liveDocument => _live?.doc;

  /// What each live object belongs to.
  Map<int, LiveOwner> get liveOwners => Map.unmodifiable(_live?.owners ?? {});

  /// The zoom lens's token while it streams.
  int? get liveLensToken => _live?.lensToken;

  /// Every `live.gesture` received, oldest first.
  final liveGestures = <LiveGesture>[];

  /// Every `live.pointer` sample received, oldest first.
  final livePointerSamples = <({PixelPoint point, int hostNs})>[];

  /// The session shortcuts live annotation reports it could not register.
  List<String> liveHotkeysFailed = const [];

  /// Moves live annotation's clock on by [elapsed]: fading objects whose
  /// hold and fade times have passed leave (and the session ends if that
  /// empties a click-through screen with no pointer tool).
  void advanceLive(Duration elapsed) {
    if (_events.isClosed) return;
    _advanceLive(elapsed);
  }

  @override
  Future<void> uiRequest(String action, {Map<String, Object?>? args}) async {
    _enter();
    final event = UiRequested(action: action, args: args ?? const {});
    uiRequests.add(event);
    _emit(event);
  }

  @override
  Stream<CoreEvent> get events => _events.stream;

  @override
  Future<void> close() async {
    if (_events.isClosed) return;
    _meterOff();
    _recordTimer?.cancel();
    _recordTimer = null;
    _playTimer?.cancel();
    _playTimer = null;
    _exportTimer?.cancel();
    _exportTimer = null;
    _m4Timer?.cancel();
    _m4Timer = null;
    _m5Timer?.cancel();
    _m5Timer = null;
    _live = null;
    await _events.close();
    if (_ownsDir && _dir.existsSync()) _dir.deleteSync(recursive: true);
  }
}
