import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/widgets.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../editor/editor_controller.dart';
import '../editor/editor_tools.dart';
import 'angle_viewer.dart';
import 'annot_bridge.dart';
import 'timeline_layout.dart';
import 'timeline_model.dart';

/// The inspector's pages.
enum InspectorPage {
  /// The selected clip: speed, gain, track.
  clip('Clip', '⌥1'),

  /// The selected annotation: timing and keyframes.
  annotation('Annotation', '⌥2'),

  /// Crop and zoom.
  camera('Camera', '⌥3'),

  /// Cursor effects.
  cursor('Cursor', '⌥4'),

  /// A storyboard's selected slide and the background.
  slide('Slide', '⌥5');

  const InspectorPage(this.label, this.keys);

  /// Its tab's name.
  final String label;

  /// Its key.
  final String keys;
}

/// The speeds offered by ⌘R, each with its digit key.
const speedChoices = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 4.0];

/// Sends the commands of one pointer drag: the newest goes out when the
/// previous call has been answered, all under one gesture number; [finish]
/// waits for everything and ends the gesture.
class _GestureSender {
  _GestureSender(this.c, this.gesture);

  final VideoEditorController c;
  final int gesture;
  VideoCommand? _pending;
  Future<void>? _inFlight;
  bool sent = false;
  Object? lastError;

  void send(VideoCommand command) {
    _pending = command;
    _pump();
  }

  void _pump() {
    if (_inFlight != null || _pending == null) return;
    final s = c.state;
    if (s == null || c.closed) return;
    final command = _pending!;
    _pending = null;
    sent = true;
    _inFlight = c
        ._serial(() => c.core.videoApply(s.session, command, gesture: gesture))
        .then<void>(
          (reply) {
            lastError = null;
            c._absorb(reply);
          },
          onError: (Object e) {
            // A refused step (an overlap) keeps the last good one.
            lastError = e;
          },
        )
        .whenComplete(() {
          _inFlight = null;
          c._changed();
          _pump();
        });
  }

  Future<void> finish() async {
    while (_inFlight != null || _pending != null) {
      _pump();
      final f = _inFlight;
      if (f == null) break;
      await f;
    }
    if (!sent || c.closed) return;
    final s = c.state;
    if (s == null) return;
    try {
      c._absorb(await c._serial(() => c.core.videoEndGesture(s.session)));
    } on Object catch (e) {
      c._failed(e);
    }
  }
}

/// What a timeline drag is doing.
sealed class _TimelineDrag {
  _TimelineDrag(this.startX);
  final double startX;
  bool moved = false;
  _GestureSender? sender;
}

class _ScrubDrag extends _TimelineDrag {
  _ScrubDrag(super.startX);
}

class _ClipMoveDrag extends _TimelineDrag {
  _ClipMoveDrag(super.startX, this.clip, this.linked);
  final VideoClip clip;
  final bool linked;
  int startUs = 0;
}

class _ClipTrimDrag extends _TimelineDrag {
  _ClipTrimDrag(super.startX, this.clip, this.edge, this.linked, this.ripple);
  final VideoClip clip;
  final ClipEdge edge;
  final bool linked;
  final bool ripple;
}

class _AnnotTimeDrag extends _TimelineDrag {
  _AnnotTimeDrag(super.startX, this.annot, this.part, this.inUs, this.outUs);
  final AnnotObject annot;
  final SpanPart part;
  final int? inUs;
  final int? outUs;
}

class _AnnotKeyDrag extends _TimelineDrag {
  _AnnotKeyDrag(super.startX, this.annot, this.keyUs);
  final AnnotObject annot;
  int keyUs;
  final Map<String, List<VideoKey>> keys0 = {};
}

class _CutDrag extends _TimelineDrag {
  _CutDrag(super.startX, this.cut);
  final ProgramCut cut;
}

class _CameraKeyDrag extends _TimelineDrag {
  _CameraKeyDrag(super.startX, this.key, this.keys0);
  final CameraKey key;
  final List<CameraKey> keys0;
  late int currentUs = key.tUs;
}

/// What the camera tool's drag does.
enum _CamDragKind { draw, move, resize }

class _CameraDrag {
  _CameraDrag(this.kind, this.start, this.rect0, [this.handle]);
  final _CamDragKind kind;
  final PixelPoint start;
  final PixelRect rect0;
  final Handle? handle;
  bool moved = false;
}

/// The video editor's state and everything it does with the core. One per
/// window. Widgets read it and call it; it sends the `video.*` ops.
class VideoEditorController extends ChangeNotifier {
  /// Creates the controller for the recording [id].
  VideoEditorController({
    required this.core,
    required this.id,
    required this.styles,
    required this.onStyleDefault,
  });

  /// The core.
  final CoreApi core;

  /// The recording.
  final String id;

  /// The style each annotation tool draws with now.
  final ToolStyle Function(EditorTool tool) styles;

  /// Records a style as its tool's default.
  final void Function(EditorTool tool, StyleChange change) onStyleDefault;

  /// The recording as the library has it.
  CaptureItem? item;

  /// The last full state.
  VideoState? state;

  /// The annotation drawing and selection, from the still editor.
  VideoAnnotController? annot;

  /// Why the editor cannot work, if it cannot.
  String? failure;

  /// A short message for the status line, or an error.
  String? notice;

  /// Whether [notice] is an error.
  bool noticeIsError = false;

  /// Whether the session has been closed.
  bool closed = false;

  // Playback.
  int _playheadUs = 0;
  bool _playing = false;
  double _rate = 1;
  int _revision = 0;
  bool _canUndo = false;
  bool _canRedo = false;

  // Selection on the timeline.
  /// Selected clips (the clicked one and, while linked, its partners).
  Set<int> selectedClips = {};

  /// The clip that was clicked.
  int? focusClip;

  /// The selected camera key (source time).
  int? selectedCameraKey;

  /// The selected annotation key (source time).
  int? selectedAnnotKey;

  /// Every track (and unlinked edits), or the simple view.
  bool advanced = false;

  /// The inspector page on show.
  InspectorPage page = InspectorPage.clip;

  /// Whether the camera tool is armed (it replaces the still editor's crop).
  bool cameraTool = false;

  /// The camera frame being dragged.
  PixelRect? cameraDraft;

  // The timeline view.
  double _pxPerSecond = 80;
  int _scrollUs = 0;
  double _timelineWidth = 0;
  bool _timelineFit = true;

  // The preview.
  Rect _display = Rect.zero;
  Size _previewSize = Size.zero;

  Future<void> _tail = Future.value();
  int _gesture = 1 << 20; // Above the annotation controller's numbers.
  _TimelineDrag? _drag;
  _CameraDrag? _camDrag;

  // Scrubbing: one seek in flight, the newest waiting.
  int? _seekPending;
  bool _seekInFlight = false;

  /// Waveform peaks by audio track.
  Map<int, List<double>> peaks = {};

  /// Filmstrip frames over the timeline.
  List<FilmstripFrame> filmstrip = const [];
  Timer? _mediaTimer;
  int _mediaRevision = -1;

  /// A ghost rectangle while dragging on the timeline.
  Rect? ghost;

  /// The document as of the last full reply.
  VideoDocument? get document => state?.document;

  /// Whether the session is open.
  bool get ready => state != null && !closed && failure == null;

  /// The playhead, timeline time.
  int get playheadUs => _playheadUs;

  /// Whether it is playing.
  bool get playing => _playing;

  /// The playback rate.
  double get rate => _rate;

  /// The timeline's length.
  int get durationUs => document?.durationUs ?? state?.durationUs ?? 0;

  /// Whether there is a step to undo.
  bool get canUndo => _canUndo;

  /// Whether there is a step to redo.
  bool get canRedo => _canRedo;

  /// The session's revision.
  int get revision => _revision;

  /// Whether the document is a storyboard.
  bool get isStoryboard => document?.isStoryboard ?? false;

  /// The clip of the main video track under the playhead (a slide).
  VideoClip? get mainClip => document?.mainClipAt(_playheadUs);

  /// The media on show at the playhead: the clip's under it, else the
  /// primary (else the last slide).
  String? get currentMedia {
    final d = document;
    if (d == null) return null;
    return mainClip?.media ??
        d.primary ??
        (d.slides.isEmpty ? null : d.slides.last.media);
  }

  /// The playhead in the source time of the media on show.
  int get playheadSourceUs {
    final d = document;
    if (d == null) return _playheadUs;
    final c = mainClip;
    if (c != null) return clipSourceAt(c, math.min(_playheadUs, c.endUs));
    return d.timeMapOf(currentMedia).toSource(_playheadUs);
  }

  /// The playhead in camera time (the primary's source time, or timeline
  /// time in a storyboard).
  int get cameraTimeUs =>
      document?.cameraMap.toSource(_playheadUs) ?? _playheadUs;

  /// The timeline zoom.
  double get pxPerSecond => _pxPerSecond;

  /// The timeline time at the left edge of the lanes.
  int get scrollUs => _scrollUs;

  /// Where the picture is, in the preview's coordinates.
  Rect get displayRect => _display;

  /// The selected annotation.
  int? get selectedAnnot => annot?.selected;

  void _changed() {
    if (!_disposed) notifyListeners();
  }

  bool _disposed = false;

  // Opening and closing.

  /// Opens the session. Errors land in [failure].
  Future<void> open() async {
    try {
      item = await core.libraryGet(id);
      if (!item!.kind.isTimeline) {
        failure = 'Only recordings and storyboards open in the video editor.';
        _changed();
        return;
      }
      final s = await core.videoOpen(id);
      _absorb(s);
      if (document?.isStoryboard ?? false) page = InspectorPage.slide;
      unawaited(_loadSettings());
      if (document?.isShow ?? false) await _loadShow();
      final a = annot = VideoAnnotController(
        bridge: AnnotCoreBridge(
          core: core,
          session: () => state!.session,
          item: () => item!,
          current: () => state!,
          received: _absorb,
          newTiming: _newAnnotTiming,
        ),
        id: id,
        styles: styles,
        onStyleDefault: onStyleDefault,
      )..addListener(_annotChanged);
      await a.open();
      _place();
      _scheduleMedia(immediately: true);
    } on CoreException catch (e) {
      failure = switch (e.code) {
        CoreErrorCode.notFound => 'This recording is no longer in the library.',
        CoreErrorCode.engine =>
          'The editing engine could not start. ${e.message}',
        _ => 'The recording could not be opened for editing. ${e.message}',
      };
    }
    _changed();
  }

  int? _lastAnnotSelected;

  /// How long a newly drawn annotation shows.
  static const newAnnotUs = 4000000;

  /// A new annotation sits on the media on show and shows from the
  /// playhead for [newAnnotUs] (to the end of the media, or of its clip for
  /// a picture, if that is sooner).
  NewAnnotTiming _newAnnotTiming() {
    final d = document;
    if (d == null) return (media: null, inUs: null, outUs: null);
    final media = currentMedia;
    final s = playheadSourceUs;
    final m = media == null ? null : d.mediaOf(media);
    final clip = mainClip;
    final end = media == d.primary && d.primaryMedia != null
        ? d.primaryMedia!.durationUs
        : (m == null || m.isImage || m.durationUs <= 0
              ? (clip?.sourceOutUs ?? s + newAnnotUs)
              : m.durationUs);
    final out = math.min(s + newAnnotUs, end);
    return (
      media: d.isStoryboard || media != d.primary ? media : null,
      inUs: s <= 0 ? null : s,
      outUs: out >= end ? null : out,
    );
  }

  String? _lastAnnotNotice;

  void _annotChanged() {
    // The still editor's messages (a refused edit) show in this window's
    // status line.
    final n = annot?.notice;
    if (n != null && n != _lastAnnotNotice) {
      notice = n;
      noticeIsError = annot!.noticeIsError;
    }
    _lastAnnotNotice = n;
    final sel = annot?.selected;
    if (sel != _lastAnnotSelected) {
      _lastAnnotSelected = sel;
      selectedAnnotKey = null;
      if (sel != null) {
        selectedClips = {};
        focusClip = null;
        selectedCameraKey = null;
        page = InspectorPage.annotation;
      }
    }
    _changed();
  }

  /// Closes the session after anything still on its way to the core.
  Future<CaptureItem?> close() async {
    if (closed) return null;
    closed = true;
    _mediaTimer?.cancel();
    final s = state;
    if (s == null) return null;
    if (anglesAttached) {
      anglesAttached = false;
      unawaited(
        _serial(() => core.videoAnglesDetach(s.session))
            .then<void>((_) {}, onError: (_) {}),
      );
    }
    if (voice != null) {
      voice = null;
      unawaited(
        _serial(() => core.voiceCancel(s.session))
            .then<void>((_) {}, onError: (_) {}),
      );
    }
    return _serial(() => core.videoClose(s.session))
        .then<CaptureItem?>((item) => item, onError: (_) => null);
  }

  /// The core ended the session (its recording was deleted).
  void endedElsewhere() {
    closed = true;
    failure = 'This recording was deleted.';
    _changed();
  }

  /// Gives the keys back to the editor (after a field is done).
  VoidCallback? refocusEditor;

  /// The slide length field (D).
  final durationFocus = FocusNode(debugLabel: 'slide length');

  /// The speaker notes field (⌥N).
  final notesFocus = FocusNode(debugLabel: 'slide notes');

  /// The background colour field (⌥B).
  final backgroundFocus = FocusNode(debugLabel: 'background colour');

  @override
  void dispose() {
    _disposed = true;
    durationFocus.dispose();
    notesFocus.dispose();
    backgroundFocus.dispose();
    unawaited(close());
    annot
      ?..removeListener(_annotChanged)
      ..dispose();
    super.dispose();
  }

  // Calls to the core, one after another.

  Future<T> _serial<T>(Future<T> Function() call) {
    final result = _tail.then((_) => call());
    _tail = result.then<void>((_) {}, onError: (_) {});
    return result;
  }

  void _absorb(VideoState s) {
    _revision = s.revision;
    _canUndo = s.canUndo;
    _canRedo = s.canRedo;
    _playheadUs = s.playheadUs;
    _playing = s.playing;
    _rate = s.rate;
    if (s.isFull) {
      state = s;
      final d = s.document!;
      selectedClips = {
        for (final id in selectedClips)
          if (d.clip(id) != null) id,
      };
      if (focusClip != null && d.clip(focusClip!) == null) focusClip = null;
      if (selectedCameraKey != null &&
          !d.camera.keys.any((k) => k.tUs == selectedCameraKey)) {
        selectedCameraKey = null;
      }
      annot?.sync(AnnotCoreBridge.editStateOf(s));
      if (anglesAttached &&
          angles != null &&
          _anglesCheckedAt != s.revision &&
          !_sameAngles(d.angles, angles!.angles)) {
        _anglesCheckedAt = s.revision;
        unawaited(_anglesChanged());
      }
      if (_timelineFit) _fitTimeline();
      _scheduleMedia();
    } else if (state != null) {
      state = VideoState(
        session: state!.session,
        id: state!.id,
        revision: s.revision,
        document: state!.document,
        durationUs: s.durationUs,
        playheadUs: s.playheadUs,
        playing: s.playing,
        rate: s.rate,
        outputWidthPx: s.outputWidthPx,
        outputHeightPx: s.outputHeightPx,
        bounds: state!.bounds,
        cursorAvailable: state!.cursorAvailable,
        cursorNote: state!.cursorNote,
        canUndo: s.canUndo,
        canRedo: s.canRedo,
      );
    }
    _place();
  }

  /// A playhead event from the core.
  void playheadEvent(VideoPlayhead e) {
    if (state == null || e.session != state!.session) return;
    final stopped = _playing && !e.playing;
    _playheadUs = e.atUs;
    _playing = e.playing;
    _followPlayhead();
    _place();
    _changed();
    // The bounds are of the old playhead; a paused state carries them.
    if (stopped) unawaited(_refresh());
  }

  /// A `video.changed` from the core: another window changed the session.
  void changedEvent(VideoChanged e) {
    if (state == null || e.session != state!.session) return;
    if (e.revision == _revision) return;
    unawaited(_refresh());
  }

  Future<void> _refresh() async {
    if (closed) return;
    try {
      _absorb(await _serial(() => core.videoOpen(id)));
      _changed();
    } on Object {
      // The next change brings it.
    }
  }

  void _say(String text, {bool error = false}) {
    notice = text;
    noticeIsError = error;
    _changed();
  }

  void _failed(Object e) {
    if (e is CoreException) {
      _say(switch (e.code) {
        CoreErrorCode.engine => 'The editing engine failed: ${e.message}',
        CoreErrorCode.notFound => 'This recording is no longer being edited.',
        CoreErrorCode.invalidArgument =>
          'That edit is not possible: ${e.message}',
        _ => 'That did not work: ${e.message}',
      }, error: true);
    } else {
      _say('That did not work: $e', error: true);
    }
  }

  /// Sends [command] as its own undo step.
  Future<VideoState?> send(VideoCommand command) async {
    final s = state;
    if (s == null || closed) return null;
    try {
      final reply = await _serial(() => core.videoApply(s.session, command));
      _absorb(reply);
      _changed();
      return reply;
    } on Object catch (e) {
      _failed(e);
      return null;
    }
  }

  Future<void> _op(Future<VideoState> Function(int session) op) async {
    final s = state;
    if (s == null || closed) return;
    try {
      _absorb(await _serial(() => op(s.session)));
    } on Object catch (e) {
      _failed(e);
    }
    _changed();
  }

  // Undo.

  /// ⌘Z.
  Future<void> undo() => _op(core.videoUndo);

  /// ⇧⌘Z.
  Future<void> redo() => _op(core.videoRedo);

  /// Back to the recording as made; one undoable step.
  Future<void> revert() async {
    annot?.select(null);
    selectedClips = {};
    await _op(core.videoRevert);
    _say('Reverted to the original. ⌘Z brings the edits back.');
  }

  // Transport.

  /// Space.
  Future<void> togglePlay() => _playing ? pause() : play();

  /// Plays at [rate].
  Future<void> play([double rate = 1]) async {
    final s = state;
    if (s == null || closed) return;
    if (rate > 0 && _playheadUs >= durationUs - 1000) {
      await seek(0);
    }
    _rate = rate;
    await _op((session) => core.videoPlay(session, rate: rate));
  }

  /// K.
  Future<void> pause() => _op(core.videoPause);

  /// J (-1) or L (1): shuttle, faster on every press.
  Future<void> shuttle(int direction) {
    var next = direction.toDouble();
    if (_playing && _rate.sign == direction.sign) {
      next = (_rate * 2).clamp(-8, 8).toDouble();
    }
    return play(next);
  }

  /// Seeks to [atUs] (timeline time). With [scrub], one seek is in flight at
  /// a time and the newest waits.
  Future<void> seek(int atUs, {bool scrub = false}) async {
    final s = state;
    if (s == null || closed) return;
    final t = atUs.clamp(0, math.max(0, durationUs)).toInt();
    _playheadUs = t;
    _place();
    _changed();
    if (scrub) {
      _seekPending = t;
      if (_seekInFlight) return;
      _seekInFlight = true;
      while (_seekPending != null && !closed) {
        final next = _seekPending!;
        _seekPending = null;
        try {
          final reply = await core.videoSeek(s.session, next, scrub: true);
          if (_seekPending == null) _absorb(reply);
        } on Object catch (e) {
          _failed(e);
        }
      }
      _seekInFlight = false;
      _changed();
      return;
    }
    await _op((session) => core.videoSeek(session, t));
  }

  /// ← / →: [frames] frames.
  Future<void> step(int frames) => _op((s) => core.videoStep(s, frames));

  /// ⇧← / ⇧→: [seconds] seconds.
  Future<void> stepSeconds(int seconds) =>
      seek(_playheadUs + seconds * 1000000);

  /// Home.
  Future<void> toStart() => seek(0);

  /// End.
  Future<void> toEnd() => seek(math.max(0, durationUs - 1));

  /// ↑ / ↓: the previous or next edit point or marker.
  Future<void> jumpEdit(int direction) async {
    final d = document;
    if (d == null) return;
    final points = d.editPoints;
    final next = direction > 0
        ? points.where((p) => p > _playheadUs + 1000).firstOrNull
        : points.where((p) => p < _playheadUs - 1000).lastOrNull;
    if (next != null) await seek(math.min(next, math.max(0, durationUs - 1)));
  }

  // The preview's placement.

  /// The preview area is [size] view points.
  void setPreviewSize(Size size) {
    if (size == _previewSize) return;
    _previewSize = size;
    _place();
  }

  /// The source area on show: the camera's view at the playhead, or the
  /// whole frame while the camera tool is armed.
  PixelRect get previewArea {
    final d = document;
    if (d == null) return const PixelRect(0, 0, 1, 1);
    return cameraTool ? d.sourceRect : d.cameraAt(cameraTimeUs);
  }

  /// Where the frame (the primary's pixels, or a storyboard's output) is
  /// drawn in the preview. The camera tool works in it.
  EditorView framePlacement = const EditorView(
    1,
    Offset.zero,
    PixelRect(0, 0, 1, 1),
  );

  /// [frame] (the frame's placement) for the pixels of media [media]:
  /// fitted or filled inside the frame as the engine draws it.
  static EditorView mediaPlacement(
    EditorView frame,
    PixelRect mediaRect,
    PixelRect mediaPixels,
  ) {
    if (mediaPixels.w <= 0 || mediaRect.w <= 0) return frame;
    final k = mediaRect.w / mediaPixels.w;
    final cam = frame.area;
    return EditorView(
      frame.scale * k,
      frame.origin,
      PixelRect(
        (cam.x - mediaRect.x) / k,
        (cam.y - mediaRect.y) / k,
        cam.w / k,
        cam.h / k,
      ),
    );
  }

  void _place() {
    final a = annot;
    final d = document;
    if (d == null || _previewSize.isEmpty) return;
    final area = previewArea;
    if (area.isEmpty) return;
    const margin = 16.0;
    final scale = math.max(
      0.001,
      math.min(
        (_previewSize.width - 2 * margin) / area.w,
        (_previewSize.height - 2 * margin) / area.h,
      ),
    );
    final w = area.w * scale, h = area.h * scale;
    _display = Rect.fromLTWH(
      ((_previewSize.width - w) / 2).roundToDouble(),
      ((_previewSize.height - h) / 2).roundToDouble(),
      w,
      h,
    );
    framePlacement = EditorView(scale, _display.topLeft, area);
    if (a != null) {
      final media = currentMedia;
      final clip = mainClip;
      a.placement = media == null || media == d.primary
          ? framePlacement
          : mediaPlacement(
              framePlacement,
              d.mediaRect(media, fill: clip?.fill ?? false),
              d.mediaPixels(media),
            );
      final sel = a.selected;
      final o = sel == null ? null : d.annotation(sel);
      a.chromeVisible =
          !_playing && !cameraTool && (o == null || annotShowsNow(o));
    }
  }

  /// Where the rendered output sits in the preview while the camera tool
  /// shows the whole frame.
  Rect get outputRectInPreview {
    final d = document;
    if (d == null) return _display;
    return framePlacement.rectToView(d.cameraAt(cameraTimeUs));
  }

  /// Whether annotation [o] shows at the playhead: it sits on the media on
  /// show and the playhead is inside its in and out.
  bool annotShowsNow(AnnotObject o) {
    final d = document;
    final media = currentMedia;
    if (d == null || media == null) return false;
    if (!o.isOn(media, d.primary)) return false;
    if (mainClip == null) return false;
    return o.visibleAt(playheadSourceUs);
  }

  /// The annotations showing at the playhead, back to front.
  List<AnnotObject> get visibleAnnotations => [
    for (final o in document?.annotations.objects ?? const <AnnotObject>[])
      if (annotShowsNow(o)) o,
  ];

  // The timeline view.

  /// The timeline is [width] points wide.
  void setTimelineWidth(double width) {
    if (width == _timelineWidth) return;
    _timelineWidth = width;
    if (_timelineFit) _fitTimeline();
  }

  void _fitTimeline() {
    final lanes = _timelineWidth - TimelineLayout.header - 24;
    final d = durationUs;
    if (lanes <= 0 || d <= 0) return;
    _pxPerSecond = lanes / (d / 1e6);
    _scrollUs = 0;
  }

  /// ⌘0: the whole timeline.
  void fitTimeline() {
    _timelineFit = true;
    _fitTimeline();
    _changed();
  }

  /// ⌘+ / ⌘-, or a pinch: zooms around [focusX] (the playhead if null).
  void zoomTimeline(double factor, {double? focusX}) {
    final layout = timelineLayout();
    if (layout == null) return;
    final fx = focusX ?? layout.x(_playheadUs);
    final t = layout.tAt(fx);
    _timelineFit = false;
    _pxPerSecond = (_pxPerSecond * factor).clamp(2.0, 4000.0);
    _scrollUs = math.max(
      0,
      t - ((fx - TimelineLayout.header) / _pxPerSecond * 1e6).round(),
    );
    _changed();
  }

  /// Scrolls the timeline by [dx] points.
  void scrollTimeline(double dx) {
    _timelineFit = false;
    _scrollUs = math.max(0, _scrollUs + (dx / _pxPerSecond * 1e6).round());
    _changed();
  }

  void _followPlayhead() {
    if (!_playing || _timelineWidth <= 0) return;
    final lanes = _timelineWidth - TimelineLayout.header;
    final x = (_playheadUs - _scrollUs) / 1e6 * _pxPerSecond;
    if (x > lanes - 20 || x < 0) {
      _scrollUs = math.max(
        0,
        _playheadUs - (lanes * 0.1 / _pxPerSecond * 1e6).round(),
      );
    }
  }

  /// The timeline's layout now, or null before the document is in.
  TimelineLayout? timelineLayout() {
    final d = document;
    if (d == null || _timelineWidth <= 0) return null;
    return TimelineLayout(
      doc: d,
      width: _timelineWidth,
      pxPerSecond: _pxPerSecond,
      scrollUs: _scrollUs,
      advanced: advanced,
      cuts: d.isShow,
    );
  }

  /// ⇧A: every track, or the simple view.
  void toggleAdvanced() {
    advanced = !advanced;
    if (!advanced && focusClip != null) _selectClip(focusClip!, linked: true);
    _changed();
  }

  /// Shows [p] in the inspector.
  void showPage(InspectorPage p) {
    page = p;
    _changed();
  }

  // Waveforms and filmstrip.

  void _scheduleMedia({bool immediately = false}) {
    if (_mediaRevision == _revision && !immediately) return;
    _mediaTimer?.cancel();
    _mediaTimer = Timer(
      immediately ? Duration.zero : const Duration(milliseconds: 350),
      () => unawaited(_fetchMedia()),
    );
  }

  Future<void> _fetchMedia() async {
    final s = state;
    final d = document;
    if (s == null || d == null || closed) return;
    _mediaRevision = _revision;
    final next = <int, List<double>>{};
    for (final t in d.audioTracks) {
      final secs = t.endUs / 1e6;
      final buckets = (secs * 50).clamp(64, 4000).round();
      try {
        next[t.id] = await core.videoWaveform(s.session, t.id, buckets);
      } on Object {
        // No waveform; the lane stays plain.
      }
      if (closed) return;
    }
    peaks = next;
    try {
      final count = ((_timelineWidth - TimelineLayout.header) / 60)
          .clamp(8, 60)
          .round();
      filmstrip = await core.videoFilmstrip(s.session, count, 96);
    } on Object {
      filmstrip = const [];
    }
    _changed();
  }

  // Selection.

  void _selectClip(int id, {required bool linked}) {
    final d = document;
    if (d == null) return;
    focusClip = id;
    selectedClips = linked ? {for (final c in d.linkedWith(id)) c.id} : {id};
    selectedCameraKey = null;
    annot?.select(null);
    page = InspectorPage.clip;
  }

  /// Selects clip [id] (with its linked partners unless [unlinked]).
  void selectClip(int id, {bool unlinked = false}) {
    _selectClip(id, linked: !unlinked);
    _changed();
  }

  /// Clears every selection.
  void deselect() {
    selectedClips = {};
    focusClip = null;
    selectedCameraKey = null;
    selectedAnnotKey = null;
    annot?.select(null);
    _changed();
  }

  /// Clears the clip and camera key selection (a click in the picture).
  void deselectTimeline() {
    selectedClips = {};
    focusClip = null;
    selectedCameraKey = null;
    _changed();
  }

  /// Whether anything is selected.
  bool get hasSelection =>
      selectedClips.isNotEmpty ||
      selectedCameraKey != null ||
      annot?.selected != null;

  /// The clip edits act on: the clicked one, or the primary clip under the
  /// playhead.
  VideoClip? get targetClip {
    final d = document;
    if (d == null) return null;
    if (focusClip != null) return d.clip(focusClip!);
    for (final c in d.primaryVideo?.clips ?? const <VideoClip>[]) {
      if (_playheadUs >= c.startUs && _playheadUs < c.endUs) return c;
    }
    return null;
  }

  // Timeline edits.

  /// ⌘B: splits at the playhead (the selected clips, or everything under
  /// it).
  Future<void> split() async {
    final ids = selectedClips.isEmpty ? null : selectedClips.toList();
    await send(
      SplitCommand(
        atUs: _playheadUs,
        clips: ids,
        linked: !advanced || ids == null,
      ),
    );
  }

  /// ⌫ / ⇧⌫: deletes the selection (an annotation, a camera key, or clips),
  /// closing the gap with [ripple].
  Future<void> deleteSelection({bool ripple = false}) async {
    final a = annot;
    if (a?.selected != null) {
      if (selectedAnnotKey != null) {
        await removeAnnotKeysAt(selectedAnnotKey!);
        return;
      }
      await a!.deleteSelected();
      return;
    }
    if (selectedCameraKey != null) {
      final t = selectedCameraKey!;
      selectedCameraKey = null;
      await send(CameraKeyCommand(tUs: t, remove: true));
      return;
    }
    if (selectedClips.isEmpty) return;
    final slide = selectedSlide;
    if (isStoryboard && slide != null) {
      await removeSlide(slide);
      return;
    }
    final ids = advanced
        ? selectedClips.toList()
        : [focusClip ?? selectedClips.first];
    selectedClips = {};
    focusClip = null;
    await send(
      DeleteClipsCommand(clips: ids, ripple: ripple, linked: !advanced),
    );
  }

  /// Q (start) and W (end): trims the clip under the playhead to the
  /// playhead, closing the gap.
  Future<void> trimToPlayhead(ClipEdge edge) async {
    final c = targetClip;
    if (c == null || _playheadUs <= c.startUs || _playheadUs >= c.endUs) {
      _say('Put the playhead inside a clip to trim it.');
      return;
    }
    await send(
      TrimCommand(
        clip: c.id,
        edge: edge,
        toUs: _playheadUs,
        ripple: true,
        linked: !advanced,
      ),
    );
    if (edge == ClipEdge.start) await seek(c.startUs);
  }

  /// M: a marker at the playhead; ⇧M removes the one there.
  Future<void> marker({bool remove = false}) async {
    final d = document;
    if (d == null) return;
    final s = cameraTimeUs;
    if (remove) {
      VideoMarker? near;
      for (final m in d.markers) {
        if ((m.tUs - s).abs() <= 250000 &&
            (near == null || (m.tUs - s).abs() < (near.tUs - s).abs())) {
          near = m;
        }
      }
      if (near == null) {
        _say('No marker at the playhead.');
        return;
      }
      await send(MarkerCommand(tUs: near.tUs, remove: true));
      return;
    }
    await send(MarkerCommand(tUs: s));
  }

  /// Sets the speed of the selected clips (or the one under the playhead).
  Future<void> setSpeed(double speed) async {
    final ids = selectedClips.isNotEmpty
        ? (advanced
              ? selectedClips.toList()
              : [focusClip ?? selectedClips.first])
        : [?targetClip?.id];
    if (ids.isEmpty) {
      _say('Select a clip to change its speed.');
      return;
    }
    await send(SpeedCommand(clips: ids, speed: speed, linked: !advanced));
  }

  /// Sets the gain of the selected clips.
  Future<void> setClipGain(double db) async {
    if (selectedClips.isEmpty) return;
    await send(ClipGainCommand(clips: selectedClips.toList(), gainDb: db));
  }

  /// Mutes or unmutes track [track].
  Future<void> toggleMute(VideoTrack track) =>
      send(TrackCommand(track: track.id, muted: !track.muted));

  /// Sets track [track]'s gain.
  Future<void> setTrackGain(VideoTrack track, double db) =>
      send(TrackCommand(track: track.id, gainDb: db));

  // Timeline pointer input. Positions are in the timeline's coordinates.

  /// A pointer went down on the timeline.
  void timelineDown(Offset p, {bool alt = false, bool shift = false}) {
    final layout = timelineLayout();
    if (layout == null || !ready) return;
    final hit = layout.hitAt(p);
    switch (hit) {
      case RulerHit(:final tUs):
        _drag = _ScrubDrag(p.dx);
        unawaited(seek(tUs, scrub: true));
      case MarkerHit(:final tUs):
        _drag = null;
        unawaited(seek(tUs));
      case HeaderHit(:final row, :final mute):
        if (mute && row.track != null) unawaited(toggleMute(row.track!));
      case ClipHit(:final clip, :final part):
        final unlinked = alt;
        if (!selectedClips.contains(clip.id) || unlinked) {
          _selectClip(clip.id, linked: !unlinked);
        }
        focusClip = clip.id;
        _drag = switch (part) {
          SpanPart.start => _ClipTrimDrag(
            p.dx,
            clip,
            ClipEdge.start,
            !unlinked,
            !shift,
          ),
          SpanPart.end => _ClipTrimDrag(
            p.dx,
            clip,
            ClipEdge.end,
            !unlinked,
            !shift,
          ),
          SpanPart.body => _ClipMoveDrag(
            p.dx,
            clip,
            !unlinked,
          )..startUs = clip.startUs,
        };
      case AnnotHit(:final annot, :final part, :final keyUs):
        selectedClips = {};
        focusClip = null;
        selectedCameraKey = null;
        this.annot?.select(annot.id);
        page = InspectorPage.annotation;
        if (keyUs != null) {
          selectedAnnotKey = keyUs;
          final drag = _AnnotKeyDrag(p.dx, annot, keyUs);
          for (final MapEntry(:key, :value) in annot.keys.entries) {
            drag.keys0[key] = value;
          }
          _drag = drag;
        } else {
          selectedAnnotKey = null;
          _drag = _AnnotTimeDrag(p.dx, annot, part, annot.inUs, annot.outUs);
        }
      case CameraKeyHit(:final key, :final tUs):
        selectedClips = {};
        focusClip = null;
        annot?.select(null);
        selectedCameraKey = key.tUs;
        page = InspectorPage.camera;
        _drag = _CameraKeyDrag(
          p.dx,
          document!.camera.keys.firstWhere(
            (k) => k.tUs == key.tUs,
            orElse: () => key,
          ),
          document!.camera.keys,
        );
        unawaited(seek(tUs));
      case CutHit(:final cut):
        deselectTimeline();
        activeCutUs = cut.atUs;
        _drag = _CutDrag(p.dx, cut);
      case EmptyHit(:final tUs):
        deselect();
        _drag = _ScrubDrag(p.dx);
        unawaited(seek(tUs, scrub: true));
    }
    _changed();
  }

  int _snap(TimelineLayout layout, int t, {Set<int> exclude = const {}}) {
    final d = document!;
    final reach = 6 * layout.usPerPx;
    var best = t;
    var bestD = reach;
    for (final p in [_playheadUs, ...d.editPoints]) {
      if (exclude.contains(p)) continue;
      final dd = (p - t).abs().toDouble();
      if (dd < bestD) {
        bestD = dd;
        best = p;
      }
    }
    return best;
  }

  /// The pointer moved on the timeline.
  void timelineMove(Offset p) {
    final drag = _drag;
    final layout = timelineLayout();
    if (drag == null || layout == null) return;
    if (!drag.moved && (p.dx - drag.startX).abs() < 3) return;
    drag.moved = true;
    final t = layout.tAt(p.dx);
    final dt = ((p.dx - drag.startX) * layout.usPerPx).round();
    switch (drag) {
      case _ScrubDrag():
        unawaited(seek(math.max(0, t), scrub: true));
      case _ClipMoveDrag(:final clip, :final linked):
        final start = _snap(
          layout,
          math.max(0, clip.startUs + dt),
          exclude: {clip.startUs, clip.endUs},
        );
        drag.startUs = start;
        _sender(
          drag,
        ).send(MoveClipCommand(clip: clip.id, startUs: start, linked: linked));
      case _ClipTrimDrag(
        :final clip,
        :final edge,
        :final linked,
        :final ripple,
      ):
        final to = _snap(
          layout,
          math.max(0, t),
          exclude: {edge == ClipEdge.start ? clip.startUs : clip.endUs},
        );
        _sender(drag).send(
          TrimCommand(
            clip: clip.id,
            edge: edge,
            toUs: to,
            ripple: ripple,
            linked: linked,
          ),
        );
      case _AnnotTimeDrag(:final annot, :final part, :final inUs, :final outUs):
        final map = document!.annotMap(annot);
        final s = map.toSource(math.max(0, t));
        final ds = (dt * _speedAt(layout.tAt(drag.startX))).round();
        final media = document!.mediaOf(document!.mediaOfAnnot(annot) ?? '');
        final dur = media != null && media.durationUs > 0
            ? media.durationUs
            : (map.clips.isEmpty
                  ? durationUs
                  : map.clips.map((c) => c.sourceOutUs).reduce(math.max));
        final command = switch (part) {
          SpanPart.start => AnnotTimeCommand(
            id: annot.id,
            inUs: Change(math.min(s, (outUs ?? dur) - 10000)),
          ),
          SpanPart.end => AnnotTimeCommand(
            id: annot.id,
            outUs: Change(math.max(s, (inUs ?? 0) + 10000)),
          ),
          SpanPart.body => AnnotTimeCommand(
            id: annot.id,
            inUs: Change((inUs ?? 0) + ds),
            outUs: Change((outUs ?? dur) + ds),
          ),
        };
        _sender(drag).send(command);
      case _AnnotKeyDrag(:final annot):
        final s = document!.annotMap(annot).toSource(math.max(0, t));
        final from = drag.keyUs;
        final commands = <VideoCommand>[
          for (final MapEntry(:key, :value) in drag.keys0.entries)
            if (value.any((k) => k.tUs == drag.keyUs || k.tUs == from))
              AnnotKeysCommand(
                id: annot.id,
                prop: key,
                keys: _movedKeys(value, drag.keyUs, s),
              ),
        ];
        selectedAnnotKey = s;
        if (commands.isNotEmpty) _sender(drag).send(BatchCommand(commands));
      case _CutDrag(:final cut):
        final edge = cut.clampRoll(
          _snap(layout, cut.clampRoll(t), exclude: {cut.atUs}),
          minUs: frameUs,
        );
        if (edge == activeCutUs) return;
        activeCutUs = edge;
        _sender(drag).send(RollCommand(clip: cut.left.id, edgeUs: edge));
      case _CameraKeyDrag(:final key):
        final s = document!.cameraMap.toSource(math.max(0, t));
        if (s == drag.currentUs) return;
        drag.currentUs = s;
        selectedCameraKey = s;
        // Absolute (the whole list as it was, this key moved), so a step
        // that is coalesced away cannot leave the key behind.
        _sender(drag).send(
          CameraKeysCommand(
            [
              for (final k in drag.keys0)
                if (identical(k, key))
                  k.copyWith(tUs: s, auto: false)
                else if (k.tUs != s)
                  k,
            ]..sort((a, b) => a.tUs.compareTo(b.tUs)),
          ),
        );
    }
    _changed();
  }

  /// [keys] with the key at [from0] (the drag's original time) moved to
  /// [to].
  static List<VideoKey> _movedKeys(List<VideoKey> keys, int from0, int to) => [
    for (final k in keys)
      if (k.tUs == from0)
        VideoKey(tUs: to, value: k.value, ease: k.ease)
      else if (k.tUs != to)
        k,
  ]..sort((a, b) => a.tUs.compareTo(b.tUs));

  double _speedAt(int t) {
    for (final c in document?.primaryVideo?.clips ?? const <VideoClip>[]) {
      if (t >= c.startUs && t < c.endUs) return c.speed;
    }
    return 1;
  }

  _GestureSender _sender(_TimelineDrag drag) =>
      drag.sender ??= _GestureSender(this, ++_gesture);

  /// The pointer went up on the timeline.
  Future<void> timelineUp() async {
    final drag = _drag;
    _drag = null;
    if (drag == null) return;
    final sender = drag.sender;
    if (sender != null) {
      await sender.finish();
      if (sender.lastError != null && drag is! _ScrubDrag) {
        _failed(sender.lastError!);
      }
    }
    if (drag is _ScrubDrag && state != null) {
      // Land on the exact frame.
      await seek(_playheadUs);
    }
    if (drag is _CutDrag) {
      if (!drag.moved) {
        await seek(drag.cut.atUs);
      } else if (sender?.lastError == null) {
        _say(
          'Cut moved to ${formatTimecode(activeCutUs ?? drag.cut.atUs)}. '
          '⌥[ ⌥] move it by a frame; ⌘Z undoes.',
        );
      }
      activeCutUs = null;
    }
    _changed();
  }

  // Annotation timing and keys.

  /// I / O: the selected annotation's in or out point at the playhead.
  Future<void> setAnnotPoint({required bool isIn}) async {
    final id = annot?.selected;
    if (id == null) {
      setRangePoint(isIn: isIn);
      return;
    }
    final s = playheadSourceUs;
    await send(
      isIn
          ? AnnotTimeCommand(id: id, inUs: Change(s))
          : AnnotTimeCommand(id: id, outUs: Change(s)),
    );
  }

  /// Clears the selected annotation's in or out point.
  Future<void> clearAnnotPoint({required bool isIn}) async {
    final id = annot?.selected;
    if (id == null) {
      clearRangePoint(isIn: isIn);
      return;
    }
    await send(
      isIn
          ? AnnotTimeCommand(id: id, inUs: const Change(null))
          : AnnotTimeCommand(id: id, outUs: const Change(null)),
    );
  }

  /// Changes the selected laser's [color], [width] or trail length
  /// ([trailMs]), as one undo step. Nothing for another kind.
  Future<void> setLaser({
    AnnotColor? color,
    double? width,
    int? trailMs,
  }) async {
    final id = annot?.selected;
    final o = id == null ? null : document?.annotation(id);
    final shape = o?.shape;
    if (o == null || shape is! LaserShape) return;
    final next = shape.copyWith(color: color, width: width, trailMs: trailMs);
    if (next == shape) return;
    await send(AnnotCommand(EditCommand.update(o.id, next)));
  }

  /// The selected annotation's value of [prop] at the playhead.
  double annotValue(String prop) {
    final id = annot?.selected;
    final o = id == null ? null : document?.annotation(id);
    if (o == null) return annotPropRest[prop] ?? 0;
    return keyValueAt(
      o.keys[prop] ?? const [],
      playheadSourceUs,
      annotPropRest[prop] ?? 0,
    );
  }

  /// Sets [prop] of the selected annotation to [value] at the playhead,
  /// adding or replacing the key there.
  Future<void> setAnnotKey(String prop, double value, {Ease? ease}) async {
    final id = annot?.selected;
    final o = id == null ? null : document?.annotation(id);
    if (o == null) return;
    final s = playheadSourceUs;
    final keys = [...?o.keys[prop]];
    final i = keys.indexWhere((k) => k.tUs == s);
    final next = VideoKey(
      tUs: s,
      value: value,
      ease: ease ?? (i >= 0 ? keys[i].ease : Ease.easeInOut),
    );
    if (i >= 0) {
      keys[i] = next;
    } else {
      keys.add(next);
    }
    keys.sort((a, b) => a.tUs.compareTo(b.tUs));
    selectedAnnotKey = s;
    await send(AnnotKeysCommand(id: o.id, prop: prop, keys: keys));
  }

  /// ⇧K: a key for every property at the playhead, with the values it has
  /// there (one undo step).
  Future<void> keyAllAtPlayhead() async {
    final id = annot?.selected;
    final o = id == null ? null : document?.annotation(id);
    if (o == null) {
      _say('Select an annotation to add a keyframe.');
      return;
    }
    final s = playheadSourceUs;
    final commands = <VideoCommand>[
      for (final prop in AnnotProp.all)
        AnnotKeysCommand(
          id: o.id,
          prop: prop,
          keys: [
            for (final k in o.keys[prop] ?? const <VideoKey>[])
              if (k.tUs != s) k,
            VideoKey(tUs: s, value: annotValue(prop)),
          ]..sort((a, b) => a.tUs.compareTo(b.tUs)),
        ),
    ];
    selectedAnnotKey = s;
    await send(BatchCommand(commands));
  }

  /// Removes every key of the selected annotation at source time [s].
  Future<void> removeAnnotKeysAt(int s) async {
    final id = annot?.selected;
    final o = id == null ? null : document?.annotation(id);
    if (o == null) return;
    final commands = <VideoCommand>[
      for (final MapEntry(:key, :value) in o.keys.entries)
        if (value.any((k) => k.tUs == s))
          AnnotKeysCommand(
            id: o.id,
            prop: key,
            keys: [
              for (final k in value)
                if (k.tUs != s) k,
            ],
          ),
    ];
    selectedAnnotKey = null;
    if (commands.isNotEmpty) await send(BatchCommand(commands));
  }

  /// Removes [prop]'s key at [s].
  Future<void> removeAnnotKey(String prop, int s) async {
    final id = annot?.selected;
    final o = id == null ? null : document?.annotation(id);
    if (o == null) return;
    await send(
      AnnotKeysCommand(
        id: o.id,
        prop: prop,
        keys: [
          for (final k in o.keys[prop] ?? const <VideoKey>[])
            if (k.tUs != s) k,
        ],
      ),
    );
  }

  /// Seeks to where source time [s] of the selected annotation's media
  /// (else the media on show) first shows.
  Future<void> seekSource(int s) async {
    final d = document;
    if (d == null) return;
    final sel = annot?.selected;
    final o = sel == null ? null : d.annotation(sel);
    final map = o != null ? d.annotMap(o) : d.timeMapOf(currentMedia);
    final t = map.firstTimeline(s);
    if (t != null) await seek(t);
  }

  // Camera.

  /// ⇧C: arms or leaves the camera tool.
  void toggleCameraTool() {
    if (annot?.textEdit != null) return;
    cameraTool = !cameraTool;
    cameraDraft = null;
    if (cameraTool) {
      annot?.select(null);
      annot?.setTool(EditorTool.select);
      page = InspectorPage.camera;
    }
    _place();
    _changed();
  }

  /// The frame the camera tool edits: the key at the playhead, or the base
  /// crop when there are no keys.
  PixelRect? get cameraFrame {
    final d = document;
    if (d == null) return null;
    return cameraDraft ?? d.cameraAt(cameraTimeUs);
  }

  /// Whether the camera tool edits a key (the document has keys) rather
  /// than the base crop.
  bool get editsCameraKey => (document?.camera.keys.isNotEmpty ?? false);

  /// The camera frame's handles, source pixels.
  Map<Handle, PixelPoint> get cameraHandles {
    final r = cameraFrame;
    if (r == null || !cameraTool) return const {};
    return {
      for (final h in Handle.box)
        h: PixelPoint(r.x + r.w * (h.dx + 1) / 2, r.y + r.h * (h.dy + 1) / 2),
    };
  }

  /// A pointer went down on the preview with the camera tool armed.
  void cameraDown(Offset viewPoint) {
    final frame = cameraFrame;
    if (frame == null) return;
    final v = framePlacement;
    final p = v.toImage(viewPoint);
    for (final MapEntry(:key, :value) in cameraHandles.entries) {
      if ((v.toView(value) - viewPoint).distance <= 7) {
        _camDrag = _CameraDrag(_CamDragKind.resize, p, frame, key);
        return;
      }
    }
    final whole = roundRect(frame) == document!.sourceRect;
    _camDrag = frame.contains(p) && !whole
        ? _CameraDrag(_CamDragKind.move, p, frame)
        : _CameraDrag(_CamDragKind.draw, p, frame);
  }

  /// The pointer moved with the camera tool armed.
  void cameraMove(Offset viewPoint) {
    final drag = _camDrag;
    final d = document;
    if (drag == null || d == null) return;
    final v = framePlacement;
    final p = v.toImage(viewPoint);
    if (!drag.moved && (v.toView(drag.start) - viewPoint).distance < 3) return;
    drag.moved = true;
    final src = d.sourceRect;
    // A key keeps the output's aspect; the base crop is free.
    final aspect = editsCameraKey ? d.camera.base.w / d.camera.base.h : null;
    PixelRect r;
    switch (drag.kind) {
      case _CamDragKind.move:
        final b = drag.rect0;
        final dx = (p.x - drag.start.x).clamp(-b.x, src.right - b.right);
        final dy = (p.y - drag.start.y).clamp(-b.y, src.bottom - b.bottom);
        r = b.translate(dx.toDouble(), dy.toDouble());
      case _CamDragKind.draw:
        r = _aspectBox(drag.start, p, aspect).intersect(src) ?? drag.rect0;
      case _CamDragKind.resize:
        final b = drag.rect0, h = drag.handle!;
        final dx = p.x - drag.start.x, dy = p.y - drag.start.y;
        r = PixelRect.fromEdges(
          b.x + (h.dx < 0 ? dx : 0),
          b.y + (h.dy < 0 ? dy : 0),
          b.right + (h.dx > 0 ? dx : 0),
          b.bottom + (h.dy > 0 ? dy : 0),
        );
        if (aspect != null) {
          final anchor = PixelPoint(
            h.dx < 0 ? b.right : b.x,
            h.dy < 0 ? b.bottom : (h.dy == 0 ? b.y : b.y),
          );
          final w = math.max(r.w, 16.0);
          final hh = w / aspect;
          r = PixelRect(
            h.dx < 0 ? anchor.x - w : anchor.x,
            h.dy < 0 ? anchor.y - hh : anchor.y,
            w,
            hh,
          );
        }
        r = r.intersect(src) ?? drag.rect0;
    }
    cameraDraft = r;
    _changed();
  }

  static PixelRect _aspectBox(PixelPoint a, PixelPoint b, double? aspect) {
    if (aspect == null) return PixelRect.fromPoints(a, b);
    final w = (b.x - a.x).abs();
    final h = w / aspect;
    return PixelRect(
      b.x < a.x ? a.x - w : a.x,
      b.y < a.y ? a.y - h : a.y,
      w,
      h,
    );
  }

  /// The pointer went up with the camera tool armed: one command.
  Future<void> cameraUp() async {
    final drag = _camDrag;
    _camDrag = null;
    final draft = cameraDraft;
    if (drag == null || draft == null || !drag.moved) {
      cameraDraft = null;
      _changed();
      return;
    }
    if (draft.w < 16 || draft.h < 16) {
      cameraDraft = null;
      _changed();
      return;
    }
    final r = roundRect(draft);
    if (editsCameraKey) {
      final s = cameraTimeUs;
      final at = document!.cameraKeyAt(s, slackUs: 20000);
      await send(CameraKeyCommand(tUs: at?.tUs ?? s, rect: r, ease: at?.ease));
      selectedCameraKey = at?.tUs ?? s;
    } else {
      await send(CameraBaseCommand(r));
    }
    cameraDraft = null;
    _place();
    _changed();
  }

  /// Resets the base crop to the whole frame.
  Future<void> resetCrop() async {
    final d = document;
    if (d == null) return;
    await send(CameraBaseCommand(d.sourceRect));
  }

  /// ⌥K: a camera key at the playhead with the view there.
  Future<void> addCameraKey() async {
    final d = document;
    if (d == null) return;
    final s = cameraTimeUs;
    selectedCameraKey = s;
    page = InspectorPage.camera;
    await send(CameraKeyCommand(tUs: s, rect: roundRect(d.cameraAt(s))));
  }

  /// Sets the ease of camera key [tUs].
  Future<void> setCameraKeyEase(int tUs, Ease ease) =>
      send(CameraKeyCommand(tUs: tUs, ease: ease));

  /// Removes camera key [tUs].
  Future<void> removeCameraKey(int tUs) =>
      send(CameraKeyCommand(tUs: tUs, remove: true));

  /// Z: auto zoom from the clicks (replaces earlier auto keys).
  Future<void> autoZoom({AutoZoomOptions? options}) async {
    final before = document?.camera.keys.where((k) => k.auto).length ?? 0;
    final reply = await send(AutoZoomCommand(options: options));
    if (reply == null) return;
    final after = document?.camera.keys.where((k) => k.auto).length ?? 0;
    page = InspectorPage.camera;
    _say(
      after == 0
          ? 'No clicks to zoom on.'
          : 'Auto zoom: $after keys${before > 0 ? ' (replacing $before)' : ''}. ⇧Z clears them.',
    );
  }

  /// ⇧Z: removes the auto zoom keys.
  Future<void> clearAutoZoom() async {
    await send(const ClearAutoZoomCommand());
    _say('Auto zoom cleared.');
  }

  // Cursor.

  /// Changes the cursor settings.
  Future<void> setCursor(CursorCommand command) => send(command);

  // Export.

  /// ⇧⌘E: queues an export with the last preset.
  Future<void> exportWithLast() async {
    try {
      final settings = await core.getSettings();
      final job = await core.exportEnqueue(
        ExportEnqueue(id: id, presetId: settings.exportPreset),
      );
      _say('Export queued: ${job.label}.');
    } on Object catch (e) {
      _failed(e);
    }
  }

  /// Shows [text] in the status line.
  void say(String text, {bool error = false}) => _say(text, error: error);

  // Settings this window uses.

  /// The voiceover pre-roll, ms (the setting).
  int prerollMs = 2000;

  /// How long a new image slide lasts, ms (the setting).
  int slideImageMs = 5000;

  Future<void> _loadSettings() async {
    try {
      final st = await core.getSettings();
      prerollMs = st.voicePrerollMs;
      slideImageMs = st.slideImageMs;
      _changed();
    } on Object {
      // The defaults stand.
    }
  }

  /// Sets the voiceover pre-roll (kept as the setting).
  Future<void> setPreroll(int ms) async {
    prerollMs = ms;
    _changed();
    try {
      await core.setSettings(SettingsPatch(voicePrerollMs: ms));
    } on Object catch (e) {
      _failed(e);
    }
  }

  /// ⇧⌥R: the next pre-roll choice (0, 1, 2, 3, 5 s).
  Future<void> cyclePreroll() async {
    const choices = [0, 1000, 2000, 3000, 5000];
    final i = choices.indexOf(prerollMs);
    final next = choices[(i + 1) % choices.length];
    voicePanel = true;
    _say('Voiceover pre-roll ${next ~/ 1000} s.');
    await setPreroll(next);
  }

  // The voiceover range: I / O with nothing selected (timeline time).

  /// The range's in point.
  int? rangeInUs;

  /// The range's out point.
  int? rangeOutUs;

  /// I / O with nothing selected: the range's in or out point at the
  /// playhead.
  void setRangePoint({required bool isIn}) {
    final t = _playheadUs;
    if (isIn) {
      rangeInUs = t;
      if (rangeOutUs != null && rangeOutUs! <= t) rangeOutUs = null;
    } else {
      rangeOutUs = t;
      if (rangeInUs != null && rangeInUs! >= t) rangeInUs = null;
    }
    _say(
      'Voiceover range ${_rangeText()}. ⌥R records into it; '
      '⌥I / ⌥O clear it.',
    );
  }

  /// ⌥I / ⌥O with nothing selected: clears a point of the range.
  void clearRangePoint({required bool isIn}) {
    if (isIn) {
      rangeInUs = null;
    } else {
      rangeOutUs = null;
    }
    _changed();
  }

  String _rangeText() =>
      '${rangeInUs == null ? 'from the playhead' : 'from ${formatTimecode(rangeInUs!)}'}'
      '${rangeOutUs == null ? '' : ' to ${formatTimecode(rangeOutUs!)}'}';

  /// What the voiceover will record, as shown.
  String get rangeDescription => _rangeText();

  // Voiceover.

  /// The take in progress, if any.
  VoiceState? voice;

  /// Whether the voiceover panel is open.
  bool voicePanel = false;

  /// Whether a take is being recorded (or pre-rolled).
  bool get recordingVoice => voice != null;

  /// ⌥V: opens or closes the voiceover panel.
  void toggleVoicePanel() {
    if (recordingVoice) return;
    voicePanel = !voicePanel;
    _changed();
  }

  /// ⌥R: records a take from the range's in point (else the playhead),
  /// with the pre-roll; ⌥R again (or Space) stops it.
  Future<void> toggleVoice() => recordingVoice ? stopVoice() : startVoice();

  /// Starts a take.
  Future<void> startVoice() async {
    final s = state;
    if (s == null || closed || recordingVoice) return;
    voicePanel = true;
    if (_playing) await pause();
    final at = rangeInUs ?? _playheadUs;
    final out = rangeOutUs != null && rangeOutUs! > at ? rangeOutUs : null;
    try {
      voice = await _serial(
        () => core.voiceStart(
          s.session,
          atUs: at,
          outUs: out,
          prerollMs: prerollMs,
        ),
      );
      _say(
        'Recording a voiceover${out == null ? '' : ' to ${formatTimecode(out)}'}. '
        'Space or ⌥R stops, Esc cancels.',
      );
    } on CoreException catch (e) {
      voice = null;
      _say(switch (e.code) {
        CoreErrorCode.permissionDenied =>
          'ShowOff needs the Microphone permission to record a voiceover '
              '(System Settings, Privacy & Security, Microphone).',
        CoreErrorCode.noMicrophone => 'No microphone is connected.',
        CoreErrorCode.busy => 'A voiceover or narration is already recording.',
        _ => 'The voiceover could not start: ${e.message}',
      }, error: true);
    } on Object catch (e) {
      voice = null;
      _failed(e);
    }
    _changed();
  }

  /// Space or ⌥R while recording: ends the take and places it (one undo
  /// step).
  Future<void> stopVoice() async {
    final s = state;
    if (s == null || voice == null) return;
    voice = null;
    try {
      _absorb(await _serial(() => core.voiceStop(s.session)));
      _say('Voiceover placed. ⌘Z removes it.');
    } on Object catch (e) {
      _failed(e);
    }
    _changed();
  }

  /// Esc while recording: ends the take and places nothing.
  Future<void> cancelVoice() async {
    final s = state;
    if (s == null || voice == null) return;
    voice = null;
    try {
      _absorb(await _serial(() => core.voiceCancel(s.session)));
      _say('Voiceover cancelled.');
    } on Object catch (e) {
      _failed(e);
    }
    _changed();
  }

  /// A `voice.state` event.
  void voiceEvent(VoiceStateChanged e) {
    final v = e.state;
    final s = state;
    if (s == null) return;
    if (v == null) {
      if (voice != null) {
        // It stopped by itself (the out point): the take is placed.
        voice = null;
        _say('Voiceover placed. ⌘Z removes it.');
        unawaited(_refresh());
      }
      return;
    }
    if (v.session != s.session) return;
    if (v.state == VoicePhase.stopping) return;
    voice = v;
    _playheadUs = v.playheadUs;
    _followPlayhead();
    _place();
    _changed();
  }

  /// The take on the voice lane: from its start to the playhead.
  (int, int)? get takeSpan {
    final v = voice;
    if (v == null || v.state != VoicePhase.recording) return null;
    return (v.atUs, math.max(v.atUs, v.playheadUs));
  }

  // Storyboards: slides.

  /// The selected slide (a clip of the main video track), if any.
  VideoClip? get selectedSlide {
    final d = document;
    final id = focusClip;
    if (d == null || id == null) return null;
    final slides = d.primaryVideo?.clips ?? const <VideoClip>[];
    return slides.where((c) => c.id == id).firstOrNull;
  }

  /// The slides in order.
  List<VideoClip> get slides =>
      [...?document?.primaryVideo?.clips]
        ..sort((a, b) => a.startUs.compareTo(b.startUs));

  /// Selects slide [clip] and puts the playhead on it.
  Future<void> selectSlide(VideoClip clip) async {
    _selectClip(clip.id, linked: true);
    page = InspectorPage.slide;
    _changed();
    await seek(clip.startUs);
  }

  /// The slide the slide keys act on: the selected one, or the one under
  /// the playhead.
  VideoClip? get slideTarget => selectedSlide ?? mainClip;

  /// ⌥← / ⌥→: moves the slide by [delta] places.
  Future<void> moveSlide(int delta) async {
    final c = slideTarget;
    if (c == null) {
      _say('Select a slide to move it.');
      return;
    }
    final i = slides.indexWhere((s) => s.id == c.id);
    final to = i + delta;
    if (i < 0 || to < 0 || to >= slides.length) return;
    await reorderSlide(c, to);
  }

  /// Moves slide [clip] to place [index].
  Future<void> reorderSlide(VideoClip clip, int index) async {
    final reply = await send(ReorderSlideCommand(clip: clip.id, index: index));
    if (reply == null) return;
    _selectClip(clip.id, linked: true);
    page = InspectorPage.slide;
    final moved = document?.clip(clip.id);
    if (moved != null) await seek(moved.startUs);
    _changed();
  }

  /// Sets slide [clip]'s length (a picture or a hold).
  Future<void> setSlideDuration(VideoClip clip, int durationUs) async {
    if (durationUs < 100000) {
      _say('A slide lasts at least 0.1 s.', error: true);
      return;
    }
    await send(SlideDurationCommand(clip: clip.id, durationUs: durationUs));
  }

  /// Sets slide [clip]'s speaker notes.
  Future<void> setNotes(VideoClip clip, String notes) async {
    final text = notes.trim().isEmpty ? null : notes;
    if (text == clip.notes) return;
    await send(ClipNotesCommand(clip: clip.id, notes: text));
  }

  /// F: fits or fills the slide.
  Future<void> toggleFill([VideoClip? clip]) async {
    final c = clip ?? slideTarget;
    if (c == null) {
      _say('Select a slide to fill the frame with it.');
      return;
    }
    await send(ClipFillCommand(clip: c.id, fill: !c.fill));
    _say(
      document?.clip(c.id)?.fill ?? false
          ? 'The slide fills the frame (cropped).'
          : 'The slide fits inside the frame.',
    );
  }

  /// ⌫ on a slide: removes it (later slides close up).
  Future<void> removeSlide(VideoClip clip) async {
    selectedClips = {};
    focusClip = null;
    await send(RemoveSlideCommand(clip.id));
  }

  /// Sets the colour behind fitted slides.
  Future<void> setBackground(AnnotColor color) =>
      send(BackgroundCommand(color));

  /// Adds the library items [ids] as slides after the selected slide (at
  /// the end without one; at the end of a recording).
  Future<void> addFromLibrary(List<String> ids) async {
    final s = state;
    if (s == null || closed || ids.isEmpty) return;
    final sel = selectedSlide;
    final at = isStoryboard && sel != null
        ? slides.indexWhere((c) => c.id == sel.id) + 1
        : null;
    try {
      _absorb(
        await _serial(() => core.videoAddMedia(s.session, ids, atIndex: at)),
      );
      _say(
        '${ids.length == 1 ? 'One item' : '${ids.length} items'} added. '
        '⌘Z takes ${ids.length == 1 ? 'it' : 'them'} out.',
      );
    } on Object catch (e) {
      _failed(e);
    }
    _changed();
  }

  // Imports.

  /// Whether files are being dragged over the window.
  bool dropHover = false;

  /// Files dragged over the window, or not.
  void setDropHover(bool over) {
    if (dropHover == over) return;
    dropHover = over;
    _changed();
  }

  /// Imports [paths] into the library and adds them to this timeline.
  Future<void> importFiles(List<String> paths) async {
    dropHover = false;
    final s = state;
    if (s == null || closed || paths.isEmpty) {
      _changed();
      return;
    }
    _say(
      'Importing ${paths.length == 1 ? 'one file' : '${paths.length} files'}…',
    );
    _importing = true;
    try {
      final ImportResult r;
      try {
        r = await core.libraryImport(paths, openIn: s.session);
      } finally {
        _importing = false;
      }
      final failed = r.failed;
      if (failed.isEmpty) {
        _say(
          '${r.items.length == 1 ? 'One file' : '${r.items.length} files'} '
          'imported and added. ⌘Z takes them out.',
        );
      } else {
        final names = failed.map((f) => f.path.split('/').last).join(', ');
        _say(
          '${r.items.length} imported; ${failed.length} could not be: '
          '$names (${failed.first.message}).',
          error: true,
        );
      }
      await _refresh();
    } on Object catch (e) {
      _failed(e);
    }
  }

  bool _importing = false;

  /// An `library.import_progress` event (shown while this window imports).
  void importProgress(ImportProgress e) {
    if (!_importing || e.total <= 0 || e.done >= e.total) return;
    _say(
      'Importing ${e.path.split('/').last} '
      '(${e.done + 1} of ${e.total}, ${(e.fraction * 100).round()} %)…',
    );
  }

  /// ⌘I: the open panel; the picked files are imported into this timeline.
  Future<void> pickImport() async {
    final s = state;
    if (s == null || closed) return;
    try {
      await core.uiRequest(UiAction.importPick, args: {'open_in': s.session});
    } on Object catch (e) {
      _say('The open panel could not open: $e', error: true);
    }
  }

  // Narration.

  /// ⇧⌘R: opens the presenter for this storyboard (a show's plan, where
  /// it is recorded again).
  Future<void> narrate() async {
    if (!ready) return;
    if (isShow) return editPlan();
    if (!isStoryboard) {
      _say(
        'Narrate works on a storyboard. Select captures in the library and '
        'press ⇧⌘N; here, ⌥R records a voiceover.',
      );
      return;
    }
    if (slides.isEmpty) {
      _say('Add a slide first (⇧⌘L from the library, ⌘I from disk).');
      return;
    }
    if (_playing) await pause();
    try {
      await core.uiRequest(UiAction.narrateOpen, args: {'id': id});
      _say(
        'Narrating. The timeline is replaced when the pass ends; ⌘Z brings this back.',
      );
    } on Object catch (e) {
      _say('The presenter could not open: $e', error: true);
    }
  }

  // Shows: angles, cuts and the plan.

  /// Whether the document is a recorded show.
  bool get isShow => document?.isShow ?? false;

  /// The show's plan and availability (scene labels and keys).
  ShowInfo? show;

  /// The angle grid the core renders, once attached.
  AnglesInfo? angles;

  /// Whether the angle grid is attached to a texture.
  bool anglesAttached = false;

  int? _anglesTexture;
  int _anglesCheckedAt = -1;

  /// One frame of the show's sources, µs (⌥[ / ⌥] roll by it).
  int frameUs = 16667;

  /// The cut being rolled (or just rolled by a key), drawn lit.
  int? activeCutUs;

  Future<void> _loadShow() async {
    try {
      show = await core.showGet(id);
    } on Object {
      // Labels fall back to the angles' own; keys to their order.
      show = null;
    }
    try {
      final fps = (await core.getSettings()).showSourceFps;
      if (fps > 0) frameUs = (1e6 / fps).round();
    } on Object {
      // 60 fps stands.
    }
    _changed();
  }

  /// Attaches the angle grid to [texture] (the screen made it). Throws what
  /// the core throws.
  Future<void> attachAngles(int texture) async {
    final s = state;
    if (s == null || closed) return;
    _anglesTexture = texture;
    angles = await _serial(
      () => core.videoAnglesAttach(s.session, texture, width: 960),
    );
    anglesAttached = true;
    _changed();
  }

  /// The plan's scene [id], or null.
  Scene? sceneOf(String? id) => id == null
      ? null
      : show?.plan.scenes.where((s) => s.id == id).firstOrNull;

  /// The angle viewer's choices: every live angle (in the document's
  /// order), then the plan's slide and clip scenes.
  List<AngleTile> get angleTiles {
    final d = document;
    if (d == null || !d.isShow) return const [];
    final cells = {
      for (final c in angles?.angles ?? const <AngleCell>[]) c.angle: c,
    };
    final tiles = <AngleTile>[];
    for (final a in d.angles) {
      final scenes = [for (final id in a.scenes) ?sceneOf(id)];
      final keyed = scenes.where((s) => s.key != null).firstOrNull;
      final first = keyed ?? scenes.firstOrNull;
      final cell = cells[a.id];
      tiles.add(
        AngleTile(
          label: a.label.isNotEmpty ? a.label : (first?.label ?? a.id),
          angle: a.id,
          scene: first?.id ?? a.scenes.firstOrNull,
          key: keyed?.key,
          kind: first?.kind.name,
          rect: cell == null
              ? null
              : Rect.fromLTWH(cell.x, cell.y, cell.width, cell.height),
        ),
      );
    }
    for (final s in show?.plan.scenes ?? const <Scene>[]) {
      if (s.isLive) continue;
      tiles.add(
        AngleTile(label: s.label, scene: s.id, key: s.key, kind: s.kind.name),
      );
    }
    final anyKey = tiles.any((t) => t.key != null);
    if (anyKey) return tiles;
    // A plan without keys (or none at hand): number them in order.
    return [
      for (final (i, t) in tiles.indexed)
        AngleTile(
          label: t.label,
          angle: t.angle,
          scene: t.scene,
          key: i < 9 ? i + 1 : null,
          kind: t.kind,
          rect: t.rect,
        ),
    ];
  }

  /// The live angle media [media] is, if it is one.
  VideoAngle? angleOfMedia(String media) {
    final d = document;
    if (d == null) return null;
    final m = d.mediaOf(media);
    return d.angles
        .where(
          (a) => a.media == media || (m?.angle != null && a.id == m!.angle),
        )
        .firstOrNull;
  }

  /// The tile program clip [clip] shows.
  AngleTile? tileOfClip(VideoClip clip, [List<AngleTile>? tiles]) {
    final all = tiles ?? angleTiles;
    final angle = angleOfMedia(clip.media);
    if (angle != null) return all.where((t) => t.angle == angle.id).firstOrNull;
    final scene = clip.scene;
    if (scene == null) return null;
    final direct = all.where((t) => !t.live && t.scene == scene).firstOrNull;
    return direct ??
        all
            .where((t) => angleById(t.angle)?.scenes.contains(scene) ?? false)
            .firstOrNull;
  }

  /// The document's angle [angle], or null.
  VideoAngle? angleById(String? angle) => angle == null
      ? null
      : document?.angles.where((a) => a.id == angle).firstOrNull;

  /// The tile on show at the playhead.
  AngleTile? get currentAngle {
    final c = mainClip;
    return c == null ? null : tileOfClip(c);
  }

  /// The label a program clip shows: its scene's (else its angle's).
  String? clipLabel(VideoClip clip) {
    if (!isShow) return null;
    final scene = sceneOf(clip.scene);
    if (scene != null) return scene.label;
    final angle = angleOfMedia(clip.media);
    if (angle != null) return angle.label;
    return null;
  }

  /// The number of a program clip's angle, from 1, or null when it shows no
  /// live angle. Drawn beside the angle's colour (DESIGN.md "Timeline").
  int? clipAngleNumber(VideoClip clip) {
    if (!isShow) return null;
    final angle = angleOfMedia(clip.media);
    if (angle == null) return null;
    final i = document!.angles.indexWhere((a) => a.id == angle.id);
    return i < 0 ? null : i + 1;
  }

  /// The colour a program clip is marked with: its angle's.
  Color? clipTint(VideoClip clip) {
    if (!isShow) return null;
    final angle = angleOfMedia(clip.media);
    if (angle == null) return angleTint(0, live: false);
    final i = document!.angles.indexWhere((a) => a.id == angle.id);
    return angleTint(i);
  }

  static AngleRef _refOf(AngleTile t) =>
      t.angle != null ? AngleRef.angle(t.angle!) : AngleRef.scene(t.scene!);

  /// A digit, 1 to 9: the scene (or angle) with that key.
  Future<void> angleKey(int digit) async {
    if (!isShow) return;
    final t = angleTiles.where((t) => t.key == digit).firstOrNull;
    if (t == null) {
      _say('No scene of this show has the key $digit.');
      return;
    }
    await pickAngle(t);
  }

  /// [t] chosen: while playing, a cut to it at the playhead (a live
  /// re-cut); while paused, the program clip under the playhead switched
  /// to it.
  Future<void> pickAngle(AngleTile t) async {
    final d = document;
    if (d == null || !ready || !d.isShow) return;
    if (t.angle == null && t.scene == null) return;
    if (_playing) {
      final at = _playheadUs;
      final c = d.mainClipAt(at);
      if (c != null && t.same(tileOfClip(c))) return;
      if (c != null && (at - c.startUs < frameUs || c.endUs - at < frameUs)) {
        // On a cut already: switch the clip that starts here instead.
        final target = at - c.startUs < frameUs ? c : d.mainClipAt(c.endUs);
        if (target != null) {
          await send(SwitchAngleCommand(clip: target.id, to: _refOf(t)));
          return;
        }
      }
      await send(CutCommand(atUs: at, to: _refOf(t)));
      return;
    }
    final c = mainClip;
    if (c == null) {
      _say('Put the playhead on the program to switch its angle.');
      return;
    }
    if (t.same(tileOfClip(c))) {
      _say('${t.label} is already on show here.');
      return;
    }
    final reply = await send(SwitchAngleCommand(clip: c.id, to: _refOf(t)));
    if (reply != null) {
      _say(
        'This clip now shows ${t.label}. Play and press a digit to cut '
        'as it plays; ⌘Z undoes.',
      );
    }
  }

  /// ⌥[ (-1) or ⌥] (1): rolls the cut nearest the playhead by a frame.
  Future<void> rollNearest(int frames) async {
    final d = document;
    if (d == null || !d.isShow) return;
    final cut = d.nearestCut(_playheadUs);
    if (cut == null) {
      _say('This show has no cuts to move.');
      return;
    }
    final edge = cut.clampRoll(cut.atUs + frames * frameUs, minUs: frameUs);
    if (edge == cut.atUs) {
      _say('That cut cannot move further that way.');
      return;
    }
    final reply = await send(RollCommand(clip: cut.left.id, edgeUs: edge));
    if (reply == null) return;
    activeCutUs = edge;
    _say('Cut at ${formatTimecode(edge)}. ⌥[ ⌥] move it by a frame.');
  }

  /// "Edit Plan" (⇧⌘P): opens the show's planner.
  Future<void> editPlan() async {
    if (!ready) return;
    if (_playing) await pause();
    try {
      await core.uiRequest(UiAction.showOpen, args: {'id': id});
      _say(
        'The plan is open. Going live again replaces this timeline; ⌘Z brings it back.',
      );
    } on Object catch (e) {
      _say('The planner could not open: $e', error: true);
    }
  }

  static bool _sameAngles(List<VideoAngle> a, List<AngleCell> cells) =>
      a.length == cells.length &&
      [for (var i = 0; i < a.length; i++) a[i].id == cells[i].angle]
          .every((x) => x);

  /// Re-attaches the grid after the angles changed (a new take).
  Future<void> _anglesChanged() async {
    final t = _anglesTexture;
    await _loadShow();
    if (t != null && anglesAttached) {
      try {
        await attachAngles(t);
      } on Object {
        // The old grid stays.
      }
    }
  }
}
