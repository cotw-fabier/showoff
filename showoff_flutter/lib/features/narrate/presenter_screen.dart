import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';
import '../../app/texture_bridge.dart';
import '../../ui/controls.dart';
import '../../ui/theme.dart';
import '../editor/editor_controller.dart';
import '../editor/editor_screen.dart';
import '../editor/editor_tools.dart';
import '../editor/fallback_painter.dart';
import 'narrate_bridge.dart';

/// How a presenter ended.
enum PresenterEnd {
  /// The pass was kept: the timeline is now the pass.
  kept,

  /// Nothing changed (cancelled, or too short to keep).
  discarded,

  /// It could not start or was ended elsewhere.
  failed,
}

/// The narration presenter (wave 20261201002821, goal 3): the storyboard
/// [id]'s slides full screen, presented by the core into a texture, with
/// the slide counter, the elapsed time, the mic level, a countdown, and the
/// still editor's annotation tools drawing live over the slide.
///
/// Keys: `→`, `Space` (and Page Down) next; `←` (Page Up) back; `C` clears
/// the screen; `P` pauses and resumes; `Esc` deselects, else ends the pass
/// and keeps it; `⌘.` ends it and keeps nothing. The tools take their still
/// editor keys, except Pen `⇧P` and Callout `⇧C`.
class PresenterScreen extends ConsumerStatefulWidget {
  /// Creates the presenter.
  const PresenterScreen({
    super.key,
    required this.id,
    required this.onClose,
    this.countdownS = 3,
    this.releaseSession = false,
    this.ticks = true,
  });

  /// The storyboard.
  final String id;

  /// Closes the window; called once the pass has ended, with how.
  final void Function(PresenterEnd end) onClose;

  /// The countdown before the pass starts.
  final int countdownS;

  /// Close the video session when the pass is not kept (no editor window
  /// holds it). A kept pass leaves it open for the editor to show.
  final bool releaseSession;

  /// Whether the elapsed time runs on between the core's states (off in
  /// widget tests, which then settle).
  final bool ticks;

  /// The presenter's picture area, for tests.
  static const canvasKey = ValueKey('presenter.canvas');

  @override
  ConsumerState<PresenterScreen> createState() => _PresenterScreenState();
}

class _PresenterScreenState extends ConsumerState<PresenterScreen> {
  late final CoreApi _core;
  late final TextureBridge _textures;
  late final NarrateCoreBridge _bridge;
  late final PresenterAnnotController _a;
  final _focus = FocusNode(debugLabel: 'presenter');
  StreamSubscription<CoreEvent>? _events;

  VideoState? _video;
  NarrateState? _state;
  int? _texture;
  String? _failure;
  bool _ending = false;
  bool _ended = false;
  int _slideShown = -1;
  int _slideAnnotations = 0;
  MouseCursor _cursor = MouseCursor.defer;
  DateTime _lastDown = DateTime(0);
  Offset _lastDownAt = Offset.zero;
  Timer? _tick;
  DateTime _stateAt = DateTime.now();

  @override
  void initState() {
    super.initState();
    _core = ref.read(coreProvider);
    _textures = ref.read(textureBridgeProvider);
    final styles = ref.read(toolStylesProvider.notifier);
    _bridge = NarrateCoreBridge(
      core: _core,
      session: () => _video?.session ?? 0,
      received: _take,
    );
    _a = PresenterAnnotController(
      bridge: _bridge,
      id: widget.id,
      styles: styles.of,
      onStyleDefault: styles.change,
    )..addListener(_changed);
    _a.setTool(EditorTool.pen);
    _events = _core.events.listen(_onEvent);
    unawaited(_start());
  }

  Future<void> _start() async {
    try {
      final item = await _core.libraryGet(widget.id);
      if (item.kind != CaptureKind.storyboard) {
        return _fail('Only a storyboard can be narrated.');
      }
      final video = await _core.videoOpen(widget.id);
      if (!mounted) return;
      _video = video;
      if (video.document?.slides.isEmpty ?? true) {
        return _fail('This storyboard has no slides yet.');
      }
      final texture = await _textures.create();
      if (!mounted) {
        if (texture.id != null) unawaited(_textures.dispose(texture.id!));
        return;
      }
      if (texture.id == null) {
        return _fail(
          'The presenter cannot show the slides: ${texture.problem}.',
        );
      }
      _texture = texture.id;
      final state = await _core.narrateStart(
        video.session,
        texture.id!,
        countdownS: widget.countdownS,
      );
      if (!mounted) return;
      _take(state);
      if (widget.ticks) {
        _tick = Timer.periodic(const Duration(milliseconds: 250), (_) {
          if (mounted && _live) setState(() {});
        });
      }
    } on CoreException catch (e) {
      _fail(switch (e.code) {
        CoreErrorCode.permissionDenied =>
          'ShowOff may not use the microphone. Allow it in System Settings, '
              'Privacy & Security, Microphone.',
        CoreErrorCode.noMicrophone => 'There is no microphone to record from.',
        CoreErrorCode.busy =>
          'A voiceover or another narration is recording. End it first.',
        CoreErrorCode.notFound =>
          'This storyboard is no longer in the library.',
        _ => 'The narration could not start: ${e.message}',
      });
    }
    _focus.requestFocus();
  }

  void _fail(String why) {
    if (!mounted) return;
    setState(() => _failure = why);
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  void _onEvent(CoreEvent event) {
    final session = _video?.session;
    if (session == null) return;
    switch (event) {
      case NarrateStateChanged(:final state?) when state.session == session:
        _take(state);
      case NarrateStateChanged(state: null) when _state != null && !_ending:
        // Ended elsewhere (the editor closed, the capture was deleted).
        _finish(PresenterEnd.failed);
      case VideoClosed(session: final s) when s == session:
        _finish(PresenterEnd.failed);
      default:
        break;
    }
  }

  /// Takes a pass state from a reply or an event.
  void _take(NarrateState state) {
    if (!mounted) return;
    final slideChanged = state.slide != _slideShown;
    final cleared = state.annotations == 0 && _slideAnnotations > 0;
    _state = state;
    _stateAt = DateTime.now();
    _slideAnnotations = state.annotations;
    if (slideChanged || cleared) {
      _slideShown = state.slide;
      final (w, h) = _slideSize(state.slide);
      _bridge.reset(w, h);
      _a
        ..select(null)
        ..sync(_bridge.stateNow());
    }
    // `→` on the last slide ended it (a stop or cancel of ours says itself).
    if (state.state == NarratePhase.stopping && !_ending) {
      _finish(PresenterEnd.kept);
    }
    setState(() {});
  }

  VideoClip? _slide(int index) {
    final slides = _video?.document?.slides ?? const <VideoClip>[];
    return index >= 0 && index < slides.length ? slides[index] : null;
  }

  (int, int) _slideSize(int index) {
    final doc = _video?.document;
    final clip = _slide(index);
    final m = clip == null ? null : doc?.mediaOf(clip.media);
    return (
      m?.widthPx ?? doc?.outputWidthPx ?? 1,
      m?.heightPx ?? doc?.outputHeightPx ?? 1,
    );
  }

  bool get _live => _state?.state == NarratePhase.live;
  bool get _paused => _state?.state == NarratePhase.paused;
  bool get _counting => _state?.state == NarratePhase.countdown;

  Future<void> _call(Future<Object?> Function(int session) op) async {
    final session = _video?.session;
    if (session == null || _ending) return;
    try {
      final reply = await op(session);
      if (reply is NarrateState) _take(reply);
    } on CoreException catch (e) {
      if (mounted) setState(() => _a.notice = e.message);
    }
  }

  Future<void> _next() => _call(_core.narrateNext);
  Future<void> _prev() => _call(_core.narratePrev);
  Future<void> _clear() => _call(_core.narrateClear);
  Future<void> _togglePause() =>
      _call(_paused ? _core.narrateResume : _core.narratePause);

  /// Ends the pass: kept with [keep], else discarded.
  Future<void> _end({required bool keep}) async {
    final session = _video?.session;
    if (session == null || _ending) {
      if (session == null) widget.onClose(PresenterEnd.failed);
      return;
    }
    _ending = true;
    setState(() {});
    var end = PresenterEnd.discarded;
    try {
      final before = _video!.revision;
      final reply = keep && !_counting
          ? await _core.narrateStop(session)
          : await _core.narrateCancel(session);
      if (keep && reply.revision != before) end = PresenterEnd.kept;
    } on CoreException {
      end = PresenterEnd.failed;
    }
    _finish(end);
  }

  void _finish(PresenterEnd end) {
    if (_ended) return;
    _ended = true;
    _ending = true;
    final session = _video?.session;
    if (widget.releaseSession && end != PresenterEnd.kept && session != null) {
      unawaited(_core.videoClose(session).then<void>((_) {}, onError: (_) {}));
    }
    // Out of the build that may have called it.
    scheduleMicrotask(() => widget.onClose(end));
  }

  @override
  void dispose() {
    _tick?.cancel();
    unawaited(_events?.cancel());
    final session = _video?.session;
    // A window closed some other way ends the pass, keeping it.
    if (!_ending && session != null && _state != null) {
      unawaited(
        (_counting ? _core.narrateCancel(session) : _core.narrateStop(session))
            .then<void>((_) {}, onError: (_) {}),
      );
    }
    final texture = _texture;
    if (texture != null) unawaited(_textures.dispose(texture));
    _a
      ..removeListener(_changed)
      ..dispose();
    _focus.dispose();
    super.dispose();
  }

  // Keys.

  bool get _typing {
    final context = FocusManager.instance.primaryFocus?.context;
    if (context == null) return false;
    return context.widget is EditableText ||
        context.findAncestorWidgetOfExactType<EditableText>() != null;
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent || _typing) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    final key = event.logicalKey;
    final shift = keys.isShiftPressed;
    if (keys.isControlPressed || keys.isAltPressed) {
      return KeyEventResult.ignored;
    }
    if (keys.isMetaPressed) {
      if (key == LogicalKeyboardKey.period) {
        unawaited(_end(keep: false));
        return KeyEventResult.handled;
      }
      return KeyEventResult.ignored;
    }
    if (event is KeyRepeatEvent) return KeyEventResult.ignored;
    if (_failure != null) {
      if (key == LogicalKeyboardKey.escape) widget.onClose(PresenterEnd.failed);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.escape) {
      if (_a.dragging) return KeyEventResult.handled;
      if (_a.selected != null) {
        _a.select(null);
      } else {
        unawaited(_end(keep: true));
      }
      return KeyEventResult.handled;
    }
    if (_counting || _state == null) return KeyEventResult.handled;
    switch (key) {
      case LogicalKeyboardKey.arrowRight ||
          LogicalKeyboardKey.space ||
          LogicalKeyboardKey.pageDown:
        unawaited(_next());
      case LogicalKeyboardKey.arrowLeft || LogicalKeyboardKey.pageUp:
        unawaited(_prev());
      case LogicalKeyboardKey.keyC when !shift:
        unawaited(_clear());
      case LogicalKeyboardKey.keyP when !shift:
        unawaited(_togglePause());
      case LogicalKeyboardKey.backspace || LogicalKeyboardKey.delete:
        unawaited(_a.deleteSelected());
      case LogicalKeyboardKey.enter || LogicalKeyboardKey.numpadEnter:
        _a.editSelectedText();
      default:
        final tool = presenterTools
            .where((t) => t.key == key && presenterToolShift(t) == shift)
            .firstOrNull;
        if (tool == null) return KeyEventResult.ignored;
        _a.setTool(tool);
    }
    return KeyEventResult.handled;
  }

  // Pointer.

  void _down(PointerDownEvent e) {
    if (e.buttons != kPrimaryButton) return;
    _focus.requestFocus();
    if (!_live && !_paused) return;
    final now = DateTime.now();
    final double =
        now.difference(_lastDown) < kDoubleTapTimeout &&
        (e.localPosition - _lastDownAt).distance < kDoubleTapSlop;
    _lastDown = now;
    _lastDownAt = e.localPosition;
    unawaited(_a.pointerDown(e.localPosition, doubleClick: double));
  }

  void _hover(PointerHoverEvent e) {
    final cursor = switch (_a.handleAt(e.localPosition)) {
      Handle.topLeft ||
      Handle.bottomRight => SystemMouseCursors.resizeUpLeftDownRight,
      Handle.topRight ||
      Handle.bottomLeft => SystemMouseCursors.resizeUpRightDownLeft,
      Handle.top || Handle.bottom => SystemMouseCursors.resizeUpDown,
      Handle.left || Handle.right => SystemMouseCursors.resizeLeftRight,
      Handle.from || Handle.to || Handle.tip => SystemMouseCursors.move,
      null when _a.tool == EditorTool.text => SystemMouseCursors.text,
      null when _a.tool.draws => SystemMouseCursors.precise,
      null => MouseCursor.defer,
    };
    if (cursor != _cursor) setState(() => _cursor = cursor);
  }

  // Layout.

  /// The output's rectangle on a screen of [size].
  Rect _outputOn(Size size) {
    final doc = _video?.document;
    final ow = doc?.outputWidthPx ?? 16, oh = doc?.outputHeightPx ?? 9;
    final s = (size.width / ow) < (size.height / oh)
        ? size.width / ow
        : size.height / oh;
    final w = ow * s, h = oh * s;
    return Rect.fromLTWH((size.width - w) / 2, (size.height - h) / 2, w, h);
  }

  EditorView _placement(Rect out) {
    final doc = _video?.document;
    final clip = _slide(_state?.slide ?? 0);
    final (mw, mh) = _slideSize(_state?.slide ?? 0);
    final ow = doc?.outputWidthPx ?? mw, oh = doc?.outputHeightPx ?? mh;
    final r = slideRect(ow, oh, mw, mh, fill: clip?.fill ?? false);
    final s = out.width / ow;
    return EditorView(
      s * r.width / mw,
      out.topLeft + Offset(r.left * s, r.top * s),
      PixelRect(0, 0, mw.toDouble(), mh.toDouble()),
    );
  }

  /// The elapsed time, run on locally between the core's once-a-second
  /// states while live.
  int get _elapsedMs {
    final s = _state;
    if (s == null) return 0;
    if (s.state != NarratePhase.live || !widget.ticks) return s.elapsedMs;
    final since = DateTime.now().difference(_stateAt).inMilliseconds;
    return s.elapsedMs + since.clamp(0, 1000);
  }

  @override
  Widget build(BuildContext context) {
    _a.devicePixelRatio = MediaQuery.devicePixelRatioOf(context);
    return Focus(
      focusNode: _focus,
      autofocus: true,
      onKeyEvent: _onKey,
      child: ColoredBox(
        color: ShowOffPalette.mediaBlack,
        child: _failure != null ? _failed() : _presenter(),
      ),
    );
  }

  Widget _failed() => Center(
    child: Column(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(
          _failure!,
          textAlign: TextAlign.center,
          style: const TextStyle(
            color: ShowOffPalette.floatText,
            fontSize: ShowOffFontSize.heading,
          ),
        ),
        const SizedBox(height: 16),
        const PresenterHint(keys: 'Esc', label: 'Close'),
      ],
    ),
  );

  Widget _presenter() {
    return LayoutBuilder(
      builder: (context, constraints) {
        final out = _outputOn(constraints.biggest);
        final view = _placement(out);
        _a.placement = view;
        final state = _state;
        return Stack(
          fit: StackFit.expand,
          children: [
            Listener(
              key: PresenterScreen.canvasKey,
              onPointerDown: _down,
              onPointerMove: (e) => _a.pointerMove(
                e.localPosition,
                constrain: HardwareKeyboard.instance.isShiftPressed,
              ),
              onPointerUp: (e) => unawaited(_a.pointerUp(e.localPosition)),
              onPointerCancel: (e) => unawaited(_a.pointerUp(e.localPosition)),
              onPointerHover: _hover,
              child: MouseRegion(
                cursor: _cursor,
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    if (_texture != null)
                      Positioned.fromRect(
                        rect: out,
                        child: Texture(
                          textureId: _texture!,
                          filterQuality: FilterQuality.medium,
                        ),
                      ),
                    ClipRect(
                      clipper: _RectClipper(out),
                      child: CustomPaint(
                        painter: FallbackPainter(
                          view: view,
                          // The core draws what it has; only the shape
                          // being drawn is shown here until it arrives.
                          objects: const [],
                          stepNumbers: _a.state?.stepNumbers ?? const {},
                          replaced: null,
                          drawing: _a.drawingShape,
                        ),
                      ),
                    ),
                    ClipRect(
                      clipper: _RectClipper(out),
                      child: CustomPaint(
                        painter: EditorChromePainter(
                          c: _a,
                          view: view,
                          colors: context.colors,
                        ),
                      ),
                    ),
                    if (_a.textEdit != null)
                      EditorInlineText(
                        key: ValueKey(_a.textEdit),
                        edit: _a.textEdit!,
                        view: view,
                        onDone: (text) {
                          unawaited(_a.commitText(text));
                          _focus.requestFocus();
                        },
                      ),
                  ],
                ),
              ),
            ),
            if (state != null && state.state == NarratePhase.countdown)
              PresenterCountdown(
                seconds: ((state.countdownMs ?? 0) + 999) ~/ 1000,
              ),
            if (state == null && _failure == null)
              const Center(
                child: Text(
                  'Getting ready…',
                  style: TextStyle(
                    color: ShowOffPalette.floatSecondary,
                    fontSize: ShowOffFontSize.heading,
                  ),
                ),
              ),
            if (_paused)
              const Center(
                child: PresenterBadge(
                  text: 'Paused  ·  P to go on',
                  large: true,
                ),
              ),
            Positioned(
              left: 16,
              right: 16,
              top: 14,
              child: ExcludeFocus(child: _topBar(state)),
            ),
            Positioned(
              left: 0,
              right: 0,
              bottom: 14,
              child: ExcludeFocus(child: _bottomBar()),
            ),
          ],
        );
      },
    );
  }

  Widget _topBar(NarrateState? s) {
    final slide = s == null ? '' : 'Slide ${s.slide + 1} of ${s.slides}';
    final rec = switch (s?.state) {
      NarratePhase.live => 'Recording',
      NarratePhase.paused => 'Paused',
      NarratePhase.countdown => 'Starting',
      NarratePhase.stopping => 'Finishing',
      null => '',
    };
    return Row(
      children: [
        PresenterBadge(key: const ValueKey('presenter.slide'), text: slide),
        const SizedBox(width: 8),
        PresenterBadge(
          key: const ValueKey('presenter.elapsed'),
          text: formatElapsed(_elapsedMs),
          dot: s?.state == NarratePhase.live
              ? ShowOffPalette.recordingRed
              : null,
          semantics: '$rec, ${formatElapsed(_elapsedMs)}',
        ),
        const SizedBox(width: 8),
        PresenterLevelMeter(dbfs: s?.levelDbfs, active: _live),
        const Spacer(),
        if (_a.notice != null) PresenterBadge(text: _a.notice!),
      ],
    );
  }

  Widget _bottomBar() {
    return Center(
      child: FittedBox(
        fit: BoxFit.scaleDown,
        child: DecoratedBox(
          decoration: floatPanelDecoration(context.colors),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                for (final tool in presenterTools)
                  EditorToolButton(
                    tool: tool,
                    selected: _a.tool == tool,
                    keyLabel: presenterToolKey(tool),
                    onFloat: true,
                    onTap: () {
                      _a.setTool(tool);
                      _focus.requestFocus();
                    },
                  ),
                const SizedBox(width: 14),
                const PresenterHint(keys: '←  →', label: 'Slides'),
                const PresenterHint(keys: 'C', label: 'Clear'),
                PresenterHint(keys: 'P', label: _paused ? 'Resume' : 'Pause'),
                const PresenterHint(keys: 'Esc', label: 'End'),
                const PresenterHint(keys: '⌘.', label: 'Discard'),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _RectClipper extends CustomClipper<Rect> {
  const _RectClipper(this.rect);

  final Rect rect;

  @override
  Rect getClip(Size size) => rect;

  @override
  bool shouldReclip(_RectClipper old) => old.rect != rect;
}

/// A dark pill of text over the slide (the stage uses it too).
class PresenterBadge extends StatelessWidget {
  const PresenterBadge({
    super.key,
    required this.text,
    this.dot,
    this.large = false,
    this.semantics,
  });

  final String text;
  final Color? dot;
  final bool large;
  final String? semantics;

  @override
  Widget build(BuildContext context) {
    if (text.isEmpty) return const SizedBox.shrink();
    return Semantics(
      label: semantics ?? text,
      child: ExcludeSemantics(
        child: DecoratedBox(
          decoration: floatPanelDecoration(context.colors),
          child: Padding(
            padding: EdgeInsets.symmetric(
              horizontal: large ? 20 : 10,
              vertical: large ? 12 : 5,
            ),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (dot != null) ...[
                  Container(
                    width: 8,
                    height: 8,
                    decoration: BoxDecoration(
                      color: dot,
                      shape: BoxShape.circle,
                    ),
                  ),
                  const SizedBox(width: 7),
                ],
                Text(
                  text,
                  style: TextStyle(
                    color: ShowOffPalette.floatText,
                    fontSize: large
                        ? StageFontSize.badge
                        : ShowOffFontSize.body,
                    fontFeatures: const [FontFeature.tabularFigures()],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// A key and what it does, in the presenter's bar.
class PresenterHint extends StatelessWidget {
  const PresenterHint({super.key, required this.keys, required this.label});

  final String keys;
  final String label;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(left: 10),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Keycap(
            keys,
            color: ShowOffPalette.floatSecondary,
            borderColor: context.colors.floatBorder,
          ),
          const SizedBox(width: 4),
          Text(
            label,
            style: const TextStyle(
              color: ShowOffPalette.floatSecondary,
              fontSize: ShowOffFontSize.caption,
            ),
          ),
        ],
      ),
    );
  }
}

/// The microphone's level, -60 to 0 dBFS.
class PresenterLevelMeter extends StatelessWidget {
  const PresenterLevelMeter({
    super.key,
    required this.dbfs,
    required this.active,
  });

  final double? dbfs;
  final bool active;

  @override
  Widget build(BuildContext context) {
    final level = dbfs == null || !active
        ? 0.0
        : ((dbfs! + 60) / 60).clamp(0.0, 1.0);
    final color = level > 0.9
        ? ShowOffPalette.meterClip
        : level > 0.7
        ? ShowOffPalette.meterHot
        : ShowOffPalette.meterOk;
    return Semantics(
      label: dbfs == null
          ? 'Microphone level unknown'
          : 'Microphone level ${dbfs!.round()} dB',
      child: Container(
        key: const ValueKey('presenter.level'),
        width: 90,
        height: 8,
        decoration: BoxDecoration(
          color: context.colors.floatBg,
          border: Border.all(color: context.colors.floatBorder),
          borderRadius: BorderRadius.circular(ShowOffRadius.xs),
        ),
        alignment: Alignment.centerLeft,
        child: FractionallySizedBox(
          widthFactor: level,
          child: Container(
            decoration: BoxDecoration(
              color: color,
              borderRadius: BorderRadius.circular(ShowOffRadius.xs),
            ),
          ),
        ),
      ),
    );
  }
}

/// The big number before the pass starts.
class PresenterCountdown extends StatelessWidget {
  const PresenterCountdown({super.key, required this.seconds});

  final int seconds;

  @override
  Widget build(BuildContext context) {
    return Center(
      child: Container(
        key: const ValueKey('presenter.countdown'),
        width: 180,
        height: 180,
        decoration: BoxDecoration(
          color: context.colors.floatBg,
          border: Border.all(color: context.colors.floatBorder),
          shape: BoxShape.circle,
        ),
        alignment: Alignment.center,
        child: Text(
          seconds <= 0 ? '' : '$seconds',
          style: const TextStyle(
            color: ShowOffPalette.floatText,
            fontSize: StageFontSize.countdown,
            fontWeight: FontWeight.w300,
          ),
        ),
      ),
    );
  }
}
