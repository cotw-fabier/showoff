import 'package:flutter/widgets.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../editor/editor_controller.dart';
import '../editor/editor_tools.dart';

/// The still editor's drawing, selecting, moving, resizing and text entry
/// (`EditorController`), reused on video: its edit ops are carried as
/// `video.apply {annot}` by [AnnotCoreBridge], and its view maps source
/// pixels through the camera at the playhead.
///
/// The video window owns the session; this controller only talks to it
/// through the bridge, and the window pushes every new state in with
/// [sync].
class VideoAnnotController extends EditorController {
  /// Creates the controller over [bridge].
  VideoAnnotController({
    required AnnotCoreBridge bridge,
    required super.id,
    required super.styles,
    required super.onStyleDefault,
    super.devicePixelRatio,
  }) : super(core: bridge);

  /// Where the picture is placed and which source area it shows. Set by the
  /// window on every layout and playhead change.
  EditorView placement = const EditorView(
    1,
    Offset.zero,
    PixelRect(0, 0, 1, 1),
  );

  /// Whether the selection's frame and handles are shown (not while
  /// playing, and not for an object hidden at the playhead).
  bool chromeVisible = true;

  @override
  EditorView get view => placement;

  @override
  PixelRect get area => placement.area;

  @override
  void setViewport(Size size) {}

  @override
  PixelRect? get selectedBounds => chromeVisible ? super.selectedBounds : null;

  @override
  Map<Handle, PixelPoint> get handles =>
      chromeVisible ? super.handles : const {};

  /// Takes a state the window received (a full one replaces the document
  /// and bounds).
  void sync(EditState s) {
    if (!s.isFull) return;
    state = s;
    final sel = selected;
    if (sel != null && s.document!.object(sel) == null) selected = null;
    notifyListeners();
  }

  /// Tells listeners the placement or visibility changed.
  void placementChanged() => notifyListeners();
}

/// Where a newly drawn annotation sits: its media (null for the primary)
/// and its in and out points in that media's source time.
typedef NewAnnotTiming = ({String? media, int? inUs, int? outUs});

/// A `CoreApi` for [VideoAnnotController]: the still editor's ops, carried
/// over the video session. Everything else is the window's business and
/// refused.
class AnnotCoreBridge implements CoreApi {
  /// Creates the bridge.
  AnnotCoreBridge({
    required this.core,
    required this.session,
    required this.item,
    required this.current,
    required this.received,
    this.newTiming,
  });

  /// The media and in and out points a newly drawn object gets.
  final NewAnnotTiming Function()? newTiming;

  /// The real core.
  final CoreApi core;

  /// The video session.
  final int Function() session;

  /// The capture, as a still-like item for the still editor's checks.
  final CaptureItem Function() item;

  /// The window's last full state.
  final VideoState Function() current;

  /// Hands every reply to the window.
  final void Function(VideoState) received;

  /// Turns a video state into the still editor's state.
  static EditState editStateOf(VideoState s) {
    final doc = s.document?.annotations;
    Map<int, int>? steps;
    if (doc != null) {
      var n = 0;
      steps = {
        for (final o in doc.objects)
          if (o.shape is StepShape) o.id: ++n,
      };
    }
    final ids = doc == null
        ? const <int>{}
        : {for (final o in doc.objects) o.id};
    final touched = s.touched?.where((t) => doc == null || ids.contains(t));
    return EditState(
      session: s.session,
      id: s.id,
      revision: s.revision,
      document: doc,
      bounds: doc == null ? null : (s.bounds ?? const {}),
      stepNumbers: steps,
      outputWidthPx: s.outputWidthPx,
      outputHeightPx: s.outputHeightPx,
      canUndo: s.canUndo,
      canRedo: s.canRedo,
      touched: touched == null || touched.isEmpty ? null : touched.first,
    );
  }

  Future<EditState> _video(Future<VideoState> call) async {
    final s = await call;
    received(s);
    return editStateOf(s);
  }

  @override
  Future<CaptureItem> libraryGet(String id) async {
    final i = item();
    return CaptureItem(
      id: i.id,
      kind: CaptureKind.still,
      created: i.created,
      widthPx: i.widthPx,
      heightPx: i.heightPx,
      scale: i.scale,
      title: i.title,
      source: i.source,
      bundlePath: i.bundlePath,
      mediaPath: i.mediaPath,
      sourcePath: i.sourcePath,
      thumbPath: i.thumbPath,
      edited: i.edited,
      bytes: i.bytes,
    );
  }

  @override
  Future<EditState> editOpen(String id) async => editStateOf(current());

  @override
  Future<EditState> editApply(int _, EditCommand command, {int? gesture}) {
    final t = command is AddCommand && newTiming != null
        ? newTiming!()
        : (media: null, inUs: null, outUs: null);
    return _video(
      core.videoApply(
        session(),
        AnnotCommand(command, media: t.media, inUs: t.inUs, outUs: t.outUs),
        gesture: gesture,
      ),
    );
  }

  @override
  Future<EditState> editEndGesture(int _) =>
      _video(core.videoEndGesture(session()));

  @override
  Future<EditState> editUndo(int _) => _video(core.videoUndo(session()));

  @override
  Future<EditState> editRedo(int _) => _video(core.videoRedo(session()));

  @override
  Future<EditState> editRevert(int _) => _video(core.videoRevert(session()));

  @override
  Future<List<int>> editHitTest(
    int _,
    PixelPoint point, {
    double tolerance = 4,
  }) => core.videoHitTest(session(), point, tolerance: tolerance);

  /// The window closes the session; the still editor's close is a no-op.
  @override
  Future<CaptureItem> editClose(int _) async => item();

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
      'not available in the video editor',
    ),
  );
}

/// The annotation tools of the video editor and their keys. The still
/// editor's tools, without its crop (the camera tool replaces it). Line and
/// Ellipse move to ⇧L and ⇧O: L is play forward and O the out point.
const videoAnnotTools = [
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

/// [tool]'s key in the video editor, as shown.
String videoToolKey(EditorTool tool) =>
    videoToolShift(tool) ? '⇧${tool.keyLabel}' : tool.keyLabel;

/// Whether [tool]'s key needs Shift in the video editor.
bool videoToolShift(EditorTool tool) =>
    tool == EditorTool.line || tool == EditorTool.ellipse;
