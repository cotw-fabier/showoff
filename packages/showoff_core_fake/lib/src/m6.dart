part of '../showoff_core_fake.dart';

// M6 in the fake: live annotation over the screen
// (`docs/notes/WAVE_20261201065826.md`). One session holds a document in
// global points over the fake display (1512 x 982 points), one undo stack,
// the tool and style, the fade setting and the pointer tool. Gestures build
// objects the way the still editor does (add on the first move, update after,
// one undo step); `live.scene` is a simple display list, not
// `showoff-annot::outline`. Fading objects leave on [FakeCore.advanceLive].
// Nothing is recorded: `recording` only says whether a recording or show
// runs while `live_keep_in_recording` is on.

/// The fake display's frame, global points.
const fakeDisplayFrame = PixelRect(0, 0, 1512, 982);

/// Window 100's frame (Safari), global points: strokes begun inside it
/// belong to it.
const fakeWindowFrame = PixelRect(120, 80, 1100, 760);

/// One snapshot of the live document for undo.
typedef _LiveSnap = ({
  AnnotDocument doc,
  Map<int, LiveOwner> owners,
  Map<int, int> fades,
});

/// The live annotation session.
class _FakeLive {
  _FakeLive({
    required this.mode,
    required this.color,
    required this.width,
    required this.fade,
    required this.pointer,
  });

  LiveMode mode;
  String tool = LiveTool.pen;
  AnnotColor color;
  double width;
  bool fade;
  LivePointer pointer;
  AnnotDocument doc = AnnotDocument(
    base: BaseImage(
      widthPx: fakeDisplayFrame.w.toInt(),
      heightPx: fakeDisplayFrame.h.toInt(),
      scale: 1,
    ),
  );
  final owners = <int, LiveOwner>{};

  /// Fading objects: id to the clock (ms) they were drawn at.
  final fades = <int, int>{};
  final undo = <_LiveSnap>[];
  final redo = <_LiveSnap>[];
  List<int> selection = const [];
  int? editingText;
  int clockMs = 0;

  // The gesture in progress.
  PixelPoint? start;
  PixelPoint? last;
  int? drawing;
  bool moved = false;
  final points = <PixelPoint>[];
  int? lensToken;
  int? annotGesture;

  _LiveSnap snap() => (doc: doc, owners: Map.of(owners), fades: Map.of(fades));

  void restore(_LiveSnap s) {
    doc = s.doc;
    owners
      ..clear()
      ..addAll(s.owners);
    fades
      ..clear()
      ..addAll(s.fades);
    selection = [
      for (final id in selection)
        if (doc.object(id) != null) id,
    ];
  }
}

extension on FakeCore {
  _FakeLive _liveOn() =>
      _live ??
      (throw const CoreException(
        CoreErrorCode.invalidArgument,
        'live annotation is not running',
      ));

  bool get _liveRecording =>
      _settings.liveKeepInRecording && (_recording != null || _show != null);

  LiveState _liveState(_FakeLive l) => LiveState(
    state: l.mode,
    tool: l.tool,
    color: l.color,
    width: l.width,
    fade: l.fade,
    pointer: l.pointer,
    objects: l.doc.objects.length,
    canUndo: l.undo.isNotEmpty,
    canRedo: l.redo.isNotEmpty,
    recording: _liveRecording,
    hotkeysFailed: liveHotkeysFailed,
    editingText: l.editingText,
  );

  LiveScene _liveSceneOf(_FakeLive l) => LiveScene(
    objects: [
      for (final o in l.doc.objects)
        LiveSceneObject(
          id: o.id,
          owner: l.owners[o.id],
          prims: livePrims(o.shape),
          fade: l.fades[o.id] == null
              ? null
              : LiveFade(
                  startMs: l.fades[o.id]!,
                  holdMs: _settings.liveFadeHoldMs,
                  outMs: _settings.liveFadeOutMs,
                ),
        ),
    ],
    selection: l.selection,
  );

  /// Announces the state, and the scene when [scene].
  LiveState _liveChanged(_FakeLive l, {bool scene = true}) {
    final s = _liveState(l);
    _emit(LiveStateChanged(s));
    if (scene) _emit(LiveSceneChanged(_liveSceneOf(l)));
    return s;
  }

  /// Ends the session when nothing is left to show: pointing, an empty
  /// screen and no pointer tool (wave goal 3).
  void _maybeEndLive(_FakeLive l) {
    if (l.mode == LiveMode.pointing &&
        l.doc.objects.isEmpty &&
        l.pointer == LivePointer.none &&
        l.editingText == null) {
      _endLive();
    }
  }

  void _endLive() {
    if (_live == null) return;
    _live = null;
    _emit(const LiveStateChanged(null));
  }

  LiveState _startLive(LiveMode? mode, LivePointer? pointer) {
    final l = _live;
    if (l != null) {
      if (mode != null) l.mode = mode;
      if (pointer != null) l.pointer = pointer;
      return _liveChanged(l, scene: false);
    }
    final s = _settings;
    final fresh = _live = _FakeLive(
      mode: mode ?? LiveMode.drawing,
      color: s.liveColor,
      width: s.liveWidth,
      fade: s.liveFade,
      pointer: pointer ?? LivePointer.none,
    );
    return _liveChanged(fresh);
  }

  LiveOwner _ownerAt(PixelPoint p) =>
      fakeWindowFrame.contains(p) && !closedWindows.contains(100)
      ? const LiveOwner.window(100)
      : const LiveOwner.display(1);

  void _pushUndo(_FakeLive l) {
    l.undo.add(l.snap());
    l.redo.clear();
  }

  LiveGestureReply _gesture(LiveGesture g) {
    final l = _liveOn();
    if (l.mode != LiveMode.drawing && g.phase == GesturePhase.begin) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'live.gesture: not in drawing mode',
      );
    }
    liveGestures.add(g);
    final p = g.point;
    switch (g.phase) {
      case GesturePhase.begin:
        l
          ..start = p
          ..last = p
          ..drawing = null
          ..moved = false
          ..points.clear()
          ..points.add(p);
        if (l.tool == LiveTool.select) {
          final hit = _liveHits(l, p, 4);
          l.selection = hit.isEmpty ? const [] : [hit.first];
          return LiveGestureReply(state: _liveChanged(l), sceneChanged: true);
        }
        if (l.tool case LiveTool.step || LiveTool.text || LiveTool.callout) {
          _pushUndo(l);
          final shape = switch (l.tool) {
            LiveTool.step => StepShape(
              center: p,
              fill: l.color,
              color: AnnotColor.white,
            ),
            LiveTool.text => TextShape(
              origin: p,
              text: '',
              fontSize: 32,
              color: l.color,
            ),
            _ => CalloutShape(
              rect: PixelRect(p.x, p.y, 240, 80),
              tip: PixelPoint(p.x + 60, p.y + 120),
              text: '',
              fill: l.color,
              color: AnnotColor.white,
            ),
          };
          _liveAdd(l, shape, p);
          if (l.tool != LiveTool.step) l.editingText = l.drawing;
          l.start = null;
          return LiveGestureReply(state: _liveChanged(l), sceneChanged: true);
        }
        return LiveGestureReply(state: _liveState(l));
      case GesturePhase.move:
        final a = l.start;
        if (a == null) return LiveGestureReply(state: _liveState(l));
        if (l.tool == LiveTool.select) {
          final from = l.last ?? a;
          l.last = p;
          if (l.selection.isEmpty) {
            return LiveGestureReply(state: _liveState(l));
          }
          if (!l.moved) _pushUndo(l);
          l.moved = true;
          var doc = l.doc;
          for (final id in l.selection) {
            (doc, _) = applyCommand(
              doc,
              EditCommand.move(id, p.x - from.x, p.y - from.y),
            );
          }
          l.doc = doc;
          return LiveGestureReply(state: _liveChanged(l), sceneChanged: true);
        }
        l
          ..last = p
          ..points.add(p);
        final shape = _liveShape(l, a, p, constrain: g.shift);
        if (l.drawing == null) {
          _pushUndo(l);
          _liveAdd(l, shape, a);
        } else {
          l.doc = applyCommand(l.doc, EditCommand.update(l.drawing!, shape)).$1;
        }
        l.moved = true;
        return LiveGestureReply(state: _liveChanged(l), sceneChanged: true);
      case GesturePhase.end:
        final id = l.drawing;
        l
          ..start = null
          ..drawing = null;
        if (id != null && l.fade && l.doc.object(id) != null) {
          l.fades[id] = l.clockMs;
          return LiveGestureReply(state: _liveChanged(l), sceneChanged: true);
        }
        return LiveGestureReply(state: _liveChanged(l, scene: false));
      case GesturePhase.cancel:
        final drew = l.drawing != null || (l.moved && l.undo.isNotEmpty);
        if (drew) l.restore(l.undo.removeLast());
        l
          ..start = null
          ..drawing = null;
        return LiveGestureReply(
          state: _liveChanged(l, scene: drew),
          sceneChanged: drew,
        );
    }
  }

  void _liveAdd(_FakeLive l, AnnotShape shape, PixelPoint first) {
    final (doc, id) = applyCommand(l.doc, EditCommand.add(shape));
    l
      ..doc = doc
      ..drawing = id
      ..owners[id!] = _ownerAt(first);
  }

  AnnotShape _liveShape(
    _FakeLive l,
    PixelPoint a,
    PixelPoint b, {
    bool constrain = false,
  }) {
    if (constrain && l.tool != LiveTool.pen) {
      final dx = b.x - a.x, dy = b.y - a.y;
      final side = math.max(dx.abs(), dy.abs());
      b = PixelPoint(a.x + side * dx.sign, a.y + side * dy.sign);
    }
    final box = PixelRect.fromPoints(a, b);
    final stroke = Stroke(color: l.color, width: l.width);
    return switch (l.tool) {
      LiveTool.arrow => ArrowShape(from: a, to: b, stroke: stroke),
      LiveTool.line => LineShape(from: a, to: b, stroke: stroke),
      LiveTool.rectangle => RectangleShape(rect: box, stroke: stroke),
      LiveTool.ellipse => EllipseShape(rect: box, stroke: stroke),
      LiveTool.highlight => HighlightShape(rect: box, color: l.color),
      LiveTool.spotlight => SpotlightShape(
        rect: box,
        shape: RegionShape.ellipse,
      ),
      _ => FreehandShape(points: List.of(l.points), stroke: stroke),
    };
  }

  List<int> _liveHits(_FakeLive l, PixelPoint p, double tolerance) => [
    for (final o in l.doc.objects.reversed)
      if (o.shape.hit(p, tolerance)) o.id,
  ];

  LiveState _liveTool({
    String? tool,
    AnnotColor? color,
    double? width,
    bool? fade,
    LivePointer? pointer,
  }) {
    final l = _liveOn();
    if (tool != null && !LiveTool.all.contains(tool)) {
      throw CoreException(CoreErrorCode.invalidArgument, 'tool "$tool"');
    }
    if (width case final w? when !(w > 0 && w <= 200)) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'width');
    }
    if (tool != null) l.tool = tool;
    if (color != null) l.color = color;
    if (width != null) l.width = width;
    if (fade != null) l.fade = fade;
    final pointerOff =
        pointer == LivePointer.none && l.pointer != LivePointer.none;
    if (pointer != null) l.pointer = pointer;
    if (pointer != LivePointer.lens) l.lensToken = null;
    final s = _liveChanged(l, scene: false);
    if (pointerOff) _maybeEndLive(l);
    return s;
  }

  LiveAnnotReply _liveAnnot(EditCommand command, int? gesture) {
    final l = _liveOn();
    if (command is SetCropCommand) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'live.annot: no crop over the screen',
      );
    }
    final before = l.snap();
    final (doc, touched) = applyCommand(l.doc, command);
    // Calls of one gesture share the first one's undo step.
    if (gesture == null || gesture != l.annotGesture) l.undo.add(before);
    l.annotGesture = gesture;
    l.redo.clear();
    l.doc = doc;
    if (command case AddCommand() when touched != null) {
      l.owners[touched] = _ownerAt(command.shape.estimatedBounds().center);
    }
    if (command case RemoveCommand(:final id)) {
      l.owners.remove(id);
      l.fades.remove(id);
      l.selection = [
        for (final s in l.selection)
          if (s != id) s,
      ];
    }
    if (command is ClearCommand) {
      l
        ..owners.clear()
        ..fades.clear()
        ..selection = const [];
    }
    // A text edit ends typing into it.
    if (command case UpdateCommand(:final id) when id == l.editingText) {
      l.editingText = null;
    }
    final s = _liveChanged(l);
    _maybeEndLive(l);
    return LiveAnnotReply(state: s, touched: [?touched]);
  }

  LiveState _liveClear() {
    final l = _liveOn();
    if (l.doc.objects.isNotEmpty) {
      _pushUndo(l);
      l
        ..doc = l.doc.copyWith(objects: const [])
        ..owners.clear()
        ..fades.clear();
    }
    l
      ..selection = const []
      ..editingText = null;
    final s = _liveChanged(l);
    _maybeEndLive(l);
    return s;
  }

  LiveState _liveUndoRedo({required bool undo}) {
    final l = _liveOn();
    final from = undo ? l.undo : l.redo;
    final to = undo ? l.redo : l.undo;
    if (from.isEmpty) return _liveState(l);
    to.add(l.snap());
    l.restore(from.removeLast());
    final s = _liveChanged(l);
    _maybeEndLive(l);
    return s;
  }

  void _advanceLive(Duration elapsed) {
    final l = _live;
    if (l == null) return;
    l.clockMs += elapsed.inMilliseconds;
    final life = _settings.liveFadeHoldMs + _settings.liveFadeOutMs;
    final gone = [
      for (final MapEntry(:key, :value) in l.fades.entries)
        if (l.clockMs - value >= life) key,
    ];
    if (gone.isEmpty) return;
    l.doc = l.doc.copyWith(
      objects: [
        for (final o in l.doc.objects)
          if (!gone.contains(o.id)) o,
      ],
    );
    for (final id in gone) {
      l.owners.remove(id);
      l.fades.remove(id);
    }
    l.selection = [
      for (final id in l.selection)
        if (!gone.contains(id)) id,
    ];
    _liveChanged(l);
    _maybeEndLive(l);
  }

  void _checkLiveSettings(SettingsPatch patch) {
    if (patch.liveDrawShortcut case final a?) {
      if (a.trim().isEmpty) {
        throw const CoreException(
          CoreErrorCode.invalidArgument,
          'live_draw_shortcut',
        );
      }
      FakeCore._checkAccelerator(a);
    }
    void range(String name, num? v, num lo, num hi) {
      if (v != null && !(v >= lo && v <= hi)) {
        throw CoreException(CoreErrorCode.invalidArgument, '$name $v');
      }
    }

    range('live_fade_hold_ms', patch.liveFadeHoldMs, 100, 60000);
    range('live_fade_out_ms', patch.liveFadeOutMs, 0, 10000);
    range('live_width', patch.liveWidth, 1, 64);
    range('live_lens_zoom', patch.liveLensZoom, 1.5, 4);
    range('live_lens_size', patch.liveLensSize, 80, 800);
    range('live_spotlight_size', patch.liveSpotlightSize, 40, 1000);
  }
}

/// A simple display list for [shape] (the fake's stand-in for
/// `showoff-annot::outline`): boxes and strokes as polygons, ellipses, text
/// runs, the spotlight's matte and the laser's dot.
List<LivePrim> livePrims(AnnotShape shape) {
  List<PixelPoint> quad(PixelPoint a, PixelPoint b, double w) {
    final dx = b.x - a.x, dy = b.y - a.y;
    final len = math.sqrt(dx * dx + dy * dy);
    final nx = len == 0 ? 0.0 : -dy / len * w / 2;
    final ny = len == 0 ? w / 2 : dx / len * w / 2;
    return [
      a.offset(nx, ny),
      b.offset(nx, ny),
      b.offset(-nx, -ny),
      a.offset(-nx, -ny),
    ];
  }

  List<PixelPoint> corners(PixelRect r) => [
    PixelPoint(r.x, r.y),
    PixelPoint(r.right, r.y),
    PixelPoint(r.right, r.bottom),
    PixelPoint(r.x, r.bottom),
  ];

  return switch (shape) {
    ArrowShape(:final from, :final to, :final stroke) ||
    LineShape(:final from, :final to, :final stroke) => [
      PolygonPrim(points: quad(from, to, stroke.width), fill: stroke.color),
    ],
    FreehandShape(:final points, :final stroke) => [
      for (var i = 1; i < points.length; i++)
        PolygonPrim(
          points: quad(points[i - 1], points[i], stroke.width),
          fill: stroke.color,
        ),
    ],
    RectangleShape(
      :final rect,
      :final stroke,
      :final fill,
      :final cornerRadius,
    ) =>
      [
        RectPrim(
          rect: rect.normalized(),
          cornerRadius: cornerRadius,
          fill: fill,
          stroke: stroke.width > 0 ? stroke : null,
        ),
      ],
    EllipseShape(:final rect, :final stroke, :final fill) => [
      EllipsePrim(rect: rect, fill: fill, stroke: stroke),
    ],
    HighlightShape(:final rect, :final color) => [
      PolygonPrim(
        points: corners(rect),
        fill: color.withAlpha(0x66),
        blend: PrimBlend.translucent,
      ),
    ],
    SpotlightShape(
      :final rect,
      :final shape,
      :final dim,
      :final cornerRadius,
    ) =>
      [
        MattePrim(
          dim: dim,
          holes: [
            MatteHole(rect: rect, shape: shape, cornerRadius: cornerRadius),
          ],
        ),
      ],
    TextShape(:final origin, :final text, :final fontSize, :final color) => [
      TextPrim(
        rect: shape.estimatedBounds().union(
          PixelRect(origin.x, origin.y, 0, 0),
        ),
        text: text,
        font: 'Inter',
        size: fontSize,
        color: color,
      ),
    ],
    CalloutShape(:final rect, :final text, :final fill, :final color) => [
      PolygonPrim(points: corners(rect), fill: fill),
      TextPrim(
        rect: rect,
        text: text,
        font: 'Inter',
        size: shape.fontSize,
        color: color,
      ),
    ],
    StepShape(:final center, :final radius, :final fill, :final color) => [
      EllipsePrim(
        rect: PixelRect(
          center.x - radius,
          center.y - radius,
          radius * 2,
          radius * 2,
        ),
        fill: fill,
      ),
      TextPrim(
        rect: PixelRect(
          center.x - radius,
          center.y - radius,
          radius * 2,
          radius * 2,
        ),
        text: '1',
        font: 'Inter',
        size: radius,
        color: color,
        align: 'center',
      ),
    ],
    LaserShape(:final points, :final color, :final width) => [
      for (var i = 1; i < points.length; i++)
        PolygonPrim(
          points: quad(points[i - 1].point, points[i].point, width / 2),
          fill: color.withAlpha(0x80),
        ),
      if (points.isNotEmpty)
        DotPrim(
          center: points.last.point,
          radius: width / 2,
          color: color,
          glow: true,
        ),
    ],
    BlurShape() || PixelateShape() || UnknownShape() => const [],
  };
}
