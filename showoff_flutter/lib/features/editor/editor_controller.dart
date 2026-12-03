import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import 'editor_tools.dart';
import 'selection_geometry.dart';

/// A handle of the selection frame or the crop frame. [dx] and [dy] say
/// which edges it moves: -1 the left (top), 1 the right (bottom), 0 none.
/// The two endpoint handles of lines and arrows, and a callout's tip, are
/// their own values.
enum Handle {
  /// Top left.
  topLeft(-1, -1),

  /// Top middle.
  top(0, -1),

  /// Top right.
  topRight(1, -1),

  /// Right middle.
  right(1, 0),

  /// Bottom right.
  bottomRight(1, 1),

  /// Bottom middle.
  bottom(0, 1),

  /// Bottom left.
  bottomLeft(-1, 1),

  /// Left middle.
  left(-1, 0),

  /// A line's or arrow's `from`.
  from(0, 0),

  /// A line's or arrow's `to`.
  to(0, 0),

  /// A callout's tail tip.
  tip(0, 0);

  const Handle(this.dx, this.dy);

  /// Which horizontal edge moves.
  final int dx;

  /// Which vertical edge moves.
  final int dy;

  /// The eight box handles.
  static const box = [
    topLeft,
    top,
    topRight,
    right,
    bottomRight,
    bottom,
    bottomLeft,
    left,
  ];
}

/// The text being typed in the inline field.
@immutable
class TextEdit {
  /// Creates the edit.
  const TextEdit({required this.shape, this.id});

  /// The object being edited, or null for a text not added yet.
  final int? id;

  /// Its shape when editing began (a [TextShape] or a [CalloutShape]).
  final AnnotShape shape;

  /// The text it had.
  String get initial => switch (shape) {
    TextShape(:final text) || CalloutShape(:final text) => text,
    _ => '',
  };
}

/// An object being drawn, or the selection being moved or resized, as this
/// window sees it before the core's reply: the handles follow this, not the
/// last reply.
class _Drag {
  _Drag({
    required this.kind,
    required this.start,
    this.rect0,
    this.handle,
    this.additive = false,
  });

  final _DragKind kind;
  final PixelPoint start;

  /// The crop frame when the drag began.
  final PixelRect? rect0;
  final Handle? handle;

  /// A marquee that adds to the selection (Shift).
  final bool additive;

  // Drawing: the new object, once the core has named it.
  int? id;
  AnnotShape? drawn;
  PixelRect? drawnBounds;

  // Moving and resizing: every selected object, before and now.
  var shapes0 = <int, AnnotShape>{};
  var bounds0 = <int, PixelRect>{};
  final shapes = <int, AnnotShape>{};
  final bounds = <int, PixelRect>{};

  /// The group's frame when the drag began, and now (a group resize).
  PixelRect? frame0;
  PixelRect? frame;

  /// What was under the pointer when it went down, if asked already.
  List<int>? hits;

  /// The pointer now (a marquee).
  PixelPoint? at;

  bool moved = false;
  bool sent = false;
  final points = <PixelPoint>[];
}

enum _DragKind {
  draw,
  move,
  resize,
  marquee,
  crop,
  cropMove,
  cropResize,
  pending,
}

/// How the picture is placed in the canvas: [scale] view points per image
/// pixel, and the view position of the displayed area's top-left corner.
@immutable
class EditorView {
  /// Creates the placement.
  const EditorView(this.scale, this.origin, this.area);

  /// View points per base-image pixel.
  final double scale;

  /// Where [area]'s top-left corner is, in view points.
  final Offset origin;

  /// The part of the base image on show (the output, or the whole image
  /// while cropping).
  final PixelRect area;

  /// [p] in view points.
  Offset toView(PixelPoint p) =>
      origin + Offset((p.x - area.x) * scale, (p.y - area.y) * scale);

  /// [r] in view points.
  Rect rectToView(PixelRect r) => Rect.fromPoints(
    toView(PixelPoint(r.x, r.y)),
    toView(PixelPoint(r.right, r.bottom)),
  );

  /// [o] in base-image pixels.
  PixelPoint toImage(Offset o) => PixelPoint(
    (o.dx - origin.dx) / scale + area.x,
    (o.dy - origin.dy) / scale + area.y,
  );
}

/// What the style bar shows: [tool]'s look in [style], with [controls]
/// (fewer than the tool's own when several kinds are selected), for
/// [count] selected objects (0: the armed tool itself).
typedef EditorStyleSubject = ({
  EditorTool tool,
  ToolStyle style,
  Set<StyleControl> controls,
  int count,
});

/// What a click on a selection's handle or body would do.
typedef _Grab = ({Handle? handle, bool body});

/// The editor's state and everything it does with the core. One per editor
/// window. Widgets read it and call it; it sends the edit ops.
class EditorController extends ChangeNotifier {
  /// Creates the controller for the capture [id].
  EditorController({
    required this.core,
    required this.id,
    required this.styles,
    required this.onStyleDefault,
    this.devicePixelRatio = 2,
    this.frameOnlyInSelect = false,
  });

  /// Whether the selection frame belongs to Select alone (the still
  /// editor): a drawing tool shows no frame and leaves what it drew
  /// unselected, and arming Select picks the drawing up. Off, what is drawn
  /// is selected under the drawing tool, frame and all (the presenter, the
  /// stage and the video editor, whose timeline and inspector follow the
  /// selection).
  final bool frameOnlyInSelect;

  /// The core.
  final CoreApi core;

  /// The capture.
  final String id;

  /// The style each tool draws with now.
  ToolStyle Function(EditorTool tool) styles;

  /// Records a style as its tool's default.
  final void Function(EditorTool tool, StyleChange change) onStyleDefault;

  /// Physical pixels per view point, for "100 %".
  double devicePixelRatio;

  /// The capture as the library has it.
  CaptureItem? item;

  /// The last full state.
  EditState? state;

  /// Whether the session is open.
  bool get ready => state != null && !_closed;

  /// Why the editor cannot work, if it cannot.
  String? failure;

  /// A short message for the status line ("Copied"), or an error.
  String? notice;

  /// Whether [notice] is an error.
  bool noticeIsError = false;

  /// The armed tool.
  EditorTool tool = EditorTool.select;

  final _selection = <int>[];

  /// The selected objects, in the order they were selected. With
  /// [frameOnlyInSelect], empty under a drawing tool: the frame and its
  /// handles belong to Select.
  List<int> get selection => List.unmodifiable(_selection);

  /// The first selected object, or null with nothing selected. Setting it
  /// selects only that object (or nothing).
  int? get selected => _selection.firstOrNull;

  set selected(int? id) {
    _selection.clear();
    if (id != null) _selection.add(id);
  }

  /// The selected object when exactly one is.
  int? get single => _selection.length == 1 ? _selection.single : null;

  // What Select picks up again when it is armed: the object drawn last
  // under a drawing tool, or else the selection it had.
  int? _lastDrawn;
  var _stash = <int>[];

  // Where the last click landed; a click on the same spot goes one object
  // deeper.
  PixelPoint? _lastClick;

  /// The text being typed.
  TextEdit? textEdit;

  /// The crop frame while the crop tool is armed.
  PixelRect? cropDraft;

  /// Whether the zoom follows the window ("Fit").
  bool fit = true;

  double _scale = 1;
  Offset _pan = Offset.zero;
  Size _viewport = Size.zero;

  int _revision = 0;
  bool _canUndo = false;
  bool _canRedo = false;
  int _outputW = 0;
  int _outputH = 0;
  bool _closed = false;
  Future<void> _tail = Future.value();
  int _gesture = 0;
  _Drag? _drag;

  // A drag's commands: the newest are sent on the next frame.
  List<EditCommand> Function(int? id)? _pending;
  bool _addInFlight = false;
  bool _frameAsked = false;
  final _outstanding = <Future<void>>{};

  /// The document as of the last full reply.
  AnnotDocument? get document => state?.document;

  /// Whether there is a step to undo.
  bool get canUndo => _canUndo;

  /// Whether there is a step to redo.
  bool get canRedo => _canRedo;

  /// The exported size.
  ({int width, int height}) get outputSize =>
      (width: _outputW, height: _outputH);

  /// The session's revision.
  int get revision => _revision;

  /// Whether a pointer drag is under way.
  bool get dragging => _drag != null;

  // Opening and closing.

  /// Opens the session. Errors land in [failure].
  Future<void> open() async {
    try {
      item = await core.libraryGet(id);
      if (item!.kind != CaptureKind.still) {
        failure = 'Recordings cannot be edited yet.';
        notifyListeners();
        return;
      }
      _apply(await core.editOpen(id));
    } on CoreException catch (e) {
      failure = switch (e.code) {
        CoreErrorCode.notFound => 'This capture is no longer in the library.',
        CoreErrorCode.engine =>
          'The editing engine could not start. ${e.message}',
        _ => 'The capture could not be opened for editing. ${e.message}',
      };
    }
    notifyListeners();
  }

  /// Closes the session, after anything still on its way to the core.
  /// Returns the item as the core left it.
  Future<CaptureItem?> close() async {
    if (_closed) return null;
    _closed = true;
    final s = state;
    if (s == null) return null;
    return _serial(() => core.editClose(s.session))
        .then<CaptureItem?>((item) => item, onError: (_) => null);
  }

  /// The core ended the session (its capture was deleted).
  void endedElsewhere() {
    _closed = true;
    failure = 'This capture was deleted.';
    notifyListeners();
  }

  @override
  void dispose() {
    unawaited(close());
    super.dispose();
  }

  // Calls to the core, one after another.

  Future<T> _serial<T>(Future<T> Function() call) {
    final result = _tail.then((_) => call());
    _tail = result.then<void>((_) {}, onError: (_) {});
    return result;
  }

  void _apply(EditState s) {
    _revision = s.revision;
    _canUndo = s.canUndo;
    _canRedo = s.canRedo;
    _outputW = s.outputWidthPx;
    _outputH = s.outputHeightPx;
    if (s.isFull) {
      final cropChanged = state?.document?.crop != s.document!.crop;
      state = s;
      _selection.removeWhere((id) => s.document!.object(id) == null);
      if (cropChanged) _cropChanged();
    }
  }

  void _say(String text, {bool error = false}) {
    notice = text;
    noticeIsError = error;
    notifyListeners();
  }

  void _failed(Object e) {
    if (e is CoreException) {
      _say(switch (e.code) {
        CoreErrorCode.engine => 'The editing engine failed: ${e.message}',
        CoreErrorCode.notFound => 'This capture is no longer being edited.',
        _ => 'That did not work: ${e.message}',
      }, error: true);
    } else {
      _say('That did not work: $e', error: true);
    }
  }

  /// Sends [command] as its own undo step.
  Future<EditState?> send(EditCommand command) async {
    final s = state;
    if (s == null || _closed) return null;
    try {
      final reply = await _serial(() => core.editApply(s.session, command));
      _apply(reply);
      notifyListeners();
      return reply;
    } on Object catch (e) {
      _failed(e);
      return null;
    }
  }

  Future<void> _step(Future<EditState> Function(int session) op) async {
    final s = state;
    if (s == null || _closed) return;
    try {
      _apply(await _serial(() => op(s.session)));
    } on Object catch (e) {
      _failed(e);
    }
    notifyListeners();
  }

  /// Sends [commands] as one undo step: one command as it is, several as
  /// one gesture of the core's history.
  Future<void> _sendAll(List<EditCommand> commands) async {
    if (commands.isEmpty) return;
    if (commands.length == 1) {
      await send(commands.single);
      return;
    }
    final s = state;
    if (s == null || _closed) return;
    final gesture = ++_gesture;
    try {
      for (final command in commands) {
        _apply(
          await _serial(
            () => core.editApply(s.session, command, gesture: gesture),
          ),
        );
      }
    } on Object catch (e) {
      _failed(e);
    }
    try {
      _apply(await _serial(() => core.editEndGesture(s.session)));
    } on Object catch (e) {
      _failed(e);
    }
    notifyListeners();
  }

  // Tools.

  /// Arms [tool]. Leaving Select puts the selection away (a drawing tool
  /// shows no frame); coming back selects what was drawn last, or else
  /// what was selected before.
  void setTool(EditorTool tool) {
    if (textEdit != null) return;
    final was = this.tool;
    final leavingCrop = was == EditorTool.crop && tool != EditorTool.crop;
    this.tool = tool;
    if (!frameOnlyInSelect) {
      // The selection stays as it is.
    } else if (was == EditorTool.select && tool != EditorTool.select) {
      _stash = List.of(_selection);
      _selection.clear();
      _lastDrawn = null;
    } else if (was != EditorTool.select && tool == EditorTool.select) {
      final d = document;
      final last = _lastDrawn;
      _selection.clear();
      if (last != null && d?.object(last) != null) {
        _selection.add(last);
      } else if (d != null) {
        _selection.addAll(_stash.where((id) => d.object(id) != null));
      }
      _stash = [];
      _lastDrawn = null;
    }
    _lastClick = null;
    if (leavingCrop) {
      cropDraft = null;
      // The area on show goes back from the whole image to the output.
      _cropChanged();
    }
    if (tool == EditorTool.crop) {
      _selection.clear();
      cropDraft = document?.outputRect;
      _cropChanged();
    }
    notifyListeners();
  }

  /// Remembers [id] as just made: selected under Select, otherwise picked
  /// up when Select is armed.
  void _made(int id) {
    if (tool == EditorTool.select || !frameOnlyInSelect) {
      selected = id;
    } else {
      _lastDrawn = id;
    }
  }

  // The view.

  /// The canvas is [size] view points.
  void setViewport(Size size) {
    if (size == _viewport) return;
    _viewport = size;
    if (fit) {
      _fitNow();
      // Called during layout: what shows the zoom has been built already.
      SchedulerBinding.instance.addPostFrameCallback((_) => notifyListeners());
    }
  }

  /// The area on show: the output, or the whole image while cropping.
  PixelRect get area {
    final d = document;
    if (d == null) return const PixelRect(0, 0, 1, 1);
    return tool == EditorTool.crop ? d.base.rect : d.outputRect;
  }

  /// How the picture is placed now.
  EditorView get view => EditorView(_scale, _pan, area);

  /// The zoom as a percentage of actual pixels.
  int get zoomPercent => (_scale * devicePixelRatio * 100).round();

  double get _actual => 1 / devicePixelRatio;

  void _fitNow() {
    final a = area;
    if (_viewport.isEmpty || a.isEmpty) return;
    const margin = 24.0;
    final s = math.min(
      math.min(
        (_viewport.width - 2 * margin) / a.w,
        (_viewport.height - 2 * margin) / a.h,
      ),
      _actual,
    );
    _scale = math.max(s, 0.01);
    _center();
  }

  void _center() {
    final a = area;
    _pan = _snap(
      Offset(
        (_viewport.width - a.w * _scale) / 2,
        (_viewport.height - a.h * _scale) / 2,
      ),
    );
  }

  /// Rounds to whole physical pixels, so 100 % is sharp.
  Offset _snap(Offset o) => Offset(
    (o.dx * devicePixelRatio).roundToDouble() / devicePixelRatio,
    (o.dy * devicePixelRatio).roundToDouble() / devicePixelRatio,
  );

  void _cropChanged() {
    if (fit) {
      _fitNow();
    } else {
      _center();
    }
  }

  /// ⌘0: fit the window.
  void zoomToFit() {
    fit = true;
    _fitNow();
    notifyListeners();
  }

  /// ⌘1: one image pixel per screen pixel.
  void zoomToActual() {
    fit = false;
    _scale = _actual;
    _center();
    notifyListeners();
  }

  /// Zooms by [factor] around [focus] (view points; the centre if null).
  void zoomBy(double factor, {Offset? focus}) {
    final f = focus ?? _viewport.center(Offset.zero);
    final next = (_scale * factor).clamp(_actual / 16, _actual * 16);
    final image = view.toImage(f);
    fit = false;
    _scale = next;
    final a = area;
    _pan = _snap(
      f - Offset((image.x - a.x) * _scale, (image.y - a.y) * _scale),
    );
    notifyListeners();
  }

  /// ⌘+ / ⌘-: the next step up or down.
  void zoomStep(int direction) => zoomBy(direction > 0 ? 1.25 : 0.8);

  /// Scrolls the picture by [delta] view points.
  void panBy(Offset delta) {
    if (_viewport.isEmpty) return;
    fit = false;
    _pan = _snap(_pan + delta);
    notifyListeners();
  }

  // Selection and its frame.

  /// [id]'s shape as this window sees it now (a drag's, before the reply).
  AnnotShape? shapeOf(int id) {
    final d = _drag;
    if (d != null) {
      final dragged = d.shapes[id];
      if (dragged != null) return dragged;
      if (d.kind == _DragKind.draw && d.id == id && d.drawn != null) {
        return d.drawn;
      }
    }
    return document?.object(id)?.shape;
  }

  /// [id]'s frame as this window sees it now, base-image pixels.
  PixelRect? boundsOf(int id) {
    final d = _drag;
    if (d != null) {
      final dragged = d.bounds[id];
      if (dragged != null) return dragged;
      if (d.kind == _DragKind.draw && d.id == id && d.drawnBounds != null) {
        return d.drawnBounds;
      }
    }
    return state?.bounds?[id] ?? shapeOf(id)?.estimatedBounds();
  }

  /// The selected object's shape, when exactly one is selected.
  AnnotShape? get selectedShape {
    final id = single;
    return id == null ? null : shapeOf(id);
  }

  /// The selection's frame, base-image pixels: one object's bounds, or the
  /// union of several. Null under any tool but Select.
  PixelRect? get selectedBounds {
    if (_selection.isEmpty) return null;
    if (frameOnlyInSelect && tool != EditorTool.select) return null;
    final d = _drag;
    if (d != null && d.kind == _DragKind.resize && d.frame != null) {
      return d.frame;
    }
    PixelRect? frame;
    for (final id in _selection) {
      final b = boundsOf(id);
      if (b != null) frame = frame == null ? b : frame.union(b);
    }
    return frame;
  }

  /// The marquee being dragged, base-image pixels.
  PixelRect? get marquee {
    final d = _drag;
    if (d == null || d.kind != _DragKind.marquee || !d.moved) return null;
    final at = d.at;
    return at == null ? null : PixelRect.fromPoints(d.start, at);
  }

  /// The object being drawn before the core has named it, for the fallback
  /// picture.
  AnnotShape? get drawingShape {
    final d = _drag;
    return d != null && d.kind == _DragKind.draw ? d.drawn : null;
  }

  /// The objects a drag is changing and how they look now, for the fallback
  /// picture.
  Map<int, AnnotShape> get draggedShapes {
    final d = _drag;
    if (d == null) return const {};
    if (d.kind == _DragKind.draw) {
      final id = d.id, shape = d.drawn;
      return id == null || shape == null ? const {} : {id: shape};
    }
    return Map.unmodifiable(d.shapes);
  }

  /// The first of [draggedShapes], for a window that shows one.
  (int, AnnotShape)? get draggedShape {
    final first = draggedShapes.entries.firstOrNull;
    return first == null ? null : (first.key, first.value);
  }

  /// The handles of the selection, base-image pixels. Several objects
  /// share the eight box handles of their frame; endpoints and a callout's
  /// tip are a single object's.
  Map<Handle, PixelPoint> get handles {
    final b = selectedBounds;
    if (b == null || textEdit != null) return const {};
    if (_selection.length > 1) return _boxHandles(b);
    final shape = selectedShape;
    if (shape == null) return const {};
    switch (shape) {
      case ArrowShape(:final from, :final to) ||
          LineShape(:final from, :final to):
        return {Handle.from: from, Handle.to: to};
      case StepShape() || UnknownShape():
        return const {};
      case TextShape():
        return {
          Handle.left: PixelPoint(b.x, b.y + b.h / 2),
          Handle.right: PixelPoint(b.right, b.y + b.h / 2),
        };
      case CalloutShape(:final rect, :final tip, :final stroke):
        return {
          ..._boxHandles(rect.normalized().inflate(stroke.width / 2)),
          Handle.tip: tip,
        };
      default:
        return _boxHandles(b);
    }
  }

  /// The crop frame's handles.
  Map<Handle, PixelPoint> get cropHandles {
    final c = cropDraft;
    return c == null ? const {} : _boxHandles(c);
  }

  static Map<Handle, PixelPoint> _boxHandles(PixelRect r) => {
    for (final h in Handle.box)
      h: PixelPoint(r.x + r.w * (h.dx + 1) / 2, r.y + r.h * (h.dy + 1) / 2),
  };

  /// Selects only [id] (or nothing).
  void select(int? id) {
    selected = id;
    notifyListeners();
  }

  /// Adds [id] to the selection, or takes it out (Shift-click).
  void toggle(int id) {
    if (!_selection.remove(id)) _selection.add(id);
    notifyListeners();
  }

  /// ⌘A: arms Select and selects every object.
  void selectAll() {
    final d = document;
    if (d == null || textEdit != null || _drag != null) return;
    if (tool != EditorTool.select) setTool(EditorTool.select);
    _selection
      ..clear()
      ..addAll(d.objects.map((o) => o.id));
    notifyListeners();
  }

  /// The style bar's subject: the selection's (the controls every selected
  /// kind has, in the first one's style) or the armed tool's.
  EditorStyleSubject? get currentStyle {
    if (_selection.isNotEmpty) {
      EditorTool? first;
      ToolStyle? style;
      Set<StyleControl>? controls;
      for (final id in _selection) {
        final shape = shapeOf(id);
        final t = shape == null ? null : EditorTool.forKind(shape.kind);
        if (t == null) return null;
        if (first == null) {
          first = t;
          style = ToolStyle.of(shape!, styles(t));
          controls = t.controls;
        } else {
          controls = controls!.intersection(t.controls);
        }
      }
      if (first == null) return null;
      return (
        tool: first,
        style: style!,
        controls: controls!,
        count: _selection.length,
      );
    }
    if (tool.controls.isEmpty) return null;
    return (tool: tool, style: styles(tool), controls: tool.controls, count: 0);
  }

  /// Applies [change] to every selected object as one undo step, and makes
  /// it their tools' default (or the armed tool's, with nothing selected).
  Future<void> changeStyle(StyleChange change) async {
    if (_selection.isNotEmpty) {
      final commands = <EditCommand>[];
      final tools = <EditorTool>{};
      for (final id in List.of(_selection)) {
        final shape = shapeOf(id);
        if (shape == null) continue;
        final t = EditorTool.forKind(shape.kind);
        if (t != null) tools.add(t);
        final next = restyle(shape, change);
        if (next != shape) commands.add(EditCommand.update(id, next));
      }
      for (final t in tools) {
        onStyleDefault(t, change);
      }
      await _sendAll(commands);
    } else if (tool.controls.isNotEmpty) {
      onStyleDefault(tool, change);
    }
    notifyListeners();
  }

  // Keyboard actions.

  /// Moves the selection by ([dx], [dy]) pixels.
  Future<void> nudge(double dx, double dy) =>
      _sendAll([for (final id in _selection) EditCommand.move(id, dx, dy)]);

  /// Deletes the selection.
  Future<void> deleteSelected() async {
    final ids = List.of(_selection);
    if (ids.isEmpty) return;
    _selection.clear();
    await _sendAll([for (final id in ids) EditCommand.remove(id)]);
  }

  /// Moves the selection one place back (-1) or forward (1) in paint order.
  /// Selected objects keep their order among themselves; one that is
  /// already at the end, or blocked by another selected one, stays.
  Future<void> reorder(int direction) async {
    final d = document;
    if (_selection.isEmpty || d == null) return;
    final chosen = _selection.toSet();
    final order = [for (final o in d.objects) o.id];
    final target = List.of(order);
    void swap(int i, int j) {
      final t = target[i];
      target[i] = target[j];
      target[j] = t;
    }

    if (direction > 0) {
      for (var i = target.length - 2; i >= 0; i--) {
        if (chosen.contains(target[i]) && !chosen.contains(target[i + 1])) {
          swap(i, i + 1);
        }
      }
    } else {
      for (var i = 1; i < target.length; i++) {
        if (chosen.contains(target[i]) && !chosen.contains(target[i - 1])) {
          swap(i, i - 1);
        }
      }
    }
    // Move the selected objects to their places, front first going forward
    // and back first going back; then whatever is still out of place.
    final commands = <EditCommand>[];
    final now = List.of(order);
    void place(int id, int index) {
      if (now[index] == id) return;
      now
        ..remove(id)
        ..insert(index, id);
      commands.add(EditCommand.reorder(id, index));
    }

    final moving = order.where(chosen.contains).toList();
    for (final id in direction > 0 ? moving.reversed : moving) {
      place(id, target.indexOf(id));
    }
    for (var k = 0; k < target.length; k++) {
      place(target[k], k);
    }
    await _sendAll(commands);
  }

  /// ⌘Z.
  Future<void> undo() => _step(core.editUndo);

  /// ⇧⌘Z.
  Future<void> redo() => _step(core.editRedo);

  /// Back to the capture as taken; one undoable step.
  Future<void> revert() async {
    selected = null;
    await _step(core.editRevert);
    _say('Reverted to the original. ⌘Z brings the edits back.');
  }

  /// Clears the crop.
  Future<void> resetCrop() async {
    await send(const EditCommand.setCrop(null));
    if (tool == EditorTool.crop) cropDraft = document?.base.rect;
    notifyListeners();
  }

  /// ⌘C: the result to the clipboard.
  Future<void> copy() async {
    try {
      await _serial(() => core.export(ExportRequest.clipboard(id)));
      _say('Copied to the clipboard.');
    } on Object catch (e) {
      _failed(e);
    }
  }

  /// ⌘S: the result to a file in the export folder, or to [path].
  Future<void> save({String? path}) async {
    try {
      final result = await _serial(
        () => core.export(
          ExportRequest(
            id: id,
            destination: ExportDestination.file,
            path: path,
            format: path == null ? null : _formatOf(path),
          ),
        ),
      );
      final written = result.path ?? path;
      _say(written == null ? 'Saved.' : 'Saved “${written.split('/').last}”.');
    } on Object catch (e) {
      _failed(e);
    }
  }

  static StillFormat? _formatOf(String path) {
    final ext = path.split('.').last.toLowerCase();
    return switch (ext) {
      'png' => StillFormat.png,
      'jpg' || 'jpeg' => StillFormat.jpeg,
      'webp' => StillFormat.webp,
      _ => null,
    };
  }

  // Text.

  /// Opens the inline field on the selected text or callout.
  void editSelectedText() {
    final id = single;
    if (id != null) _editText(id, selectedShape);
  }

  void _editText(int id, AnnotShape? shape) {
    if (shape is! TextShape && shape is! CalloutShape) return;
    textEdit = TextEdit(id: id, shape: shape!);
    notifyListeners();
  }

  /// Opens the inline field for a new text at [at].
  void startNewText(PixelPoint at) {
    final shape = shapeFor(EditorTool.text, at, at, styles(EditorTool.text));
    if (shape == null) return;
    textEdit = TextEdit(shape: shape);
    notifyListeners();
  }

  /// Ends text entry with [text]: adds, updates or (when emptied) removes
  /// the object.
  Future<void> commitText(String text) async {
    final edit = textEdit;
    if (edit == null) return;
    textEdit = null;
    notifyListeners();
    final shape = edit.shape;
    final id = edit.id;
    if (text == edit.initial && id != null) return;
    if (id == null) {
      if (text.trim().isEmpty || shape is! TextShape) return;
      final reply = await send(EditCommand.add(shape.copyWith(text: text)));
      if (reply?.touched != null) {
        _made(reply!.touched!);
        notifyListeners();
      }
      return;
    }
    switch (shape) {
      case TextShape() when text.trim().isEmpty:
        _selection.remove(id);
        await send(EditCommand.remove(id));
      case TextShape():
        await send(EditCommand.update(id, shape.copyWith(text: text)));
      case CalloutShape():
        await send(EditCommand.update(id, shape.copyWith(text: text)));
      default:
    }
  }

  // Pointer input. Positions are base-image pixels.

  static const _handleReach = 7.0; // view points
  static const _dragSlop = 3.0; // view points

  _Grab _grabAt(Offset viewPoint) {
    final v = view;
    for (final MapEntry(:key, :value) in handles.entries) {
      if ((v.toView(value) - viewPoint).distance <= _handleReach) {
        return (handle: key, body: false);
      }
    }
    final b = selectedBounds;
    final body = b != null && v.rectToView(b).inflate(2).contains(viewPoint);
    return (handle: null, body: body);
  }

  /// The handle under [viewPoint] (for the cursor), or null.
  Handle? handleAt(Offset viewPoint) {
    if (tool == EditorTool.crop) return _cropHandleAt(viewPoint);
    if (tool != EditorTool.select) return null;
    return _grabAt(viewPoint).handle;
  }

  Handle? _cropHandleAt(Offset viewPoint) {
    final v = view;
    for (final MapEntry(:key, :value) in cropHandles.entries) {
      if ((v.toView(value) - viewPoint).distance <= _handleReach) return key;
    }
    return null;
  }

  /// A pointer went down at [viewPoint]. With Select, [shift] adds to the
  /// selection: a click toggles an object, a drag adds what its marquee
  /// touches.
  Future<void> pointerDown(
    Offset viewPoint, {
    bool doubleClick = false,
    bool shift = false,
  }) async {
    if (!ready || textEdit != null) return;
    final p = view.toImage(viewPoint);
    switch (tool) {
      case EditorTool.select:
        final grab = _grabAt(viewPoint);
        if (doubleClick && grab.body && !shift) {
          final shape = selectedShape;
          if (shape is TextShape || shape is CalloutShape) {
            editSelectedText();
            return;
          }
        }
        if (grab.handle != null) {
          _beginEdit(_DragKind.resize, p, handle: grab.handle);
        } else if (shift) {
          _drag = _Drag(kind: _DragKind.marquee, start: p, additive: true);
        } else if (grab.body) {
          // A drag moves the selection; a click is decided on release.
          _beginEdit(_DragKind.move, p);
        } else {
          await _pressOutside(p, doubleClick);
        }
      case EditorTool.crop:
        final c = cropDraft ?? area;
        final handle = _cropHandleAt(viewPoint);
        if (handle != null) {
          _drag = _Drag(
            kind: _DragKind.cropResize,
            start: p,
            rect0: c,
            handle: handle,
          );
        } else if (c.contains(p) && c != document!.base.rect) {
          _drag = _Drag(kind: _DragKind.cropMove, start: p, rect0: c);
        } else {
          _drag = _Drag(kind: _DragKind.crop, start: p, rect0: c);
        }
      case EditorTool.text:
        _drag = _Drag(kind: _DragKind.pending, start: p);
      case _:
        _selection.clear();
        _drag = _Drag(kind: _DragKind.draw, start: p);
        notifyListeners();
    }
  }

  /// Select, pressed outside the selection: what is under the pointer is
  /// the core's to say. An object is selected and a drag moves it; nothing
  /// starts a marquee.
  Future<void> _pressOutside(PixelPoint p, bool doubleClick) async {
    final drag = _drag = _Drag(kind: _DragKind.pending, start: p);
    final ids = await _hitTest(p);
    if (_drag != drag) {
      // Released already.
      final last = drag.points.lastOrNull;
      if (drag.moved && ids.isEmpty && last != null) {
        _marqueeSelect(PixelRect.fromPoints(p, last), additive: false);
      } else {
        _clicked(p, ids);
      }
      notifyListeners();
      if (doubleClick) editSelectedText();
      return;
    }
    if (ids.isEmpty) {
      _selection.clear();
      final m = _drag = _Drag(kind: _DragKind.marquee, start: p)
        ..moved = drag.moved;
      m.at = drag.points.lastOrNull;
    } else {
      selected = ids.first;
      _beginEdit(_DragKind.move, p);
      _drag?.hits = ids;
      final last = drag.points.lastOrNull;
      if (last != null) pointerMove(view.toView(last));
    }
    notifyListeners();
    if (doubleClick) editSelectedText();
  }

  Future<List<int>> _hitTest(PixelPoint p) async {
    final s = state;
    if (s == null) return const [];
    try {
      return await _serial(() => core.editHitTest(s.session, p));
    } on Object catch (e) {
      _failed(e);
      return const [];
    }
  }

  /// A click at [p] over [ids] (topmost first): selects the top one, or,
  /// clicking again on the same spot over the one selected, the next one
  /// down (and round again), so a covered object can be reached.
  void _clicked(PixelPoint p, List<int> ids) {
    final current = single;
    final last = _lastClick;
    final v = view;
    final again =
        last != null && (v.toView(last) - v.toView(p)).distance < _dragSlop;
    if (ids.isEmpty) {
      _selection.clear();
    } else if (again && current != null && ids.contains(current)) {
      selected = ids[(ids.indexOf(current) + 1) % ids.length];
    } else {
      selected = ids.first;
    }
    _lastClick = p;
  }

  /// Selects what [rect] touches, in paint order; [additive] keeps the
  /// selection there was.
  void _marqueeSelect(PixelRect rect, {required bool additive}) {
    final d = document;
    if (d == null) return;
    if (!additive) _selection.clear();
    for (final o in d.objects) {
      final b = boundsOf(o.id);
      if (b != null && touches(b, rect) && !_selection.contains(o.id)) {
        _selection.add(o.id);
      }
    }
    _lastClick = null;
  }

  void _beginEdit(_DragKind kind, PixelPoint p, {Handle? handle}) {
    final shapes0 = <int, AnnotShape>{};
    final bounds0 = <int, PixelRect>{};
    for (final id in _selection) {
      final shape = shapeOf(id), bounds = boundsOf(id);
      if (shape == null || bounds == null) continue;
      shapes0[id] = shape;
      bounds0[id] = bounds;
    }
    if (shapes0.isEmpty) return;
    PixelRect? frame;
    for (final b in bounds0.values) {
      frame = frame == null ? b : frame.union(b);
    }
    _drag = _Drag(kind: kind, start: p, handle: handle)
      ..shapes0 = shapes0
      ..bounds0 = bounds0
      ..frame0 = frame;
  }

  /// The pointer moved to [viewPoint]. [constrain] is Shift: square boxes,
  /// 45-degree lines, a resize that keeps proportion. [fromCenter] is
  /// Option: a resize about the frame's centre.
  void pointerMove(
    Offset viewPoint, {
    bool constrain = false,
    bool fromCenter = false,
  }) {
    final d = _drag;
    if (d == null) return;
    final v = view;
    final p = v.toImage(viewPoint);
    if (!d.moved) {
      if ((v.toView(d.start) - viewPoint).distance < _dragSlop) return;
      d.moved = true;
    }
    switch (d.kind) {
      case _DragKind.pending:
        d.points
          ..clear()
          ..add(p);
      case _DragKind.draw:
        _draw(d, p, constrain);
      case _DragKind.marquee:
        d.at = p;
        notifyListeners();
      case _DragKind.move:
        final dx = p.x - d.start.x, dy = p.y - d.start.y;
        for (final MapEntry(key: id, value: shape) in d.shapes0.entries) {
          d.shapes[id] = shape.translate(dx, dy);
          d.bounds[id] = d.bounds0[id]!.translate(dx, dy);
        }
        _queueUpdates(d);
      case _DragKind.resize:
        if (d.shapes0.length == 1) {
          final MapEntry(key: id, value: shape0) = d.shapes0.entries.single;
          final (shape, bounds) = _resize(
            shape0,
            d.bounds0[id]!,
            d.handle!,
            d.start,
            p,
            keepRatio: constrain,
            fromCenter: fromCenter,
          );
          d.shapes[id] = shape;
          d.bounds[id] = bounds;
        } else {
          _resizeGroup(d, p, keepRatio: constrain, fromCenter: fromCenter);
        }
        _queueUpdates(d);
      case _DragKind.crop:
        cropDraft = PixelRect.fromPoints(
          d.start,
          p,
        ).intersect(document!.base.rect);
        notifyListeners();
      case _DragKind.cropMove:
        final b = d.rect0!, base = document!.base.rect;
        final dx = (p.x - d.start.x).clamp(-b.x, base.right - b.right);
        final dy = (p.y - d.start.y).clamp(-b.y, base.bottom - b.bottom);
        cropDraft = b.translate(dx.toDouble(), dy.toDouble());
        notifyListeners();
      case _DragKind.cropResize:
        final b = d.rect0!, h = d.handle!;
        final dx = p.x - d.start.x, dy = p.y - d.start.y;
        cropDraft = PixelRect.fromEdges(
          b.x + (h.dx < 0 ? dx : 0),
          b.y + (h.dy < 0 ? dy : 0),
          b.right + (h.dx > 0 ? dx : 0),
          b.bottom + (h.dy > 0 ? dy : 0),
        ).intersect(document!.base.rect);
        notifyListeners();
    }
  }

  void _draw(_Drag d, PixelPoint p, bool constrain) {
    if (tool == EditorTool.step) return;
    final style = styles(tool);
    AnnotShape? shape;
    if (tool == EditorTool.pen) {
      if (d.points.isEmpty) d.points.add(d.start);
      d.points.add(p);
      shape = FreehandShape(
        points: List.of(d.points),
        stroke: Stroke(color: style.color, width: style.width),
      );
    } else {
      shape = shapeFor(tool, d.start, p, style, constrain: constrain);
    }
    if (shape == null) return;
    d.drawn = shape;
    d.drawnBounds = shape.estimatedBounds();
    _queue(
      (id) => [
        id == null ? EditCommand.add(shape!) : EditCommand.update(id, shape!),
      ],
    );
    notifyListeners();
  }

  /// One object's handle dragged from [start] to [p]: its new shape and
  /// frame.
  (AnnotShape, PixelRect) _resize(
    AnnotShape shape0,
    PixelRect b0,
    Handle h,
    PixelPoint start,
    PixelPoint p, {
    bool keepRatio = false,
    bool fromCenter = false,
  }) {
    final dx = p.x - start.x, dy = p.y - start.y;
    switch (shape0) {
      case ArrowShape():
        final s = h == Handle.from
            ? shape0.copyWith(from: p)
            : shape0.copyWith(to: p);
        return (s, s.estimatedBounds());
      case LineShape():
        final s = h == Handle.from
            ? shape0.copyWith(from: p)
            : shape0.copyWith(to: p);
        return (s, s.estimatedBounds());
      case CalloutShape() when h == Handle.tip:
        final s = shape0.copyWith(tip: p);
        return (s, s.estimatedBounds());
      case TextShape():
        final pad = shape0.background == null
            ? 0.0
            : shape0.fontSize * textPlatePadding;
        final left = b0.x + (h.dx < 0 ? dx : 0);
        final right = b0.right + (h.dx > 0 ? dx : 0);
        final width = math.max(shape0.fontSize, right - left - 2 * pad);
        return (
          shape0.copyWith(
            origin: PixelPoint(
              h.dx < 0 ? right - width - pad : shape0.origin.x,
              shape0.origin.y,
            ),
            width: width,
          ),
          PixelRect(
            h.dx < 0 ? right - width - 2 * pad : b0.x,
            b0.y,
            width + 2 * pad,
            b0.h,
          ),
        );
      default:
        final box = shape0.box;
        if (box == null) return (shape0, b0);
        final n = box.normalized();
        final e = resizeEdges(
          n,
          h,
          dx,
          dy,
          keepRatio: keepRatio,
          fromCenter: fromCenter,
        );
        final s = shape0.withBox(PixelRect.fromEdges(e.l, e.t, e.r, e.b));
        return (
          s,
          shape0 is CalloutShape
              ? s.estimatedBounds()
              : PixelRect.fromEdges(
                  b0.x + e.l - n.x,
                  b0.y + e.t - n.y,
                  b0.right + e.r - n.right,
                  b0.bottom + e.b - n.bottom,
                ),
        );
    }
  }

  /// Several objects: the group's frame follows the handle and every
  /// object scales with it, about the opposite handle (or the centre).
  void _resizeGroup(
    _Drag d,
    PixelPoint p, {
    required bool keepRatio,
    required bool fromCenter,
  }) {
    final frame0 = d.frame0!;
    final edges = resizeEdges(
      frame0,
      d.handle!,
      p.x - d.start.x,
      p.y - d.start.y,
      keepRatio: keepRatio,
      fromCenter: fromCenter,
    );
    final map = FrameMap(frame0, edges);
    d.frame = PixelRect.fromEdges(edges.l, edges.t, edges.r, edges.b);
    for (final MapEntry(key: id, value: shape0) in d.shapes0.entries) {
      final b0 = d.bounds0[id]!;
      final shape = scaleShape(shape0, b0, map);
      d.shapes[id] = shape;
      d.bounds[id] = switch (shape0) {
        // A text keeps its size; its frame moves with it.
        TextShape() => b0.translate(
          (shape as TextShape).origin.x - shape0.origin.x,
          shape.origin.y - shape0.origin.y,
        ),
        StepShape() || LaserShape() || UnknownShape() => b0.translate(
          map.rect(b0).center.x - b0.center.x,
          map.rect(b0).center.y - b0.center.y,
        ),
        _ => map.rect(b0),
      };
    }
  }

  void _queueUpdates(_Drag d) {
    final commands = [
      for (final MapEntry(key: id, value: shape) in d.shapes.entries)
        EditCommand.update(id, shape),
    ];
    _queue((_) => commands);
    notifyListeners();
  }

  void _queue(List<EditCommand> Function(int? id) make) {
    final d = _drag;
    if (d != null && !d.sent) {
      d.sent = true;
      _gesture++;
    }
    _pending = make;
    _askFrame();
  }

  void _askFrame() {
    if (_frameAsked) return;
    _frameAsked = true;
    SchedulerBinding.instance.scheduleFrameCallback((_) {
      _frameAsked = false;
      _sendPending();
    });
    SchedulerBinding.instance.scheduleFrame();
  }

  /// Sends the newest pending commands of the drag, one gesture. Calls are
  /// not held back for replies (the core draws the latest state once and
  /// answers every call it covered), except that nothing follows an `add`
  /// until its reply has named the new object.
  void _sendPending() {
    final make = _pending;
    final s = state;
    final d = _drag;
    if (make == null || s == null || _closed || _addInFlight) return;
    _pending = null;
    for (final command in make(d?.id)) {
      _sendOne(s, command, d);
    }
  }

  void _sendOne(EditState s, EditCommand command, _Drag? d) {
    final isAdd = command is AddCommand;
    if (isAdd) _addInFlight = true;
    final gesture = _gesture;
    final reply = Completer<EditState>();
    // The queue moves on once the call is made, not when it is answered.
    _tail = _tail.then((_) {
      core
          .editApply(s.session, command, gesture: gesture)
          .then(reply.complete, onError: reply.completeError);
    });
    late final Future<void> done;
    done = reply.future
        .then<void>(
          (r) {
            _apply(r);
            if (isAdd && d != null && r.touched != null) {
              d.id = r.touched;
              // Without [frameOnlyInSelect] the drawing is selected as it
              // is drawn.
              if (!frameOnlyInSelect && identical(_drag, d)) selected = d.id;
            }
          },
          onError: (Object e) {
            _pending = null;
            _failed(e);
          },
        )
        .whenComplete(() {
          if (isAdd) {
            _addInFlight = false;
            if (_pending != null) _askFrame();
          }
          _outstanding.remove(done);
          notifyListeners();
        });
    _outstanding.add(done);
  }

  /// The pointer went up at [viewPoint].
  Future<void> pointerUp(Offset viewPoint) async {
    final d = _drag;
    if (d == null) return;
    final p = view.toImage(viewPoint);
    switch (d.kind) {
      case _DragKind.pending:
        _drag = null;
        if (tool == EditorTool.text && !d.moved) await _textClick(p);
        return;
      case _DragKind.marquee:
        _drag = null;
        if (d.moved) {
          _marqueeSelect(
            PixelRect.fromPoints(d.start, p),
            additive: d.additive,
          );
        } else if (d.additive) {
          final top = (await _hitTest(p)).firstOrNull;
          if (top != null) {
            if (!_selection.remove(top)) _selection.add(top);
          }
          _lastClick = null;
        } else {
          _lastClick = p;
        }
        notifyListeners();
        return;
      case _DragKind.crop || _DragKind.cropMove || _DragKind.cropResize:
        _drag = null;
        await _commitCrop();
        return;
      case _DragKind.draw when !d.moved:
        _drag = null;
        await _click(p);
        return;
      case _DragKind.move when !d.moved:
        _drag = null;
        notifyListeners();
        if (tool == EditorTool.select) {
          _clicked(p, d.hits ?? await _hitTest(p));
          notifyListeners();
        }
        return;
      case _DragKind.resize when !d.moved:
        _drag = null;
        notifyListeners();
        return;
      default:
    }
    await _finishGesture(d);
  }

  Future<void> _finishGesture(_Drag d) async {
    // Everything the drag sent is answered before the gesture ends.
    while (!_closed && (_pending != null || _outstanding.isNotEmpty)) {
      _sendPending();
      if (_outstanding.isEmpty) break;
      await Future.wait(_outstanding.toList());
    }
    final s = state;
    if (s != null && d.sent && !_closed) {
      try {
        _apply(await _serial(() => core.editEndGesture(s.session)));
      } on Object catch (e) {
        _failed(e);
      }
    }
    if (identical(_drag, d)) _drag = null;
    if (d.kind == _DragKind.draw && d.id != null) {
      // With [frameOnlyInSelect] not selected: the frame would cover what
      // is being drawn. Select picks it up.
      _made(d.id!);
      if (tool == EditorTool.callout) {
        final shape = document?.object(d.id!)?.shape;
        if (shape is CalloutShape) textEdit = TextEdit(id: d.id, shape: shape);
      }
    }
    _lastClick = null;
    notifyListeners();
  }

  Future<void> _click(PixelPoint p) async {
    final style = styles(tool);
    switch (tool) {
      case EditorTool.step:
        final shape = shapeFor(EditorTool.step, p, p, style)!;
        final reply = await send(EditCommand.add(shape));
        if (reply?.touched != null) {
          _made(reply!.touched!);
          notifyListeners();
        }
      case EditorTool.callout:
        final box = PixelRect(p.x, p.y, 240, 90);
        final shape = CalloutShape(
          rect: box,
          tip: calloutTipFor(box),
          text: '',
          fontSize: style.fontSize,
          fill: style.color,
          color: (shapeFor(EditorTool.callout, p, p, style)! as CalloutShape)
              .color,
        );
        final reply = await send(EditCommand.add(shape));
        final id = reply?.touched;
        if (id != null) {
          _made(id);
          textEdit = TextEdit(id: id, shape: shape);
          notifyListeners();
        }
      default:
        notifyListeners();
    }
  }

  Future<void> _textClick(PixelPoint p) async {
    final ids = await _hitTest(p);
    final top = ids.isEmpty ? null : document?.object(ids.first);
    if (top != null && (top.shape is TextShape || top.shape is CalloutShape)) {
      _editText(top.id, top.shape);
      return;
    }
    startNewText(p);
  }

  Future<void> _commitCrop() async {
    final draft = cropDraft;
    final d = document;
    if (draft == null || d == null) return;
    if (draft.w < 4 || draft.h < 4) {
      cropDraft = d.crop ?? d.base.rect;
      notifyListeners();
      return;
    }
    final whole = draft.round() == d.base.rect;
    final next = whole ? null : draft;
    if (next == d.crop) return;
    await send(EditCommand.setCrop(next));
    cropDraft = document?.crop ?? document?.base.rect;
    notifyListeners();
  }

  /// Leaves the crop tool.
  void finishCrop() => setTool(EditorTool.select);
}

extension on PixelRect {
  PixelRect round() => PixelRect.fromEdges(
    x.roundToDouble(),
    y.roundToDouble(),
    right.roundToDouble(),
    bottom.roundToDouble(),
  );
}
