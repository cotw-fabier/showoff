import 'package:flutter/widgets.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../editor/editor_controller.dart';
import '../editor/editor_tools.dart';

/// The still editor's drawing, selecting, moving, resizing and text entry
/// (`EditorController`), over a narration pass: its edit ops go out as
/// `narrate.annot` and `narrate.hit_test` through [NarrateCoreBridge], and
/// its view maps the current slide's pixels onto the presenter's screen.
class PresenterAnnotController extends EditorController {
  /// Creates the controller over [bridge].
  PresenterAnnotController({
    required NarrateCoreBridge bridge,
    required super.id,
    required super.styles,
    required super.onStyleDefault,
    super.devicePixelRatio,
  }) : super(core: bridge);

  /// Where the slide is placed on screen. Set by the presenter on every
  /// layout and slide change.
  EditorView placement = const EditorView(
    1,
    Offset.zero,
    PixelRect(0, 0, 1, 1),
  );

  @override
  EditorView get view => placement;

  @override
  PixelRect get area => placement.area;

  @override
  void setViewport(Size size) {}

  /// Takes the bridge's state of the live annotations.
  void sync(EditState s) {
    state = s;
    final sel = selected;
    if (sel != null && s.document!.object(sel) == null) selected = null;
    notifyListeners();
  }
}

/// A `CoreApi` for [PresenterAnnotController]: the still editor's ops on the
/// live annotations of a narration pass. The pass keeps no document the
/// presenter can read, so the bridge mirrors it: every command the core
/// accepts is applied here too (adds take the id the core gave). Undo is
/// not offered during a pass; everything else is refused.
///
/// A show's stage uses it too, with [annot] and [hitTest] sending
/// `show.annot` and `show.hit_test` instead.
class NarrateCoreBridge implements CoreApi {
  /// Creates the bridge.
  NarrateCoreBridge({
    required this.core,
    required this.session,
    required this.received,
    this.annot,
    this.hitTest,
  });

  /// Sends a drawing command elsewhere (a show); replies the ids touched.
  final Future<List<int>> Function(EditCommand command, int? gesture)? annot;

  /// Hit tests elsewhere (a show).
  final Future<List<int>> Function(PixelPoint point, double tolerance)? hitTest;

  /// The real core.
  final CoreApi core;

  /// The video session the pass runs on.
  final int Function() session;

  /// Hands every pass state the core replies to the presenter.
  final void Function(NarrateState) received;

  /// The live annotations on the current slide, as the core has them.
  AnnotDocument live = AnnotDocument.empty(1, 1, 1);

  /// Starts again with no live annotations over a slide of [width] x
  /// [height] pixels (a slide change, or `C`).
  void reset(int width, int height) {
    live = AnnotDocument(
      base: BaseImage(widthPx: width, heightPx: height, scale: 1),
      nextId: live.nextId,
    );
  }

  /// The still editor's state for the mirror.
  EditState stateNow({int? touched}) {
    var n = 0;
    return EditState(
      session: session(),
      id: 'narration',
      revision: 0,
      document: live,
      bounds: {for (final o in live.objects) o.id: o.shape.estimatedBounds()},
      stepNumbers: {
        for (final o in live.objects)
          if (o.shape is StepShape) o.id: ++n,
      },
      outputWidthPx: live.base.widthPx,
      outputHeightPx: live.base.heightPx,
      canUndo: false,
      canRedo: false,
      touched: touched,
    );
  }

  void _mirror(EditCommand command, int? touched) {
    final objects = [...live.objects];
    int at(int id) => objects.indexWhere((o) => o.id == id);
    switch (command) {
      case AddCommand(:final shape, :final index) when touched != null:
        final i = (index ?? objects.length).clamp(0, objects.length);
        objects.insert(i, AnnotObject(touched, shape));
      case UpdateCommand(:final id, :final shape) when at(id) >= 0:
        objects[at(id)] = AnnotObject(id, shape);
      case MoveCommand(:final id, :final dx, :final dy) when at(id) >= 0:
        objects[at(id)] = AnnotObject(
          id,
          objects[at(id)].shape.translate(dx, dy),
        );
      case RemoveCommand(:final id):
        objects.removeWhere((o) => o.id == id);
      case ReorderCommand(:final id, :final index) when at(id) >= 0:
        final o = objects.removeAt(at(id));
        objects.insert(index.clamp(0, objects.length), o);
      case ClearCommand():
        objects.clear();
      default:
        break;
    }
    live = live.copyWith(
      objects: objects,
      nextId: touched != null && touched >= live.nextId
          ? touched + 1
          : live.nextId,
    );
  }

  @override
  Future<CaptureItem> libraryGet(String id) async => CaptureItem(
    id: id,
    kind: CaptureKind.still,
    created: DateTime.fromMillisecondsSinceEpoch(0),
    widthPx: live.base.widthPx,
    heightPx: live.base.heightPx,
    scale: 1,
    title: 'Narration',
    source: const CaptureSource(kind: 'storyboard'),
    bundlePath: '',
    mediaPath: '',
    thumbPath: '',
    edited: false,
    bytes: 0,
  );

  @override
  Future<EditState> editOpen(String id) async => stateNow();

  @override
  Future<EditState> editApply(
    int _,
    EditCommand command, {
    int? gesture,
  }) async {
    final send = annot;
    if (send != null) {
      final touched = (await send(command, gesture)).firstOrNull;
      _mirror(command, touched);
      return stateNow(touched: touched);
    }
    final reply = await core.narrateAnnot(session(), command, gesture: gesture);
    final touched = reply.touched.firstOrNull;
    _mirror(command, touched);
    received(reply.state);
    return stateNow(touched: touched);
  }

  @override
  Future<EditState> editEndGesture(int _) async => stateNow();

  @override
  Future<EditState> editUndo(int _) async => stateNow();

  @override
  Future<EditState> editRedo(int _) async => stateNow();

  @override
  Future<EditState> editRevert(int _) async => stateNow();

  @override
  Future<List<int>> editHitTest(
    int _,
    PixelPoint point, {
    double tolerance = 4,
  }) =>
      hitTest?.call(point, tolerance) ??
      core.narrateHitTest(session(), point, tolerance: tolerance);

  @override
  Future<CaptureItem> editClose(int _) => libraryGet('narration');

  @override
  Future<void> editAttachTexture(int _, int _) async {}

  @override
  Stream<CoreEvent> get events => core.events;

  @override
  Future<Settings> getSettings() => core.getSettings();

  @override
  dynamic noSuchMethod(Invocation invocation) => Future<Never>.error(
    const CoreException(
      CoreErrorCode.unsupported,
      'not available during a narration pass',
    ),
  );
}

/// The presenter's annotation tools: the still editor's, without its crop.
/// Pen and Callout move to ⇧P and ⇧C: P pauses and C clears the screen.
const presenterTools = [
  EditorTool.select,
  EditorTool.arrow,
  EditorTool.line,
  EditorTool.rectangle,
  EditorTool.ellipse,
  EditorTool.pen,
  EditorTool.text,
  EditorTool.callout,
  EditorTool.step,
  EditorTool.highlight,
  EditorTool.spotlight,
  EditorTool.blur,
  EditorTool.pixelate,
];

/// Whether [tool]'s key needs Shift in the presenter.
bool presenterToolShift(EditorTool tool) =>
    tool == EditorTool.pen || tool == EditorTool.callout;

/// [tool]'s key in the presenter, as shown.
String presenterToolKey(EditorTool tool) =>
    presenterToolShift(tool) ? '⇧${tool.keyLabel}' : tool.keyLabel;

/// Where a slide of [media] lands in an output of [outW] x [outH]: fitted
/// inside, centred, or with [fill] cropped to fill (decision 4). In output
/// pixels.
Rect slideRect(
  int outW,
  int outH,
  int mediaW,
  int mediaH, {
  bool fill = false,
}) {
  if (mediaW <= 0 || mediaH <= 0) {
    return Rect.fromLTWH(0, 0, outW.toDouble(), outH.toDouble());
  }
  final sx = outW / mediaW, sy = outH / mediaH;
  final s = fill ? (sx > sy ? sx : sy) : (sx < sy ? sx : sy);
  final w = mediaW * s, h = mediaH * s;
  return Rect.fromLTWH((outW - w) / 2, (outH - h) / 2, w, h);
}

/// `mm:ss` (or `h:mm:ss`) for [ms].
String formatElapsed(int ms) {
  final total = ms ~/ 1000;
  final h = total ~/ 3600, m = total ~/ 60 % 60, s = total % 60;
  final mm = m.toString().padLeft(2, '0'), ss = s.toString().padLeft(2, '0');
  return h > 0 ? '$h:$mm:$ss' : '$mm:$ss';
}
