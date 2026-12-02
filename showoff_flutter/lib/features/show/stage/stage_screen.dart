import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../../app/core_provider.dart';
import '../../../app/texture_bridge.dart';
import '../../../ui/controls.dart';
import '../../../ui/icons.dart';
import '../../../ui/theme.dart';
import '../../editor/editor_controller.dart';
import '../../editor/editor_screen.dart';
import '../../editor/editor_tools.dart';
import '../../editor/fallback_painter.dart';
import '../../narrate/narrate_bridge.dart';
import '../../narrate/presenter_screen.dart';

/// How a stage ended.
enum StageEnd {
  /// The show was stopped here and recorded: open the editor.
  recorded,

  /// Cancelled: nothing recorded, the plan kept.
  cancelled,

  /// It could not start, or it ended elsewhere (the HUD, the menu bar),
  /// which opens the editor itself.
  ended,
}

/// The stage of a live show (wave 20261201054417, goal 2): slide and clip
/// scenes full screen, presented by the core into a texture, with the
/// narrate tools drawing live over them. For a live scene Swift orders this
/// window out (decision 8); it never orders itself.
///
/// Keys: `1`–`9` the scene with that key, `→` / `←` next and back, `C`
/// clears the drawings, `P` pauses and resumes, `Esc` deselects, else asks
/// to stop (during the countdown it cancels). The tools take their still
/// editor keys, except Pen `⇧P` and Callout `⇧C`.
class StageScreen extends ConsumerStatefulWidget {
  /// Creates the stage.
  const StageScreen({
    super.key,
    required this.id,
    required this.onClose,
    this.countdownS,
    this.scene,
    this.ticks = true,
  });

  /// The show.
  final String id;

  /// Closes the window; called once the show has ended, with how and (when
  /// recorded) the result.
  final void Function(StageEnd end, ShowResult? result) onClose;

  /// The countdown; null for the setting.
  final int? countdownS;

  /// The scene to start on; null for the first.
  final String? scene;

  /// Whether the elapsed time runs on between the core's states.
  final bool ticks;

  /// The stage's picture area, for tests.
  static const canvasKey = ValueKey('stage.canvas');

  @override
  ConsumerState<StageScreen> createState() => _StageScreenState();
}

class _StageScreenState extends ConsumerState<StageScreen> {
  late final CoreApi _core;
  late final TextureBridge _textures;
  late final NarrateCoreBridge _bridge;
  late final PresenterAnnotController _a;
  final _focus = FocusNode(debugLabel: 'stage');
  StreamSubscription<CoreEvent>? _events;

  ShowPlan? _plan;
  ShowState? _state;
  int? _texture;
  String? _failure;
  bool _asking = false;
  bool _ending = false;
  bool _ended = false;
  String _sceneShown = '';
  int _annotations = 0;
  MouseCursor _cursor = MouseCursor.defer;
  DateTime _lastDown = DateTime(0);
  Offset _lastDownAt = Offset.zero;
  Timer? _tick;
  DateTime _stateAt = DateTime.now();
  String? _notice;

  @override
  void initState() {
    super.initState();
    _core = ref.read(coreProvider);
    _textures = ref.read(textureBridgeProvider);
    final styles = ref.read(toolStylesProvider.notifier);
    _bridge = NarrateCoreBridge(
      core: _core,
      session: () => _state?.show ?? 0,
      received: (_) {},
      annot: (command, gesture) async {
        final show = _state?.show;
        if (show == null) return const [];
        final reply = await _core.showAnnot(show, command, gesture: gesture);
        _take(reply.state);
        return reply.touched;
      },
      hitTest: (point, tolerance) async {
        final show = _state?.show;
        if (show == null) return const [];
        return _core.showHitTest(show, point, tolerance: tolerance);
      },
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
      final info = await _core.showGet(widget.id);
      if (!mounted) return;
      _plan = info.plan;
      if (info.plan.scenes.isEmpty) {
        return _fail('This show has no scenes yet. Add some in its plan.');
      }
      final texture = await _textures.create();
      if (!mounted) {
        if (texture.id != null) unawaited(_textures.dispose(texture.id!));
        return;
      }
      if (texture.id == null) {
        return _fail('The stage cannot show the scenes: ${texture.problem}.');
      }
      _texture = texture.id;
      final state = await _core.showStart(
        widget.id,
        texture.id!,
        countdownS: widget.countdownS,
        scene: widget.scene,
      );
      if (!mounted) return;
      _take(state);
      if (widget.ticks) {
        _tick = Timer.periodic(const Duration(milliseconds: 250), (_) {
          if (mounted && _live) setState(() {});
        });
      }
    } on CoreException catch (e) {
      _fail(stageProblem(e));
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
    switch (event) {
      case ShowStateChanged(:final state?) when state.id == widget.id:
        if (_state == null || state.show == _state!.show) _take(state);
      case ShowStateChanged(state: null) when _state != null && !_ending:
        // Stopped elsewhere: the HUD or the menu bar asks for the editor.
        _finish(StageEnd.ended, null);
      default:
        break;
    }
  }

  void _take(ShowState state) {
    if (!mounted) return;
    final sceneChanged = state.scene != _sceneShown;
    final cleared = state.annotations == 0 && _annotations > 0;
    _state = state;
    _stateAt = DateTime.now();
    _annotations = state.annotations;
    if (sceneChanged || cleared) {
      _sceneShown = state.scene;
      final (w, h) = _sceneSize(state.scene);
      _bridge.reset(w, h);
      _a
        ..select(null)
        ..sync(_bridge.stateNow());
    }
    setState(() {});
  }

  Scene? get _scene => _plan?.scene(_state?.scene ?? '');

  (int, int) _sceneSize(String id) {
    final plan = _plan;
    final m = switch (plan?.scene(id)?.source) {
      SlideSceneSource(:final media) || ClipSceneSource(:final media) => media,
      _ => null,
    };
    return (
      m?.widthPx ?? plan?.output.width ?? 1,
      m?.heightPx ?? plan?.output.height ?? 1,
    );
  }

  bool get _live => _state?.state == ShowPhase.live;
  bool get _paused => _state?.state == ShowPhase.paused;
  bool get _counting => _state?.state == ShowPhase.countdown;
  bool get _onLiveScene => _state?.isLive ?? false;

  Future<void> _call(Future<ShowState> Function(int show) op) async {
    final show = _state?.show;
    if (show == null || _ending) return;
    try {
      _take(await op(show));
    } on CoreException catch (e) {
      if (mounted) setState(() => _notice = e.message);
    }
  }

  /// The host time of [event] in ns, for the cut's stamp: the engine's key
  /// timestamps are the event's own (mach host time), in microseconds.
  static int? _hostNs(KeyEvent event) {
    final us = event.timeStamp.inMicroseconds;
    return us > 0 ? us * 1000 : null;
  }

  Future<void> _switchKey(int key, int? hostNs) async {
    final scene = _plan?.sceneForKey(key);
    if (scene == null) {
      setState(() => _notice = 'No scene has the key $key.');
      return;
    }
    await _call((show) => _core.showSwitch(show, scene.id, hostNs: hostNs));
  }

  /// Stops the show and records it.
  Future<void> _stop() async {
    final show = _state?.show;
    if (show == null || _ending) return;
    if (_counting) return _cancel();
    _ending = true;
    setState(() => _asking = false);
    try {
      final result = await _core.showStop(show);
      _finish(StageEnd.recorded, result);
    } on CoreException catch (e) {
      _ending = false;
      if (mounted) setState(() => _notice = 'Could not stop: ${e.message}');
    }
  }

  /// Ends the show and keeps nothing.
  Future<void> _cancel() async {
    final show = _state?.show;
    if (show == null || _ending) {
      if (show == null) _finish(StageEnd.cancelled, null);
      return;
    }
    _ending = true;
    setState(() => _asking = false);
    try {
      await _core.showCancel(show);
    } on CoreException {
      // Gone already.
    }
    _finish(StageEnd.cancelled, null);
  }

  void _finish(StageEnd end, ShowResult? result) {
    if (_ended) return;
    _ended = true;
    _ending = true;
    scheduleMicrotask(() => widget.onClose(end, result));
  }

  @override
  void dispose() {
    _tick?.cancel();
    unawaited(_events?.cancel());
    final show = _state?.show;
    // A window closed some other way stops the show, keeping it.
    if (!_ending && show != null) {
      unawaited(
        (_counting ? _core.showCancel(show) : _core.showStop(show)).then<void>(
          (_) {},
          onError: (_) {},
        ),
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

  static final _digits = {
    LogicalKeyboardKey.digit1: 1,
    LogicalKeyboardKey.digit2: 2,
    LogicalKeyboardKey.digit3: 3,
    LogicalKeyboardKey.digit4: 4,
    LogicalKeyboardKey.digit5: 5,
    LogicalKeyboardKey.digit6: 6,
    LogicalKeyboardKey.digit7: 7,
    LogicalKeyboardKey.digit8: 8,
    LogicalKeyboardKey.digit9: 9,
    LogicalKeyboardKey.numpad1: 1,
    LogicalKeyboardKey.numpad2: 2,
    LogicalKeyboardKey.numpad3: 3,
    LogicalKeyboardKey.numpad4: 4,
    LogicalKeyboardKey.numpad5: 5,
    LogicalKeyboardKey.numpad6: 6,
    LogicalKeyboardKey.numpad7: 7,
    LogicalKeyboardKey.numpad8: 8,
    LogicalKeyboardKey.numpad9: 9,
  };

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent || _typing) return KeyEventResult.ignored;
    final keys = HardwareKeyboard.instance;
    final key = event.logicalKey;
    final shift = keys.isShiftPressed;
    if (keys.isControlPressed || keys.isAltPressed || keys.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    if (event is KeyRepeatEvent) return KeyEventResult.ignored;
    if (_failure != null) {
      if (key == LogicalKeyboardKey.escape) {
        widget.onClose(StageEnd.ended, null);
      }
      return KeyEventResult.handled;
    }
    if (_asking) {
      switch (key) {
        case LogicalKeyboardKey.enter || LogicalKeyboardKey.numpadEnter:
          unawaited(_stop());
        case LogicalKeyboardKey.backspace || LogicalKeyboardKey.delete:
          unawaited(_cancel());
        case LogicalKeyboardKey.escape:
          setState(() => _asking = false);
      }
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.escape) {
      if (_a.dragging) return KeyEventResult.handled;
      if (_a.selected != null) {
        _a.select(null);
      } else if (_counting) {
        unawaited(_cancel());
      } else if (_state != null) {
        setState(() => _asking = true);
      }
      return KeyEventResult.handled;
    }
    if (_state == null) return KeyEventResult.handled;
    if (_digits[key] case final digit?) {
      unawaited(_switchKey(digit, _hostNs(event)));
      return KeyEventResult.handled;
    }
    switch (key) {
      case LogicalKeyboardKey.arrowRight ||
          LogicalKeyboardKey.space ||
          LogicalKeyboardKey.pageDown:
        final at = _hostNs(event);
        unawaited(_call((show) => _core.showNext(show, hostNs: at)));
      case LogicalKeyboardKey.arrowLeft || LogicalKeyboardKey.pageUp:
        final at = _hostNs(event);
        unawaited(_call((show) => _core.showPrev(show, hostNs: at)));
      case LogicalKeyboardKey.keyC when !shift:
        if (!_counting && !_onLiveScene) unawaited(_call(_core.showClear));
      case LogicalKeyboardKey.keyP when !shift:
        if (!_counting) {
          unawaited(_call(_paused ? _core.showResume : _core.showPause));
        }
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

  bool get _canDraw => (_live || _paused) && !_onLiveScene && !_asking;

  void _down(PointerDownEvent e) {
    if (e.buttons != kPrimaryButton) return;
    _focus.requestFocus();
    if (!_canDraw) return;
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

  Rect _outputOn(Size size) {
    final out = _plan?.output;
    final ow = out?.width ?? 16, oh = out?.height ?? 9;
    final s = (size.width / ow) < (size.height / oh)
        ? size.width / ow
        : size.height / oh;
    final w = ow * s, h = oh * s;
    return Rect.fromLTWH((size.width - w) / 2, (size.height - h) / 2, w, h);
  }

  EditorView _placement(Rect out) {
    final plan = _plan;
    final (mw, mh) = _sceneSize(_state?.scene ?? '');
    final ow = plan?.output.width ?? mw, oh = plan?.output.height ?? mh;
    final r = slideRect(ow, oh, mw, mh, fill: _scene?.fill ?? false);
    final s = out.width / ow;
    return EditorView(
      s * r.width / mw,
      out.topLeft + Offset(r.left * s, r.top * s),
      PixelRect(0, 0, mw.toDouble(), mh.toDouble()),
    );
  }

  int get _elapsedMs {
    final s = _state;
    if (s == null) return 0;
    if (s.state != ShowPhase.live || !widget.ticks) return s.elapsedMs;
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
        color: _plan == null
            ? ShowOffPalette.mediaBlack
            : Color(_plan!.background.argb),
        child: _failure != null ? _failed() : _stage(),
      ),
    );
  }

  Widget _failed() => ColoredBox(
    color: ShowOffPalette.mediaBlack,
    child: Center(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 40),
            child: Text(
              _failure!,
              key: const ValueKey('stage.failure'),
              textAlign: TextAlign.center,
              style: const TextStyle(
                color: ShowOffPalette.floatText,
                fontSize: ShowOffFontSize.heading,
              ),
            ),
          ),
          const SizedBox(height: 16),
          const PresenterHint(keys: 'Esc', label: 'Close'),
        ],
      ),
    ),
  );

  Widget _stage() {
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
              key: StageScreen.canvasKey,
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
            if (state != null && _onLiveScene && !_counting)
              Center(
                child: PresenterBadge(
                  key: const ValueKey('stage.live'),
                  text:
                      'Live: ${_scene?.label ?? state.scene}  ·  '
                      'the stage is hidden while it is on',
                  large: true,
                ),
              ),
            if (state != null && _counting)
              PresenterCountdown(
                key: const ValueKey('stage.countdown'),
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
            if (_paused && !_asking)
              const Center(
                child: PresenterBadge(
                  text: 'Paused  ·  P to go on',
                  large: true,
                ),
              ),
            if (_asking) Center(child: _askStop()),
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

  Widget _askStop() => DecoratedBox(
    key: const ValueKey('stage.ask'),
    decoration: floatPanelDecoration(context.colors),
    child: const Padding(
      padding: EdgeInsets.symmetric(horizontal: 28, vertical: 20),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(
            'Stop the show?',
            style: TextStyle(
              color: ShowOffPalette.floatText,
              fontSize: StageFontSize.badge,
            ),
          ),
          SizedBox(height: 14),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              PresenterHint(keys: 'Return', label: 'Stop and edit'),
              PresenterHint(keys: '⌫', label: 'Discard the take'),
              PresenterHint(keys: 'Esc', label: 'Keep going'),
            ],
          ),
        ],
      ),
    ),
  );

  Widget _topBar(ShowState? s) {
    final scene = s == null
        ? ''
        : 'Scene ${s.sceneIndex + 1} of ${s.scenes}'
              '${_scene == null ? '' : ': ${_scene!.label}'}';
    final rec = switch (s?.state) {
      ShowPhase.live => 'Live',
      ShowPhase.paused => 'Paused',
      ShowPhase.countdown => 'Starting',
      ShowPhase.stopping => 'Building the edit',
      null => '',
    };
    final dropped = s?.sources.fold(0, (n, x) => n + x.dropped) ?? 0;
    final lost = [
      for (final x in s?.sources ?? const <ShowSourceStatus>[])
        if (!x.ok) x.label,
    ];
    final failed = s?.hotkeysFailed ?? const <String>[];
    return Row(
      children: [
        PresenterBadge(key: const ValueKey('stage.scene'), text: scene),
        const SizedBox(width: 8),
        PresenterBadge(
          key: const ValueKey('stage.elapsed'),
          text: formatElapsed(_elapsedMs),
          dot: s?.state == ShowPhase.live ? ShowOffPalette.recordingRed : null,
          semantics: '$rec, ${formatElapsed(_elapsedMs)}',
        ),
        const SizedBox(width: 8),
        PresenterLevelMeter(dbfs: s?.levelDbfs, active: _live),
        if (dropped > 0) ...[
          const SizedBox(width: 8),
          PresenterBadge(text: '$dropped dropped'),
        ],
        const Spacer(),
        if (lost.isNotEmpty)
          PresenterBadge(
            key: const ValueKey('stage.lost'),
            text: 'Stopped recording: ${lost.join(', ')}',
          ),
        if (failed.isNotEmpty)
          PresenterBadge(
            key: const ValueKey('stage.hotkeys'),
            text: 'Taken by another app: ${failed.join(', ')}',
          ),
        if ((_notice ?? _a.notice) case final n?) PresenterBadge(text: n),
      ],
    );
  }

  Widget _bottomBar() {
    final plan = _plan;
    final current = _state?.scene;
    return Center(
      child: FittedBox(
        fit: BoxFit.scaleDown,
        child: DecoratedBox(
          decoration: floatPanelDecoration(context.colors),
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                if (plan != null)
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      for (final scene in plan.scenes)
                        Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 4),
                          child: _SceneChip(
                            key: ValueKey('stage.scene ${scene.id}'),
                            scene: scene,
                            on: scene.id == current,
                          ),
                        ),
                    ],
                  ),
                const SizedBox(height: 6),
                Row(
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
                    const PresenterHint(keys: '1–9', label: 'Scene'),
                    const PresenterHint(keys: '←  →', label: 'Back, next'),
                    const PresenterHint(keys: 'C', label: 'Clear'),
                    PresenterHint(
                      keys: 'P',
                      label: _paused ? 'Resume' : 'Pause',
                    ),
                    const PresenterHint(keys: 'Esc', label: 'Stop'),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// What the stage says when a show cannot start.
String stageProblem(CoreException e) => switch (e.code) {
  CoreErrorCode.sourceUnavailable =>
    'A live scene cannot be shown: ${e.message}. Pick it again in the plan.',
  CoreErrorCode.tooManySources =>
    'This show records too many live sources at once (${e.message}).',
  CoreErrorCode.permissionDenied =>
    'ShowOff may not record the screen or the microphone. Allow it in '
        'System Settings, Privacy & Security.',
  CoreErrorCode.busy =>
    'A recording, a narration or another show is running. End it first.',
  CoreErrorCode.notFound => 'This show is no longer in the library.',
  CoreErrorCode.diskFull => 'There is not enough free disk space to record.',
  _ => 'The show could not start: ${e.message}',
};

/// A scene in the stage's bar: its key, its kind and label, lit when on.
class _SceneChip extends StatelessWidget {
  const _SceneChip({super.key, required this.scene, required this.on});

  final Scene scene;
  final bool on;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Semantics(
      selected: on,
      label: '${scene.label}${scene.key == null ? '' : ', key ${scene.key}'}',
      child: ExcludeSemantics(
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
          decoration: BoxDecoration(
            // Red: this scene is the one on air (the Red Means Live Rule).
            color: on ? c.recording : c.floatHover,
            borderRadius: BorderRadius.circular(ShowOffRadius.sm),
          ),
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (scene.key != null) ...[
                Keycap(
                  '${scene.key}',
                  color: c.floatText,
                  borderColor: c.floatBorder,
                ),
                const SizedBox(width: 5),
              ],
              Icon(sceneIcon(scene.kind), size: 13, color: c.floatText),
              const SizedBox(width: 4),
              Text(
                scene.label,
                style: TextStyle(
                  color: c.floatText,
                  fontSize: ShowOffFontSize.body,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The icon of a scene kind.
IconData sceneIcon(SceneKind kind) => switch (kind) {
  SceneKind.slide => ShowOffIcons.image,
  SceneKind.clip => ShowOffIcons.clip,
  SceneKind.display => ShowOffIcons.display,
  SceneKind.window => ShowOffIcons.window,
  SceneKind.region => ShowOffIcons.region,
};

class _RectClipper extends CustomClipper<Rect> {
  const _RectClipper(this.rect);

  final Rect rect;

  @override
  Rect getClip(Size size) => rect;

  @override
  bool shouldReclip(_RectClipper old) => old.rect != rect;
}
