import 'annot.dart';

part 'record.dart';
part 'narrate.dart';
part 'video.dart';
part 'show.dart';
part 'live.dart';

/// The ABI version this package speaks. Matches `showoff_types::ABI_VERSION`.
const int showoffAbiVersion = 8;

/// Why a core call failed. Mirrors `showoff_types::ErrorCode`.
enum CoreErrorCode {
  /// The op code is not in the table.
  unknownOp('unknown_op'),

  /// The payload did not decode, or a field was out of range.
  invalidArgument('invalid_argument'),

  /// Not available on this platform or in this host process.
  unsupported('unsupported'),

  /// The thing named already exists.
  alreadyExists('already_exists'),

  /// The thing named does not exist.
  notFound('not_found'),

  /// The operating system refused.
  platform('platform'),

  /// A privacy permission is missing. The message names it.
  permissionDenied('permission_denied'),

  /// The user or a newer request cancelled the operation.
  cancelled('cancelled'),

  /// Reading or writing a file failed.
  io('io'),

  /// The editing engine failed. The message says where.
  engine('engine'),

  /// A recording is already running.
  busy('busy'),

  /// Not enough free disk space to start (or go on) recording.
  diskFull('disk_full'),

  /// A `record.*` op that needs a recording, with none running.
  notRecording('not_recording'),

  /// A recording ended on its own because the recorded window closed.
  windowClosed('window_closed'),

  /// A recording ended on its own because the recorded display went away.
  displayRemoved('display_removed'),

  /// A recording ended on its own because free disk space ran low.
  diskLow('disk_low'),

  /// A recording ended on its own because the stream or writer failed.
  streamFailed('stream_failed'),

  /// An export job id the queue does not know.
  jobNotFound('job_not_found'),

  /// An imported file is not an image or video ShowOff reads.
  unsupportedFormat('unsupported_format'),

  /// An imported file is over 20 GB, or an image over 16384 px a side.
  tooLarge('too_large'),

  /// There is no microphone to record from.
  noMicrophone('no_microphone'),

  /// A show's live scene cannot be shown (window closed, display gone). The
  /// message names the scene.
  sourceUnavailable('source_unavailable'),

  /// A show has more live sources than can be recorded at once.
  tooManySources('too_many_sources'),

  /// A bug in the core.
  internal('internal');

  const CoreErrorCode(this.wire);

  /// The name used on the wire.
  final String wire;

  /// The code for a wire name; [internal] for one this version does not know.
  static CoreErrorCode fromWire(String wire) => values.firstWhere(
    (code) => code.wire == wire,
    orElse: () => CoreErrorCode.internal,
  );
}

/// A failed core call.
class CoreException implements Exception {
  /// Creates the exception.
  const CoreException(this.code, this.message);

  /// Machine-readable reason.
  final CoreErrorCode code;

  /// Detail for logs. Not user-facing copy.
  final String message;

  @override
  String toString() => 'CoreException(${code.wire}): $message';
}

typedef _Json = Map<String, Object?>;

_Json _map(Object? value) => (value! as Map).cast<String, Object?>();

double _f64(Object? value) => (value! as num).toDouble();

/// Reply to `core.ping`.
class PingReply {
  /// Creates the reply.
  const PingReply({required this.version, required this.abi});

  /// Decodes the wire form.
  factory PingReply.fromJson(Map<String, Object?> json) =>
      PingReply(version: json['version']! as String, abi: json['abi']! as int);

  /// The core's version.
  final String version;

  /// The core's ABI version.
  final int abi;
}

/// Reply to `core.info`.
class CoreInfo {
  /// Creates the reply.
  const CoreInfo({
    required this.version,
    required this.abi,
    required this.dataDir,
    required this.libraryDir,
  });

  /// Decodes the wire form.
  factory CoreInfo.fromJson(Map<String, Object?> json) => CoreInfo(
    version: json['version']! as String,
    abi: json['abi']! as int,
    dataDir: json['data_dir']! as String,
    libraryDir: json['library_dir']! as String,
  );

  /// The core's version.
  final String version;

  /// The core's ABI version.
  final int abi;

  /// The data root everything is stored under.
  final String dataDir;

  /// Where capture bundles live.
  final String libraryDir;
}

/// A global shortcut.
class HotkeyBinding {
  /// Creates the binding.
  const HotkeyBinding({required this.id, required this.accelerator});

  /// The caller's name for the action, for example `capture.overlay`.
  final String id;

  /// The key combination, for example `cmd+shift+2`.
  final String accelerator;

  /// The wire form.
  Map<String, Object?> toJson() => {'id': id, 'accelerator': accelerator};
}

/// A rectangle in points. Named so it does not collide with `dart:ui`.
class CoreRect {
  /// Creates the rectangle.
  const CoreRect({
    required this.x,
    required this.y,
    required this.w,
    required this.h,
  });

  /// Decodes the wire form.
  factory CoreRect.fromJson(Map<String, Object?> json) => CoreRect(
    x: _f64(json['x']),
    y: _f64(json['y']),
    w: _f64(json['w']),
    h: _f64(json['h']),
  );

  /// Left edge.
  final double x;

  /// Top edge.
  final double y;

  /// Width.
  final double w;

  /// Height.
  final double h;

  /// The wire form.
  Map<String, Object?> toJson() => {'x': x, 'y': y, 'w': w, 'h': h};

  @override
  bool operator ==(Object other) =>
      other is CoreRect &&
      other.x == x &&
      other.y == y &&
      other.w == w &&
      other.h == h;

  @override
  int get hashCode => Object.hash(x, y, w, h);

  @override
  String toString() => 'CoreRect($x, $y, $w, $h)';
}

/// A display that can be captured.
class CaptureDisplay {
  /// Creates the display.
  const CaptureDisplay({
    required this.id,
    required this.name,
    required this.frame,
    required this.scale,
    required this.main,
  });

  /// Decodes the wire form.
  factory CaptureDisplay.fromJson(Map<String, Object?> json) => CaptureDisplay(
    id: json['id']! as int,
    name: json['name']! as String,
    frame: CoreRect.fromJson(_map(json['frame'])),
    scale: _f64(json['scale']),
    main: json['main']! as bool,
  );

  /// The CoreGraphics display id.
  final int id;

  /// The display's name.
  final String name;

  /// Its frame in global points (origin top-left of the main display).
  final CoreRect frame;

  /// Pixels per point.
  final double scale;

  /// Whether this is the main display.
  final bool main;
}

/// An on-screen window that can be captured.
class CaptureWindow {
  /// Creates the window.
  const CaptureWindow({
    required this.id,
    required this.title,
    required this.app,
    required this.bundleId,
    required this.pid,
    required this.frame,
    required this.layer,
    required this.z,
    required this.display,
  });

  /// Decodes the wire form.
  factory CaptureWindow.fromJson(Map<String, Object?> json) => CaptureWindow(
    id: json['id']! as int,
    title: json['title']! as String,
    app: json['app']! as String,
    bundleId: json['bundle_id']! as String,
    pid: json['pid']! as int,
    frame: CoreRect.fromJson(_map(json['frame'])),
    layer: json['layer']! as int,
    z: json['z']! as int,
    display: json['display']! as int,
  );

  /// The CoreGraphics window id.
  final int id;

  /// The window's title.
  final String title;

  /// The owning app's name.
  final String app;

  /// The owning app's bundle id.
  final String bundleId;

  /// The owning process.
  final int pid;

  /// Its frame in global points.
  final CoreRect frame;

  /// The window layer; 0 is a normal window.
  final int layer;

  /// Stacking order; 0 is frontmost.
  final int z;

  /// The display most of the window is on.
  final int display;
}

/// Reply to `capture.content`.
class CaptureContent {
  /// Creates the reply.
  const CaptureContent({required this.displays, required this.windows});

  /// Decodes the wire form.
  factory CaptureContent.fromJson(Map<String, Object?> json) => CaptureContent(
    displays: [
      for (final d in json['displays']! as List)
        CaptureDisplay.fromJson(_map(d)),
    ],
    windows: [
      for (final w in json['windows']! as List) CaptureWindow.fromJson(_map(w)),
    ],
  );

  /// The displays.
  final List<CaptureDisplay> displays;

  /// The windows, front to back.
  final List<CaptureWindow> windows;
}

/// What to capture.
sealed class CaptureTarget {
  const CaptureTarget();

  /// A whole display.
  const factory CaptureTarget.display(int display) = DisplayTarget;

  /// A rectangle of a display, in display-local points.
  const factory CaptureTarget.region(int display, CoreRect rect) = RegionTarget;

  /// One window.
  const factory CaptureTarget.window(int window) = WindowTarget;

  /// The region captured last time.
  const factory CaptureTarget.lastRegion() = LastRegionTarget;

  /// Decodes the wire form.
  factory CaptureTarget.fromJson(Map<String, Object?> json) =>
      switch (json['kind']) {
        'display' => DisplayTarget(json['display']! as int),
        'region' => RegionTarget(
          json['display']! as int,
          CoreRect.fromJson(_map(json['rect'])),
        ),
        'window' => WindowTarget(json['window']! as int),
        'last_region' => const LastRegionTarget(),
        final kind => throw FormatException('unknown target kind $kind'),
      };

  /// The wire form.
  Map<String, Object?> toJson();
}

/// A whole display.
final class DisplayTarget extends CaptureTarget {
  /// Creates the target.
  const DisplayTarget(this.display);

  /// The display id.
  final int display;

  @override
  Map<String, Object?> toJson() => {'kind': 'display', 'display': display};

  @override
  bool operator ==(Object other) =>
      other is DisplayTarget && other.display == display;

  @override
  int get hashCode => Object.hash('display', display);
}

/// A rectangle of a display.
final class RegionTarget extends CaptureTarget {
  /// Creates the target.
  const RegionTarget(this.display, this.rect);

  /// The display id.
  final int display;

  /// The rectangle in display-local points.
  final CoreRect rect;

  @override
  Map<String, Object?> toJson() => {
    'kind': 'region',
    'display': display,
    'rect': rect.toJson(),
  };

  @override
  bool operator ==(Object other) =>
      other is RegionTarget && other.display == display && other.rect == rect;

  @override
  int get hashCode => Object.hash('region', display, rect);
}

/// One window.
final class WindowTarget extends CaptureTarget {
  /// Creates the target.
  const WindowTarget(this.window);

  /// The window id.
  final int window;

  @override
  Map<String, Object?> toJson() => {'kind': 'window', 'window': window};

  @override
  bool operator ==(Object other) =>
      other is WindowTarget && other.window == window;

  @override
  int get hashCode => Object.hash('window', window);
}

/// The region captured last time.
final class LastRegionTarget extends CaptureTarget {
  /// Creates the target.
  const LastRegionTarget();

  @override
  Map<String, Object?> toJson() => {'kind': 'last_region'};

  @override
  bool operator ==(Object other) => other is LastRegionTarget;

  @override
  int get hashCode => 'last_region'.hashCode;
}

/// What a library item is.
enum CaptureKind {
  /// A screenshot.
  still,

  /// A recording, or an imported video.
  video,

  /// Slides to narrate: a video document over stills and clips (M4).
  storyboard,

  /// A live show: a plan of scenes and, once recorded, its timeline (M5).
  show;

  /// The value for a wire name; [still] for one this version does not know.
  static CaptureKind fromWire(String wire) => switch (wire) {
    'video' => video,
    'storyboard' => storyboard,
    'show' => show,
    _ => still,
  };

  /// Whether it opens in the video editor (a recording or a storyboard; a
  /// show once it has been recorded).
  bool get isTimeline => this != still;
}

/// Where a capture came from.
class CaptureSource {
  /// Creates the source.
  const CaptureSource({
    required this.kind,
    this.app,
    this.windowTitle,
    this.display,
    this.originalName,
  });

  /// Decodes the wire form.
  factory CaptureSource.fromJson(Map<String, Object?> json) => CaptureSource(
    kind: json['kind']! as String,
    app: json['app'] as String?,
    windowTitle: json['window_title'] as String?,
    display: json['display'] as int?,
    originalName: json['original_name'] as String?,
  );

  /// `display`, `region`, `window`, or `import` for a file from disk.
  final String kind;

  /// For an import: the file's name as it was on disk.
  final String? originalName;

  /// Whether the capture was imported from a file.
  bool get isImport => kind == 'import';

  /// The app, for a window capture.
  final String? app;

  /// The window title, for a window capture.
  final String? windowTitle;

  /// The display id, when known.
  final int? display;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'kind': kind,
    'app': ?app,
    'window_title': ?windowTitle,
    'display': ?display,
    'original_name': ?originalName,
  };
}

/// One capture in the library.
class CaptureItem {
  /// Creates the item.
  const CaptureItem({
    required this.id,
    required this.kind,
    required this.created,
    required this.widthPx,
    required this.heightPx,
    required this.scale,
    required this.title,
    required this.source,
    required this.bundlePath,
    required this.mediaPath,
    String? sourcePath,
    required this.thumbPath,
    required this.edited,
    required this.bytes,
    this.durationMs,
    this.recovered = false,
    this.tracks,
    this.markers,
    this.exportedPath,
    this.exported,
    this.editedAt,
    this.slides,
    this.scenes,
  }) : sourcePath = sourcePath ?? mediaPath;

  /// Decodes the wire form.
  factory CaptureItem.fromJson(Map<String, Object?> json) => CaptureItem(
    id: json['id']! as String,
    kind: CaptureKind.fromWire(json['kind']! as String),
    created: DateTime.fromMillisecondsSinceEpoch(
      json['created_unix_ms']! as int,
    ),
    widthPx: json['width_px']! as int,
    heightPx: json['height_px']! as int,
    scale: _f64(json['scale']),
    title: json['title']! as String,
    source: CaptureSource.fromJson(_map(json['source'])),
    bundlePath: json['bundle_path']! as String,
    mediaPath: json['media_path']! as String,
    sourcePath: json['source_path'] as String?,
    thumbPath: json['thumb_path']! as String,
    edited: json['edited']! as bool,
    bytes: json['bytes']! as int,
    durationMs: json['duration_ms'] as int?,
    recovered: json['recovered'] as bool? ?? false,
    tracks: json['tracks'] == null
        ? null
        : RecordTracks.fromJson(_map(json['tracks'])),
    markers: json['markers'] == null
        ? null
        : [for (final m in json['markers']! as List) m as int],
    exportedPath: json['exported_path'] as String?,
    exported: json['exported_unix_ms'] == null
        ? null
        : DateTime.fromMillisecondsSinceEpoch(json['exported_unix_ms']! as int),
    editedAt: json['edited_unix_ms'] == null
        ? null
        : DateTime.fromMillisecondsSinceEpoch(json['edited_unix_ms']! as int),
    slides: json['slides'] as int?,
    scenes: json['scenes'] as int?,
  );

  /// The item's id.
  final String id;

  /// Still or video.
  final CaptureKind kind;

  /// When it was captured.
  final DateTime created;

  /// Width in pixels.
  final int widthPx;

  /// Height in pixels.
  final int heightPx;

  /// Pixels per point at capture time.
  final double scale;

  /// The display title.
  final String title;

  /// Where it came from.
  final CaptureSource source;

  /// The `.showoff` bundle on disk.
  final String bundlePath;

  /// The media to show: the edited image once there is one, otherwise the
  /// capture itself.
  final String mediaPath;

  /// The capture as taken, never changed by editing. The same as
  /// [mediaPath] for an unedited capture (and from a core that does not
  /// send it).
  final String sourcePath;

  /// A small image for grids. Shown from the file; pixels never cross FFI.
  final String thumbPath;

  /// Whether the capture has edits.
  final bool edited;

  /// Size on disk.
  final int bytes;

  /// A video's length in milliseconds.
  final int? durationMs;

  /// Whether this is a recording finished after a crash that nobody has
  /// opened or dismissed yet (`library.ack_recovered` clears it).
  final bool recovered;

  /// A video's tracks.
  final RecordTracks? tracks;

  /// A video's markers, video time in ms.
  final List<int>? markers;

  /// The latest export of an edited video, if any.
  final String? exportedPath;

  /// When [exportedPath] was written.
  final DateTime? exported;

  /// The last change to the edit, if any.
  final DateTime? editedAt;

  /// A storyboard's slide count.
  final int? slides;

  /// A show's scene count.
  final int? scenes;

  /// Whether this is a show that has been recorded (it has a length).
  bool get isRecordedShow => kind == CaptureKind.show && (durationMs ?? 0) > 0;

  /// Whether [exportedPath] is there and newer than the last edit: copy and
  /// drag-out use it instead of rendering.
  bool get exportIsCurrent =>
      exportedPath != null &&
      exported != null &&
      (editedAt == null || !exported!.isBefore(editedAt!));

  /// Whether the item has an export (the core sends [exportedPath] only for
  /// an edited video's latest export).
  bool get hasExport => exportedPath != null;

  /// A copy with the given fields replaced.
  CaptureItem copyWith({
    String? title,
    String? mediaPath,
    String? thumbPath,
    bool? edited,
    int? bytes,
    bool? recovered,
    String? exportedPath,
    DateTime? exported,
    DateTime? editedAt,
    int? slides,
    int? durationMs,
    int? scenes,
  }) => CaptureItem(
    id: id,
    kind: kind,
    created: created,
    widthPx: widthPx,
    heightPx: heightPx,
    scale: scale,
    title: title ?? this.title,
    source: source,
    bundlePath: bundlePath,
    mediaPath: mediaPath ?? this.mediaPath,
    sourcePath: sourcePath,
    thumbPath: thumbPath ?? this.thumbPath,
    edited: edited ?? this.edited,
    bytes: bytes ?? this.bytes,
    durationMs: durationMs ?? this.durationMs,
    recovered: recovered ?? this.recovered,
    tracks: tracks,
    markers: markers,
    exportedPath: exportedPath ?? this.exportedPath,
    exported: exported ?? this.exported,
    editedAt: editedAt ?? this.editedAt,
    slides: slides ?? this.slides,
    scenes: scenes ?? this.scenes,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    'id': id,
    'kind': kind.name,
    'created_unix_ms': created.millisecondsSinceEpoch,
    'width_px': widthPx,
    'height_px': heightPx,
    'scale': scale,
    'title': title,
    'source': source.toJson(),
    'bundle_path': bundlePath,
    'media_path': mediaPath,
    'source_path': sourcePath,
    'thumb_path': thumbPath,
    'edited': edited,
    'bytes': bytes,
    'duration_ms': ?durationMs,
    'recovered': recovered,
    'tracks': ?tracks?.toJson(),
    'markers': ?markers,
    'exported_path': ?exportedPath,
    'exported_unix_ms': ?exported?.millisecondsSinceEpoch,
    'edited_unix_ms': ?editedAt?.millisecondsSinceEpoch,
    'slides': ?slides,
    'scenes': ?scenes,
  };
}

/// The file format of a still.
enum StillFormat {
  /// PNG.
  png,

  /// JPEG.
  jpeg,

  /// WebP.
  webp;

  /// The value for a wire name; [png] for one this version does not know.
  static StillFormat fromWire(String wire) =>
      values.firstWhere((f) => f.name == wire, orElse: () => png);
}

/// The last region captured, for "capture last region again".
class LastRegion {
  /// Creates the value.
  const LastRegion({required this.display, required this.rect});

  /// Decodes the wire form.
  factory LastRegion.fromJson(Map<String, Object?> json) => LastRegion(
    display: json['display']! as int,
    rect: CoreRect.fromJson(_map(json['rect'])),
  );

  /// The display id.
  final int display;

  /// The rectangle in display-local points.
  final CoreRect rect;
}

/// The user's settings.
class Settings {
  /// Creates the settings.
  const Settings({
    required this.primaryShortcut,
    required this.copyAfterCapture,
    required this.saveAfterCapture,
    required this.showThumbnail,
    required this.stillFormat,
    required this.jpegQuality,
    required this.exportDir,
    required this.libraryDir,
    required this.retentionDays,
    this.lastRegion,
    this.recordCodec = RecordCodec.hevc,
    this.recordFps = 60,
    this.recordMic = false,
    this.recordMicDevice,
    this.recordSystemAudio = true,
    this.recordCountdownS = 0,
    this.recordClicks = true,
    this.recordKeys = false,
    this.shortcutRecordStop,
    this.shortcutRecordPause,
    this.shortcutRecordMarker,
    this.editorCursorSize = 1,
    this.editorCursorSmoothing = 0.5,
    this.editorClickRings = true,
    this.editorHideIdleCursor = false,
    this.exportPreset = 'mp4-source',
    this.slideImageMs = 5000,
    this.voicePrerollMs = 2000,
    this.voiceMuteTrack = true,
    this.narrateDisplay,
    this.showStageDisplay,
    this.showSourceFps = 60,
    this.showCountdownS = 3,
    this.showHotkeyMods = 'ctrl+alt',
    this.liveDrawShortcut = 'ctrl+alt+a',
    this.liveFade = false,
    this.liveFadeHoldMs = 2500,
    this.liveFadeOutMs = 500,
    this.liveColor = AnnotColor.red,
    this.liveWidth = 6,
    this.liveLensZoom = 2,
    this.liveLensSize = 280,
    this.liveSpotlightSize = 220,
    this.liveKeepInRecording = true,
    this.openEditorAfterStill = false,
    this.openEditorAfterRecording = false,
    this.stillDelayS = 0,
    this.stillCursor = false,
    this.recordCursor = true,
    this.shortcutScreenshotOpen,
    this.shortcutRecordOpen,
    this.stillCopyText = false,
    this.shortcutTextOpen,
  });

  /// Decodes the wire form.
  factory Settings.fromJson(Map<String, Object?> json) => Settings(
    primaryShortcut: json['primary_shortcut']! as String,
    copyAfterCapture: json['copy_after_capture']! as bool,
    saveAfterCapture: json['save_after_capture']! as bool,
    showThumbnail: json['show_thumbnail']! as bool,
    stillFormat: StillFormat.fromWire(json['still_format']! as String),
    jpegQuality: json['jpeg_quality']! as int,
    exportDir: json['export_dir']! as String,
    libraryDir: json['library_dir']! as String,
    retentionDays: json['retention_days'] as int?,
    lastRegion: json['last_region'] == null
        ? null
        : LastRegion.fromJson(_map(json['last_region'])),
    // Absent keys (an older core) read as the contract's defaults.
    recordCodec: RecordCodec.fromWire(
      json['record_codec'] as String? ?? 'hevc',
    ),
    recordFps: json['record_fps'] as int? ?? 60,
    recordMic: json['record_mic'] as bool? ?? false,
    recordMicDevice: json['record_mic_device'] as String?,
    recordSystemAudio: json['record_system_audio'] as bool? ?? true,
    recordCountdownS: json['record_countdown_s'] as int? ?? 0,
    recordClicks: json['record_clicks'] as bool? ?? true,
    recordKeys: json['record_keys'] as bool? ?? false,
    shortcutRecordStop: json['shortcut_record_stop'] as String?,
    shortcutRecordPause: json['shortcut_record_pause'] as String?,
    shortcutRecordMarker: json['shortcut_record_marker'] as String?,
    editorCursorSize: _f64(json['editor_cursor_size'] ?? 1),
    editorCursorSmoothing: _f64(json['editor_cursor_smoothing'] ?? 0.5),
    editorClickRings: json['editor_click_rings'] as bool? ?? true,
    editorHideIdleCursor: json['editor_hide_idle_cursor'] as bool? ?? false,
    exportPreset: json['export_preset'] as String? ?? 'mp4-source',
    slideImageMs: json['slide_image_ms'] as int? ?? 5000,
    voicePrerollMs: json['voice_preroll_ms'] as int? ?? 2000,
    voiceMuteTrack: json['voice_mute_track'] as bool? ?? true,
    narrateDisplay: json['narrate_display'] as int?,
    showStageDisplay: json['show_stage_display'] as int?,
    showSourceFps: json['show_source_fps'] as int? ?? 60,
    showCountdownS: json['show_countdown_s'] as int? ?? 3,
    showHotkeyMods: json['show_hotkey_mods'] as String? ?? 'ctrl+alt',
    liveDrawShortcut: json['live_draw_shortcut'] as String? ?? 'ctrl+alt+a',
    liveFade: json['live_fade'] as bool? ?? false,
    liveFadeHoldMs: json['live_fade_hold_ms'] as int? ?? 2500,
    liveFadeOutMs: json['live_fade_out_ms'] as int? ?? 500,
    liveColor: json['live_color'] == null
        ? AnnotColor.red
        : AnnotColor.fromJson(json['live_color']),
    liveWidth: _f64(json['live_width'] ?? 6),
    liveLensZoom: _f64(json['live_lens_zoom'] ?? 2),
    liveLensSize: json['live_lens_size'] as int? ?? 280,
    liveSpotlightSize: json['live_spotlight_size'] as int? ?? 220,
    liveKeepInRecording: json['live_keep_in_recording'] as bool? ?? true,
    openEditorAfterStill: json['open_editor_after_still'] as bool? ?? false,
    openEditorAfterRecording:
        json['open_editor_after_recording'] as bool? ?? false,
    stillDelayS: json['still_delay_s'] as int? ?? 0,
    stillCursor: json['still_cursor'] as bool? ?? false,
    recordCursor: json['record_cursor'] as bool? ?? true,
    shortcutScreenshotOpen: json['shortcut_screenshot_open'] as String?,
    shortcutRecordOpen: json['shortcut_record_open'] as String?,
    stillCopyText: json['still_copy_text'] as bool? ?? false,
    shortcutTextOpen: json['shortcut_text_open'] as String?,
  );

  /// The global capture shortcut, for example `cmd+shift+2`.
  final String primaryShortcut;

  /// Copy every capture to the clipboard.
  final bool copyAfterCapture;

  /// Save every capture as a file in [exportDir].
  final bool saveAfterCapture;

  /// Show the corner thumbnail after a capture.
  final bool showThumbnail;

  /// The format of saved stills.
  final StillFormat stillFormat;

  /// JPEG quality, 1 to 100.
  final int jpegQuality;

  /// Where exports are saved.
  final String exportDir;

  /// Where the library lives.
  final String libraryDir;

  /// Prune unedited captures after this many days; null keeps them forever.
  final int? retentionDays;

  /// The last region captured, if any.
  final LastRegion? lastRegion;

  /// The video codec of recordings.
  final RecordCodec recordCodec;

  /// Recording frame rate: 30 or 60.
  final int recordFps;

  /// Record the microphone.
  final bool recordMic;

  /// The microphone's [AudioDevice.id]; null follows the system default.
  final String? recordMicDevice;

  /// Record system audio.
  final bool recordSystemAudio;

  /// Countdown before a recording starts: 0 (none), 3, 5 or 10 seconds.
  final int recordCountdownS;

  /// Write clicks and scrolls to the input track (needs Input Monitoring).
  final bool recordClicks;

  /// Write key presses to the input track. Off by default; when off no key
  /// is recorded at all.
  final bool recordKeys;

  /// A global shortcut that stops a recording; null is unbound.
  final String? shortcutRecordStop;

  /// A global shortcut that pauses and resumes a recording; null is unbound.
  final String? shortcutRecordPause;

  /// A global shortcut that drops a marker; null is unbound.
  final String? shortcutRecordMarker;

  /// The cursor size a newly opened recording starts with, 0.5 to 3.
  final double editorCursorSize;

  /// The cursor smoothing a newly opened recording starts with, 0 to 1.
  final double editorCursorSmoothing;

  /// Whether a newly opened recording shows click rings.
  final bool editorClickRings;

  /// Whether a newly opened recording hides the cursor when idle.
  final bool editorHideIdleCursor;

  /// The id of the default export preset.
  final String exportPreset;

  /// How long an image slide shows in a new storyboard, ms.
  final int slideImageMs;

  /// How much of the program plays before a voiceover take starts, ms.
  final int voicePrerollMs;

  /// Whether the voice track is muted while a take records.
  final bool voiceMuteTrack;

  /// The display the presenter fills; null for the one the library is on.
  final int? narrateDisplay;

  /// The display a show's stage fills; null for the one the library is on.
  final int? showStageDisplay;

  /// The frame rate each live source of a show records at.
  final int showSourceFps;

  /// The countdown before a show goes live, seconds (0 for none).
  final int showCountdownS;

  /// The modifiers of a show's global shortcuts, for example `ctrl+alt`
  /// (then ⌃⌥1–9, ⌃⌥→ / ⌃⌥←, ⌃⌥P, ⌃⌥S).
  final String showHotkeyMods;

  /// The global shortcut that turns live annotation's drawing mode on and
  /// off, for example `ctrl+alt+a`. Held from launch.
  final String liveDrawShortcut;

  /// Whether strokes drawn live fade by themselves.
  final bool liveFade;

  /// How long a fading stroke stays fully opaque, ms.
  final int liveFadeHoldMs;

  /// How long a fading stroke takes to fade out, ms.
  final int liveFadeOutMs;

  /// The colour live annotation starts with.
  final AnnotColor liveColor;

  /// The stroke width live annotation starts with, points.
  final double liveWidth;

  /// The zoom lens's magnification, 1.5 to 4.
  final double liveLensZoom;

  /// The zoom lens's diameter, points.
  final int liveLensSize;

  /// The spotlight pointer's diameter, points.
  final int liveSpotlightSize;

  /// Whether strokes, laser trails and the spotlight drawn live while a
  /// recording or show runs are kept as annotations on it.
  final bool liveKeepInRecording;

  /// Open a new screenshot in the editor instead of showing the thumbnail.
  final bool openEditorAfterStill;

  /// Open a new recording in the editor instead of showing the thumbnail.
  final bool openEditorAfterRecording;

  /// Delay before a screenshot is taken: 0 (none), 3, 5 or 10 seconds. The
  /// overlay counts down; the core only stores it.
  final int stillDelayS;

  /// Show the system pointer in screenshots.
  final bool stillCursor;

  /// Draw the pointer in a new recording's edit. Its position is recorded
  /// either way, so the editor can turn it back on.
  final bool recordCursor;

  /// A global shortcut that opens the capture overlay in Screenshot; null
  /// is unbound.
  final String? shortcutScreenshotOpen;

  /// A global shortcut that opens the capture overlay in Video; null is
  /// unbound.
  final String? shortcutRecordOpen;

  /// Put the text read from a screenshot on the clipboard in place of the
  /// picture, when some is found. [CoreApi.take]'s `copyText` overrides it.
  final bool stillCopyText;

  /// A global shortcut that opens the capture overlay in Text (copy the
  /// text on screen); null is unbound.
  final String? shortcutTextOpen;
}

/// A partial [Settings]: the fields given replace, the rest stay.
class SettingsPatch {
  /// Creates the patch.
  const SettingsPatch({
    this.primaryShortcut,
    this.copyAfterCapture,
    this.saveAfterCapture,
    this.showThumbnail,
    this.stillFormat,
    this.jpegQuality,
    this.exportDir,
    this.libraryDir,
    this.retentionDays,
    this.keepForever = false,
    this.recordCodec,
    this.recordFps,
    this.recordMic,
    this.recordMicDevice,
    this.recordSystemAudio,
    this.recordCountdownS,
    this.recordClicks,
    this.recordKeys,
    this.shortcutRecordStop,
    this.shortcutRecordPause,
    this.shortcutRecordMarker,
    this.editorCursorSize,
    this.editorCursorSmoothing,
    this.editorClickRings,
    this.editorHideIdleCursor,
    this.exportPreset,
    this.slideImageMs,
    this.voicePrerollMs,
    this.voiceMuteTrack,
    this.narrateDisplay,
    this.showStageDisplay,
    this.showSourceFps,
    this.showCountdownS,
    this.showHotkeyMods,
    this.liveDrawShortcut,
    this.liveFade,
    this.liveFadeHoldMs,
    this.liveFadeOutMs,
    this.liveColor,
    this.liveWidth,
    this.liveLensZoom,
    this.liveLensSize,
    this.liveSpotlightSize,
    this.liveKeepInRecording,
    this.openEditorAfterStill,
    this.openEditorAfterRecording,
    this.stillDelayS,
    this.stillCursor,
    this.recordCursor,
    this.shortcutScreenshotOpen,
    this.shortcutRecordOpen,
    this.stillCopyText,
    this.shortcutTextOpen,
  });

  /// See [Settings.primaryShortcut].
  final String? primaryShortcut;

  /// See [Settings.copyAfterCapture].
  final bool? copyAfterCapture;

  /// See [Settings.saveAfterCapture].
  final bool? saveAfterCapture;

  /// See [Settings.showThumbnail].
  final bool? showThumbnail;

  /// See [Settings.stillFormat].
  final StillFormat? stillFormat;

  /// See [Settings.jpegQuality].
  final int? jpegQuality;

  /// See [Settings.exportDir].
  final String? exportDir;

  /// See [Settings.libraryDir].
  final String? libraryDir;

  /// A new retention period in days. To keep captures forever set
  /// [keepForever] instead: null here means "leave as is".
  final int? retentionDays;

  /// Sets retention to "keep forever" (`retention_days: null` on the wire).
  final bool keepForever;

  /// See [Settings.recordCodec].
  final RecordCodec? recordCodec;

  /// See [Settings.recordFps].
  final int? recordFps;

  /// See [Settings.recordMic].
  final bool? recordMic;

  /// See [Settings.recordMicDevice]. `Change(null)` follows the system
  /// default.
  final Change<String?>? recordMicDevice;

  /// See [Settings.recordSystemAudio].
  final bool? recordSystemAudio;

  /// See [Settings.recordCountdownS].
  final int? recordCountdownS;

  /// See [Settings.recordClicks].
  final bool? recordClicks;

  /// See [Settings.recordKeys].
  final bool? recordKeys;

  /// See [Settings.shortcutRecordStop]. `Change(null)` unbinds it.
  final Change<String?>? shortcutRecordStop;

  /// See [Settings.shortcutRecordPause]. `Change(null)` unbinds it.
  final Change<String?>? shortcutRecordPause;

  /// See [Settings.shortcutRecordMarker]. `Change(null)` unbinds it.
  final Change<String?>? shortcutRecordMarker;

  /// See [Settings.editorCursorSize].
  final double? editorCursorSize;

  /// See [Settings.editorCursorSmoothing].
  final double? editorCursorSmoothing;

  /// See [Settings.editorClickRings].
  final bool? editorClickRings;

  /// See [Settings.editorHideIdleCursor].
  final bool? editorHideIdleCursor;

  /// See [Settings.exportPreset].
  final String? exportPreset;

  /// See [Settings.slideImageMs].
  final int? slideImageMs;

  /// See [Settings.voicePrerollMs].
  final int? voicePrerollMs;

  /// See [Settings.voiceMuteTrack].
  final bool? voiceMuteTrack;

  /// See [Settings.narrateDisplay]. `Change(null)` follows the library.
  final Change<int?>? narrateDisplay;

  /// See [Settings.showStageDisplay]. `Change(null)` follows the library.
  final Change<int?>? showStageDisplay;

  /// See [Settings.showSourceFps].
  final int? showSourceFps;

  /// See [Settings.showCountdownS].
  final int? showCountdownS;

  /// See [Settings.showHotkeyMods].
  final String? showHotkeyMods;

  /// See [Settings.liveDrawShortcut].
  final String? liveDrawShortcut;

  /// See [Settings.liveFade].
  final bool? liveFade;

  /// See [Settings.liveFadeHoldMs].
  final int? liveFadeHoldMs;

  /// See [Settings.liveFadeOutMs].
  final int? liveFadeOutMs;

  /// See [Settings.liveColor].
  final AnnotColor? liveColor;

  /// See [Settings.liveWidth].
  final double? liveWidth;

  /// See [Settings.liveLensZoom].
  final double? liveLensZoom;

  /// See [Settings.liveLensSize].
  final int? liveLensSize;

  /// See [Settings.liveSpotlightSize].
  final int? liveSpotlightSize;

  /// See [Settings.liveKeepInRecording].
  final bool? liveKeepInRecording;

  /// See [Settings.openEditorAfterStill].
  final bool? openEditorAfterStill;

  /// See [Settings.openEditorAfterRecording].
  final bool? openEditorAfterRecording;

  /// See [Settings.stillDelayS].
  final int? stillDelayS;

  /// See [Settings.stillCursor].
  final bool? stillCursor;

  /// See [Settings.recordCursor].
  final bool? recordCursor;

  /// See [Settings.shortcutScreenshotOpen]. `Change(null)` unbinds it.
  final Change<String?>? shortcutScreenshotOpen;

  /// See [Settings.shortcutRecordOpen]. `Change(null)` unbinds it.
  final Change<String?>? shortcutRecordOpen;

  /// See [Settings.stillCopyText].
  final bool? stillCopyText;

  /// See [Settings.shortcutTextOpen]. `Change(null)` unbinds it.
  final Change<String?>? shortcutTextOpen;

  /// The wire form: only the keys that change.
  Map<String, Object?> toJson() => {
    'primary_shortcut': ?primaryShortcut,
    'copy_after_capture': ?copyAfterCapture,
    'save_after_capture': ?saveAfterCapture,
    'show_thumbnail': ?showThumbnail,
    'still_format': ?stillFormat?.name,
    'jpeg_quality': ?jpegQuality,
    'export_dir': ?exportDir,
    'library_dir': ?libraryDir,
    if (keepForever)
      'retention_days': null
    else
      'retention_days': ?retentionDays,
    'record_codec': ?recordCodec?.name,
    'record_fps': ?recordFps,
    'record_mic': ?recordMic,
    if (recordMicDevice case final c?) 'record_mic_device': c.value,
    'record_system_audio': ?recordSystemAudio,
    'record_countdown_s': ?recordCountdownS,
    'record_clicks': ?recordClicks,
    'record_keys': ?recordKeys,
    if (shortcutRecordStop case final c?) 'shortcut_record_stop': c.value,
    if (shortcutRecordPause case final c?) 'shortcut_record_pause': c.value,
    if (shortcutRecordMarker case final c?) 'shortcut_record_marker': c.value,
    'editor_cursor_size': ?editorCursorSize,
    'editor_cursor_smoothing': ?editorCursorSmoothing,
    'editor_click_rings': ?editorClickRings,
    'editor_hide_idle_cursor': ?editorHideIdleCursor,
    'export_preset': ?exportPreset,
    'slide_image_ms': ?slideImageMs,
    'voice_preroll_ms': ?voicePrerollMs,
    'voice_mute_track': ?voiceMuteTrack,
    if (narrateDisplay case final c?) 'narrate_display': c.value,
    if (showStageDisplay case final c?) 'show_stage_display': c.value,
    'show_source_fps': ?showSourceFps,
    'show_countdown_s': ?showCountdownS,
    'show_hotkey_mods': ?showHotkeyMods,
    'live_draw_shortcut': ?liveDrawShortcut,
    'live_fade': ?liveFade,
    'live_fade_hold_ms': ?liveFadeHoldMs,
    'live_fade_out_ms': ?liveFadeOutMs,
    'live_color': ?liveColor?.hex,
    'live_width': ?liveWidth,
    'live_lens_zoom': ?liveLensZoom,
    'live_lens_size': ?liveLensSize,
    'live_spotlight_size': ?liveSpotlightSize,
    'live_keep_in_recording': ?liveKeepInRecording,
    'open_editor_after_still': ?openEditorAfterStill,
    'open_editor_after_recording': ?openEditorAfterRecording,
    'still_delay_s': ?stillDelayS,
    'still_cursor': ?stillCursor,
    'record_cursor': ?recordCursor,
    if (shortcutScreenshotOpen case final c?)
      'shortcut_screenshot_open': c.value,
    if (shortcutRecordOpen case final c?) 'shortcut_record_open': c.value,
    'still_copy_text': ?stillCopyText,
    if (shortcutTextOpen case final c?) 'shortcut_text_open': c.value,
  };
}

/// The state of a privacy permission.
enum Permission {
  /// Granted.
  granted,

  /// Refused; the user must change it in System Settings.
  denied,

  /// Not asked yet, or cannot be told.
  unknown;

  /// The value for a wire name; [unknown] for one this version does not know.
  static Permission fromWire(String wire) =>
      values.firstWhere((p) => p.name == wire, orElse: () => unknown);
}

/// A permission that can be requested.
enum PermissionKind {
  /// Screen Recording.
  screenRecording('screen_recording'),

  /// The microphone.
  microphone('microphone'),

  /// Input Monitoring, for clicks, scrolls and keys in the input track.
  inputMonitoring('input_monitoring');

  const PermissionKind(this.wire);

  /// The name used on the wire.
  final String wire;
}

/// Reply to `permission.status` and `permission.request`.
class PermissionStatus {
  /// Creates the reply.
  const PermissionStatus({
    required this.screenRecording,
    this.microphone = Permission.unknown,
    this.inputMonitoring = Permission.unknown,
  });

  /// Decodes the wire form.
  factory PermissionStatus.fromJson(
    Map<String, Object?> json,
  ) => PermissionStatus(
    screenRecording: Permission.fromWire(json['screen_recording']! as String),
    microphone: Permission.fromWire(json['microphone'] as String? ?? 'unknown'),
    inputMonitoring: Permission.fromWire(
      json['input_monitoring'] as String? ?? 'unknown',
    ),
  );

  /// Screen Recording.
  final Permission screenRecording;

  /// The microphone.
  final Permission microphone;

  /// Input Monitoring.
  final Permission inputMonitoring;

  /// The state of [kind].
  Permission of(PermissionKind kind) => switch (kind) {
    PermissionKind.screenRecording => screenRecording,
    PermissionKind.microphone => microphone,
    PermissionKind.inputMonitoring => inputMonitoring,
  };
}

/// A `library.list` request.
class LibraryQuery {
  /// Creates the query.
  const LibraryQuery({
    this.query,
    this.kind,
    required this.limit,
    this.offset = 0,
  });

  /// Text to match against titles and sources; null or empty matches all.
  final String? query;

  /// Only this kind; null for both.
  final CaptureKind? kind;

  /// The most items to return.
  final int limit;

  /// How many matching items to skip, newest first.
  final int offset;

  /// The wire form.
  Map<String, Object?> toJson() => {
    if (query != null && query!.isNotEmpty) 'query': query,
    'kind': ?kind?.name,
    'limit': limit,
    'offset': offset,
  };
}

/// Reply to `library.list`.
class LibraryPage {
  /// Creates the reply.
  const LibraryPage({required this.items, required this.total});

  /// Decodes the wire form.
  factory LibraryPage.fromJson(Map<String, Object?> json) => LibraryPage(
    items: [
      for (final i in json['items']! as List) CaptureItem.fromJson(_map(i)),
    ],
    total: json['total']! as int,
  );

  /// This page, newest first.
  final List<CaptureItem> items;

  /// How many items match in all.
  final int total;
}

/// Where an export goes.
enum ExportDestination {
  /// The system clipboard.
  clipboard,

  /// A file.
  file,
}

/// An `export.run` request.
class ExportRequest {
  /// Creates the request.
  const ExportRequest({
    required this.id,
    required this.destination,
    this.format,
    this.quality,
    this.path,
  });

  /// Copies the item [id] to the clipboard.
  const ExportRequest.clipboard(this.id)
    : destination = ExportDestination.clipboard,
      format = null,
      quality = null,
      path = null;

  /// The library item.
  final String id;

  /// Where it goes.
  final ExportDestination destination;

  /// The format; the settings' format when null.
  final StillFormat? format;

  /// JPEG quality; the settings' quality when null.
  final int? quality;

  /// The file to write; a templated name in the export folder when null.
  final String? path;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'id': id,
    'destination': destination.name,
    'format': ?format?.name,
    'quality': ?quality,
    'path': ?path,
  };
}

/// Reply to `export.run`.
class ExportResult {
  /// Creates the reply.
  const ExportResult({this.path});

  /// Decodes the wire form.
  factory ExportResult.fromJson(Map<String, Object?> json) =>
      ExportResult(path: json['path'] as String?);

  /// The file written, for a file export.
  final String? path;
}

/// One line of text read from a picture (`capture.text`).
class TextLine {
  /// Creates the line.
  const TextLine({
    required this.text,
    required this.box,
    required this.confidence,
  });

  /// Decodes the wire form.
  factory TextLine.fromJson(Map<String, Object?> json) => TextLine(
    text: json['text']! as String,
    box: CoreRect.fromJson(_map(json['box'])),
    confidence: _f64(json['confidence']),
  );

  /// The text.
  final String text;

  /// Where it is, as fractions (0 to 1) of the picture's width and height,
  /// origin at the top left.
  final CoreRect box;

  /// The engine's confidence, 0 to 1.
  final double confidence;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'text': text,
    'box': box.toJson(),
    'confidence': confidence,
  };

  @override
  bool operator ==(Object other) =>
      other is TextLine &&
      other.text == text &&
      other.box == box &&
      other.confidence == confidence;

  @override
  int get hashCode => Object.hash(text, box, confidence);

  @override
  String toString() => 'TextLine($text, $box, $confidence)';
}

/// Reply to `capture.text`.
class CaptureTextResult {
  /// Creates the reply.
  const CaptureTextResult({
    required this.text,
    required this.lines,
    required this.copied,
  });

  /// Decodes the wire form.
  factory CaptureTextResult.fromJson(Map<String, Object?> json) =>
      CaptureTextResult(
        text: json['text']! as String,
        lines: [
          for (final line in json['lines']! as List<Object?>)
            TextLine.fromJson(_map(line)),
        ],
        copied: json['copied']! as bool,
      );

  /// Every line's text, top to bottom then left to right, joined with
  /// newlines; empty when none was found.
  final String text;

  /// The lines, in the same order.
  final List<TextLine> lines;

  /// Whether [text] was put on the clipboard (never when it is empty).
  final bool copied;
}

/// The `ui.request` actions of the contract.
abstract final class UiAction {
  /// Open the capture overlay (`args.mode`: region, window, display). Swift.
  static const overlayOpen = 'overlay.open';

  /// Open or focus the library window. Dart.
  static const libraryOpen = 'library.open';

  /// Open or focus the settings window. Dart.
  static const settingsOpen = 'settings.open';

  /// Open the editor for `args.id`. Dart.
  static const editorOpen = 'editor.open';

  /// Open or focus the render queue window. Dart.
  static const exportQueue = 'export.queue';

  /// Open the presenter for the storyboard `args.id`. Dart.
  static const narrateOpen = 'narrate.open';

  /// Show the open panel for images and videos to import. Swift; it calls
  /// `library.import` with what was chosen (`args.open_in` passes through).
  static const importPick = 'import.pick';

  /// Open the show planner for the show `args.id`. Dart.
  static const showOpen = 'show.open';

  /// Open (or focus) the stage window of the running show `args.show`. Dart.
  static const showStage = 'show.stage';
}

/// Why the library changed.
enum LibraryChangeReason {
  /// An item was added.
  added,

  /// An item was removed.
  removed,

  /// An item changed.
  updated,

  /// The index was rebuilt; reload everything.
  rebuilt,

  /// A recording cut off by a crash was finished at launch.
  recovered,

  /// An export of the item finished ([CaptureItem.exportedPath] changed).
  exported,

  /// Files from disk were imported as the item.
  imported,

  /// A show was recorded (the item now has a timeline).
  showRecorded;

  /// The name used on the wire.
  String get wire => this == showRecorded ? 'show_recorded' : name;

  /// The value for a wire name; [rebuilt] (reload everything) for one this
  /// version does not know.
  static LibraryChangeReason fromWire(String wire) =>
      values.firstWhere((r) => r.wire == wire, orElse: () => rebuilt);
}

/// Something the core announces to every front-end.
sealed class CoreEvent {
  const CoreEvent();

  /// Decodes an event envelope's `t` and `v`. Null for an event this version
  /// does not know, so an older front-end ignores what a newer core adds.
  static CoreEvent? fromWire(
    String type,
    Map<String, Object?> value,
  ) => switch (type) {
    'hotkey.pressed' => HotkeyPressed(
      id: value['id']! as String,
      at: DateTime.fromMicrosecondsSinceEpoch(value['at_unix_us']! as int),
    ),
    'capture.finished' => CaptureFinished(
      item: CaptureItem.fromJson(_map(value['item'])),
      copied: value['copied']! as bool,
      openedEditor: value['opened_editor'] as bool? ?? false,
      textLines: value['text_lines'] as int?,
      savedPath: value['saved_path'] as String?,
    ),
    'capture.failed' => CaptureFailed(
      code: CoreErrorCode.fromWire(value['code']! as String),
      message: value['message']! as String,
    ),
    'library.changed' => LibraryChanged(
      reason: LibraryChangeReason.fromWire(value['reason']! as String),
      id: value['id'] as String?,
    ),
    'settings.changed' => SettingsChanged(
      Settings.fromJson(_map(value['settings'])),
    ),
    'ui.requested' => UiRequested(
      action: value['action']! as String,
      args: value['args'] == null ? const {} : _map(value['args']),
    ),
    'edit.changed' => EditChanged(
      session: value['session']! as int,
      revision: value['revision']! as int,
      canUndo: value['can_undo']! as bool,
      canRedo: value['can_redo']! as bool,
    ),
    'edit.closed' => EditClosed(
      session: value['session']! as int,
      id: value['id']! as String,
    ),
    'record.state' => RecordStateChanged(
      value['state'] == null
          ? null
          : RecordingState.fromJson(_map(value['state'])),
    ),
    'record.levels' => RecordLevels(
      micDbfs: (value['mic_dbfs'] as num?)?.toDouble(),
      systemDbfs: (value['system_dbfs'] as num?)?.toDouble(),
    ),
    'record.finished' => RecordFinished(
      item: CaptureItem.fromJson(_map(value['item'])),
      copied: value['copied']! as bool,
      openedEditor: value['opened_editor'] as bool? ?? false,
      savedPath: value['saved_path'] as String?,
      reason: RecordEndReason.fromWire(value['reason']! as String),
    ),
    'record.failed' => RecordFailed(
      code: CoreErrorCode.fromWire(value['code']! as String),
      message: value['message']! as String,
      id: value['id'] as String?,
    ),
    'audio.devices' => AudioDevicesChanged(_devices(value)),
    'video.changed' => VideoChanged(
      session: value['session']! as int,
      revision: value['revision']! as int,
      canUndo: value['can_undo']! as bool,
      canRedo: value['can_redo']! as bool,
    ),
    'video.playhead' => VideoPlayhead(
      session: value['session']! as int,
      atUs: (value['at_us']! as num).toInt(),
      playing: value['playing']! as bool,
    ),
    'video.closed' => VideoClosed(
      session: value['session']! as int,
      id: value['id']! as String,
    ),
    'export.progress' => ExportProgress(ExportJob.fromJson(_map(value['job']))),
    'library.import_progress' => ImportProgress.fromJson(value),
    'voice.state' => VoiceStateChanged(
      value['state'] == null ? null : VoiceState.fromJson(_map(value['state'])),
    ),
    'narrate.state' => NarrateStateChanged(
      value['state'] == null
          ? null
          : NarrateState.fromJson(_map(value['state'])),
    ),
    'show.state' => ShowStateChanged(
      value['state'] == null ? null : ShowState.fromJson(_map(value['state'])),
    ),
    'live.state' => LiveStateChanged(
      value['state'] == null ? null : LiveState.fromJson(_map(value['state'])),
    ),
    'live.scene' => LiveSceneChanged(LiveScene.fromJson(value)),
    'live.geometry' => LiveGeometryChanged(LiveGeometry.fromJson(value)),
    _ => null,
  };
}

/// A registered global shortcut was pressed.
final class HotkeyPressed extends CoreEvent {
  /// Creates the event.
  const HotkeyPressed({required this.id, required this.at});

  /// The id given at registration.
  final String id;

  /// When the core saw the press.
  final DateTime at;
}

/// A capture was taken and is in the library.
final class CaptureFinished extends CoreEvent {
  /// Creates the event.
  const CaptureFinished({
    required this.item,
    required this.copied,
    this.openedEditor = false,
    this.textLines,
    this.savedPath,
  });

  /// The new library item.
  final CaptureItem item;

  /// Whether it was copied to the clipboard (its text or its picture).
  final bool copied;

  /// Whether the core asked for the editor ([UiRequested] `editor.open`,
  /// right after this event); no thumbnail is shown then.
  final bool openedEditor;

  /// Null when text was not asked for (`copyText`) or could not be read;
  /// otherwise the number of lines put on the clipboard in place of the
  /// picture, 0 when none was found (then [copied] is about the picture).
  final int? textLines;

  /// The exported file, if one was saved.
  final String? savedPath;
}

/// A capture could not be taken.
final class CaptureFailed extends CoreEvent {
  /// Creates the event.
  const CaptureFailed({required this.code, required this.message});

  /// Machine-readable reason.
  final CoreErrorCode code;

  /// Detail for logs.
  final String message;
}

/// The library's contents changed.
final class LibraryChanged extends CoreEvent {
  /// Creates the event.
  const LibraryChanged({required this.reason, this.id});

  /// What happened.
  final LibraryChangeReason reason;

  /// The item concerned, when there is one.
  final String? id;
}

/// The settings changed, from any front-end.
final class SettingsChanged extends CoreEvent {
  /// Creates the event.
  const SettingsChanged(this.settings);

  /// The settings now.
  final Settings settings;
}

/// A front-end asked another to do something (`ui.request`).
final class UiRequested extends CoreEvent {
  /// Creates the event.
  const UiRequested({required this.action, this.args = const {}});

  /// The action; see [UiAction].
  final String action;

  /// The action's arguments; empty when none were given.
  final Map<String, Object?> args;
}

/// An edit session's document changed. Sent after every change, for the
/// windows that did not make it (the one that did has the reply). During a
/// drag one event may stand for several commands.
final class EditChanged extends CoreEvent {
  /// Creates the event.
  const EditChanged({
    required this.session,
    required this.revision,
    required this.canUndo,
    required this.canRedo,
  });

  /// The session.
  final int session;

  /// Its revision now.
  final int revision;

  /// Whether there is a step to undo.
  final bool canUndo;

  /// Whether there is a step to redo.
  final bool canRedo;
}

/// An edit session ended: it was closed, or its capture was deleted.
final class EditClosed extends CoreEvent {
  /// Creates the event.
  const EditClosed({required this.session, required this.id});

  /// The session.
  final int session;

  /// The capture it was editing.
  final String id;
}

/// The state of an edit session, as every edit op replies it.
///
/// A "full" state carries [document], [bounds] and [stepNumbers]; replies to
/// `edit.apply` calls made with a gesture leave them out ([isFull] false).
class EditState {
  /// Creates the state.
  const EditState({
    required this.session,
    required this.id,
    required this.revision,
    this.document,
    this.bounds,
    this.stepNumbers,
    required this.outputWidthPx,
    required this.outputHeightPx,
    required this.canUndo,
    required this.canRedo,
    this.touched,
    this.touchedBounds,
  });

  /// Decodes the wire form. Bounds and step numbers are keyed by object id,
  /// which JSON writes as decimal strings.
  factory EditState.fromJson(Map<String, Object?> json) {
    final bounds = json['bounds'] as Map?;
    final steps = json['step_numbers'] as Map?;
    return EditState(
      session: json['session']! as int,
      id: json['id']! as String,
      revision: json['revision']! as int,
      document: json['document'] == null
          ? null
          : AnnotDocument.fromJson(_map(json['document'])),
      bounds: bounds == null
          ? null
          : {
              for (final MapEntry(:key, :value) in bounds.entries)
                int.parse('$key'): PixelRect.fromJson(value),
            },
      stepNumbers: steps == null
          ? null
          : {
              for (final MapEntry(:key, :value) in steps.entries)
                int.parse('$key'): value as int,
            },
      outputWidthPx: json['output_width_px']! as int,
      outputHeightPx: json['output_height_px']! as int,
      canUndo: json['can_undo']! as bool,
      canRedo: json['can_redo']! as bool,
      touched: json['touched'] as int?,
      touchedBounds: json['touched_bounds'] == null
          ? null
          : PixelRect.fromJson(json['touched_bounds']),
    );
  }

  /// The session.
  final int session;

  /// The capture being edited.
  final String id;

  /// Counts the changes made in this session, from 0.
  final int revision;

  /// The document; null in replies to gesture calls.
  final AnnotDocument? document;

  /// Every object's bounds as rendered, base-image pixels, by object id.
  /// Present exactly when [document] is.
  final Map<int, PixelRect>? bounds;

  /// The number each step badge shows, by object id. Present exactly when
  /// [document] is.
  final Map<int, int>? stepNumbers;

  /// Width of the exported image (after the crop).
  final int outputWidthPx;

  /// Height of the exported image.
  final int outputHeightPx;

  /// Whether `edit.undo` would do anything.
  final bool canUndo;

  /// Whether `edit.redo` would do anything.
  final bool canRedo;

  /// In replies to `edit.apply`: the object the command added or changed.
  final int? touched;

  /// In replies to `edit.apply`: the bounds of [touched] after the command.
  final PixelRect? touchedBounds;

  /// Whether this carries the document, bounds and step numbers.
  bool get isFull => document != null;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'session': session,
    'id': id,
    'revision': revision,
    'document': ?document?.toJson(),
    'bounds': ?bounds?.map((k, v) => MapEntry('$k', v.toJson())),
    'step_numbers': ?stepNumbers?.map((k, v) => MapEntry('$k', v)),
    'output_width_px': outputWidthPx,
    'output_height_px': outputHeightPx,
    'can_undo': canUndo,
    'can_redo': canRedo,
    'touched': ?touched,
    'touched_bounds': ?touchedBounds?.toJson(),
  };
}
