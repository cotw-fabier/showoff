import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import 'editor_tools.dart';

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

/// An object being drawn, moved or resized, as this window sees it before
/// the core's reply: the handles follow this, not the last reply.
class _Drag {
  _Drag({
    required this.kind,
    required this.start,
    this.id,
    this.shape0,
    this.bounds0,
    this.handle,
  });

  final _DragKind kind;
  final PixelPoint start;
  int? id;
  final AnnotShape? shape0;
  final PixelRect? bounds0;
  final Handle? handle;

  AnnotShape? shape;
  PixelRect? bounds;
  bool moved = false;
  bool sent = false;
  final points = <PixelPoint>[];
}

enum _DragKind { draw, move, resize, crop, cropMove, cropResize, pending }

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
  });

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

  /// The selected object.
  int? selected;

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

  // A drag's commands: the newest is sent on the next frame.
  EditCommand Function(int? id)? _pending;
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
      if (selected != null && s.document!.object(selected!) == null) {
        selected = null;
      }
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

  // Tools.

  /// Arms [tool].
  void setTool(EditorTool tool) {
    if (textEdit != null) return;
    final leavingCrop = this.tool == EditorTool.crop && tool != EditorTool.crop;
    this.tool = tool;
    if (leavingCrop) {
      cropDraft = null;
      // The area on show goes back from the whole image to the output.
      _cropChanged();
    }
    if (tool == EditorTool.crop) {
      selected = null;
      cropDraft = document?.outputRect;
      _cropChanged();
    }
    notifyListeners();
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

  /// The selected object's shape as this window sees it now.
  AnnotShape? get selectedShape {
    final d = _drag;
    if (d != null && d.id == selected && d.shape != null) return d.shape;
    final id = selected;
    return id == null ? null : document?.object(id)?.shape;
  }

  /// The selected object's frame, base-image pixels.
  PixelRect? get selectedBounds {
    final d = _drag;
    if (d != null && d.id == selected && d.bounds != null) return d.bounds;
    final id = selected;
    return id == null
        ? null
        : state?.bounds?[id] ?? selectedShape?.estimatedBounds();
  }

  /// The object being drawn before the core has named it, for the fallback
  /// picture.
  AnnotShape? get drawingShape {
    final d = _drag;
    return d != null && d.kind == _DragKind.draw ? d.shape : null;
  }

  /// The object a drag is changing and how it looks now, for the fallback
  /// picture.
  (int, AnnotShape)? get draggedShape {
    final d = _drag;
    if (d == null || d.id == null || d.shape == null) return null;
    return (d.id!, d.shape!);
  }

  /// The handles of the selection, base-image pixels.
  Map<Handle, PixelPoint> get handles {
    final shape = selectedShape;
    final b = selectedBounds;
    if (shape == null || b == null || textEdit != null) return const {};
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

  /// Selects [id] (or nothing).
  void select(int? id) {
    selected = id;
    notifyListeners();
  }

  /// The style the style bar shows, and the tool it belongs to.
  (EditorTool, ToolStyle)? get currentStyle {
    final shape = selectedShape;
    if (shape != null) {
      final tool = EditorTool.forKind(shape.kind);
      if (tool == null) return null;
      return (tool, ToolStyle.of(shape, styles(tool)));
    }
    if (tool.controls.isEmpty) return null;
    return (tool, styles(tool));
  }

  /// Applies [change] to the selection, and makes it its tool's default
  /// (or the armed tool's, with nothing selected).
  Future<void> changeStyle(StyleChange change) async {
    final shape = selectedShape;
    final id = selected;
    if (shape != null && id != null) {
      final tool = EditorTool.forKind(shape.kind);
      if (tool != null) onStyleDefault(tool, change);
      final next = restyle(shape, change);
      if (next != shape) await send(EditCommand.update(id, next));
    } else if (tool.controls.isNotEmpty) {
      onStyleDefault(tool, change);
    }
    notifyListeners();
  }

  // Keyboard actions.

  /// Moves the selection by ([dx], [dy]) pixels.
  Future<void> nudge(double dx, double dy) async {
    final id = selected;
    if (id == null) return;
    await send(EditCommand.move(id, dx, dy));
  }

  /// Deletes the selection.
  Future<void> deleteSelected() async {
    final id = selected;
    if (id == null) return;
    selected = null;
    await send(EditCommand.remove(id));
  }

  /// Moves the selection one place back (-1) or forward (1) in paint order.
  Future<void> reorder(int direction) async {
    final id = selected;
    final d = document;
    if (id == null || d == null) return;
    final index = d.indexOf(id) + direction;
    if (index < 0 || index >= d.objects.length) return;
    await send(EditCommand.reorder(id, index));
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
    final id = selected;
    final shape = selectedShape;
    if (id == null || (shape is! TextShape && shape is! CalloutShape)) return;
    textEdit = TextEdit(id: id, shape: shape!);
    notifyListeners();
  }

  /// Opens the inline field for a new text at [at].
  void startNewText(PixelPoint at) {
    final shape = shapeFor(EditorTool.text, at, at, styles(EditorTool.text));
    if (shape == null) return;
    selected = null;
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
      if (reply?.touched != null) select(reply!.touched);
      return;
    }
    switch (shape) {
      case TextShape() when text.trim().isEmpty:
        selected = null;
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

  /// A pointer went down at [viewPoint].
  Future<void> pointerDown(Offset viewPoint, {bool doubleClick = false}) async {
    if (!ready || textEdit != null) return;
    final p = view.toImage(viewPoint);
    switch (tool) {
      case EditorTool.select:
        final grab = _grabAt(viewPoint);
        if (doubleClick && grab.body) {
          final shape = selectedShape;
          if (shape is TextShape || shape is CalloutShape) {
            editSelectedText();
            return;
          }
        }
        if (grab.handle != null) {
          _beginEdit(_DragKind.resize, p, handle: grab.handle);
        } else if (grab.body) {
          _beginEdit(_DragKind.move, p);
        } else {
          // What is under the pointer is the core's to say.
          final drag = _drag = _Drag(kind: _DragKind.pending, start: p);
          final s = state!;
          List<int> ids;
          try {
            ids = await _serial(() => core.editHitTest(s.session, p));
          } on Object catch (e) {
            _failed(e);
            ids = const [];
          }
          if (_drag != drag) {
            // Released already: it was a click.
            selected = ids.firstOrNull;
            notifyListeners();
            if (doubleClick) editSelectedText();
            return;
          }
          selected = ids.firstOrNull;
          if (selected == null) {
            _drag = null;
          } else {
            _beginEdit(_DragKind.move, p);
            final last = drag.points.lastOrNull;
            if (last != null) pointerMove(view.toView(last));
          }
          notifyListeners();
          if (doubleClick) editSelectedText();
        }
      case EditorTool.crop:
        final c = cropDraft ?? area;
        final handle = _cropHandleAt(viewPoint);
        if (handle != null) {
          _drag = _Drag(
            kind: _DragKind.cropResize,
            start: p,
            bounds0: c,
            handle: handle,
          );
        } else if (c.contains(p) && c != document!.base.rect) {
          _drag = _Drag(kind: _DragKind.cropMove, start: p, bounds0: c);
        } else {
          _drag = _Drag(kind: _DragKind.crop, start: p, bounds0: c);
        }
      case EditorTool.text:
        _drag = _Drag(kind: _DragKind.pending, start: p);
      case _:
        selected = null;
        _drag = _Drag(kind: _DragKind.draw, start: p);
        notifyListeners();
    }
  }

  void _beginEdit(_DragKind kind, PixelPoint p, {Handle? handle}) {
    final id = selected;
    final shape = selectedShape;
    final bounds = selectedBounds;
    if (id == null || shape == null || bounds == null) return;
    _drag = _Drag(
      kind: kind,
      start: p,
      id: id,
      shape0: shape,
      bounds0: bounds,
      handle: handle,
    );
  }

  /// The pointer moved to [viewPoint]. [constrain] is Shift.
  void pointerMove(Offset viewPoint, {bool constrain = false}) {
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
      case _DragKind.move:
        final dx = p.x - d.start.x, dy = p.y - d.start.y;
        d.shape = d.shape0!.translate(dx, dy);
        d.bounds = d.bounds0!.translate(dx, dy);
        _queueUpdate(d);
      case _DragKind.resize:
        _resize(d, p);
        _queueUpdate(d);
      case _DragKind.crop:
        cropDraft = PixelRect.fromPoints(
          d.start,
          p,
        ).intersect(document!.base.rect);
        notifyListeners();
      case _DragKind.cropMove:
        final b = d.bounds0!, base = document!.base.rect;
        final dx = (p.x - d.start.x).clamp(-b.x, base.right - b.right);
        final dy = (p.y - d.start.y).clamp(-b.y, base.bottom - b.bottom);
        cropDraft = b.translate(dx.toDouble(), dy.toDouble());
        notifyListeners();
      case _DragKind.cropResize:
        final b = d.bounds0!, h = d.handle!;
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
    d.shape = shape;
    d.bounds = shape.estimatedBounds();
    _queue(
      (id) =>
          id == null ? EditCommand.add(shape!) : EditCommand.update(id, shape!),
    );
    notifyListeners();
  }

  void _resize(_Drag d, PixelPoint p) {
    final shape0 = d.shape0!, b0 = d.bounds0!, h = d.handle!;
    final dx = p.x - d.start.x, dy = p.y - d.start.y;
    switch (shape0) {
      case ArrowShape():
        d.shape = h == Handle.from
            ? shape0.copyWith(from: p)
            : shape0.copyWith(to: p);
        d.bounds = d.shape!.estimatedBounds();
        return;
      case LineShape():
        d.shape = h == Handle.from
            ? shape0.copyWith(from: p)
            : shape0.copyWith(to: p);
        d.bounds = d.shape!.estimatedBounds();
        return;
      case CalloutShape() when h == Handle.tip:
        d.shape = shape0.copyWith(tip: p);
        d.bounds = d.shape!.estimatedBounds();
        return;
      case TextShape():
        final pad = shape0.background == null
            ? 0.0
            : shape0.fontSize * textPlatePadding;
        final left = b0.x + (h.dx < 0 ? dx : 0);
        final right = b0.right + (h.dx > 0 ? dx : 0);
        final width = math.max(shape0.fontSize, right - left - 2 * pad);
        d.shape = shape0.copyWith(
          origin: PixelPoint(
            h.dx < 0 ? right - width - pad : shape0.origin.x,
            shape0.origin.y,
          ),
          width: width,
        );
        d.bounds = PixelRect(
          h.dx < 0 ? right - width - 2 * pad : b0.x,
          b0.y,
          width + 2 * pad,
          b0.h,
        );
        return;
      default:
        final box = shape0.box;
        if (box == null) return;
        final dl = h.dx < 0 ? dx : 0.0, dr = h.dx > 0 ? dx : 0.0;
        final dt = h.dy < 0 ? dy : 0.0, db = h.dy > 0 ? dy : 0.0;
        final n = box.normalized();
        d.shape = shape0.withBox(
          PixelRect.fromEdges(n.x + dl, n.y + dt, n.right + dr, n.bottom + db),
        );
        d.bounds = shape0 is CalloutShape
            ? d.shape!.estimatedBounds()
            : PixelRect.fromEdges(
                b0.x + dl,
                b0.y + dt,
                b0.right + dr,
                b0.bottom + db,
              );
    }
  }

  void _queueUpdate(_Drag d) {
    final shape = d.shape!;
    final id = d.id!;
    _queue((_) => EditCommand.update(id, shape));
    notifyListeners();
  }

  void _queue(EditCommand Function(int? id) make) {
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

  /// Sends the newest pending command of the drag. Calls are not held back
  /// for replies (the core draws the latest state once and answers every
  /// call it covered), except that nothing follows an `add` until its
  /// reply has named the new object.
  void _sendPending() {
    final make = _pending;
    final s = state;
    final d = _drag;
    if (make == null || s == null || _closed || _addInFlight) return;
    _pending = null;
    final command = make(d?.id);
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
              if (identical(_drag, d)) selected = d.id;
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
      case _DragKind.crop || _DragKind.cropMove || _DragKind.cropResize:
        _drag = null;
        await _commitCrop();
        return;
      case _DragKind.draw when !d.moved:
        _drag = null;
        await _click(p);
        return;
      case _DragKind.move || _DragKind.resize when !d.moved:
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
      selected = d.id;
      if (tool == EditorTool.callout) {
        final shape = document?.object(d.id!)?.shape;
        if (shape is CalloutShape) textEdit = TextEdit(id: d.id, shape: shape);
      }
    }
    notifyListeners();
  }

  Future<void> _click(PixelPoint p) async {
    final style = styles(tool);
    switch (tool) {
      case EditorTool.step:
        final shape = shapeFor(EditorTool.step, p, p, style)!;
        final reply = await send(EditCommand.add(shape));
        if (reply?.touched != null) select(reply!.touched);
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
          selected = id;
          textEdit = TextEdit(id: id, shape: shape);
          notifyListeners();
        }
      default:
        notifyListeners();
    }
  }

  Future<void> _textClick(PixelPoint p) async {
    final s = state;
    if (s == null) return;
    try {
      final ids = await _serial(() => core.editHitTest(s.session, p));
      final top = ids.isEmpty ? null : document?.object(ids.first);
      if (top != null &&
          (top.shape is TextShape || top.shape is CalloutShape)) {
        selected = top.id;
        editSelectedText();
        return;
      }
    } on Object catch (e) {
      _failed(e);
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
