part of 'dto.dart';

// The video document (`showoff-timeline`), its commands, the video edit
// session's state, export presets and jobs, and their events. The contract
// is `docs/notes/WAVE_20261130221546.md`. Times are integer microseconds
// (`…Us`); timeline time is the output's, source time a media file's own.
// Every class keeps the keys this version does not know and writes them
// back, as the annotation model does.

/// The keys of [json] not in [known], or null when there are none.
Map<String, Object?>? _rest(Map<String, Object?> json, Set<String> known) {
  final rest = {
    for (final MapEntry(:key, :value) in json.entries)
      if (!known.contains(key)) key: value,
  };
  return rest.isEmpty ? null : rest;
}

int _int(Object? value, [int fallback = 0]) =>
    value == null ? fallback : (value as num).toInt();

double _dbl(Object? value, [double fallback = 0]) =>
    value == null ? fallback : (value as num).toDouble();

List<Map<String, Object?>> _maps(Object? value) => [
  for (final v in (value as List?) ?? const []) _map(v),
];

/// How a keyframed value travels from one key to the next.
enum Ease {
  /// A straight line.
  linear('linear'),

  /// Stays at this key's value until the next key.
  hold('hold'),

  /// Starts slowly.
  easeIn('ease_in'),

  /// Ends slowly.
  easeOut('ease_out'),

  /// Starts and ends slowly. The default.
  easeInOut('ease_in_out');

  const Ease(this.wire);

  /// The name used on the wire.
  final String wire;

  /// The value for a wire name; [easeInOut] for one this version does not
  /// know (or none).
  static Ease fromWire(Object? wire) =>
      values.firstWhere((e) => e.wire == wire, orElse: () => easeInOut);
}

/// What a media file or a track holds.
enum MediaKind {
  /// Video (and maybe audio streams).
  video,

  /// A still image (M4 imports).
  image,

  /// Audio only.
  audio;

  /// The value for a wire name; [video] for one this version does not know.
  static MediaKind fromWire(Object? wire) =>
      values.firstWhere((k) => k.name == wire, orElse: () => video);
}

/// Which recorded audio a stream or track is.
enum AudioRole {
  /// System audio.
  system,

  /// The microphone.
  mic,

  /// Narration recorded afterwards: voiceover takes and narration passes
  /// (M4). Only tracks have it.
  voice;

  /// The value for a wire name, or null for none or one this version does
  /// not know.
  static AudioRole? fromWire(Object? wire) =>
      values.where((r) => r.name == wire).firstOrNull;
}

/// One stream of a media file.
class MediaStream {
  /// Creates the stream.
  const MediaStream({
    required this.index,
    required this.kind,
    this.role,
    this.channels,
    this.extra,
  });

  /// Decodes the wire form.
  factory MediaStream.fromJson(Map<String, Object?> json) => MediaStream(
    index: _int(json['index']),
    kind: MediaKind.fromWire(json['kind']),
    role: AudioRole.fromWire(json['role']),
    channels: json['channels'] as int?,
    extra: _rest(json, const {'index', 'kind', 'role', 'channels'}),
  );

  /// The stream's index in the file.
  final int index;

  /// [MediaKind.video] or [MediaKind.audio].
  final MediaKind kind;

  /// For audio: system or mic.
  final AudioRole? role;

  /// For audio: the channel count.
  final int? channels;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'index': index,
    'kind': kind.name,
    'role': ?role?.name,
    'channels': ?channels,
  };
}

/// A file the document uses.
class VideoMedia {
  /// Creates the entry.
  const VideoMedia({
    required this.id,
    required this.path,
    required this.kind,
    required this.durationUs,
    this.widthPx,
    this.heightPx,
    this.streams = const [],
    this.instanceOf,
    this.originalName,
    this.showOffsetUs,
    this.angle,
    this.extra,
  });

  /// Decodes the wire form.
  factory VideoMedia.fromJson(Map<String, Object?> json) => VideoMedia(
    id: json['id']! as String,
    path: json['path']! as String,
    kind: MediaKind.fromWire(json['kind']),
    durationUs: _int(json['duration_us']),
    widthPx: json['width_px'] as int?,
    heightPx: json['height_px'] as int?,
    streams: [for (final s in _maps(json['streams'])) MediaStream.fromJson(s)],
    instanceOf: json['instance_of'] as String?,
    originalName: json['original_name'] as String?,
    showOffsetUs: (json['show_offset_us'] as num?)?.toInt(),
    angle: json['angle'] as String?,
    extra: _rest(json, const {
      'id',
      'path',
      'kind',
      'duration_us',
      'width_px',
      'height_px',
      'streams',
      'instance_of',
      'original_name',
      'show_offset_us',
      'angle',
    }),
  );

  /// The media id clips name.
  final String id;

  /// Relative to the bundle, or absolute (M4 imports).
  final String path;

  /// What the file is.
  final MediaKind kind;

  /// Its length.
  final int durationUs;

  /// Its picture's width, for video and images.
  final int? widthPx;

  /// Its picture's height, for video and images.
  final int? heightPx;

  /// Its streams.
  final List<MediaStream> streams;

  /// For a revisited slide: the media entry it is another showing of (same
  /// file; its own annotations).
  final String? instanceOf;

  /// For an import: the file's name as it was on disk.
  final String? originalName;

  /// For a show's live source: the show time of its source time 0 (its
  /// first frame). Its source time is show time less this.
  final int? showOffsetUs;

  /// For a show's live source: the angle id ([VideoAngle.id]) it is.
  final String? angle;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// Whether it is a show's live source.
  bool get isLiveSource => showOffsetUs != null || angle != null;

  /// Whether it is a still image.
  bool get isImage => kind == MediaKind.image;

  /// The entry it is a showing of: [instanceOf], or itself.
  String get root => instanceOf ?? id;

  /// Whether it has an audio stream.
  bool get hasAudio => streams.any((s) => s.kind == MediaKind.audio);

  /// A copy with the given fields replaced.
  VideoMedia copyWith({
    String? id,
    String? path,
    Change<String?>? instanceOf,
  }) => VideoMedia(
    id: id ?? this.id,
    path: path ?? this.path,
    kind: kind,
    durationUs: durationUs,
    widthPx: widthPx,
    heightPx: heightPx,
    streams: streams,
    instanceOf: instanceOf == null ? this.instanceOf : instanceOf.value,
    originalName: originalName,
    showOffsetUs: showOffsetUs,
    angle: angle,
    extra: extra,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'id': id,
    'path': path,
    'kind': kind.name,
    'duration_us': durationUs,
    'width_px': ?widthPx,
    'height_px': ?heightPx,
    if (streams.isNotEmpty) 'streams': [for (final s in streams) s.toJson()],
    'instance_of': ?instanceOf,
    'original_name': ?originalName,
    'show_offset_us': ?showOffsetUs,
    'angle': ?angle,
  };
}

/// A piece of a media file placed on a track.
class VideoClip {
  /// Creates the clip.
  const VideoClip({
    required this.id,
    required this.media,
    this.stream,
    required this.startUs,
    required this.sourceInUs,
    required this.sourceOutUs,
    this.speed = 1,
    this.gainDb = 0,
    this.link,
    this.notes,
    this.fill = false,
    this.hold = false,
    this.scene,
    this.extra,
  });

  /// Decodes the wire form.
  factory VideoClip.fromJson(Map<String, Object?> json) => VideoClip(
    id: _int(json['id']),
    media: json['media']! as String,
    stream: json['stream'] as int?,
    startUs: _int(json['start_us']),
    sourceInUs: _int(json['source_in_us']),
    sourceOutUs: _int(json['source_out_us']),
    speed: _dbl(json['speed'], 1),
    gainDb: _dbl(json['gain_db']),
    link: json['link'] as int?,
    notes: json['notes'] as String?,
    fill: json['fill'] as bool? ?? false,
    hold: json['hold'] as bool? ?? false,
    scene: json['scene'] as String?,
    extra: _rest(json, const {
      'id',
      'media',
      'stream',
      'start_us',
      'source_in_us',
      'source_out_us',
      'speed',
      'gain_db',
      'link',
      'notes',
      'fill',
      'hold',
      'scene',
    }),
  );

  /// Unique in the document.
  final int id;

  /// The [VideoMedia.id] it shows.
  final String media;

  /// For audio, the stream index.
  final int? stream;

  /// Where it starts on the timeline.
  final int startUs;

  /// Where it starts in the media.
  final int sourceInUs;

  /// Where it ends in the media.
  final int sourceOutUs;

  /// Playback speed, 0.25 to 4.
  final double speed;

  /// Gain in dB.
  final double gainDb;

  /// Clips with the same link move together.
  final int? link;

  /// A slide's speaker notes (never rendered).
  final String? notes;

  /// Crop the picture to fill the output instead of fitting it inside.
  final bool fill;

  /// Shows its video media's last frame for its length (a clip slide shown
  /// longer than it plays); its source time runs on past the file's end.
  final bool hold;

  /// In a show: the plan scene this program clip came from.
  final String? scene;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// Its length on the timeline: the source span over the speed, rounded
  /// down (so the halves of a split never add up to more than the whole).
  int get durationUs => ((sourceOutUs - sourceInUs) / speed + 1e-9).floor();

  /// Where it ends on the timeline.
  int get endUs => startUs + durationUs;

  /// A copy with the given fields replaced.
  VideoClip copyWith({
    int? id,
    int? startUs,
    int? sourceInUs,
    int? sourceOutUs,
    double? speed,
    double? gainDb,
    Change<int?>? link,
    String? media,
    Change<String?>? notes,
    bool? fill,
    bool? hold,
    Change<String?>? scene,
  }) => VideoClip(
    id: id ?? this.id,
    media: media ?? this.media,
    stream: stream,
    startUs: startUs ?? this.startUs,
    sourceInUs: sourceInUs ?? this.sourceInUs,
    sourceOutUs: sourceOutUs ?? this.sourceOutUs,
    speed: speed ?? this.speed,
    gainDb: gainDb ?? this.gainDb,
    link: link == null ? this.link : link.value,
    notes: notes == null ? this.notes : notes.value,
    fill: fill ?? this.fill,
    hold: hold ?? this.hold,
    scene: scene == null ? this.scene : scene.value,
    extra: extra,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'id': id,
    'media': media,
    'stream': ?stream,
    'start_us': startUs,
    'source_in_us': sourceInUs,
    'source_out_us': sourceOutUs,
    'speed': speed,
    'gain_db': gainDb,
    'link': ?link,
    'notes': ?notes,
    if (fill) 'fill': true,
    if (hold) 'hold': true,
    'scene': ?scene,
  };
}

/// A lane of clips. Video tracks come first, top to bottom, then audio.
class VideoTrack {
  /// Creates the track.
  const VideoTrack({
    required this.id,
    required this.kind,
    this.role,
    this.muted = false,
    this.gainDb = 0,
    this.clips = const [],
    this.extra,
  });

  /// Decodes the wire form.
  factory VideoTrack.fromJson(Map<String, Object?> json) => VideoTrack(
    id: _int(json['id']),
    kind: MediaKind.fromWire(json['kind']),
    role: AudioRole.fromWire(json['role']),
    muted: json['muted'] as bool? ?? false,
    gainDb: _dbl(json['gain_db']),
    clips: [for (final c in _maps(json['clips'])) VideoClip.fromJson(c)],
    extra: _rest(json, const {
      'id',
      'kind',
      'role',
      'muted',
      'gain_db',
      'clips',
    }),
  );

  /// Unique in the document.
  final int id;

  /// [MediaKind.video] or [MediaKind.audio].
  final MediaKind kind;

  /// For audio: system or mic.
  final AudioRole? role;

  /// Whether it is silent.
  final bool muted;

  /// Gain in dB.
  final double gainDb;

  /// Its clips, by start time.
  final List<VideoClip> clips;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// Whether this is an audio track.
  bool get isAudio => kind == MediaKind.audio;

  /// Where its last clip ends, or 0.
  int get endUs => clips.fold(0, (end, c) => c.endUs > end ? c.endUs : end);

  /// A copy with the given fields replaced.
  VideoTrack copyWith({bool? muted, double? gainDb, List<VideoClip>? clips}) =>
      VideoTrack(
        id: id,
        kind: kind,
        role: role,
        muted: muted ?? this.muted,
        gainDb: gainDb ?? this.gainDb,
        clips: clips ?? this.clips,
        extra: extra,
      );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'id': id,
    'kind': kind.name,
    'role': ?role?.name,
    'muted': muted,
    'gain_db': gainDb,
    'clips': [for (final c in clips) c.toJson()],
  };
}

/// One keyframe of an annotation property, at a source time.
class VideoKey {
  /// Creates the key.
  const VideoKey({
    required this.tUs,
    required this.value,
    this.ease = Ease.easeInOut,
  });

  /// Decodes the wire form.
  factory VideoKey.fromJson(Map<String, Object?> json) => VideoKey(
    tUs: _int(json['t_us']),
    value: _dbl(json['value']),
    ease: Ease.fromWire(json['ease']),
  );

  /// Source time of the primary recording.
  final int tUs;

  /// The value there.
  final double value;

  /// How the value travels to the next key.
  final Ease ease;

  /// The wire form.
  Map<String, Object?> toJson() => {
    't_us': tUs,
    'value': value,
    'ease': ease.wire,
  };

  @override
  bool operator ==(Object other) =>
      other is VideoKey &&
      other.tUs == tUs &&
      other.value == value &&
      other.ease == ease;

  @override
  int get hashCode => Object.hash(tUs, value, ease);
}

/// The keyframeable properties of an annotation.
abstract final class AnnotProp {
  /// Horizontal offset of the object, px.
  static const x = 'x';

  /// Vertical offset of the object, px.
  static const y = 'y';

  /// Scale, 1 is the drawn size.
  static const scale = 'scale';

  /// Rotation in degrees.
  static const rotation = 'rotation';

  /// Opacity, 0 to 1.
  static const opacity = 'opacity';

  /// All of them.
  static const all = [x, y, scale, rotation, opacity];
}

/// The video timing of an annotation object: in and out points and
/// keyframes. Kept in the object's JSON (as [AnnotShape.extra] here), and
/// ignored by stills.
extension AnnotTiming on AnnotObject {
  /// The media entry it sits on; null for the primary recording (M4).
  String? get media => shape.extra?['media'] as String?;

  /// Whether it sits on [mediaId], given the document's [primary].
  bool isOn(String mediaId, String? primary) => (media ?? primary) == mediaId;

  /// Where it appears, source time; null for the start of the recording.
  int? get inUs => (shape.extra?['in_us'] as num?)?.toInt();

  /// Where it disappears, source time; null for the end of the recording.
  int? get outUs => (shape.extra?['out_us'] as num?)?.toInt();

  /// Its keyframes, by property ([AnnotProp]).
  Map<String, List<VideoKey>> get keys {
    final raw = shape.extra?['keys'];
    if (raw is! Map) return const {};
    return {
      for (final MapEntry(:key, :value) in raw.entries)
        '$key': [for (final k in _maps(value)) VideoKey.fromJson(k)],
    };
  }

  /// Whether it shows at source time [tUs] (keyframes aside).
  bool visibleAt(int tUs) =>
      (inUs == null || tUs >= inUs!) && (outUs == null || tUs < outUs!);
}

/// One camera keyframe: the view at a source time.
class CameraKey {
  /// Creates the key.
  const CameraKey({
    required this.tUs,
    required this.rect,
    this.ease = Ease.easeInOut,
    this.auto = false,
  });

  /// Decodes the wire form.
  factory CameraKey.fromJson(Map<String, Object?> json) => CameraKey(
    tUs: _int(json['t_us']),
    rect: PixelRect.fromJson(json['rect']),
    ease: Ease.fromWire(json['ease']),
    auto: json['auto'] as bool? ?? false,
  );

  /// Source time of the primary recording.
  final int tUs;

  /// The view, source pixels, of the output's aspect.
  final PixelRect rect;

  /// How the view travels to the next key.
  final Ease ease;

  /// Whether auto zoom made it (regenerating replaces only these).
  final bool auto;

  /// A copy with the given fields replaced.
  CameraKey copyWith({int? tUs, PixelRect? rect, Ease? ease, bool? auto}) =>
      CameraKey(
        tUs: tUs ?? this.tUs,
        rect: rect ?? this.rect,
        ease: ease ?? this.ease,
        auto: auto ?? this.auto,
      );

  /// The wire form.
  Map<String, Object?> toJson() => {
    't_us': tUs,
    'rect': rect.toJson(),
    'ease': ease.wire,
    'auto': auto,
  };

  @override
  bool operator ==(Object other) =>
      other is CameraKey &&
      other.tUs == tUs &&
      other.rect == rect &&
      other.ease == ease &&
      other.auto == auto;

  @override
  int get hashCode => Object.hash(tUs, rect, ease, auto);
}

/// Crop and zoom in one.
class VideoCamera {
  /// Creates the camera.
  const VideoCamera({required this.base, this.keys = const [], this.extra});

  /// Decodes the wire form.
  factory VideoCamera.fromJson(Map<String, Object?> json) => VideoCamera(
    base: PixelRect.fromJson(json['base']),
    keys: [for (final k in _maps(json['keys'])) CameraKey.fromJson(k)],
    extra: _rest(json, const {'base', 'keys'}),
  );

  /// The static crop, source pixels of the primary video.
  final PixelRect base;

  /// The keyframes, by time. With none, [base] is the view.
  final List<CameraKey> keys;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// A copy with the given fields replaced.
  VideoCamera copyWith({PixelRect? base, List<CameraKey>? keys}) => VideoCamera(
    base: base ?? this.base,
    keys: keys ?? this.keys,
    extra: extra,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'base': base.toJson(),
    'keys': [for (final k in keys) k.toJson()],
  };
}

/// How the cursor is drawn from the input track.
class CursorSettings {
  /// Creates the settings.
  const CursorSettings({
    this.show = true,
    this.size = 1,
    this.smoothing = 0.5,
    this.hideIdleMs,
    this.clickRings = true,
    this.clickSound = false,
    this.keystrokes = false,
    this.extra,
  });

  /// Decodes the wire form.
  factory CursorSettings.fromJson(Map<String, Object?> json) => CursorSettings(
    show: json['show'] as bool? ?? true,
    size: _dbl(json['size'], 1),
    smoothing: _dbl(json['smoothing'], 0.5),
    hideIdleMs: json['hide_idle_ms'] as int?,
    clickRings: json['click_rings'] as bool? ?? true,
    clickSound: json['click_sound'] as bool? ?? false,
    keystrokes: json['keystrokes'] as bool? ?? false,
    extra: _rest(json, const {
      'show',
      'size',
      'smoothing',
      'hide_idle_ms',
      'click_rings',
      'click_sound',
      'keystrokes',
    }),
  );

  /// Draw the cursor.
  final bool show;

  /// Its size, 0.5 to 3.
  final double size;

  /// Smoothing of its path, 0 to 1.
  final double smoothing;

  /// Hide it after this many ms without movement; null never hides it.
  final int? hideIdleMs;

  /// Rings at clicks.
  final bool clickRings;

  /// A sound at clicks.
  final bool clickSound;

  /// Show keystrokes (only when keys were recorded).
  final bool keystrokes;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// A copy with the given fields replaced. `hideIdleMs: Change(null)`
  /// turns idle hiding off.
  CursorSettings copyWith({
    bool? show,
    double? size,
    double? smoothing,
    Change<int?>? hideIdleMs,
    bool? clickRings,
    bool? clickSound,
    bool? keystrokes,
  }) => CursorSettings(
    show: show ?? this.show,
    size: size ?? this.size,
    smoothing: smoothing ?? this.smoothing,
    hideIdleMs: hideIdleMs == null ? this.hideIdleMs : hideIdleMs.value,
    clickRings: clickRings ?? this.clickRings,
    clickSound: clickSound ?? this.clickSound,
    keystrokes: keystrokes ?? this.keystrokes,
    extra: extra,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'show': show,
    'size': size,
    'smoothing': smoothing,
    'hide_idle_ms': ?hideIdleMs,
    'click_rings': clickRings,
    'click_sound': clickSound,
    'keystrokes': keystrokes,
  };
}

/// A marker, source time.
class VideoMarker {
  /// Creates the marker.
  const VideoMarker({required this.tUs, this.label});

  /// Decodes the wire form.
  factory VideoMarker.fromJson(Map<String, Object?> json) =>
      VideoMarker(tUs: _int(json['t_us']), label: json['label'] as String?);

  /// Source time of the primary recording.
  final int tUs;

  /// Its label, if any.
  final String? label;

  /// The wire form.
  Map<String, Object?> toJson() => {'t_us': tUs, 'label': ?label};
}

/// What a [VideoDocument] is.
enum VideoDocumentKind {
  /// A recording's (or imported video's) edit.
  video,

  /// Slides to narrate.
  storyboard,

  /// A recorded live show: the program cut over slides, clips and live
  /// sources, each live source an angle (M5).
  show;

  /// The value for a wire name; [video] for one this version does not know.
  static VideoDocumentKind fromWire(Object? wire) => switch (wire) {
    'storyboard' => storyboard,
    'show' => show,
    _ => video,
  };
}

/// One live source of a recorded show, as the angle viewer offers it.
class VideoAngle {
  /// Creates the angle.
  const VideoAngle({
    required this.id,
    required this.media,
    required this.label,
    this.scenes = const [],
    this.extra,
  });

  /// Decodes the wire form.
  factory VideoAngle.fromJson(Map<String, Object?> json) => VideoAngle(
    id: json['id']! as String,
    media: json['media']! as String,
    label: json['label'] as String? ?? '',
    scenes: [
      for (final s in (json['scenes'] as List?) ?? const []) s as String,
    ],
    extra: _rest(json, const {'id', 'media', 'label', 'scenes'}),
  );

  /// The angle id ([VideoMedia.angle], `AngleRef.angle`).
  final String id;

  /// The media entry of its recording.
  final String media;

  /// Its label.
  final String label;

  /// The plan scenes that show it.
  final List<String> scenes;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'id': id,
    'media': media,
    'label': label,
    'scenes': scenes,
  };
}

/// A plan scene as a recorded show's take saw it (`VideoDocument.scenes`),
/// so the editor can show labels and keys and switch to any scene.
class VideoSceneInfo {
  /// Creates the entry.
  const VideoSceneInfo({
    required this.id,
    required this.label,
    this.key,
    required this.kind,
    this.media,
    this.angle,
    this.fill = false,
    this.notes,
    this.inUs,
    this.outUs,
    this.extra,
  });

  /// Decodes the wire form.
  factory VideoSceneInfo.fromJson(Map<String, Object?> json) => VideoSceneInfo(
    id: json['id']! as String,
    label: json['label'] as String? ?? '',
    key: (json['key'] as num?)?.toInt(),
    kind: SceneKind.fromWire(json['kind']),
    media: json['media'] as String?,
    angle: json['angle'] as String?,
    fill: json['fill'] as bool? ?? false,
    notes: json['notes'] as String?,
    inUs: (json['in_us'] as num?)?.toInt(),
    outUs: (json['out_us'] as num?)?.toInt(),
    extra: _rest(json, const {
      'id',
      'label',
      'key',
      'kind',
      'media',
      'angle',
      'fill',
      'notes',
      'in_us',
      'out_us',
    }),
  );

  /// The plan scene id.
  final String id;

  /// Its label.
  final String label;

  /// Its number key, 1 to 9, if any.
  final int? key;

  /// What it shows.
  final SceneKind kind;

  /// Its media id (a live scene's recording; absent if it was not recorded).
  final String? media;

  /// A live scene's angle id.
  final String? angle;

  /// Fill instead of fit.
  final bool fill;

  /// Its notes.
  final String? notes;

  /// A clip scene's in point.
  final int? inUs;

  /// A clip scene's out point.
  final int? outUs;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// Whether it is recorded from the screen.
  bool get isLive => kind.isLive;

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'id': id,
    'label': label,
    'key': ?key,
    'kind': kind.name,
    'media': ?media,
    'angle': ?angle,
    'fill': fill,
    'notes': ?notes,
    'in_us': ?inUs,
    'out_us': ?outUs,
  };
}

/// What an angle edit switches to: a live angle, or a plan scene (a slide
/// or clip, or a live scene, which means its angle).
sealed class AngleRef {
  const AngleRef();

  /// A live angle.
  const factory AngleRef.angle(String angle) = AngleRefAngle;

  /// A plan scene.
  const factory AngleRef.scene(String scene) = AngleRefScene;

  /// Decodes the wire form.
  factory AngleRef.fromJson(Map<String, Object?> json) =>
      json['angle'] is String
      ? AngleRefAngle(json['angle']! as String)
      : AngleRefScene(json['scene']! as String);

  /// The wire form.
  Map<String, Object?> toJson();
}

/// A live angle.
final class AngleRefAngle extends AngleRef {
  /// Creates the reference.
  const AngleRefAngle(this.angle);

  /// The angle id.
  final String angle;

  @override
  Map<String, Object?> toJson() => {'angle': angle};

  @override
  bool operator ==(Object other) =>
      other is AngleRefAngle && other.angle == angle;

  @override
  int get hashCode => Object.hash('angle', angle);
}

/// A plan scene.
final class AngleRefScene extends AngleRef {
  /// Creates the reference.
  const AngleRefScene(this.scene);

  /// The scene id.
  final String scene;

  @override
  Map<String, Object?> toJson() => {'scene': scene};

  @override
  bool operator ==(Object other) =>
      other is AngleRefScene && other.scene == scene;

  @override
  int get hashCode => Object.hash('scene', scene);
}

/// An edited video: what `project.json` in the bundle holds.
class VideoDocument {
  /// Creates the document.
  const VideoDocument({
    this.version = 1,
    this.kind = VideoDocumentKind.video,
    this.primary,
    required this.media,
    required this.tracks,
    required this.annotations,
    required this.camera,
    required this.outputWidthPx,
    required this.outputHeightPx,
    this.cursor = const CursorSettings(),
    this.markers = const [],
    this.background = AnnotColor.black,
    this.backgroundGiven = false,
    this.angles = const [],
    this.scenes = const [],
    required this.nextId,
    this.extra,
  });

  /// Decodes the wire form.
  factory VideoDocument.fromJson(Map<String, Object?> json) {
    final output = json['output'] == null
        ? const <String, Object?>{}
        : _map(json['output']);
    return VideoDocument(
      version: _int(json['version'], 1),
      kind: VideoDocumentKind.fromWire(json['kind']),
      primary: json['primary'] as String?,
      media: [for (final m in _maps(json['media'])) VideoMedia.fromJson(m)],
      tracks: [for (final t in _maps(json['tracks'])) VideoTrack.fromJson(t)],
      annotations: AnnotDocument.fromJson(_map(json['annotations'])),
      camera: VideoCamera.fromJson(_map(json['camera'])),
      outputWidthPx: _int(output['width_px']),
      outputHeightPx: _int(output['height_px']),
      cursor: json['cursor'] == null
          ? const CursorSettings()
          : CursorSettings.fromJson(_map(json['cursor'])),
      markers: [
        for (final m in _maps(json['markers'])) VideoMarker.fromJson(m),
      ],
      background: switch (json['background']) {
        final String hex => AnnotColor.tryParse(hex) ?? AnnotColor.black,
        _ => AnnotColor.black,
      },
      backgroundGiven: json.containsKey('background'),
      angles: [for (final a in _maps(json['angles'])) VideoAngle.fromJson(a)],
      scenes: [
        for (final s in _maps(json['scenes'])) VideoSceneInfo.fromJson(s),
      ],
      nextId: _int(json['next_id'], 1),
      extra: _rest(json, const {
        'version',
        'kind',
        'primary',
        'media',
        'tracks',
        'annotations',
        'camera',
        'output',
        'cursor',
        'markers',
        'background',
        'angles',
        'scenes',
        'next_id',
      }),
    );
  }

  /// Format version.
  final int version;

  /// A recording's edit, or a storyboard.
  final VideoDocumentKind kind;

  /// The media id of the recording; null for a storyboard.
  final String? primary;

  /// The files used.
  final List<VideoMedia> media;

  /// Video tracks first, top to bottom, then audio.
  final List<VideoTrack> tracks;

  /// The annotations; base is the primary video. Objects carry
  /// [AnnotTiming].
  final AnnotDocument annotations;

  /// Crop and zoom.
  final VideoCamera camera;

  /// Output width.
  final int outputWidthPx;

  /// Output height.
  final int outputHeightPx;

  /// Cursor drawing.
  final CursorSettings cursor;

  /// Markers, source time.
  final List<VideoMarker> markers;

  /// The colour behind slides fitted inside the output.
  final AnnotColor background;

  /// Whether the wire form names [background] even when it is the default
  /// (so a document written by an older core reads back unchanged).
  final bool backgroundGiven;

  /// A show's live sources, each an angle; empty otherwise.
  final List<VideoAngle> angles;

  /// A show's plan scenes as its take saw them; empty otherwise.
  final List<VideoSceneInfo> scenes;

  /// The id the next track, clip, link group or annotation gets (one
  /// counter; `annotations.next_id` follows it).
  final int nextId;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// Whether this is a storyboard.
  bool get isStoryboard => kind == VideoDocumentKind.storyboard;

  /// Whether this is a recorded show.
  bool get isShow => kind == VideoDocumentKind.show;

  /// The scene [id] of a show, or null.
  VideoSceneInfo? sceneInfo(String id) =>
      scenes.where((s) => s.id == id).firstOrNull;

  /// The scene whose number key is [key], or null.
  VideoSceneInfo? sceneForKey(int key) =>
      scenes.where((s) => s.key == key).firstOrNull;

  /// The angle [id], or null.
  VideoAngle? angle(String id) => angles.where((a) => a.id == id).firstOrNull;

  /// The angle recorded in media [mediaId] (or a showing of it), or null.
  VideoAngle? angleOfMedia(String mediaId) {
    final root = mediaOf(mediaId)?.root ?? mediaId;
    return angles
        .where((a) => a.media == mediaId || a.media == root)
        .firstOrNull;
  }

  /// The program track's clips (a show's main track), in order.
  List<VideoClip> get program => slides;

  /// The primary recording's media entry; null for a storyboard.
  VideoMedia? get primaryMedia =>
      media.where((m) => m.id == primary).firstOrNull;

  /// The media entry [id], or null.
  VideoMedia? mediaOf(String id) => media.where((m) => m.id == id).firstOrNull;

  /// The slides: the clips of the first video track, in order.
  List<VideoClip> get slides => videoTracks.firstOrNull?.clips ?? const [];

  /// The voice track, if there is one.
  VideoTrack? get voiceTrack =>
      tracks.where((t) => t.isAudio && t.role == AudioRole.voice).firstOrNull;

  /// The annotations sitting on media [id] (the primary's when [id] is it
  /// and they name none).
  Iterable<AnnotObject> annotationsOn(String id) =>
      annotations.objects.where((o) => o.isOn(id, primary));

  /// The video tracks, top to bottom.
  Iterable<VideoTrack> get videoTracks => tracks.where((t) => !t.isAudio);

  /// The audio tracks.
  Iterable<VideoTrack> get audioTracks => tracks.where((t) => t.isAudio);

  /// Every clip on every track.
  Iterable<VideoClip> get clips => tracks.expand((t) => t.clips);

  /// The clip with [id], or null.
  VideoClip? clip(int id) => clips.where((c) => c.id == id).firstOrNull;

  /// The track holding clip [id], or null.
  VideoTrack? trackOf(int clipId) =>
      tracks.where((t) => t.clips.any((c) => c.id == clipId)).firstOrNull;

  /// The track with [id], or null.
  VideoTrack? track(int id) => tracks.where((t) => t.id == id).firstOrNull;

  /// The timeline's length: where the last clip ends.
  int get durationUs =>
      tracks.fold(0, (end, t) => t.endUs > end ? t.endUs : end);

  /// The clip of the first video track under timeline time [tUs], or null.
  VideoClip? clipAt(int tUs) {
    for (final t in videoTracks) {
      for (final c in t.clips) {
        if (tUs >= c.startUs && tUs < c.endUs) return c;
      }
    }
    return null;
  }

  /// The source time shown at timeline time [tUs], or null in a gap.
  int? timelineToSource(int tUs) {
    final c = clipAt(tUs);
    if (c == null) return null;
    return c.sourceInUs + ((tUs - c.startUs) * c.speed).round();
  }

  /// The media shown at timeline time [tUs], or null in a gap.
  String? mediaAt(int tUs) => clipAt(tUs)?.media;

  /// Every timeline time showing source time [tUs] of [media] (the primary
  /// when null; any media when the document has no primary): zero or more.
  List<int> sourceToTimeline(int tUs, {String? media}) {
    final m = media ?? primary;
    return [
      for (final t in videoTracks.take(1))
        for (final c in t.clips)
          if ((m == null || c.media == m) &&
              tUs >= c.sourceInUs &&
              tUs < c.sourceOutUs)
            c.startUs + ((tUs - c.sourceInUs) / c.speed).round(),
    ];
  }

  /// A copy with the given fields replaced.
  VideoDocument copyWith({
    List<VideoMedia>? media,
    List<VideoTrack>? tracks,
    AnnotDocument? annotations,
    VideoCamera? camera,
    int? outputWidthPx,
    int? outputHeightPx,
    CursorSettings? cursor,
    List<VideoMarker>? markers,
    AnnotColor? background,
    List<VideoAngle>? angles,
    List<VideoSceneInfo>? scenes,
    int? nextId,
  }) => VideoDocument(
    version: version,
    kind: kind,
    primary: primary,
    media: media ?? this.media,
    tracks: tracks ?? this.tracks,
    annotations: annotations ?? this.annotations,
    camera: camera ?? this.camera,
    outputWidthPx: outputWidthPx ?? this.outputWidthPx,
    outputHeightPx: outputHeightPx ?? this.outputHeightPx,
    cursor: cursor ?? this.cursor,
    markers: markers ?? this.markers,
    background: background ?? this.background,
    backgroundGiven: backgroundGiven || background != null,
    angles: angles ?? this.angles,
    scenes: scenes ?? this.scenes,
    nextId: nextId ?? this.nextId,
    extra: extra,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'version': version,
    'kind': kind.name,
    'primary': ?primary,
    'media': [for (final m in media) m.toJson()],
    'tracks': [for (final t in tracks) t.toJson()],
    'annotations': annotations.toJson(),
    'camera': camera.toJson(),
    'output': {'width_px': outputWidthPx, 'height_px': outputHeightPx},
    'cursor': cursor.toJson(),
    'markers': [for (final m in markers) m.toJson()],
    if (backgroundGiven ||
        isStoryboard ||
        isShow ||
        background != AnnotColor.black)
      'background': background.hex,
    if (angles.isNotEmpty || isShow)
      'angles': [for (final a in angles) a.toJson()],
    if (scenes.isNotEmpty) 'scenes': [for (final s in scenes) s.toJson()],
    'next_id': nextId,
  };

  @override
  bool operator ==(Object other) =>
      other is VideoDocument && _jsonEquals(other.toJson(), toJson());

  @override
  int get hashCode => Object.hash(primary, nextId, tracks.length);
}

bool _jsonEquals(Object? a, Object? b) {
  if (a is Map && b is Map) {
    if (a.length != b.length) return false;
    for (final key in a.keys) {
      if (!b.containsKey(key) || !_jsonEquals(a[key], b[key])) return false;
    }
    return true;
  }
  if (a is List && b is List) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (!_jsonEquals(a[i], b[i])) return false;
    }
    return true;
  }
  return a == b;
}

/// Which edge of a clip a trim moves.
enum ClipEdge {
  /// The start.
  start('in'),

  /// The end.
  end('out');

  const ClipEdge(this.wire);

  /// The name used on the wire.
  final String wire;
}

/// One edit of a video document (`video.apply`). The wire form is
/// `{"op": …}` in snake case.
sealed class VideoCommand {
  const VideoCommand();

  /// Decodes the wire form.
  factory VideoCommand.fromJson(Map<String, Object?> json) {
    List<int> ids(Object? v) => [
      for (final i in (v as List?) ?? const []) i as int,
    ];
    bool linked() => json['linked'] as bool? ?? true;
    Change<int?>? change(String key) =>
        json.containsKey(key) ? Change(json[key] as int?) : null;
    return switch (json['op']) {
      'trim' => TrimCommand(
        clip: _int(json['clip']),
        edge: json['edge'] == 'in' ? ClipEdge.start : ClipEdge.end,
        toUs: _int(json['to_us']),
        ripple: json['ripple'] as bool? ?? false,
        linked: linked(),
      ),
      'split' => SplitCommand(
        atUs: _int(json['at_us']),
        clips: json['clips'] == null ? null : ids(json['clips']),
        linked: linked(),
      ),
      'delete' => DeleteClipsCommand(
        clips: ids(json['clips']),
        ripple: json['ripple'] as bool? ?? false,
        linked: linked(),
      ),
      'move' => MoveClipCommand(
        clip: _int(json['clip']),
        startUs: _int(json['start_us']),
        linked: linked(),
      ),
      'speed' => SpeedCommand(
        clips: ids(json['clips']),
        speed: _dbl(json['speed'], 1),
        ripple: json['ripple'] as bool? ?? true,
        linked: linked(),
      ),
      'track' => TrackCommand(
        track: _int(json['track']),
        muted: json['muted'] as bool?,
        gainDb: (json['gain_db'] as num?)?.toDouble(),
      ),
      'clip_gain' => ClipGainCommand(
        clips: ids(json['clips']),
        gainDb: _dbl(json['gain_db']),
      ),
      'annot' => AnnotCommand(
        EditCommand.fromJson(_map(json['command'])),
        media: json['media'] as String?,
        inUs: json['in_us'] as int?,
        outUs: json['out_us'] as int?,
        keys: json['keys'] == null
            ? null
            : {
                for (final MapEntry(:key, :value) in _map(json['keys']).entries)
                  key: [for (final k in _maps(value)) VideoKey.fromJson(k)],
              },
      ),
      'annot_time' => AnnotTimeCommand(
        id: _int(json['id']),
        inUs: change('in_us'),
        outUs: change('out_us'),
      ),
      'keys' when json['target'] == 'camera' => CameraKeysCommand([
        for (final k in _maps(json['keys'])) CameraKey.fromJson(k),
      ]),
      'keys' => AnnotKeysCommand(
        id: _int(_map(json['target'])['annot']),
        prop: json['prop']! as String,
        keys: [for (final k in _maps(json['keys'])) VideoKey.fromJson(k)],
      ),
      'camera_base' => CameraBaseCommand(PixelRect.fromJson(json['rect'])),
      'camera_key' => CameraKeyCommand(
        tUs: _int(json['t_us']),
        rect: json['rect'] == null ? null : PixelRect.fromJson(json['rect']),
        ease: json['ease'] == null ? null : Ease.fromWire(json['ease']),
        moveToUs: json['move_to_us'] as int?,
        remove: json['remove'] as bool? ?? false,
      ),
      'auto_zoom' => AutoZoomCommand(
        replace: json['replace'] as bool? ?? true,
        options: json['options'] == null
            ? null
            : AutoZoomOptions.fromJson(_map(json['options'])),
      ),
      'clear_auto_zoom' => const ClearAutoZoomCommand(),
      'cursor' => CursorCommand(
        show: json['show'] as bool?,
        size: (json['size'] as num?)?.toDouble(),
        smoothing: (json['smoothing'] as num?)?.toDouble(),
        hideIdleMs: change('hide_idle_ms'),
        clickRings: json['click_rings'] as bool?,
        clickSound: json['click_sound'] as bool?,
        keystrokes: json['keystrokes'] as bool?,
      ),
      'set_output' => SetOutputCommand(
        widthPx: json['width_px'] as int?,
        heightPx: json['height_px'] as int?,
      ),
      'marker' => MarkerCommand(
        tUs: _int(json['t_us']),
        label: json['label'] as String?,
        remove: json['remove'] as bool? ?? false,
      ),
      'batch' => BatchCommand([
        for (final c in _maps(json['commands'])) VideoCommand.fromJson(c),
      ]),
      'reorder' => ReorderSlideCommand(
        clip: _int(json['clip']),
        index: _int(json['index']),
      ),
      'add_media' => AddMediaCommand(
        media: [for (final m in _maps(json['media'])) VideoMedia.fromJson(m)],
        atIndex: json['at_index'] as int?,
        imageUs: (json['image_us'] as num?)?.toInt(),
      ),
      'remove_slide' => RemoveSlideCommand(_int(json['clip'])),
      'slide_duration' => SlideDurationCommand(
        clip: _int(json['clip']),
        durationUs: _int(json['duration_us']),
      ),
      'notes' => ClipNotesCommand(
        clip: _int(json['clip']),
        notes: json['notes'] as String?,
      ),
      'fill' => ClipFillCommand(
        clip: _int(json['clip']),
        fill: json['fill'] as bool? ?? false,
      ),
      'background' => BackgroundCommand(AnnotColor.fromJson(json['color'])),
      'place_voice' => PlaceVoiceCommand(
        media: VideoMedia.fromJson(_map(json['media'])),
        atUs: _int(json['at_us']),
        overwrite: json['overwrite'] as bool? ?? true,
        track: json['track'] as int?,
      ),
      'narration' => NarrationCommand(
        NarrationTake.fromJson(_map(json['take'])),
      ),
      'switch_angle' => SwitchAngleCommand(
        clip: _int(json['clip']),
        to: AngleRef.fromJson(_map(json['to'])),
      ),
      'cut' => CutCommand(
        atUs: _int(json['at_us']),
        to: AngleRef.fromJson(_map(json['to'])),
      ),
      'roll' => RollCommand(
        clip: _int(json['clip']),
        edgeUs: _int(json['edge_us']),
      ),
      'show_take' => ShowTakeCommand(ShowTake.fromJson(_map(json['take']))),
      'live_take' => LiveTakeCommand([
        for (final o in _maps(json['objects'])) AnnotObject.fromJson(o),
      ]),
      final op => throw FormatException('unknown video command op', op),
    };
  }

  /// The wire form.
  Map<String, Object?> toJson();
}

/// Moves one edge of [clip] to timeline time [toUs]. With [ripple] the clips
/// after it follow; with [linked] its linked clips are trimmed too.
final class TrimCommand extends VideoCommand {
  /// Creates the command.
  const TrimCommand({
    required this.clip,
    required this.edge,
    required this.toUs,
    this.ripple = false,
    this.linked = true,
  });

  /// The clip.
  final int clip;

  /// Which edge.
  final ClipEdge edge;

  /// Where the edge goes, timeline time.
  final int toUs;

  /// Close or open the gap by moving later clips.
  final bool ripple;

  /// Trim linked clips too.
  final bool linked;

  @override
  Map<String, Object?> toJson() => {
    'op': 'trim',
    'clip': clip,
    'edge': edge.wire,
    'to_us': toUs,
    'ripple': ripple,
    'linked': linked,
  };
}

/// Splits clips at timeline time [atUs]: [clips], or every clip there.
final class SplitCommand extends VideoCommand {
  /// Creates the command.
  const SplitCommand({required this.atUs, this.clips, this.linked = true});

  /// Where, timeline time.
  final int atUs;

  /// The clips to split; null for every clip under [atUs].
  final List<int>? clips;

  /// Split linked clips too.
  final bool linked;

  @override
  Map<String, Object?> toJson() => {
    'op': 'split',
    'at_us': atUs,
    'clips': ?clips,
    'linked': linked,
  };
}

/// Deletes [clips]; with [ripple] the gap closes.
final class DeleteClipsCommand extends VideoCommand {
  /// Creates the command.
  const DeleteClipsCommand({
    required this.clips,
    this.ripple = false,
    this.linked = true,
  });

  /// The clips.
  final List<int> clips;

  /// Close the gap.
  final bool ripple;

  /// Delete linked clips too.
  final bool linked;

  @override
  Map<String, Object?> toJson() => {
    'op': 'delete',
    'clips': clips,
    'ripple': ripple,
    'linked': linked,
  };
}

/// Moves [clip] to start at [startUs]. Refused if it would overlap.
final class MoveClipCommand extends VideoCommand {
  /// Creates the command.
  const MoveClipCommand({
    required this.clip,
    required this.startUs,
    this.linked = true,
  });

  /// The clip.
  final int clip;

  /// Its new start, timeline time.
  final int startUs;

  /// Move linked clips too.
  final bool linked;

  @override
  Map<String, Object?> toJson() => {
    'op': 'move',
    'clip': clip,
    'start_us': startUs,
    'linked': linked,
  };
}

/// Sets the speed of [clips] (0.25 to 4), which changes their length.
final class SpeedCommand extends VideoCommand {
  /// Creates the command.
  const SpeedCommand({
    required this.clips,
    required this.speed,
    this.ripple = true,
    this.linked = true,
  });

  /// The clips.
  final List<int> clips;

  /// The speed.
  final double speed;

  /// Move later clips by the change in length.
  final bool ripple;

  /// Change linked clips too.
  final bool linked;

  @override
  Map<String, Object?> toJson() => {
    'op': 'speed',
    'clips': clips,
    'speed': speed,
    'ripple': ripple,
    'linked': linked,
  };
}

/// Mutes a track or sets its gain.
final class TrackCommand extends VideoCommand {
  /// Creates the command.
  const TrackCommand({required this.track, this.muted, this.gainDb});

  /// The track.
  final int track;

  /// Mute or unmute; null leaves it.
  final bool? muted;

  /// Gain in dB; null leaves it.
  final double? gainDb;

  @override
  Map<String, Object?> toJson() => {
    'op': 'track',
    'track': track,
    'muted': ?muted,
    'gain_db': ?gainDb,
  };
}

/// Sets the gain of [clips].
final class ClipGainCommand extends VideoCommand {
  /// Creates the command.
  const ClipGainCommand({required this.clips, required this.gainDb});

  /// The clips.
  final List<int> clips;

  /// Gain in dB.
  final double gainDb;

  @override
  Map<String, Object?> toJson() => {
    'op': 'clip_gain',
    'clips': clips,
    'gain_db': gainDb,
  };
}

/// An annotation edit, as for stills (`set_crop` is refused: the camera is
/// the crop). [inUs], [outUs] and [keys] apply to the object an `add`
/// creates and are ignored otherwise; `update` keeps timing and keys.
final class AnnotCommand extends VideoCommand {
  /// Creates the command.
  const AnnotCommand(
    this.command, {
    this.media,
    this.inUs,
    this.outUs,
    this.keys,
  });

  /// The still editor's command.
  final EditCommand command;

  /// For an add: the media entry the object sits on (its pixels and source
  /// time); null for the primary recording. A storyboard needs it.
  final String? media;

  /// For an add: the in point, source time.
  final int? inUs;

  /// For an add: the out point, source time.
  final int? outUs;

  /// For an add: keyframes by property.
  final Map<String, List<VideoKey>>? keys;

  @override
  Map<String, Object?> toJson() => {
    'op': 'annot',
    'command': command.toJson(),
    'media': ?media,
    'in_us': ?inUs,
    'out_us': ?outUs,
    if (keys case final k?)
      'keys': {
        for (final MapEntry(:key, :value) in k.entries)
          key: [for (final v in value) v.toJson()],
      },
  };
}

/// Sets an annotation's in and out points (source time). Null leaves a
/// point alone; `Change(null)` clears it (the whole recording).
final class AnnotTimeCommand extends VideoCommand {
  /// Creates the command.
  const AnnotTimeCommand({required this.id, this.inUs, this.outUs});

  /// The annotation.
  final int id;

  /// The new in point.
  final Change<int?>? inUs;

  /// The new out point.
  final Change<int?>? outUs;

  @override
  Map<String, Object?> toJson() => {
    'op': 'annot_time',
    'id': id,
    if (inUs case final c?) 'in_us': c.value,
    if (outUs case final c?) 'out_us': c.value,
  };
}

/// Replaces the keyframes of one property of an annotation.
final class AnnotKeysCommand extends VideoCommand {
  /// Creates the command.
  const AnnotKeysCommand({
    required this.id,
    required this.prop,
    required this.keys,
  });

  /// The annotation.
  final int id;

  /// The property ([AnnotProp]).
  final String prop;

  /// The new keys; empty removes them.
  final List<VideoKey> keys;

  @override
  Map<String, Object?> toJson() => {
    'op': 'keys',
    'target': {'annot': id},
    'prop': prop,
    'keys': [for (final k in keys) k.toJson()],
  };
}

/// Replaces every camera keyframe.
final class CameraKeysCommand extends VideoCommand {
  /// Creates the command.
  const CameraKeysCommand(this.keys);

  /// The new keys.
  final List<CameraKey> keys;

  @override
  Map<String, Object?> toJson() => {
    'op': 'keys',
    'target': 'camera',
    'keys': [for (final k in keys) k.toJson()],
  };
}

/// Sets the static crop.
final class CameraBaseCommand extends VideoCommand {
  /// Creates the command.
  const CameraBaseCommand(this.rect);

  /// The crop, source pixels.
  final PixelRect rect;

  @override
  Map<String, Object?> toJson() => {'op': 'camera_base', 'rect': rect.toJson()};
}

/// Adds, changes or removes the camera key at [tUs].
final class CameraKeyCommand extends VideoCommand {
  /// Creates the command.
  const CameraKeyCommand({
    required this.tUs,
    this.rect,
    this.ease,
    this.moveToUs,
    this.remove = false,
  });

  /// Source time of the key (or of the new one).
  final int tUs;

  /// Moves the key at [tUs] to this time.
  final int? moveToUs;

  /// The view; null keeps the current one (or the view there, for a new key).
  final PixelRect? rect;

  /// The ease; null keeps it.
  final Ease? ease;

  /// Remove the key instead.
  final bool remove;

  @override
  Map<String, Object?> toJson() => {
    'op': 'camera_key',
    't_us': tUs,
    'rect': ?rect?.toJson(),
    'ease': ?ease?.wire,
    'move_to_us': ?moveToUs,
    if (remove) 'remove': true,
  };
}

/// Options of auto zoom.
class AutoZoomOptions {
  /// Creates the options.
  const AutoZoomOptions({this.maxScale, this.holdMs, this.minGapMs});

  /// Decodes the wire form.
  factory AutoZoomOptions.fromJson(Map<String, Object?> json) =>
      AutoZoomOptions(
        maxScale: (json['max_scale'] as num?)?.toDouble(),
        holdMs: json['hold_ms'] as int?,
        minGapMs: json['min_gap_ms'] as int?,
      );

  /// The most it zooms in.
  final double? maxScale;

  /// How long it holds after a click.
  final int? holdMs;

  /// Clusters closer than this merge.
  final int? minGapMs;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'max_scale': ?maxScale,
    'hold_ms': ?holdMs,
    'min_gap_ms': ?minGapMs,
  };
}

/// Generates camera keys from the clicks (`auto: true`).
final class AutoZoomCommand extends VideoCommand {
  /// Creates the command.
  const AutoZoomCommand({this.replace = true, this.options});

  /// Replace the auto keys made before.
  final bool replace;

  /// Options; null for the defaults.
  final AutoZoomOptions? options;

  @override
  Map<String, Object?> toJson() => {
    'op': 'auto_zoom',
    'replace': replace,
    'options': ?options?.toJson(),
  };
}

/// Removes every auto zoom key.
final class ClearAutoZoomCommand extends VideoCommand {
  /// Creates the command.
  const ClearAutoZoomCommand();

  @override
  Map<String, Object?> toJson() => {'op': 'clear_auto_zoom'};
}

/// Changes cursor settings; null fields stay.
final class CursorCommand extends VideoCommand {
  /// Creates the command.
  const CursorCommand({
    this.show,
    this.size,
    this.smoothing,
    this.hideIdleMs,
    this.clickRings,
    this.clickSound,
    this.keystrokes,
  });

  /// See [CursorSettings.show].
  final bool? show;

  /// See [CursorSettings.size].
  final double? size;

  /// See [CursorSettings.smoothing].
  final double? smoothing;

  /// See [CursorSettings.hideIdleMs]. `Change(null)` never hides.
  final Change<int?>? hideIdleMs;

  /// See [CursorSettings.clickRings].
  final bool? clickRings;

  /// See [CursorSettings.clickSound].
  final bool? clickSound;

  /// See [CursorSettings.keystrokes].
  final bool? keystrokes;

  @override
  Map<String, Object?> toJson() => {
    'op': 'cursor',
    'show': ?show,
    'size': ?size,
    'smoothing': ?smoothing,
    if (hideIdleMs case final c?) 'hide_idle_ms': c.value,
    'click_rings': ?clickRings,
    'click_sound': ?clickSound,
    'keystrokes': ?keystrokes,
  };
}

/// Sets the output size; one side keeps the aspect.
final class SetOutputCommand extends VideoCommand {
  /// Creates the command.
  const SetOutputCommand({this.widthPx, this.heightPx});

  /// The width.
  final int? widthPx;

  /// The height.
  final int? heightPx;

  @override
  Map<String, Object?> toJson() => {
    'op': 'set_output',
    'width_px': ?widthPx,
    'height_px': ?heightPx,
  };
}

/// Adds, relabels or removes a marker at source time [tUs].
final class MarkerCommand extends VideoCommand {
  /// Creates the command.
  const MarkerCommand({required this.tUs, this.label, this.remove = false});

  /// Source time.
  final int tUs;

  /// The label.
  final String? label;

  /// Remove the marker instead.
  final bool remove;

  @override
  Map<String, Object?> toJson() => {
    'op': 'marker',
    't_us': tUs,
    'label': ?label,
    if (remove) 'remove': true,
  };
}

/// Several commands as one undo step.
final class BatchCommand extends VideoCommand {
  /// Creates the command.
  const BatchCommand(this.commands);

  /// The commands, in order.
  final List<VideoCommand> commands;

  @override
  Map<String, Object?> toJson() => {
    'op': 'batch',
    'commands': [for (final c in commands) c.toJson()],
  };
}

/// Moves the slide [clip] to [index] among the slides (ripple on its video
/// track; linked audio follows).
final class ReorderSlideCommand extends VideoCommand {
  /// Creates the command.
  const ReorderSlideCommand({required this.clip, required this.index});

  /// The slide's clip.
  final int clip;

  /// Its new place, from 0.
  final int index;

  @override
  Map<String, Object?> toJson() => {
    'op': 'reorder',
    'clip': clip,
    'index': index,
  };
}

/// Adds [media] as slides at [atIndex] (the end when null): an image as an
/// image clip [imageUs] long, a video at its full length with its sound on
/// a linked audio clip. `video.add_media` is the op that copies library
/// items into the bundle and sends this.
final class AddMediaCommand extends VideoCommand {
  /// Creates the command.
  const AddMediaCommand({required this.media, this.atIndex, this.imageUs});

  /// The media entries, in order.
  final List<VideoMedia> media;

  /// Where among the slides; null for the end.
  final int? atIndex;

  /// An image slide's length; null for 5 s.
  final int? imageUs;

  @override
  Map<String, Object?> toJson() => {
    'op': 'add_media',
    'media': [for (final m in media) m.toJson()],
    'at_index': ?atIndex,
    'image_us': ?imageUs,
  };
}

/// Ripple-deletes the slide [clip] and its linked clips.
final class RemoveSlideCommand extends VideoCommand {
  /// Creates the command.
  const RemoveSlideCommand(this.clip);

  /// The slide's clip.
  final int clip;

  @override
  Map<String, Object?> toJson() => {'op': 'remove_slide', 'clip': clip};
}

/// Sets an image slide's length (ripple).
final class SlideDurationCommand extends VideoCommand {
  /// Creates the command.
  const SlideDurationCommand({required this.clip, required this.durationUs});

  /// The slide's clip.
  final int clip;

  /// Its new length.
  final int durationUs;

  @override
  Map<String, Object?> toJson() => {
    'op': 'slide_duration',
    'clip': clip,
    'duration_us': durationUs,
  };
}

/// Sets or clears (null) a slide's speaker notes.
final class ClipNotesCommand extends VideoCommand {
  /// Creates the command.
  const ClipNotesCommand({required this.clip, this.notes});

  /// The slide's clip.
  final int clip;

  /// The notes; null or empty clears them.
  final String? notes;

  @override
  Map<String, Object?> toJson() => {
    'op': 'notes',
    'clip': clip,
    'notes': ?notes,
  };
}

/// Fits a slide inside the output, or crops it to fill.
final class ClipFillCommand extends VideoCommand {
  /// Creates the command.
  const ClipFillCommand({required this.clip, required this.fill});

  /// The slide's clip.
  final int clip;

  /// Crop to fill.
  final bool fill;

  @override
  Map<String, Object?> toJson() => {'op': 'fill', 'clip': clip, 'fill': fill};
}

/// Sets the colour behind fitted slides.
final class BackgroundCommand extends VideoCommand {
  /// Creates the command.
  const BackgroundCommand(this.color);

  /// The colour.
  final AnnotColor color;

  @override
  Map<String, Object?> toJson() => {'op': 'background', 'color': color.hex};
}

/// Places a voice take [media] at timeline time [atUs] on the voice track
/// (made if needed, or [track]); [overwrite] replaces the voice clips in
/// its range, splitting them, and never ripples.
final class PlaceVoiceCommand extends VideoCommand {
  /// Creates the command.
  const PlaceVoiceCommand({
    required this.media,
    required this.atUs,
    this.overwrite = true,
    this.track,
  });

  /// The take's media entry (audio).
  final VideoMedia media;

  /// Where it starts, timeline time.
  final int atUs;

  /// Replace what lies under it.
  final bool overwrite;

  /// The voice track; null for the first (made if there is none).
  final int? track;

  @override
  Map<String, Object?> toJson() => {
    'op': 'place_voice',
    'media': media.toJson(),
    'at_us': atUs,
    'overwrite': overwrite,
    'track': ?track,
  };
}

/// One slide as shown in a narration pass.
class NarrationShown {
  /// Creates the entry.
  const NarrationShown({
    required this.media,
    required this.fromUs,
    required this.toUs,
    this.sourceInUs = 0,
  });

  /// Decodes the wire form.
  factory NarrationShown.fromJson(Map<String, Object?> json) => NarrationShown(
    media: json['media']! as String,
    fromUs: _int(json['from_us']),
    toUs: _int(json['to_us']),
    sourceInUs: _int(json['source_in_us']),
  );

  /// The slide's media id.
  final String media;

  /// When it came on screen, pass time.
  final int fromUs;

  /// When it left, pass time.
  final int toUs;

  /// The source time it started from (a clip's in point).
  final int sourceInUs;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'media': media,
    'from_us': fromUs,
    'to_us': toUs,
    'source_in_us': sourceInUs,
  };
}

/// One annotation drawn live in a narration pass.
class NarrationAnnotation {
  /// Creates the entry.
  const NarrationAnnotation({
    required this.media,
    required this.object,
    required this.inUs,
    required this.outUs,
  });

  /// Decodes the wire form.
  factory NarrationAnnotation.fromJson(Map<String, Object?> json) =>
      NarrationAnnotation(
        media: json['media']! as String,
        object: AnnotObject.fromJson(_map(json['object'])),
        inUs: _int(json['in_us']),
        outUs: _int(json['out_us']),
      );

  /// The slide's media id it was drawn on.
  final String media;

  /// The object, in that media's pixels.
  final AnnotObject object;

  /// When the stroke began, pass time.
  final int inUs;

  /// When the slide left or the screen was cleared, pass time.
  final int outUs;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'media': media,
    'object': object.toJson(),
    'in_us': inUs,
    'out_us': outUs,
  };
}

/// What a narration pass recorded: the slides as shown, the live
/// annotations and the voice.
class NarrationTake {
  /// Creates the take.
  const NarrationTake({
    this.voice,
    this.voiceOffsetUs = 0,
    this.shown = const [],
    this.annotations = const [],
  });

  /// Decodes the wire form.
  factory NarrationTake.fromJson(Map<String, Object?> json) => NarrationTake(
    voice: json['voice'] == null
        ? null
        : VideoMedia.fromJson(_map(json['voice'])),
    voiceOffsetUs: _int(json['voice_offset_us']),
    shown: [for (final s in _maps(json['shown'])) NarrationShown.fromJson(s)],
    annotations: [
      for (final a in _maps(json['annotations']))
        NarrationAnnotation.fromJson(a),
    ],
  );

  /// The mic file, if any.
  final VideoMedia? voice;

  /// Where the voice starts against pass time (alignment).
  final int voiceOffsetUs;

  /// The slides in the order shown.
  final List<NarrationShown> shown;

  /// The live annotations.
  final List<NarrationAnnotation> annotations;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'voice': ?voice?.toJson(),
    'voice_offset_us': voiceOffsetUs,
    'shown': [for (final s in shown) s.toJson()],
    'annotations': [for (final a in annotations) a.toJson()],
  };
}

/// Replaces the timeline with a narration pass, as one undo step.
final class NarrationCommand extends VideoCommand {
  /// Creates the command.
  const NarrationCommand(this.take);

  /// What the pass recorded.
  final NarrationTake take;

  @override
  Map<String, Object?> toJson() => {'op': 'narration', 'take': take.toJson()};
}

/// Switches the program clip [clip] to [to], keeping its span: a live
/// clip switched to another angle keeps its show-time span; switched to a
/// slide or clip scene it becomes that scene held or played for the span;
/// a slide or clip switched to an angle takes it at the matching show time.
final class SwitchAngleCommand extends VideoCommand {
  /// Creates the command.
  const SwitchAngleCommand({required this.clip, required this.to});

  /// The program clip.
  final int clip;

  /// What it shows afterwards.
  final AngleRef to;

  @override
  Map<String, Object?> toJson() => {
    'op': 'switch_angle',
    'clip': clip,
    'to': to.toJson(),
  };
}

/// Splits the program clip at timeline time [atUs] and switches the right
/// part to [to] (a live re-cut). At a clip boundary it switches the clip
/// that starts there.
final class CutCommand extends VideoCommand {
  /// Creates the command.
  const CutCommand({required this.atUs, required this.to});

  /// Where the cut lands, timeline time.
  final int atUs;

  /// What shows from there.
  final AngleRef to;

  @override
  Map<String, Object?> toJson() => {
    'op': 'cut',
    'at_us': atUs,
    'to': to.toJson(),
  };
}

/// Moves the cut after the program clip [clip] to timeline time [edgeUs]:
/// [clip] ends there and the next clip starts there (a roll; nothing
/// ripples and the program's length does not change).
final class RollCommand extends VideoCommand {
  /// Creates the command.
  const RollCommand({required this.clip, required this.edgeUs});

  /// The program clip before the cut.
  final int clip;

  /// The cut's new place, timeline time.
  final int edgeUs;

  @override
  Map<String, Object?> toJson() => {
    'op': 'roll',
    'clip': clip,
    'edge_us': edgeUs,
  };
}

/// One live source of a show take.
class ShowTakeSource {
  /// Creates the entry.
  const ShowTakeSource({
    required this.angle,
    this.scenes = const [],
    required this.media,
  });

  /// Decodes the wire form.
  factory ShowTakeSource.fromJson(Map<String, Object?> json) => ShowTakeSource(
    angle: json['angle']! as String,
    scenes: [
      for (final s in (json['scenes'] as List?) ?? const []) s as String,
    ],
    media: VideoMedia.fromJson(_map(json['media'])),
  );

  /// The angle id it becomes.
  final String angle;

  /// The plan scenes that show it.
  final List<String> scenes;

  /// Its recording (with [VideoMedia.showOffsetUs]).
  final VideoMedia media;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'angle': angle,
    'scenes': scenes,
    'media': media.toJson(),
  };
}

/// One scene switch of a show, show time.
class ShowSwitch {
  /// Creates the switch.
  const ShowSwitch({required this.atUs, required this.scene});

  /// Decodes the wire form.
  factory ShowSwitch.fromJson(Map<String, Object?> json) =>
      ShowSwitch(atUs: _int(json['at_us']), scene: json['scene']! as String);

  /// When, show time.
  final int atUs;

  /// The scene that came on.
  final String scene;

  /// The wire form.
  Map<String, Object?> toJson() => {'at_us': atUs, 'scene': scene};
}

/// One annotation drawn live during a show: on a slide or clip scene
/// ([scene], [atVisit]) through the stage, or over the screen (M6) while a
/// live scene was on, on that scene's source ([source], an angle id).
class ShowTakeAnnotation {
  /// Creates the entry.
  const ShowTakeAnnotation({
    this.scene,
    this.atVisit = 0,
    this.source,
    required this.object,
    required this.inUs,
    required this.outUs,
  });

  /// Decodes the wire form.
  factory ShowTakeAnnotation.fromJson(Map<String, Object?> json) =>
      ShowTakeAnnotation(
        scene: json['scene'] as String?,
        atVisit: _int(json['at_visit']),
        source: json['source'] as String?,
        object: AnnotObject.fromJson(_map(json['object'])),
        inUs: _int(json['in_us']),
        outUs: _int(json['out_us']),
      );

  /// The scene it was drawn on (stage annotations).
  final String? scene;

  /// Which visit of the scene, from 0.
  final int atVisit;

  /// The live source (angle id) it was drawn over (M6 live annotation).
  final String? source;

  /// The object, in the scene media's pixels (a live source's pixels for
  /// [source]).
  final AnnotObject object;

  /// When the stroke began, show time.
  final int inUs;

  /// When the scene left or the stage was cleared, show time.
  final int outUs;

  /// Whether it was drawn over the screen on a live source.
  bool get isLiveSource => source != null;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'scene': ?scene,
    if (scene != null) 'at_visit': atVisit,
    'source': ?source,
    'object': object.toJson(),
    'in_us': inUs,
    'out_us': outUs,
  };
}

/// What a show recorded: the plan, the live sources, the audio, the switch
/// log and the live annotations (show time throughout).
class ShowTake {
  /// Creates the take.
  const ShowTake({
    required this.durationUs,
    required this.plan,
    this.sources = const [],
    this.audioFrom,
    this.voice,
    this.switches = const [],
    this.pausesRemoved = true,
    this.annotations = const [],
    this.markers = const [],
  });

  /// Decodes the wire form.
  factory ShowTake.fromJson(Map<String, Object?> json) => ShowTake(
    durationUs: _int(json['duration_us']),
    plan: ShowPlan.fromJson(_map(json['plan'])),
    sources: [
      for (final s in _maps(json['sources'])) ShowTakeSource.fromJson(s),
    ],
    audioFrom: json['audio_from'] as String?,
    voice: json['voice'] == null
        ? null
        : VideoMedia.fromJson(_map(json['voice'])),
    switches: [for (final s in _maps(json['switches'])) ShowSwitch.fromJson(s)],
    pausesRemoved: json['pauses_removed'] as bool? ?? true,
    annotations: [
      for (final a in _maps(json['annotations']))
        ShowTakeAnnotation.fromJson(a),
    ],
    markers: [for (final m in _maps(json['markers'])) VideoMarker.fromJson(m)],
  );

  /// The show's length.
  final int durationUs;

  /// The plan as it was recorded.
  final ShowPlan plan;

  /// The live sources.
  final List<ShowTakeSource> sources;

  /// The media id whose file carries the mic and system audio tracks.
  final String? audioFrom;

  /// With no live source: the mic file.
  final VideoMedia? voice;

  /// The switch log, by time; the first is at 0.
  final List<ShowSwitch> switches;

  /// Whether pauses left no gap (always, in M5).
  final bool pausesRemoved;

  /// The live annotations.
  final List<ShowTakeAnnotation> annotations;

  /// Markers dropped during the show, show time.
  final List<VideoMarker> markers;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'duration_us': durationUs,
    'plan': plan.toJson(),
    'sources': [for (final s in sources) s.toJson()],
    'audio_from': ?audioFrom,
    'voice': ?voice?.toJson(),
    'switches': [for (final s in switches) s.toJson()],
    'pauses_removed': pausesRemoved,
    'annotations': [for (final a in annotations) a.toJson()],
    if (markers.isNotEmpty) 'markers': [for (final m in markers) m.toJson()],
  };
}

/// Replaces the timeline with a show take, as one undo step.
final class ShowTakeCommand extends VideoCommand {
  /// Creates the command.
  const ShowTakeCommand(this.take);

  /// What the show recorded.
  final ShowTake take;

  @override
  Map<String, Object?> toJson() => {'op': 'show_take', 'take': take.toJson()};
}

/// Adds annotations drawn live over the screen (M6) in one undo step. Each
/// object carries its media, in and out points and keys in its JSON, as
/// annotations do.
final class LiveTakeCommand extends VideoCommand {
  /// Creates the command.
  const LiveTakeCommand(this.objects);

  /// The objects, ids ignored (the document gives new ones).
  final List<AnnotObject> objects;

  @override
  Map<String, Object?> toJson() => {
    'op': 'live_take',
    'objects': [for (final o in objects) o.toJson()],
  };
}

/// The state of a video edit session, as every `video.*` op replies it.
///
/// A "full" state carries [document] and [bounds]; replies to `video.apply`
/// calls made with a gesture leave them out ([isFull] false).
class VideoState {
  /// Creates the state.
  const VideoState({
    required this.session,
    required this.id,
    required this.revision,
    this.document,
    required this.durationUs,
    required this.playheadUs,
    required this.playing,
    this.rate = 1,
    required this.outputWidthPx,
    required this.outputHeightPx,
    this.bounds,
    this.touched,
    this.cursorAvailable = false,
    this.cursorNote,
    required this.canUndo,
    required this.canRedo,
  });

  /// Decodes the wire form. Bounds are keyed by object id, which JSON writes
  /// as decimal strings.
  factory VideoState.fromJson(Map<String, Object?> json) {
    final bounds = json['bounds'] as Map?;
    return VideoState(
      session: _int(json['session']),
      id: json['id']! as String,
      revision: _int(json['revision']),
      document: json['document'] == null
          ? null
          : VideoDocument.fromJson(_map(json['document'])),
      durationUs: _int(json['duration_us']),
      playheadUs: _int(json['playhead_us']),
      playing: json['playing'] as bool? ?? false,
      rate: _dbl(json['rate'], 1),
      outputWidthPx: _int(json['output_width_px']),
      outputHeightPx: _int(json['output_height_px']),
      bounds: bounds == null
          ? null
          : {
              for (final MapEntry(:key, :value) in bounds.entries)
                int.parse('$key'): PixelRect.fromJson(value),
            },
      touched: json['touched'] == null
          ? null
          : [for (final t in json['touched']! as List) t as int],
      cursorAvailable: json['cursor_available'] as bool? ?? false,
      cursorNote: json['cursor_note'] as String?,
      canUndo: json['can_undo'] as bool? ?? false,
      canRedo: json['can_redo'] as bool? ?? false,
    );
  }

  /// The session.
  final int session;

  /// The capture being edited.
  final String id;

  /// Counts the changes made in this session, from 0.
  final int revision;

  /// The document; null in replies to gesture calls.
  final VideoDocument? document;

  /// The timeline's length.
  final int durationUs;

  /// The playhead, timeline time.
  final int playheadUs;

  /// Whether it is playing.
  final bool playing;

  /// The playback rate (negative plays backwards).
  final double rate;

  /// Output width.
  final int outputWidthPx;

  /// Output height.
  final int outputHeightPx;

  /// The bounds of the annotations at the playhead, source pixels, by id.
  /// Present with [document].
  final Map<int, PixelRect>? bounds;

  /// In replies to `video.apply`: the clips and annotations the command
  /// added or changed.
  final List<int>? touched;

  /// Whether the cursor can be drawn (the recording has an input track and
  /// capture geometry).
  final bool cursorAvailable;

  /// Why the cursor cannot be drawn, when it cannot.
  final String? cursorNote;

  /// Whether `video.undo` would do anything.
  final bool canUndo;

  /// Whether `video.redo` would do anything.
  final bool canRedo;

  /// Whether this carries the document.
  bool get isFull => document != null;

  /// A copy with the playback fields replaced.
  VideoState withPlayback({int? playheadUs, bool? playing, double? rate}) =>
      VideoState(
        session: session,
        id: id,
        revision: revision,
        document: document,
        durationUs: durationUs,
        playheadUs: playheadUs ?? this.playheadUs,
        playing: playing ?? this.playing,
        rate: rate ?? this.rate,
        outputWidthPx: outputWidthPx,
        outputHeightPx: outputHeightPx,
        bounds: bounds,
        touched: touched,
        cursorAvailable: cursorAvailable,
        cursorNote: cursorNote,
        canUndo: canUndo,
        canRedo: canRedo,
      );

  /// The wire form.
  Map<String, Object?> toJson() => {
    'session': session,
    'id': id,
    'revision': revision,
    'document': ?document?.toJson(),
    'duration_us': durationUs,
    'playhead_us': playheadUs,
    'playing': playing,
    'rate': rate,
    'output_width_px': outputWidthPx,
    'output_height_px': outputHeightPx,
    'bounds': ?bounds?.map((k, v) => MapEntry('$k', v.toJson())),
    'touched': ?touched,
    'cursor_available': cursorAvailable,
    'cursor_note': ?cursorNote,
    'can_undo': canUndo,
    'can_redo': canRedo,
  };
}

/// One frame of a filmstrip (`video.filmstrip`).
class FilmstripFrame {
  /// Creates the frame.
  const FilmstripFrame({required this.tUs, required this.path});

  /// Decodes the wire form.
  factory FilmstripFrame.fromJson(Map<String, Object?> json) =>
      FilmstripFrame(tUs: _int(json['t_us']), path: json['path']! as String);

  /// Timeline time.
  final int tUs;

  /// A PNG in a cache directory.
  final String path;

  /// The wire form.
  Map<String, Object?> toJson() => {'t_us': tUs, 'path': path};
}

/// The file format of an export.
enum ExportFormat {
  /// MP4 video.
  mp4,

  /// Animated GIF.
  gif,

  /// Animated WebP.
  webp,

  /// AAC audio in M4A.
  m4a,

  /// WAV audio.
  wav;

  /// The value for a wire name; [mp4] for one this version does not know.
  static ExportFormat fromWire(Object? wire) =>
      values.firstWhere((f) => f.name == wire, orElse: () => mp4);

  /// Whether it has no picture.
  bool get isAudio => this == m4a || this == wav;

  /// The file extension.
  String get extension => name;
}

/// The video codec of an MP4 export.
enum ExportCodec {
  /// HEVC (H.265).
  hevc,

  /// H.264.
  h264;

  /// The value for a wire name, or null.
  static ExportCodec? fromWire(Object? wire) =>
      values.where((c) => c.name == wire).firstOrNull;
}

/// Export settings with a name.
class ExportPreset {
  /// Creates the preset.
  const ExportPreset({
    this.id,
    required this.name,
    this.builtin = false,
    required this.format,
    this.codec,
    this.maxWidthPx,
    this.maxHeightPx,
    this.fps,
    this.quality,
    this.audio = true,
    this.extra,
  });

  /// Decodes the wire form.
  factory ExportPreset.fromJson(Map<String, Object?> json) => ExportPreset(
    // The core reads a missing id as "", and may write it so.
    id: switch (json['id']) {
      final String id when id.isNotEmpty => id,
      _ => null,
    },
    name: json['name']! as String,
    builtin: json['builtin'] as bool? ?? false,
    format: ExportFormat.fromWire(json['format']),
    codec: ExportCodec.fromWire(json['codec']),
    maxWidthPx: json['max_width_px'] as int?,
    maxHeightPx: json['max_height_px'] as int?,
    fps: (json['fps'] as num?)?.toDouble(),
    quality: json['quality'] as int?,
    audio: json['audio'] as bool? ?? true,
    extra: _rest(json, const {
      'id',
      'name',
      'builtin',
      'format',
      'codec',
      'max_width_px',
      'max_height_px',
      'fps',
      'quality',
      'audio',
    }),
  );

  /// Its id; null for a preset not saved yet.
  final String? id;

  /// Its name.
  final String name;

  /// Whether it ships with the app (cannot be deleted).
  final bool builtin;

  /// The file format.
  final ExportFormat format;

  /// For MP4: the codec.
  final ExportCodec? codec;

  /// The largest width; null for the source's. Never scales up.
  final int? maxWidthPx;

  /// The largest height; null for the source's.
  final int? maxHeightPx;

  /// Frame rate; null for the source's.
  final double? fps;

  /// Quality, 0 to 100.
  final int? quality;

  /// Whether audio is included (always for audio formats).
  final bool audio;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// A copy with the given fields replaced. `id: Change(null)` makes it a
  /// new preset.
  ExportPreset copyWith({
    Change<String?>? id,
    String? name,
    bool? builtin,
    ExportFormat? format,
    Change<ExportCodec?>? codec,
    Change<int?>? maxWidthPx,
    Change<int?>? maxHeightPx,
    Change<double?>? fps,
    Change<int?>? quality,
    bool? audio,
  }) => ExportPreset(
    id: id == null ? this.id : id.value,
    name: name ?? this.name,
    builtin: builtin ?? this.builtin,
    format: format ?? this.format,
    codec: codec == null ? this.codec : codec.value,
    maxWidthPx: maxWidthPx == null ? this.maxWidthPx : maxWidthPx.value,
    maxHeightPx: maxHeightPx == null ? this.maxHeightPx : maxHeightPx.value,
    fps: fps == null ? this.fps : fps.value,
    quality: quality == null ? this.quality : quality.value,
    audio: audio ?? this.audio,
    extra: extra,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'id': ?id,
    'name': name,
    'builtin': builtin,
    'format': format.name,
    'codec': ?codec?.name,
    'max_width_px': ?maxWidthPx,
    'max_height_px': ?maxHeightPx,
    'fps': ?fps,
    'quality': ?quality,
    'audio': audio,
  };
}

/// Where a finished export goes.
enum JobDestination {
  /// A file (the default).
  file,

  /// The file on the clipboard.
  clipboard,

  /// Both.
  both;

  /// The value for a wire name; [file] for one this version does not know.
  static JobDestination fromWire(Object? wire) =>
      values.firstWhere((d) => d.name == wire, orElse: () => file);
}

/// Where an export job is.
enum ExportJobState {
  /// Waiting for the one before it.
  queued,

  /// Rendering.
  running,

  /// Finished.
  done,

  /// Failed; see [ExportJob.error].
  failed,

  /// Cancelled.
  cancelled;

  /// The value for a wire name; [failed] for one this version does not know.
  static ExportJobState fromWire(Object? wire) =>
      values.firstWhere((s) => s.name == wire, orElse: () => failed);

  /// Whether the job is over.
  bool get isFinished => this == done || this == failed || this == cancelled;
}

/// One export in the render queue.
class ExportJob {
  /// Creates the job.
  const ExportJob({
    required this.id,
    required this.itemId,
    required this.presetId,
    required this.label,
    this.path,
    this.destination = JobDestination.file,
    required this.state,
    this.progress = 0,
    this.etaS,
    this.error,
    required this.created,
    this.finished,
  });

  /// Decodes the wire form.
  factory ExportJob.fromJson(Map<String, Object?> json) => ExportJob(
    id: _int(json['id']),
    itemId: json['item_id']! as String,
    presetId: json['preset_id'] as String? ?? '',
    label: json['label'] as String? ?? '',
    path: json['path'] as String?,
    destination: JobDestination.fromWire(json['destination']),
    state: ExportJobState.fromWire(json['state']),
    progress: _dbl(json['progress']),
    etaS: (json['eta_s'] as num?)?.toDouble(),
    error: json['error'] as String?,
    created: DateTime.fromMillisecondsSinceEpoch(_int(json['created_unix_ms'])),
    finished: json['finished_unix_ms'] == null
        ? null
        : DateTime.fromMillisecondsSinceEpoch(_int(json['finished_unix_ms'])),
  );

  /// The job's id.
  final int id;

  /// The library item exported.
  final String itemId;

  /// The preset used.
  final String presetId;

  /// What the queue shows: the item and the preset.
  final String label;

  /// The file it writes (once known).
  final String? path;

  /// Where it goes when done.
  final JobDestination destination;

  /// Where it is.
  final ExportJobState state;

  /// 0 to 1.
  final double progress;

  /// Seconds left, when known.
  final double? etaS;

  /// Why it failed.
  final String? error;

  /// When it was queued.
  final DateTime created;

  /// When it ended.
  final DateTime? finished;

  /// A copy with the given fields replaced.
  ExportJob copyWith({
    String? path,
    ExportJobState? state,
    double? progress,
    Change<double?>? etaS,
    Change<String?>? error,
    Change<DateTime?>? finished,
  }) => ExportJob(
    id: id,
    itemId: itemId,
    presetId: presetId,
    label: label,
    path: path ?? this.path,
    destination: destination,
    state: state ?? this.state,
    progress: progress ?? this.progress,
    etaS: etaS == null ? this.etaS : etaS.value,
    error: error == null ? this.error : error.value,
    created: created,
    finished: finished == null ? this.finished : finished.value,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    'id': id,
    'item_id': itemId,
    'preset_id': presetId,
    'label': label,
    'path': ?path,
    'destination': destination.name,
    'state': state.name,
    'progress': progress,
    'eta_s': ?etaS,
    'error': ?error,
    'created_unix_ms': created.millisecondsSinceEpoch,
    'finished_unix_ms': ?finished?.millisecondsSinceEpoch,
  };
}

/// An `export.enqueue` request.
class ExportEnqueue {
  /// Creates the request.
  const ExportEnqueue({
    required this.id,
    this.presetId,
    this.preset,
    this.destination,
    this.path,
  });

  /// The library item.
  final String id;

  /// A saved preset; with neither this nor [preset], the default preset.
  final String? presetId;

  /// Settings given in full, not saved.
  final ExportPreset? preset;

  /// Where it goes; null for a file.
  final JobDestination? destination;

  /// The file to write; null for a name in the export folder.
  final String? path;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'id': id,
    'preset_id': ?presetId,
    'preset': ?preset?.toJson(),
    'destination': ?destination?.name,
    'path': ?path,
  };
}

/// A video edit session changed (for the windows that did not change it).
final class VideoChanged extends CoreEvent {
  /// Creates the event.
  const VideoChanged({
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

/// The playhead moved: about 30 a second while playing, once after a seek.
final class VideoPlayhead extends CoreEvent {
  /// Creates the event.
  const VideoPlayhead({
    required this.session,
    required this.atUs,
    required this.playing,
  });

  /// The session.
  final int session;

  /// The playhead, timeline time.
  final int atUs;

  /// Whether it is playing.
  final bool playing;
}

/// A video edit session ended: closed, or its capture deleted.
final class VideoClosed extends CoreEvent {
  /// Creates the event.
  const VideoClosed({required this.session, required this.id});

  /// The session.
  final int session;

  /// The capture it was editing.
  final String id;
}

/// An export job changed state, or moved on (about 4 a second).
final class ExportProgress extends CoreEvent {
  /// Creates the event.
  const ExportProgress(this.job);

  /// The job now.
  final ExportJob job;
}
