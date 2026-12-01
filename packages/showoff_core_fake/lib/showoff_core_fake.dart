/// An in-memory [CoreApi] for widget tests and UI work.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';

import 'src/edit_session.dart';
import 'src/png.dart';

export 'src/edit_session.dart' show EditCall, FakeEditSession;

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
    int? durationMs,
    bool recovered = false,
    RecordTracks? tracks,
    List<int>? markers,
  }) {
    id ??= _newId();
    final n = int.tryParse(id.split('-').last) ?? 0;
    final bundle = Directory('${_settings.libraryDir}/$id.showoff')
      ..createSync(recursive: true);
    final colour = _colours[n % _colours.length];
    final media = encodePng(width: 320, height: 200, rgb: colour);
    final still = kind == CaptureKind.still;
    final mediaPath =
        '${bundle.path}/${still ? 'capture.png' : 'recording.mp4'}';
    // A fake video has no real media; its thumbnail is all there is to see.
    File(mediaPath).writeAsBytesSync(still ? media : const []);
    final thumb = encodePng(width: 96, height: 60, rgb: colour);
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
      scale: 2,
      title: title,
      source: source,
      bundlePath: bundle.path,
      mediaPath: mediaPath,
      sourcePath: mediaPath,
      thumbPath: '${bundle.path}/thumb.png',
      edited: false,
      bytes: media.length + thumb.length,
      durationMs: still ? null : durationMs ?? 0,
      recovered: recovered,
      tracks: still
          ? null
          : tracks ??
                const RecordTracks(systemAudio: true, mic: false, input: true),
      markers: still ? null : markers ?? const [],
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
    if (patch.recordCountdownS case final s? when ![0, 3, 5].contains(s)) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'record_countdown_s',
      );
    }
    for (final shortcut in [
      patch.shortcutRecordStop,
      patch.shortcutRecordPause,
      patch.shortcutRecordMarker,
    ]) {
      if (shortcut?.value case final accelerator?) {
        _checkAccelerator(accelerator);
      }
    }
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
  }) async {
    _enter();
    try {
      if (screenRecording != Permission.granted) {
        throw const CoreException(
          CoreErrorCode.permissionDenied,
          'Screen Recording',
        );
      }
      final (title, source) = switch (target) {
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
      final item = _insert(
        title: title,
        kind: CaptureKind.still,
        source: source,
        created: _newest(),
      );
      // The order the real core announces things in: added, the remembered
      // region, then finished.
      _emit(LibraryChanged(reason: LibraryChangeReason.added, id: item.id));
      if (target is RegionTarget) _rememberRegion(target);
      final copied = copy ?? _settings.copyAfterCapture;
      if (copied) clipboard.add(item.id);
      String? saved;
      if (save ?? _settings.saveAfterCapture) saved = _exportFile(item, null);
      _emit(CaptureFinished(item: item, copied: copied, savedPath: saved));
      return item;
    } on CoreException catch (e) {
      _emit(CaptureFailed(code: e.code, message: e.message));
      rethrow;
    }
  }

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
    switch (request.destination) {
      case ExportDestination.clipboard:
        clipboard.add(item.id);
        return const ExportResult();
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
  }) async {
    _enter();
    try {
      return _start(target, (
        mic: mic,
        systemAudio: systemAudio,
        countdownS: countdownS,
      ));
    } on CoreException catch (e) {
      _emit(RecordFailed(code: e.code, message: e.message));
      rethrow;
    }
  }

  RecordingState _start(
    CaptureTarget target,
    ({bool? mic, bool? systemAudio, int? countdownS}) options,
  ) {
    if (_recording != null) {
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
    _emit(
      RecordFinished(
        item: item,
        copied: copied,
        savedPath: saved,
        reason: reason,
      ),
    );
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
  Future<List<AudioDevice>> audioDevices() async {
    _enter();
    return audioInputs;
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
    _recordTimer?.cancel();
    _recordTimer = null;
    await _events.close();
    if (_ownsDir && _dir.existsSync()) _dir.deleteSync(recursive: true);
  }
}
