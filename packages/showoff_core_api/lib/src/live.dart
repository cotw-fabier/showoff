part of 'dto.dart';

// M6: live annotation over the screen. The contract is
// `docs/notes/WAVE_20261201065826.md`. Geometry is in global points (top-left
// origin, as `CaptureTarget` rects); the annotation types ([PixelPoint],
// [PixelRect], [EditCommand]) carry it unchanged. Display lists ([LivePrim])
// are what Swift paints; Dart only reads them (tests, the fake).

double _num(Object? v, [double fallback = 0]) =>
    v is num ? v.toDouble() : fallback;

/// A point written as `{"x","y"}` or `[x, y]`.
PixelPoint _livePoint(Object? json) {
  if (json is List && json.length >= 2) {
    return PixelPoint(_num(json[0]), _num(json[1]));
  }
  final m = _map(json);
  return PixelPoint(_num(m['x']), _num(m['y']));
}

/// A rectangle written as `{"x","y","w","h"}` or `{"x","y","width","height"}`.
PixelRect _liveRect(Object? json) {
  final m = _map(json);
  return PixelRect(
    _num(m['x']),
    _num(m['y']),
    _num(m['w'] ?? m['width']),
    _num(m['h'] ?? m['height']),
  );
}

/// Whether the overlay takes the pointer.
enum LiveMode {
  /// The pointer draws with the current tool.
  drawing,

  /// Click-through: drawings stay, the user works in their apps.
  pointing;

  /// The value for a wire name; [pointing] for one this version does not
  /// know.
  static LiveMode fromWire(Object? wire) =>
      values.firstWhere((m) => m.name == wire, orElse: () => pointing);
}

/// The pointer tool, in either mode.
enum LivePointer {
  /// None.
  none,

  /// A glowing dot with a short fading trail.
  laser,

  /// Everything dimmed except a circle around the pointer.
  spotlight,

  /// A live magnified circle of the screen under the pointer.
  lens;

  /// The value for a wire name; [none] for one this version does not know.
  static LivePointer fromWire(Object? wire) =>
      values.firstWhere((p) => p.name == wire, orElse: () => none);
}

/// The drawing tools of live annotation (wave decision 3), as `live.tool`
/// names them: the narrate set minus crop, blur and pixelate.
abstract final class LiveTool {
  /// Select, move (V).
  static const select = 'select';

  /// Arrow (A).
  static const arrow = 'arrow';

  /// Line (L).
  static const line = 'line';

  /// Rectangle (R).
  static const rectangle = 'rectangle';

  /// Ellipse (O).
  static const ellipse = 'ellipse';

  /// Freehand pen (⇧P).
  static const pen = 'pen';

  /// Text (T).
  static const text = 'text';

  /// Callout (⇧C).
  static const callout = 'callout';

  /// Step badge (N).
  static const step = 'step';

  /// Highlighter (H).
  static const highlight = 'highlight';

  /// Spotlight shape (S).
  static const spotlight = 'spotlight';

  /// All of them, in toolbar order.
  static const all = [
    select, arrow, line, rectangle, ellipse, pen, text, callout, step, //
    highlight, spotlight,
  ];
}

/// The live annotation session, as `live.*` replies and `live.state` report
/// it.
class LiveState {
  /// Creates the state.
  const LiveState({
    required this.state,
    required this.tool,
    required this.color,
    required this.width,
    this.fade = false,
    this.pointer = LivePointer.none,
    this.objects = 0,
    this.canUndo = false,
    this.canRedo = false,
    this.recording = false,
    this.hotkeysFailed = const [],
    this.editingText,
  });

  /// Decodes the wire form.
  factory LiveState.fromJson(Map<String, Object?> json) => LiveState(
    state: LiveMode.fromWire(json['state']),
    tool: json['tool'] as String? ?? LiveTool.pen,
    color: json['color'] == null
        ? AnnotColor.red
        : AnnotColor.fromJson(json['color']),
    width: _num(json['width'], 6),
    fade: json['fade'] as bool? ?? false,
    pointer: LivePointer.fromWire(json['pointer']),
    objects: (json['objects'] as num?)?.toInt() ?? 0,
    canUndo: json['can_undo'] as bool? ?? false,
    canRedo: json['can_redo'] as bool? ?? false,
    recording: json['recording'] as bool? ?? false,
    hotkeysFailed: [
      for (final h in (json['hotkeys_failed'] as List?) ?? const [])
        h as String,
    ],
    editingText: (json['editing_text'] as num?)?.toInt(),
  );

  /// Drawing or pointing (click-through).
  final LiveMode state;

  /// The drawing tool ([LiveTool]).
  final String tool;

  /// The current colour.
  final AnnotColor color;

  /// The current stroke width, points.
  final double width;

  /// Whether new strokes fade by themselves.
  final bool fade;

  /// The pointer tool on.
  final LivePointer pointer;

  /// How many objects are on screen.
  final int objects;

  /// Whether `live.undo` would change something.
  final bool canUndo;

  /// Whether `live.redo` would change something.
  final bool canRedo;

  /// Whether a recording or show is keeping what is drawn.
  final bool recording;

  /// The session shortcuts that could not be registered.
  final List<String> hotkeysFailed;

  /// The text or callout object being typed into, if any.
  final int? editingText;

  /// Whether the overlay takes the pointer.
  bool get drawing => state == LiveMode.drawing;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'state': state.name,
    'tool': tool,
    'color': color.hex,
    'width': width,
    'fade': fade,
    'pointer': pointer.name,
    'objects': objects,
    'can_undo': canUndo,
    'can_redo': canRedo,
    'recording': recording,
    'hotkeys_failed': hotkeysFailed,
    'editing_text': ?editingText,
  };
}

/// How a polygon is composited.
enum PrimBlend {
  /// Plain source-over.
  normal,

  /// A translucent fill (the live highlight).
  translucent;

  /// The value for a wire name; [normal] for one this version does not know.
  static PrimBlend fromWire(Object? wire) =>
      values.firstWhere((b) => b.name == wire, orElse: () => normal);
}

/// One primitive of a live object's display list (`showoff-annot::outline`),
/// in global points.
sealed class LivePrim {
  const LivePrim();

  /// Decodes the wire form; an [UnknownPrim] for a kind this version does
  /// not know.
  factory LivePrim.fromJson(
    Map<String, Object?> json,
  ) => switch (json['kind']) {
    'polygon' => PolygonPrim(
      points: [
        for (final p in (json['points'] as List?) ?? const []) _livePoint(p),
      ],
      fill: AnnotColor.fromJson(json['fill']),
      blend: PrimBlend.fromWire(json['blend']),
      stroke: json['stroke'] == null ? null : Stroke.fromJson(json['stroke']),
    ),
    'rect' => RectPrim(
      rect: _liveRect(json['rect']),
      cornerRadius: _num(json['corner_radius']),
      fill: json['fill'] == null ? null : AnnotColor.fromJson(json['fill']),
      stroke: json['stroke'] == null ? null : Stroke.fromJson(json['stroke']),
    ),
    'ellipse' => EllipsePrim(
      rect: _liveRect(json['rect']),
      fill: json['fill'] == null ? null : AnnotColor.fromJson(json['fill']),
      stroke: json['stroke'] == null ? null : Stroke.fromJson(json['stroke']),
    ),
    'text' => TextPrim(
      rect: _liveRect(json['rect']),
      text: json['text'] as String? ?? '',
      font: json['font'] as String? ?? '',
      size: _num(json['size'], 32),
      color: json['color'] == null
          ? AnnotColor.black
          : AnnotColor.fromJson(json['color']),
      align: json['align'] as String? ?? 'left',
      wrap: json['wrap'] as bool? ?? false,
    ),
    'matte' => MattePrim(
      dim: _num(json['dim'], 0.6),
      holes: [
        for (final h in (json['holes'] as List?) ?? const [])
          MatteHole.fromJson(_map(h)),
      ],
    ),
    'dot' => DotPrim(
      center: _livePoint(json['center']),
      radius: _num(json['radius']),
      color: AnnotColor.fromJson(json['color']),
      glow: json['glow'] as bool? ?? false,
    ),
    _ => UnknownPrim(Map.of(json)),
  };

  /// The JSON tag.
  String get kind;

  /// The wire form.
  Map<String, Object?> toJson();
}

/// A filled polygon (strokes, arrows, boxes are outlined into these).
final class PolygonPrim extends LivePrim {
  /// Creates the primitive.
  const PolygonPrim({
    required this.points,
    required this.fill,
    this.blend = PrimBlend.normal,
    this.stroke,
  });

  /// The outline.
  final List<PixelPoint> points;

  /// The fill.
  final AnnotColor fill;

  /// How it is composited.
  final PrimBlend blend;

  /// An outline, if any (the callout bubble's).
  final Stroke? stroke;

  @override
  String get kind => 'polygon';

  @override
  Map<String, Object?> toJson() => {
    'kind': kind,
    'points': [
      for (final p in points) [p.x, p.y],
    ],
    'fill': fill.hex,
    if (blend != PrimBlend.normal) 'blend': blend.name,
    'stroke': ?stroke?.toJson(),
  };
}

/// A rectangle, rounded or not, filled and / or outlined (rectangles, text
/// plates).
final class RectPrim extends LivePrim {
  /// Creates the primitive.
  const RectPrim({
    required this.rect,
    this.cornerRadius = 0,
    this.fill,
    this.stroke,
  });

  /// Its area.
  final PixelRect rect;

  /// Its corner radius.
  final double cornerRadius;

  /// The fill, if any.
  final AnnotColor? fill;

  /// The outline, if any.
  final Stroke? stroke;

  @override
  String get kind => 'rect';

  @override
  Map<String, Object?> toJson() => {
    'kind': kind,
    'rect': rect.toJson(),
    if (cornerRadius != 0) 'corner_radius': cornerRadius,
    'fill': ?fill?.hex,
    'stroke': ?stroke?.toJson(),
  };
}

/// An ellipse, filled and / or outlined.
final class EllipsePrim extends LivePrim {
  /// Creates the primitive.
  const EllipsePrim({required this.rect, this.fill, this.stroke});

  /// Its bounding box.
  final PixelRect rect;

  /// The fill, if any.
  final AnnotColor? fill;

  /// The outline, if any.
  final Stroke? stroke;

  @override
  String get kind => 'ellipse';

  @override
  Map<String, Object?> toJson() => {
    'kind': kind,
    'rect': rect.toJson(),
    'fill': ?fill?.hex,
    'stroke': ?stroke?.toJson(),
  };
}

/// A run of text laid out in [rect].
final class TextPrim extends LivePrim {
  /// Creates the primitive.
  const TextPrim({
    required this.rect,
    required this.text,
    required this.font,
    required this.size,
    required this.color,
    this.align = 'left',
    this.wrap = false,
  });

  /// Where it is laid out (its top is the top of the first line).
  final PixelRect rect;

  /// The text.
  final String text;

  /// `regular` or `bold`.
  final String font;

  /// The font size, points.
  final double size;

  /// The colour.
  final AnnotColor color;

  /// `left` or `center`.
  final String align;

  /// Whether it wraps between words at the rect's width (else only at
  /// line breaks).
  final bool wrap;

  @override
  String get kind => 'text';

  @override
  Map<String, Object?> toJson() => {
    'kind': kind,
    'rect': rect.toJson(),
    'text': text,
    'font': font,
    'size': size,
    'color': color.hex,
    'align': align,
    if (wrap) 'wrap': true,
  };
}

/// A lit hole of a spotlight matte.
class MatteHole {
  /// Creates the hole.
  const MatteHole({
    required this.rect,
    this.shape = RegionShape.ellipse,
    this.cornerRadius = 0,
  });

  /// Decodes the wire form.
  factory MatteHole.fromJson(Map<String, Object?> json) => MatteHole(
    rect: _liveRect(json['rect']),
    shape: json['shape'] == 'rect'
        ? RegionShape.rectangle
        : RegionShape.fromWire(json['shape']),
    cornerRadius: _num(json['corner_radius']),
  );

  /// Its bounding box.
  final PixelRect rect;

  /// Rectangle or ellipse.
  final RegionShape shape;

  /// Corner radius, for a rectangle.
  final double cornerRadius;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'rect': rect.toJson(),
    'shape': shape == RegionShape.rectangle ? 'rect' : 'ellipse',
    'corner_radius': cornerRadius,
  };
}

/// Everything dimmed by [dim] except the [holes].
final class MattePrim extends LivePrim {
  /// Creates the primitive.
  const MattePrim({required this.dim, this.holes = const []});

  /// How dark the rest becomes, 0 to 1.
  final double dim;

  /// The lit areas.
  final List<MatteHole> holes;

  @override
  String get kind => 'matte';

  @override
  Map<String, Object?> toJson() => {
    'kind': kind,
    'dim': dim,
    'holes': [for (final h in holes) h.toJson()],
  };
}

/// A laser's head: a dot, glowing or not.
final class DotPrim extends LivePrim {
  /// Creates the primitive.
  const DotPrim({
    required this.center,
    required this.radius,
    required this.color,
    this.glow = false,
  });

  /// Its centre.
  final PixelPoint center;

  /// Its radius, points.
  final double radius;

  /// Its colour.
  final AnnotColor color;

  /// Whether it glows.
  final bool glow;

  @override
  String get kind => 'dot';

  @override
  Map<String, Object?> toJson() => {
    'kind': kind,
    'center': center.toJson(),
    'radius': radius,
    'color': color.hex,
    'glow': glow,
  };
}

/// A primitive of a kind this version does not know, kept as its JSON.
final class UnknownPrim extends LivePrim {
  /// Creates the primitive from its wire form.
  const UnknownPrim(this.json);

  /// The wire form.
  final Map<String, Object?> json;

  @override
  String get kind => json['kind']?.toString() ?? '';

  @override
  Map<String, Object?> toJson() => Map.of(json);
}

/// When a fading object fades: fully opaque for [holdMs] from [startMs] (a
/// host clock in ms), then out over [outMs].
class LiveFade {
  /// Creates the value.
  const LiveFade({
    required this.startMs,
    required this.holdMs,
    required this.outMs,
  });

  /// Decodes the wire form.
  factory LiveFade.fromJson(Map<String, Object?> json) => LiveFade(
    startMs: (json['start_ms'] as num?)?.toInt() ?? 0,
    holdMs: (json['hold_ms'] as num?)?.toInt() ?? 2500,
    outMs: (json['out_ms'] as num?)?.toInt() ?? 500,
  );

  /// When the object was drawn, ms.
  final int startMs;

  /// How long it stays opaque, ms.
  final int holdMs;

  /// How long it takes to fade out, ms.
  final int outMs;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'start_ms': startMs,
    'hold_ms': holdMs,
    'out_ms': outMs,
  };
}

/// One object on screen, as Swift paints it.
class LiveSceneObject {
  /// Creates the entry.
  const LiveSceneObject({
    required this.id,
    this.owner,
    this.prims = const [],
    this.fade,
  });

  /// Decodes the wire form.
  factory LiveSceneObject.fromJson(Map<String, Object?> json) =>
      LiveSceneObject(
        id: (json['id']! as num).toInt(),
        owner: LiveOwner.fromJson(json['owner']),
        prims: [
          for (final p in (json['prims'] as List?) ?? const [])
            LivePrim.fromJson(_map(p)),
        ],
        fade: json['fade'] == null
            ? null
            : LiveFade.fromJson(_map(json['fade'])),
      );

  /// The object's id in the live document.
  final int id;

  /// The window or display it belongs to.
  final LiveOwner? owner;

  /// Its display list.
  final List<LivePrim> prims;

  /// When it fades, for a fading object.
  final LiveFade? fade;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'id': id,
    'owner': ?owner?.toJson(),
    'prims': [for (final p in prims) p.toJson()],
    'fade': ?fade?.toJson(),
  };
}

/// Everything on screen: `live.scene`'s reply and event.
class LiveScene {
  /// Creates the scene.
  const LiveScene({this.objects = const [], this.selection = const []});

  /// Decodes the wire form.
  factory LiveScene.fromJson(Map<String, Object?> json) => LiveScene(
    objects: [
      for (final o in (json['objects'] as List?) ?? const [])
        LiveSceneObject.fromJson(_map(o)),
    ],
    selection: [
      for (final s in (json['selection'] as List?) ?? const [])
        (s as num).toInt(),
    ],
  );

  /// The objects, back to front.
  final List<LiveSceneObject> objects;

  /// The selected objects' ids.
  final List<int> selection;

  /// The object [id], or null.
  LiveSceneObject? object(int id) =>
      objects.where((o) => o.id == id).firstOrNull;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'objects': [for (final o in objects) o.toJson()],
    'selection': selection,
  };
}

/// Where a window that owns live objects is now.
class LiveWindowGeometry {
  /// Creates the entry.
  const LiveWindowGeometry({
    required this.window,
    this.dx = 0,
    this.dy = 0,
    this.visible = true,
    this.clip = const [],
  });

  /// Decodes the wire form.
  factory LiveWindowGeometry.fromJson(Map<String, Object?> json) =>
      LiveWindowGeometry(
        window: (json['window']! as num).toInt(),
        dx: _num(json['dx']),
        dy: _num(json['dy']),
        visible: json['visible'] as bool? ?? true,
        clip: [
          for (final r in (json['clip'] as List?) ?? const []) _liveRect(r),
        ],
      );

  /// The CG window id.
  final int window;

  /// How far it moved right since its objects were drawn, points.
  final double dx;

  /// How far it moved down, points.
  final double dy;

  /// Whether it is on screen (not minimised or on another Space).
  final bool visible;

  /// Its visible parts, global points.
  final List<PixelRect> clip;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'window': window,
    'dx': dx,
    'dy': dy,
    'visible': visible,
    'clip': [
      for (final r in clip) {'x': r.x, 'y': r.y, 'width': r.w, 'height': r.h},
    ],
  };
}

/// The owner windows' offsets and clips: the `live.geometry` event.
class LiveGeometry {
  /// Creates the value.
  const LiveGeometry({this.windows = const []});

  /// Decodes the wire form.
  factory LiveGeometry.fromJson(Map<String, Object?> json) => LiveGeometry(
    windows: [
      for (final w in (json['windows'] as List?) ?? const [])
        LiveWindowGeometry.fromJson(_map(w)),
    ],
  );

  /// One entry per window that owns objects.
  final List<LiveWindowGeometry> windows;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'windows': [for (final w in windows) w.toJson()],
  };
}

/// The phase of a `live.gesture`.
enum GesturePhase {
  /// The pointer went down.
  begin,

  /// It moved while down.
  move,

  /// It went up.
  end,

  /// The gesture was abandoned (nothing is kept).
  cancel,
}

/// One pointer event of a drawing gesture, in global points.
class LiveGesture {
  /// Creates the event.
  const LiveGesture({
    required this.phase,
    required this.point,
    required this.hostNs,
    this.shift = false,
    this.alt = false,
  });

  /// Where it is.
  final GesturePhase phase;

  /// The pointer, global points.
  final PixelPoint point;

  /// The host time of the event, ns.
  final int hostNs;

  /// Shift held (square boxes, 45° lines).
  final bool shift;

  /// Option held.
  final bool alt;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'phase': phase.name,
    'point': point.toJson(),
    'host_ns': hostNs,
    if (shift) 'shift': true,
    if (alt) 'alt': true,
  };
}

/// Reply to `live.gesture`.
class LiveGestureReply {
  /// Creates the reply.
  const LiveGestureReply({required this.state, this.sceneChanged = false});

  /// Decodes the wire form.
  factory LiveGestureReply.fromJson(Map<String, Object?> json) =>
      LiveGestureReply(
        state: LiveState.fromJson(_map(json['state'])),
        sceneChanged: json['scene_changed'] as bool? ?? false,
      );

  /// The session now.
  final LiveState state;

  /// Whether a `live.scene` follows.
  final bool sceneChanged;
}

/// Reply to `live.annot`.
class LiveAnnotReply {
  /// Creates the reply.
  const LiveAnnotReply({required this.state, this.touched = const []});

  /// Decodes the wire form.
  factory LiveAnnotReply.fromJson(Map<String, Object?> json) => LiveAnnotReply(
    state: LiveState.fromJson(_map(json['state'])),
    touched: [
      for (final t in (json['touched'] as List?) ?? const [])
        (t as num).toInt(),
    ],
  );

  /// The session now.
  final LiveState state;

  /// The objects the command added or changed.
  final List<int> touched;
}

/// Reply to `live.lens`.
class LiveLens {
  /// Creates the reply.
  const LiveLens({required this.token, this.width = 0, this.height = 0});

  /// Decodes the wire form.
  factory LiveLens.fromJson(Map<String, Object?> json) => LiveLens(
    token: (json['token'] as num?)?.toInt() ?? 0,
    width: (json['width'] as num?)?.toInt() ?? 0,
    height: (json['height'] as num?)?.toInt() ?? 0,
  );

  /// The surface presenter token frames arrive on.
  final int token;

  /// The display's width in pixels.
  final int width;

  /// The display's height in pixels.
  final int height;
}

/// Live annotation changed; null when it ended.
final class LiveStateChanged extends CoreEvent {
  /// Creates the event.
  const LiveStateChanged(this.state);

  /// The session now, or null.
  final LiveState? state;
}

/// What is on screen changed.
final class LiveSceneChanged extends CoreEvent {
  /// Creates the event.
  const LiveSceneChanged(this.scene);

  /// Everything on screen.
  final LiveScene scene;
}

/// An owner window moved, or its clip or visibility changed.
final class LiveGeometryChanged extends CoreEvent {
  /// Creates the event.
  const LiveGeometryChanged(this.geometry);

  /// The owner windows now.
  final LiveGeometry geometry;
}
