part of 'dto.dart';

// M5: the live show. The contract is `docs/notes/WAVE_20261201054417.md`.
// A show plan (`show.json`), its edit commands, the show session's state and
// result, and the angle grid. Times are integer microseconds (`…Us`) or
// milliseconds (`…Ms`) as the wire names them. Plan classes keep keys this
// version does not know and write them back.

/// What a scene shows.
enum SceneKind {
  /// A still image, full screen on the stage.
  slide,

  /// A video file, played on the stage.
  clip,

  /// A whole display, live.
  display,

  /// One window, live.
  window,

  /// A rectangle of a display, live.
  region;

  /// The value for a wire name; [slide] for one this version does not know.
  static SceneKind fromWire(Object? wire) =>
      values.firstWhere((k) => k.name == wire, orElse: () => slide);

  /// Whether it is recorded from the screen (display, window or region).
  bool get isLive => this == display || this == window || this == region;
}

/// Where a scene's picture comes from.
sealed class SceneSource {
  const SceneSource({this.extra});

  /// A still image (copied into the show's `media/`).
  const factory SceneSource.slide(VideoMedia media) = SlideSceneSource;

  /// A video file (copied; its in and out points kept).
  const factory SceneSource.clip(VideoMedia media, {int? inUs, int? outUs}) =
      ClipSceneSource;

  /// A whole display.
  const factory SceneSource.display(int display) = DisplaySceneSource;

  /// One window, with what finds it again when its id is gone.
  const factory SceneSource.window(
    int window, {
    String? appBundleId,
    String? appName,
    String? title,
  }) = WindowSceneSource;

  /// A rectangle of a display, in display-local points.
  const factory SceneSource.region(int display, CoreRect rect) =
      RegionSceneSource;

  /// Decodes the wire form.
  factory SceneSource.fromJson(Map<String, Object?> json) {
    Map<String, Object?>? rest(Set<String> known) =>
        _rest(json, {'kind', ...known});
    return switch (json['kind']) {
      'slide' => SlideSceneSource(
        VideoMedia.fromJson(_map(json['media'])),
        extra: rest(const {'media'}),
      ),
      'clip' => ClipSceneSource(
        VideoMedia.fromJson(_map(json['media'])),
        inUs: (json['in_us'] as num?)?.toInt(),
        outUs: (json['out_us'] as num?)?.toInt(),
        extra: rest(const {'media', 'in_us', 'out_us'}),
      ),
      'display' => DisplaySceneSource(
        _int(json['display']),
        extra: rest(const {'display'}),
      ),
      'window' => WindowSceneSource(
        _int(json['window']),
        appBundleId: json['app_bundle_id'] as String?,
        appName: json['app_name'] as String?,
        title: json['title'] as String?,
        extra: rest(const {'window', 'app_bundle_id', 'app_name', 'title'}),
      ),
      'region' => RegionSceneSource(
        _int(json['display']),
        CoreRect.fromJson(_map(json['rect'])),
        extra: rest(const {'display', 'rect'}),
      ),
      final kind => throw FormatException('unknown scene source kind', kind),
    };
  }

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// Slide, clip, display, window or region.
  SceneKind get kind;

  /// Whether it is recorded from the screen.
  bool get isLive => kind.isLive;

  /// The fields of the wire form other than `kind` and [extra].
  Map<String, Object?> _fields();

  /// The wire form.
  Map<String, Object?> toJson() => {...?extra, 'kind': kind.name, ..._fields()};

  @override
  bool operator ==(Object other) =>
      other is SceneSource && _jsonEquals(other.toJson(), toJson());

  @override
  int get hashCode => Object.hash(kind, _fields().length);
}

/// A still image scene.
final class SlideSceneSource extends SceneSource {
  /// Creates the source.
  const SlideSceneSource(this.media, {super.extra});

  /// The image (path relative to the show's bundle once saved).
  final VideoMedia media;

  @override
  SceneKind get kind => SceneKind.slide;

  @override
  Map<String, Object?> _fields() => {'media': media.toJson()};
}

/// A video file scene.
final class ClipSceneSource extends SceneSource {
  /// Creates the source.
  const ClipSceneSource(this.media, {this.inUs, this.outUs, super.extra});

  /// The video (path relative to the show's bundle once saved).
  final VideoMedia media;

  /// Where each visit starts playing; null for 0.
  final int? inUs;

  /// Where it stops (then holds); null for the file's end.
  final int? outUs;

  @override
  SceneKind get kind => SceneKind.clip;

  @override
  Map<String, Object?> _fields() => {
    'in_us': ?inUs,
    'out_us': ?outUs,
    'media': media.toJson(),
  };
}

/// A whole display, live.
final class DisplaySceneSource extends SceneSource {
  /// Creates the source.
  const DisplaySceneSource(this.display, {super.extra});

  /// The CoreGraphics display id.
  final int display;

  @override
  SceneKind get kind => SceneKind.display;

  @override
  Map<String, Object?> _fields() => {'display': display};
}

/// One window, live.
final class WindowSceneSource extends SceneSource {
  /// Creates the source.
  const WindowSceneSource(
    this.window, {
    this.appBundleId,
    this.appName,
    this.title,
    super.extra,
  });

  /// The CoreGraphics window id when it was picked.
  final int window;

  /// The owning app's bundle id.
  final String? appBundleId;

  /// The owning app's name.
  final String? appName;

  /// The window's title when it was picked.
  final String? title;

  @override
  SceneKind get kind => SceneKind.window;

  @override
  Map<String, Object?> _fields() => {
    'window': window,
    'app_bundle_id': ?appBundleId,
    'app_name': ?appName,
    'title': ?title,
  };
}

/// A rectangle of a display, live.
final class RegionSceneSource extends SceneSource {
  /// Creates the source.
  const RegionSceneSource(this.display, this.rect, {super.extra});

  /// The display id.
  final int display;

  /// The rectangle, display-local points.
  final CoreRect rect;

  @override
  SceneKind get kind => SceneKind.region;

  @override
  Map<String, Object?> _fields() => {'display': display, 'rect': rect.toJson()};
}

/// One scene of a show plan.
class Scene {
  /// Creates the scene.
  const Scene({
    required this.id,
    required this.label,
    this.key,
    this.notes,
    this.fill = false,
    required this.source,
    this.extra,
  });

  /// Decodes the wire form.
  factory Scene.fromJson(Map<String, Object?> json) => Scene(
    id: json['id']! as String,
    label: json['label'] as String? ?? '',
    key: (json['key'] as num?)?.toInt(),
    notes: json['notes'] as String?,
    fill: json['fill'] as bool? ?? false,
    source: SceneSource.fromJson(_map(json['source'])),
    extra: _rest(json, const {'id', 'label', 'key', 'notes', 'fill', 'source'}),
  );

  /// Unique in the plan.
  final String id;

  /// Its name, shown in the planner, the HUD and on program clips.
  final String label;

  /// Its number key, 1 to 9 (unique), or null for none.
  final int? key;

  /// Speaker notes (never rendered).
  final String? notes;

  /// Crop the picture to fill the output instead of fitting it inside.
  final bool fill;

  /// What it shows.
  final SceneSource source;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// Slide, clip, display, window or region.
  SceneKind get kind => source.kind;

  /// Whether it is recorded from the screen.
  bool get isLive => source.isLive;

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'id': id,
    'label': label,
    'key': ?key,
    'notes': ?notes,
    'fill': fill,
    'source': source.toJson(),
  };
}

/// The output frame of a show, in pixels.
class ShowOutput {
  /// Creates the size.
  const ShowOutput({required this.width, required this.height});

  /// Decodes the wire form.
  factory ShowOutput.fromJson(Map<String, Object?> json) =>
      ShowOutput(width: _int(json['width']), height: _int(json['height']));

  /// Width.
  final int width;

  /// Height.
  final int height;

  /// The wire form.
  Map<String, Object?> toJson() => {'width': width, 'height': height};

  @override
  bool operator ==(Object other) =>
      other is ShowOutput && other.width == width && other.height == height;

  @override
  int get hashCode => Object.hash(width, height);
}

/// A show plan: what `show.json` in the bundle holds.
class ShowPlan {
  /// Creates the plan.
  const ShowPlan({
    this.version = 1,
    required this.title,
    required this.output,
    this.background = AnnotColor.black,
    this.stageDisplay,
    this.scenes = const [],
    this.nextScene,
    this.extra,
  });

  /// Decodes the wire form.
  factory ShowPlan.fromJson(Map<String, Object?> json) => ShowPlan(
    version: _int(json['version'], 1),
    title: json['title'] as String? ?? '',
    output: json['output'] == null
        ? const ShowOutput(width: 1920, height: 1080)
        : ShowOutput.fromJson(_map(json['output'])),
    background: switch (json['background']) {
      final String hex => AnnotColor.tryParse(hex) ?? AnnotColor.black,
      _ => AnnotColor.black,
    },
    stageDisplay: (json['stage_display'] as num?)?.toInt(),
    scenes: [for (final s in _maps(json['scenes'])) Scene.fromJson(s)],
    nextScene: (json['next_scene'] as num?)?.toInt(),
    extra: _rest(json, const {
      'version',
      'title',
      'output',
      'background',
      'stage_display',
      'scenes',
      'next_scene',
    }),
  );

  /// Format version.
  final int version;

  /// The show's title.
  final String title;

  /// The output frame every scene is fitted (or filled) into.
  final ShowOutput output;

  /// The colour behind fitted scenes.
  final AnnotColor background;

  /// The display the stage fills; null for the setting's.
  final int? stageDisplay;

  /// The scenes, in order.
  final List<Scene> scenes;

  /// The number the next new scene's id (`scene-<n>`) takes; ids are never
  /// reused.
  final int? nextScene;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// The scene [id], or null.
  Scene? scene(String id) => scenes.where((s) => s.id == id).firstOrNull;

  /// The scene whose number key is [key], or null.
  Scene? sceneForKey(int key) => scenes.where((s) => s.key == key).firstOrNull;

  /// Whether any scene is live.
  bool get hasLive => scenes.any((s) => s.isLive);

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'version': version,
    'title': title,
    'output': output.toJson(),
    'background': background.hex,
    'stage_display': ?stageDisplay,
    'scenes': [for (final s in scenes) s.toJson()],
    'next_scene': ?nextScene,
  };

  @override
  bool operator ==(Object other) =>
      other is ShowPlan && _jsonEquals(other.toJson(), toJson());

  @override
  int get hashCode => Object.hash(title, scenes.length);
}

/// One edit of a show plan (`show.edit`). The wire form is `{"op": …}`.
sealed class PlanCommand {
  const PlanCommand();

  /// Decodes the wire form.
  factory PlanCommand.fromJson(Map<String, Object?> json) =>
      switch (json['op']) {
        'add_scenes' => AddScenesCommand(
          ids: json['ids'] == null
              ? null
              : [for (final i in json['ids']! as List) i as String],
          media: json['media'] == null
              ? null
              : [for (final m in _maps(json['media'])) VideoMedia.fromJson(m)],
          live: json['live'] == null
              ? null
              : [for (final s in _maps(json['live'])) SceneSource.fromJson(s)],
          atIndex: (json['at_index'] as num?)?.toInt(),
        ),
        'remove' => RemoveSceneCommand(json['scene']! as String),
        'reorder' => ReorderSceneCommand(
          scene: json['scene']! as String,
          index: _int(json['index']),
        ),
        'source' => SceneSourceCommand(
          scene: json['scene']! as String,
          source: SceneSource.fromJson(_map(json['source'])),
        ),
        'set' => SetSceneCommand(
          scene: json['scene']! as String,
          label: json['label'] as String?,
          key: json.containsKey('key')
              ? Change((json['key'] as num?)?.toInt())
              : null,
          notes: json.containsKey('notes')
              ? Change(json['notes'] as String?)
              : null,
          fill: json['fill'] as bool?,
        ),
        'output' => PlanOutputCommand(
          width: _int(json['width']),
          height: _int(json['height']),
        ),
        'background' => PlanBackgroundCommand(
          AnnotColor.fromJson(json['color']),
        ),
        'title' => PlanTitleCommand(json['title'] as String? ?? ''),
        'stage_display' => PlanStageDisplayCommand(
          (json['display'] as num?)?.toInt(),
        ),
        final op => throw FormatException('unknown plan command op', op),
      };

  /// The wire form.
  Map<String, Object?> toJson();
}

/// Adds scenes at [atIndex] (the end when null): a slide or clip scene per
/// library item of [ids] (the core copies their files into the show) and per
/// entry of [media], then a live scene per entry of [live].
final class AddScenesCommand extends PlanCommand {
  /// Creates the command.
  const AddScenesCommand({this.ids, this.media, this.live, this.atIndex});

  /// Library items (stills and videos) to add as slide and clip scenes.
  final List<String>? ids;

  /// Images and videos to add as slide and clip scenes.
  final List<VideoMedia>? media;

  /// Live sources to add as display, window and region scenes.
  final List<SceneSource>? live;

  /// Where among the scenes; null for the end.
  final int? atIndex;

  @override
  Map<String, Object?> toJson() => {
    'op': 'add_scenes',
    'ids': ?ids,
    if (media case final m?) 'media': [for (final e in m) e.toJson()],
    if (live case final l?) 'live': [for (final e in l) e.toJson()],
    'at_index': ?atIndex,
  };
}

/// Removes the scene.
final class RemoveSceneCommand extends PlanCommand {
  /// Creates the command.
  const RemoveSceneCommand(this.scene);

  /// The scene's id.
  final String scene;

  @override
  Map<String, Object?> toJson() => {'op': 'remove', 'scene': scene};
}

/// Moves the scene to [index] among the scenes.
final class ReorderSceneCommand extends PlanCommand {
  /// Creates the command.
  const ReorderSceneCommand({required this.scene, required this.index});

  /// The scene's id.
  final String scene;

  /// Its new place, from 0.
  final int index;

  @override
  Map<String, Object?> toJson() => {
    'op': 'reorder',
    'scene': scene,
    'index': index,
  };
}

/// Replaces what the scene shows (a live scene picked again).
final class SceneSourceCommand extends PlanCommand {
  /// Creates the command.
  const SceneSourceCommand({required this.scene, required this.source});

  /// The scene's id.
  final String scene;

  /// The new source.
  final SceneSource source;

  @override
  Map<String, Object?> toJson() => {
    'op': 'source',
    'scene': scene,
    'source': source.toJson(),
  };
}

/// Sets the given fields of a scene. `key: Change(null)` removes its key,
/// `notes: Change(null)` its notes.
final class SetSceneCommand extends PlanCommand {
  /// Creates the command.
  const SetSceneCommand({
    required this.scene,
    this.label,
    this.key,
    this.notes,
    this.fill,
  });

  /// The scene's id.
  final String scene;

  /// A new label.
  final String? label;

  /// A new number key (1 to 9, unique in the plan) or none.
  final Change<int?>? key;

  /// New notes or none.
  final Change<String?>? notes;

  /// Fill instead of fit.
  final bool? fill;

  @override
  Map<String, Object?> toJson() => {
    'op': 'set',
    'scene': scene,
    'label': ?label,
    if (key case final k?) 'key': k.value,
    if (notes case final n?) 'notes': n.value,
    'fill': ?fill,
  };
}

/// Renames the show.
final class PlanTitleCommand extends PlanCommand {
  /// Creates the command.
  const PlanTitleCommand(this.title);

  /// The new title.
  final String title;

  @override
  Map<String, Object?> toJson() => {'op': 'title', 'title': title};
}

/// Sets the output frame (clamped to 16 to 8192, rounded down to even).
final class PlanOutputCommand extends PlanCommand {
  /// Creates the command.
  const PlanOutputCommand({required this.width, required this.height});

  /// Width in pixels.
  final int width;

  /// Height in pixels.
  final int height;

  @override
  Map<String, Object?> toJson() => {
    'op': 'output',
    'width': width,
    'height': height,
  };
}

/// Sets the colour behind fitted scenes.
final class PlanBackgroundCommand extends PlanCommand {
  /// Creates the command.
  const PlanBackgroundCommand(this.color);

  /// The colour.
  final AnnotColor color;

  @override
  Map<String, Object?> toJson() => {'op': 'background', 'color': color.hex};
}

/// Sets the stage display; null follows the setting.
final class PlanStageDisplayCommand extends PlanCommand {
  /// Creates the command.
  const PlanStageDisplayCommand(this.display);

  /// The display id, or null.
  final int? display;

  @override
  Map<String, Object?> toJson() => {'op': 'stage_display', 'display': ?display};
}

/// Whether a scene can be shown now (`show.get`).
class SceneAvailability {
  /// Creates the entry.
  const SceneAvailability({
    required this.scene,
    required this.available,
    this.reason,
  });

  /// Decodes the wire form.
  factory SceneAvailability.fromJson(Map<String, Object?> json) =>
      SceneAvailability(
        scene: json['scene']! as String,
        available: json['available'] as bool? ?? false,
        reason: json['reason'] as String?,
      );

  /// The scene's id.
  final String scene;

  /// Whether it can be shown (window open, display connected, file there).
  final bool available;

  /// Why not, when it cannot.
  final String? reason;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'scene': scene,
    'available': available,
    'reason': ?reason,
  };
}

/// Reply to `show.get` and `show.edit`.
class ShowInfo {
  /// Creates the reply.
  const ShowInfo({
    required this.id,
    required this.plan,
    this.scenes = const [],
    this.recorded = false,
    this.durationUs,
  });

  /// Decodes the wire form.
  factory ShowInfo.fromJson(Map<String, Object?> json) => ShowInfo(
    id: json['id']! as String,
    plan: ShowPlan.fromJson(_map(json['plan'])),
    scenes: [
      for (final s in _maps(json['scenes'])) SceneAvailability.fromJson(s),
    ],
    recorded: json['recorded'] as bool? ?? false,
    durationUs: (json['duration_us'] as num?)?.toInt(),
  );

  /// The library item.
  final String id;

  /// The plan.
  final ShowPlan plan;

  /// Each scene's availability, resolved when the reply was made.
  final List<SceneAvailability> scenes;

  /// Whether the show has been recorded (it has a timeline).
  final bool recorded;

  /// The recorded timeline's length, when recorded.
  final int? durationUs;

  /// The availability of scene [id], or null.
  SceneAvailability? availability(String id) =>
      scenes.where((s) => s.scene == id).firstOrNull;

  /// Whether scene [id] is available (true when not reported).
  bool isAvailable(String id) => availability(id)?.available ?? true;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'id': id,
    'plan': plan.toJson(),
    'scenes': [for (final s in scenes) s.toJson()],
    'recorded': recorded,
    'duration_us': ?durationUs,
  };
}

/// Where a show session is.
enum ShowPhase {
  /// Counting down; nothing is recorded yet.
  countdown,

  /// Recording.
  live,

  /// Paused: every source and the clock stopped at one host time.
  paused,

  /// Finishing the sources and building the timeline.
  stopping;

  /// The value for a wire name; [stopping] for one this version does not
  /// know.
  static ShowPhase fromWire(Object? wire) =>
      values.firstWhere((p) => p.name == wire, orElse: () => stopping);
}

/// Whether the stage window is on screen.
enum StageVisibility {
  /// Showing a slide or clip scene (or the countdown).
  shown,

  /// Ordered out for a live scene.
  hidden;

  /// The value for a wire name; [shown] for one this version does not know.
  static StageVisibility fromWire(Object? wire) =>
      wire == 'hidden' ? hidden : shown;
}

/// One live source being recorded.
class ShowSourceStatus {
  /// Creates the status.
  const ShowSourceStatus({
    required this.angle,
    required this.label,
    this.fps = 0,
    this.dropped = 0,
    this.ok = true,
  });

  /// Decodes the wire form.
  factory ShowSourceStatus.fromJson(Map<String, Object?> json) =>
      ShowSourceStatus(
        angle: json['angle']! as String,
        label: json['label'] as String? ?? '',
        fps: _dbl(json['fps']),
        dropped: _int(json['dropped']),
        ok: json['ok'] as bool? ?? true,
      );

  /// The angle id it becomes.
  final String angle;

  /// Its label (the scene's, or the scenes' joined).
  final String label;

  /// Frames a second now.
  final double fps;

  /// Frames dropped so far.
  final int dropped;

  /// Whether it is still recording (false once it failed or ended).
  final bool ok;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'angle': angle,
    'label': label,
    'fps': fps,
    'dropped': dropped,
    'ok': ok,
  };
}

/// A show session in progress (`show.*`, `show.state`).
class ShowState {
  /// Creates the state.
  const ShowState({
    required this.show,
    required this.id,
    required this.state,
    required this.scene,
    required this.sceneIndex,
    required this.scenes,
    required this.sceneKind,
    this.stage = StageVisibility.shown,
    this.activatePid,
    required this.elapsedMs,
    required this.sceneElapsedMs,
    this.countdownMs,
    this.sources = const [],
    this.annotations = 0,
    this.levelDbfs,
    this.notes,
    this.nextScene,
    this.hotkeysFailed = const [],
  });

  /// Decodes the wire form.
  factory ShowState.fromJson(Map<String, Object?> json) => ShowState(
    show: _int(json['show']),
    id: json['id']! as String,
    state: ShowPhase.fromWire(json['state']),
    scene: json['scene'] as String? ?? '',
    sceneIndex: _int(json['scene_index']),
    scenes: _int(json['scenes']),
    sceneKind: SceneKind.fromWire(json['scene_kind']),
    stage: StageVisibility.fromWire(json['stage']),
    activatePid: (json['activate_pid'] as num?)?.toInt(),
    elapsedMs: _int(json['elapsed_ms']),
    sceneElapsedMs: _int(json['scene_elapsed_ms']),
    countdownMs: (json['countdown_ms'] as num?)?.toInt(),
    sources: [
      for (final s in _maps(json['sources'])) ShowSourceStatus.fromJson(s),
    ],
    annotations: _int(json['annotations']),
    levelDbfs: _dbfs(json['level_dbfs']),
    notes: json['notes'] as String?,
    nextScene: json['next_scene'] as String?,
    hotkeysFailed: [
      for (final h in (json['hotkeys_failed'] as List?) ?? const [])
        h as String,
    ],
  );

  /// The session number the other `show.*` ops take.
  final int show;

  /// The show's library item.
  final String id;

  /// Countdown, live, paused or stopping.
  final ShowPhase state;

  /// The scene on now (during the countdown, the one that starts).
  final String scene;

  /// Its place in the plan, from 0.
  final int sceneIndex;

  /// How many scenes the plan has.
  final int scenes;

  /// What the current scene is.
  final SceneKind sceneKind;

  /// Whether the stage window should be on screen.
  final StageVisibility stage;

  /// For a window scene: the process Swift brings to the front.
  final int? activatePid;

  /// Show time so far (pauses and the countdown excluded).
  final int elapsedMs;

  /// How long the current scene has been on.
  final int sceneElapsedMs;

  /// During the countdown: how long is left.
  final int? countdownMs;

  /// The live sources being recorded.
  final List<ShowSourceStatus> sources;

  /// How many live annotations are on the stage.
  final int annotations;

  /// The mic's level now, dBFS; null when not known.
  final double? levelDbfs;

  /// The current scene's notes.
  final String? notes;

  /// The next scene's id, if any.
  final String? nextScene;

  /// Global shortcuts that could not be registered (taken by another app).
  final List<String> hotkeysFailed;

  /// Whether the current scene is live (the stage is hidden).
  bool get isLive => sceneKind.isLive;

  /// Whether the scene on is the last.
  bool get atLast => scenes == 0 || sceneIndex >= scenes - 1;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'show': show,
    'id': id,
    'state': state.name,
    'scene': scene,
    'scene_index': sceneIndex,
    'scenes': scenes,
    'scene_kind': sceneKind.name,
    'stage': stage.name,
    'activate_pid': ?activatePid,
    'elapsed_ms': elapsedMs,
    'scene_elapsed_ms': sceneElapsedMs,
    'countdown_ms': ?countdownMs,
    'sources': [for (final s in sources) s.toJson()],
    'annotations': annotations,
    'level_dbfs': ?levelDbfs,
    'notes': ?notes,
    'next_scene': ?nextScene,
    'hotkeys_failed': hotkeysFailed,
  };
}

/// Reply to `show.annot`.
class ShowAnnotReply {
  /// Creates the reply.
  const ShowAnnotReply({required this.state, this.touched = const []});

  /// Decodes the wire form.
  factory ShowAnnotReply.fromJson(Map<String, Object?> json) => ShowAnnotReply(
    state: ShowState.fromJson(_map(json['state'])),
    touched: [for (final t in (json['touched'] as List?) ?? const []) t as int],
  );

  /// The session now.
  final ShowState state;

  /// The live annotations the command added or changed.
  final List<int> touched;
}

/// Reply to `show.stop`.
class ShowResult {
  /// Creates the reply.
  const ShowResult({
    required this.item,
    required this.durationUs,
    required this.sources,
  });

  /// Decodes the wire form.
  factory ShowResult.fromJson(Map<String, Object?> json) => ShowResult(
    item: CaptureItem.fromJson(_map(json['item'])),
    durationUs: _int(json['duration_us']),
    sources: _int(json['sources']),
  );

  /// The show's library item, recorded (open it with `video.open`).
  final CaptureItem item;

  /// The show's length.
  final int durationUs;

  /// How many live sources were recorded.
  final int sources;
}

/// Where one angle sits in the angle grid's texture.
class AngleCell {
  /// Creates the cell.
  const AngleCell({
    required this.angle,
    required this.label,
    required this.x,
    required this.y,
    required this.width,
    required this.height,
  });

  /// Decodes the wire form.
  factory AngleCell.fromJson(Map<String, Object?> json) {
    final rect = _map(json['rect']);
    return AngleCell(
      angle: json['angle']! as String,
      label: json['label'] as String? ?? '',
      x: _dbl(rect['x']),
      y: _dbl(rect['y']),
      width: _dbl(rect['width']),
      height: _dbl(rect['height']),
    );
  }

  /// The angle id ([VideoAngle.id]).
  final String angle;

  /// Its label.
  final String label;

  /// Left edge, texture pixels.
  final double x;

  /// Top edge, texture pixels.
  final double y;

  /// Width, texture pixels.
  final double width;

  /// Height, texture pixels.
  final double height;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'angle': angle,
    'label': label,
    'rect': {'x': x, 'y': y, 'width': width, 'height': height},
  };
}

/// Reply to `video.angles_attach`: the grid the core renders.
class AnglesInfo {
  /// Creates the reply.
  const AnglesInfo({
    this.angles = const [],
    required this.width,
    required this.height,
  });

  /// Decodes the wire form.
  factory AnglesInfo.fromJson(Map<String, Object?> json) => AnglesInfo(
    angles: [for (final a in _maps(json['angles'])) AngleCell.fromJson(a)],
    width: _int(json['width']),
    height: _int(json['height']),
  );

  /// Each angle's cell, in the document's angle order.
  final List<AngleCell> angles;

  /// The texture's width, pixels.
  final int width;

  /// The texture's height, pixels.
  final int height;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'angles': [for (final a in angles) a.toJson()],
    'width': width,
    'height': height,
  };
}

/// A show session changed: each change, and once a second while live.
/// Null when it ended.
final class ShowStateChanged extends CoreEvent {
  /// Creates the event.
  const ShowStateChanged(this.state);

  /// The session, or null when there is none.
  final ShowState? state;
}
