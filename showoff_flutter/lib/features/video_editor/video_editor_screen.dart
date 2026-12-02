import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';
import '../../app/import_center.dart';
import '../../app/platform_bridge.dart';
import '../../app/texture_bridge.dart';
import '../../ui/bar_message.dart';
import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/sheet.dart';
import '../../ui/theme.dart';
import '../editor/editor_controller.dart';
import '../editor/editor_screen.dart';
import '../editor/editor_tools.dart';
import '../editor/fallback_painter.dart';
import 'angle_viewer.dart';
import 'annot_bridge.dart';
import 'inspector.dart';
import 'library_picker.dart';
import 'slide_strip.dart';
import 'timeline_layout.dart';
import 'timeline_model.dart';
import 'timeline_view.dart';
import 'video_editor_controller.dart';
import 'voiceover_panel.dart';

/// What a test (or another window) may read of an open video editor.
abstract interface class VideoEditorAccess {
  /// The editor's controller.
  VideoEditorController get controller;
}

/// Opens the export panel for a recording (`-7`'s, given by the router).
typedef ExportPanelOpener = Future<void> Function(BuildContext context);

/// The video editor: one window per recording. The picture is the core's
/// (a `Texture`); the annotation chrome over it is the still editor's. Every
/// action has a key, shown beside it or in its tooltip.
class VideoEditorScreen extends ConsumerStatefulWidget {
  /// Creates the editor for the recording [id]. [onClose] closes its window;
  /// [onExport] opens the export panel (⌘E).
  const VideoEditorScreen({
    super.key,
    required this.id,
    this.onClose,
    this.onExport,
  });

  /// The recording.
  final String id;

  /// Closes the window.
  final VoidCallback? onClose;

  /// Opens the export panel.
  final ExportPanelOpener? onExport;

  /// The preview area.
  static const previewKey = ValueKey('video preview');

  /// The playhead's timecode.
  static const timecodeKey = ValueKey('video timecode');

  @override
  ConsumerState<VideoEditorScreen> createState() => _VideoEditorScreenState();
}

class _VideoEditorScreenState extends ConsumerState<VideoEditorScreen>
    implements VideoEditorAccess {
  late final VideoEditorController _c;

  @override
  VideoEditorController get controller => _c;
  final _focus = FocusNode(debugLabel: 'video editor');
  StreamSubscription<CoreEvent>? _events;
  int? _texture;
  String? _textureProblem;
  int? _anglesTexture;
  String? _anglesProblem;
  late final TextureBridge _textures;
  DateTime _lastDown = DateTime(0);
  Offset _lastDownAt = Offset.zero;
  MouseCursor _cursor = MouseCursor.defer;

  @override
  void initState() {
    super.initState();
    final styles = ref.read(toolStylesProvider.notifier);
    _textures = ref.read(textureBridgeProvider);
    _c = VideoEditorController(
      core: ref.read(coreProvider),
      id: widget.id,
      styles: styles.of,
      onStyleDefault: styles.change,
    )..addListener(_changed);
    _c.refocusEditor = () {
      if (mounted) _focus.requestFocus();
    };
    _events = ref.read(coreProvider).events.listen((event) {
      switch (event) {
        case VoiceStateChanged():
          _c.voiceEvent(event);
        case ImportProgress():
          _c.importProgress(event);
        case VideoPlayhead():
          _c.playheadEvent(event);
        case VideoChanged():
          _c.changedEvent(event);
        case VideoClosed(:final session)
            when session == _c.state?.session && _c.ready:
          _c.endedElsewhere();
        default:
      }
    });
    unawaited(_start());
  }

  Future<void> _start() async {
    await _c.open();
    if (!mounted || !_c.ready) return;
    final result = await _textures.create();
    if (!mounted) {
      if (result.id != null) unawaited(_textures.dispose(result.id!));
      return;
    }
    if (result.id == null) {
      setState(() => _textureProblem = result.problem);
      return;
    }
    try {
      await _c.core.videoAttachTexture(_c.state!.session, result.id!);
      if (!mounted) return;
      setState(() => _texture = result.id);
      if (_c.isShow) unawaited(_startAngles());
    } on CoreException catch (e) {
      unawaited(_textures.dispose(result.id!));
      if (!mounted) return;
      setState(
        () => _textureProblem = e.code == CoreErrorCode.engine
            ? 'the editing engine failed: ${e.message}'
            : e.message,
      );
    }
  }

  /// A second texture for the angle grid (shows only).
  Future<void> _startAngles() async {
    if (_c.document?.angles.isEmpty ?? true) return;
    final result = await _textures.create();
    if (!mounted || _c.closed) {
      if (result.id != null) unawaited(_textures.dispose(result.id!));
      return;
    }
    if (result.id == null) {
      setState(() => _anglesProblem = 'No angle pictures: ${result.problem}');
      return;
    }
    try {
      await _c.attachAngles(result.id!);
      if (!mounted) return;
      setState(() => _anglesTexture = result.id);
    } on CoreException catch (e) {
      unawaited(_textures.dispose(result.id!));
      if (!mounted) return;
      setState(() => _anglesProblem = 'No angle pictures: ${e.message}');
    }
  }

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    unawaited(_events?.cancel());
    final texture = _texture;
    final angles = _anglesTexture;
    final textures = _textures;
    // The session goes first; the textures after it has stopped presenting.
    unawaited(
      _c.close().whenComplete(() {
        if (texture != null) unawaited(textures.dispose(texture));
        if (angles != null) unawaited(textures.dispose(angles));
      }),
    );
    _c
      ..removeListener(_changed)
      ..dispose();
    _focus.dispose();
    super.dispose();
  }

  VideoAnnotController? get _a => _c.annot;

  // Keys.

  bool get _typing {
    final context = FocusManager.instance.primaryFocus?.context;
    if (context == null) return false;
    return context.widget is EditableText ||
        context.findAncestorWidgetOfExactType<EditableText>() != null;
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent || PlatformBridge.panelHasTheKeys || _typing) {
      return KeyEventResult.ignored;
    }
    final handled = _key(event);
    return handled ? KeyEventResult.handled : KeyEventResult.ignored;
  }

  /// Acts on a key; true when it was one of the editor's.
  bool _key(KeyEvent event) {
    final keys = HardwareKeyboard.instance;
    final meta = keys.isMetaPressed, shift = keys.isShiftPressed;
    final alt = keys.isAltPressed;
    final key = event.logicalKey;
    final phys = event.physicalKey;
    final repeat = event is KeyRepeatEvent;
    if (keys.isControlPressed) return false;
    final a = _a;
    if (_c.recordingVoice) {
      // A take is running: only its own keys.
      if (repeat) return true;
      if (key == LogicalKeyboardKey.space ||
          (alt && phys == PhysicalKeyboardKey.keyR)) {
        unawaited(_c.stopVoice());
      } else if (key == LogicalKeyboardKey.escape) {
        unawaited(_c.cancelVoice());
      }
      return true;
    }
    if (meta) {
      if (repeat && key != LogicalKeyboardKey.keyZ) return false;
      final Future<void> Function()? action = switch (key) {
        LogicalKeyboardKey.keyZ when shift => _c.redo,
        LogicalKeyboardKey.keyZ => _c.undo,
        LogicalKeyboardKey.keyB => _c.split,
        LogicalKeyboardKey.keyR when alt => _c.revert,
        LogicalKeyboardKey.keyR when shift => _c.narrate,
        LogicalKeyboardKey.keyP when shift && _c.isShow => _c.editPlan,
        LogicalKeyboardKey.keyR => _speed,
        LogicalKeyboardKey.keyI => _c.pickImport,
        LogicalKeyboardKey.keyL when shift => _addFromLibrary,
        LogicalKeyboardKey.keyE when alt => _queue,
        LogicalKeyboardKey.keyE when shift => _c.exportWithLast,
        LogicalKeyboardKey.keyE => _export,
        LogicalKeyboardKey.keyW => () async => widget.onClose?.call(),
        LogicalKeyboardKey.digit0 => () async => _c.fitTimeline(),
        LogicalKeyboardKey.equal ||
        LogicalKeyboardKey.add ||
        LogicalKeyboardKey.numpadAdd => () async => _c.zoomTimeline(1.5),
        LogicalKeyboardKey.minus || LogicalKeyboardKey.numpadSubtract =>
          () async => _c.zoomTimeline(1 / 1.5),
        _ => null,
      };
      if (action == null) return false;
      unawaited(action());
      return true;
    }
    if (alt) {
      if (key == LogicalKeyboardKey.arrowLeft ||
          key == LogicalKeyboardKey.arrowRight) {
        if (!_c.isStoryboard) return false;
        unawaited(_c.moveSlide(key == LogicalKeyboardKey.arrowLeft ? -1 : 1));
        return true;
      }
      if (phys == PhysicalKeyboardKey.bracketLeft ||
          phys == PhysicalKeyboardKey.bracketRight) {
        // ⌥[ / ⌥] roll the nearest cut by a frame (held, it repeats).
        if (!_c.isShow) return false;
        unawaited(
          _c.rollNearest(phys == PhysicalKeyboardKey.bracketLeft ? -1 : 1),
        );
        return true;
      }
      if (repeat) return false;
      switch (phys) {
        case PhysicalKeyboardKey.keyR when shift:
          unawaited(_c.cyclePreroll());
          return true;
        case PhysicalKeyboardKey.keyR:
          unawaited(_c.toggleVoice());
          return true;
        case PhysicalKeyboardKey.keyV:
          _c.toggleVoicePanel();
          return true;
        case PhysicalKeyboardKey.keyN when _c.isStoryboard:
          _focusField(_c.notesFocus);
          return true;
        case PhysicalKeyboardKey.keyB when _c.isStoryboard:
          _focusField(_c.backgroundFocus);
          return true;
        default:
      }
      if (phys == PhysicalKeyboardKey.keyK) {
        unawaited(_c.addCameraKey());
        return true;
      }
      if (phys == PhysicalKeyboardKey.keyI ||
          phys == PhysicalKeyboardKey.keyO) {
        unawaited(_c.clearAnnotPoint(isIn: phys == PhysicalKeyboardKey.keyI));
        return true;
      }
      final pages = {
        PhysicalKeyboardKey.digit1: InspectorPage.clip,
        PhysicalKeyboardKey.digit2: InspectorPage.annotation,
        PhysicalKeyboardKey.digit3: InspectorPage.camera,
        PhysicalKeyboardKey.digit4: InspectorPage.cursor,
        PhysicalKeyboardKey.digit5: InspectorPage.slide,
      };
      final page = pages[phys];
      if (page == null) return false;
      _c.showPage(page);
      return true;
    }
    final annotSelected = a?.selected != null && !_c.cameraTool;
    switch (key) {
      case LogicalKeyboardKey.arrowLeft:
        if (annotSelected) {
          unawaited(a!.nudge(shift ? -10 : -1, 0));
        } else {
          unawaited(shift ? _c.stepSeconds(-1) : _c.step(-1));
        }
        return true;
      case LogicalKeyboardKey.arrowRight:
        if (annotSelected) {
          unawaited(a!.nudge(shift ? 10 : 1, 0));
        } else {
          unawaited(shift ? _c.stepSeconds(1) : _c.step(1));
        }
        return true;
      case LogicalKeyboardKey.arrowUp:
        unawaited(
          annotSelected ? a!.nudge(0, shift ? -10 : -1) : _c.jumpEdit(-1),
        );
        return true;
      case LogicalKeyboardKey.arrowDown:
        unawaited(annotSelected ? a!.nudge(0, shift ? 10 : 1) : _c.jumpEdit(1));
        return true;
      case _ when repeat:
        return false;
      case LogicalKeyboardKey.space:
        unawaited(_c.togglePlay());
      case LogicalKeyboardKey.keyJ:
        unawaited(_c.shuttle(-1));
      case LogicalKeyboardKey.keyK when shift:
        unawaited(_c.keyAllAtPlayhead());
      case LogicalKeyboardKey.keyK:
        unawaited(_c.pause());
      case LogicalKeyboardKey.keyL when !shift:
        unawaited(_c.shuttle(1));
      case LogicalKeyboardKey.home:
        unawaited(_c.toStart());
      case LogicalKeyboardKey.end:
        unawaited(_c.toEnd());
      case LogicalKeyboardKey.escape:
        _escape();
      case LogicalKeyboardKey.backspace || LogicalKeyboardKey.delete:
        unawaited(_c.deleteSelection(ripple: shift));
      case LogicalKeyboardKey.keyQ:
        unawaited(_c.trimToPlayhead(ClipEdge.start));
      case LogicalKeyboardKey.keyW:
        unawaited(_c.trimToPlayhead(ClipEdge.end));
      case LogicalKeyboardKey.keyM:
        unawaited(_c.marker(remove: shift));
      case LogicalKeyboardKey.keyI when !shift:
        unawaited(_c.setAnnotPoint(isIn: true));
      case LogicalKeyboardKey.keyO when !shift:
        unawaited(_c.setAnnotPoint(isIn: false));
      case LogicalKeyboardKey.keyZ:
        unawaited(shift ? _c.clearAutoZoom() : _c.autoZoom());
      case LogicalKeyboardKey.keyD when !shift && _c.isStoryboard:
        _focusField(_c.durationFocus);
      case LogicalKeyboardKey.keyF when !shift && _c.isStoryboard:
        unawaited(_c.toggleFill());
      case LogicalKeyboardKey.keyC when shift:
        _c.toggleCameraTool();
      case LogicalKeyboardKey.keyA when shift:
        _c.toggleAdvanced();
      case _ when !shift && _c.isShow && _digit(phys) != null:
        unawaited(_c.angleKey(_digit(phys)!));
      case LogicalKeyboardKey.bracketLeft:
        unawaited(a?.reorder(-1));
      case LogicalKeyboardKey.bracketRight:
        unawaited(a?.reorder(1));
      case LogicalKeyboardKey.enter || LogicalKeyboardKey.numpadEnter:
        if (_c.cameraTool) {
          _c.toggleCameraTool();
        } else {
          a?.editSelectedText();
        }
      default:
        final tool = videoAnnotTools
            .where((t) => t.key == key && videoToolShift(t) == shift)
            .firstOrNull;
        if (tool == null || a == null) return false;
        _setTool(tool);
    }
    return true;
  }

  /// The digit 1 to 9 of physical key [k], or null.
  static int? _digit(PhysicalKeyboardKey k) => switch (k) {
    PhysicalKeyboardKey.digit1 || PhysicalKeyboardKey.numpad1 => 1,
    PhysicalKeyboardKey.digit2 || PhysicalKeyboardKey.numpad2 => 2,
    PhysicalKeyboardKey.digit3 || PhysicalKeyboardKey.numpad3 => 3,
    PhysicalKeyboardKey.digit4 || PhysicalKeyboardKey.numpad4 => 4,
    PhysicalKeyboardKey.digit5 || PhysicalKeyboardKey.numpad5 => 5,
    PhysicalKeyboardKey.digit6 || PhysicalKeyboardKey.numpad6 => 6,
    PhysicalKeyboardKey.digit7 || PhysicalKeyboardKey.numpad7 => 7,
    PhysicalKeyboardKey.digit8 || PhysicalKeyboardKey.numpad8 => 8,
    PhysicalKeyboardKey.digit9 || PhysicalKeyboardKey.numpad9 => 9,
    _ => null,
  };

  void _setTool(EditorTool tool) {
    if (_c.cameraTool) _c.toggleCameraTool();
    _a?.setTool(tool);
  }

  void _escape() {
    final a = _a;
    if (_c.cameraTool) {
      _c.toggleCameraTool();
    } else if (_c.hasSelection) {
      _c.deselect();
    } else if (a != null && a.tool != EditorTool.select) {
      a.setTool(EditorTool.select);
    } else if (_c.voicePanel) {
      _c.toggleVoicePanel();
    } else {
      widget.onClose?.call();
    }
  }

  /// Shows the Slide page and puts the keys in [node]'s field.
  void _focusField(FocusNode node) {
    _c.showPage(InspectorPage.slide);
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) node.requestFocus();
    });
  }

  Future<void> _addFromLibrary() async {
    if (!_c.ready) return;
    if (_c.playing) await _c.pause();
    if (!mounted) return;
    final ids = await showLibraryPicker(context, core: _c.core, exclude: _c.id);
    if (mounted) _focus.requestFocus();
    if (ids != null && ids.isNotEmpty) await _c.addFromLibrary(ids);
  }

  Future<void> _export() async {
    final open = widget.onExport;
    if (open == null) {
      await _c.exportWithLast();
      return;
    }
    if (_c.playing) await _c.pause();
    if (!mounted) return;
    await open(context);
    if (mounted) _focus.requestFocus();
  }

  Future<void> _queue() async {
    try {
      await _c.core.uiRequest(UiAction.exportQueue);
    } on Object catch (e) {
      _c.say('The render queue could not open: $e', error: true);
    }
  }

  Future<void> _speed() async {
    final clip = _c.targetClip;
    if (clip == null) {
      _c.say('Select a clip to change its speed.');
      return;
    }
    final choice = await showSheet<double>(
      context,
      builder: (context) => _SpeedSheet(current: clip.speed),
    );
    if (mounted) _focus.requestFocus();
    if (choice != null) await _c.setSpeed(choice);
  }

  // Pointer on the preview.

  void _down(PointerDownEvent e) {
    if (e.buttons != kPrimaryButton) return;
    _focus.requestFocus();
    if (_c.playing) unawaited(_c.pause());
    if (_c.cameraTool) {
      _c.cameraDown(e.localPosition);
      return;
    }
    final now = DateTime.now();
    final double =
        now.difference(_lastDown) < kDoubleTapTimeout &&
        (e.localPosition - _lastDownAt).distance < kDoubleTapSlop;
    _lastDown = now;
    _lastDownAt = e.localPosition;
    final a = _a;
    if (a == null) return;
    _c.deselectTimeline();
    unawaited(a.pointerDown(e.localPosition, doubleClick: double));
  }

  void _move(PointerMoveEvent e) {
    if (_c.cameraTool) {
      _c.cameraMove(e.localPosition);
      return;
    }
    _a?.pointerMove(
      e.localPosition,
      constrain: HardwareKeyboard.instance.isShiftPressed,
    );
  }

  void _up(Offset p) {
    if (_c.cameraTool) {
      unawaited(_c.cameraUp());
      return;
    }
    unawaited(_a?.pointerUp(p));
  }

  void _hover(PointerHoverEvent e) {
    final a = _a;
    if (a == null) return;
    Handle? handle;
    if (_c.cameraTool) {
      for (final MapEntry(:key, :value) in _c.cameraHandles.entries) {
        if ((_c.framePlacement.toView(value) - e.localPosition).distance <= 7) {
          handle = key;
        }
      }
    } else {
      handle = a.handleAt(e.localPosition);
    }
    final cursor = switch (handle) {
      Handle.topLeft ||
      Handle.bottomRight => SystemMouseCursors.resizeUpLeftDownRight,
      Handle.topRight ||
      Handle.bottomLeft => SystemMouseCursors.resizeUpRightDownLeft,
      Handle.top || Handle.bottom => SystemMouseCursors.resizeUpDown,
      Handle.left || Handle.right => SystemMouseCursors.resizeLeftRight,
      Handle.from || Handle.to || Handle.tip => SystemMouseCursors.move,
      null when _c.cameraTool => SystemMouseCursors.precise,
      null when a.tool == EditorTool.text => SystemMouseCursors.text,
      null when a.tool.draws => SystemMouseCursors.precise,
      null => MouseCursor.defer,
    };
    if (cursor != _cursor) setState(() => _cursor = cursor);
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    _a?.devicePixelRatio = MediaQuery.devicePixelRatioOf(context);
    return FileDropRegion(
      onDrop: (paths) => unawaited(_c.importFiles(paths)),
      onHover: _c.setDropHover,
      child: Focus(
        focusNode: _focus,
        autofocus: true,
        onKeyEvent: _onKey,
        child: Column(
          children: [
            ExcludeFocus(
              child: _Toolbar(
                c: _c,
                onExport: _export,
                onTool: _setTool,
                onAdd: () => unawaited(_addFromLibrary()),
              ),
            ),
            Divider(height: 1, thickness: 1, color: colors.border),
            if (_a != null && !_c.cameraTool) EditorStyleBar(c: _a!),
            if (_c.cameraTool) _CameraBar(c: _c),
            if (_c.voicePanel || _c.recordingVoice) ...[
              Divider(height: 1, thickness: 1, color: colors.border),
              ExcludeFocus(child: VoiceoverPanel(c: _c)),
            ],
            Divider(height: 1, thickness: 1, color: colors.border),
            Expanded(
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Expanded(child: _preview(colors)),
                  VerticalDivider(width: 1, thickness: 1, color: colors.border),
                  SizedBox(width: 300, child: Inspector(c: _c)),
                ],
              ),
            ),
            Divider(height: 1, thickness: 1, color: colors.border),
            ExcludeFocus(child: _Transport(c: _c)),
            Divider(height: 1, thickness: 1, color: colors.border),
            if (_c.ready && _c.isStoryboard) ...[
              SlideStrip(c: _c, onAdd: () => unawaited(_addFromLibrary())),
              Divider(height: 1, thickness: 1, color: colors.border),
            ],
            if (_c.ready && _c.isShow) ...[
              ExcludeFocus(
                child: AngleViewer(
                  tiles: _c.angleTiles,
                  current: _c.currentAngle,
                  playing: _c.playing,
                  texture: _anglesTexture,
                  textureSize: _c.angles == null
                      ? null
                      : Size(
                          _c.angles!.width.toDouble(),
                          _c.angles!.height.toDouble(),
                        ),
                  problem: _anglesProblem,
                  onPick: (t) {
                    _focus.requestFocus();
                    unawaited(_c.pickAngle(t));
                  },
                ),
              ),
              Divider(height: 1, thickness: 1, color: colors.border),
            ],
            if (_c.ready)
              ConstrainedBox(
                constraints: const BoxConstraints(maxHeight: 320),
                child: SingleChildScrollView(
                  child: TimelineView(c: _c, focus: _focus),
                ),
              ),
            Divider(height: 1, thickness: 1, color: colors.border),
            ExcludeFocus(
              child: _StatusBar(
                c: _c,
                problem: _textureProblem == null
                    ? null
                    : 'No video preview: $_textureProblem. Annotations are '
                          'drawn approximately; exports render the real '
                          'picture.',
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _preview(ShowOffColors colors) {
    if (_c.failure != null) {
      return ColoredBox(
        color: colors.well,
        child: Center(
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Text(
              _c.failure!,
              textAlign: TextAlign.center,
              style: TextStyle(color: colors.secondary),
            ),
          ),
        ),
      );
    }
    final a = _a;
    final d = _c.document;
    if (!_c.ready || a == null || d == null) {
      return ColoredBox(color: colors.well);
    }
    return LayoutBuilder(
      builder: (context, constraints) {
        _c.setPreviewSize(constraints.biggest);
        final view = a.placement;
        final frame = _c.framePlacement;
        final out = _c.cameraTool ? _c.outputRectInPreview : _c.displayRect;
        final visible = _c.visibleAnnotations;
        return Listener(
          key: VideoEditorScreen.previewKey,
          onPointerDown: _down,
          onPointerMove: _move,
          onPointerUp: (e) => _up(e.localPosition),
          onPointerCancel: (e) => _up(e.localPosition),
          onPointerHover: _hover,
          child: MouseRegion(
            cursor: _cursor,
            child: ClipRect(
              child: Stack(
                fit: StackFit.expand,
                children: [
                  ColoredBox(color: colors.well),
                  if (_c.cameraTool)
                    Positioned.fromRect(
                      rect: frame.rectToView(d.sourceRect),
                      child: const ColoredBox(color: ShowOffPalette.wellDark),
                    ),
                  if (_texture != null)
                    Positioned.fromRect(
                      rect: out,
                      child: Texture(
                        textureId: _texture!,
                        filterQuality: FilterQuality.medium,
                      ),
                    )
                  else ...[
                    Positioned.fromRect(
                      rect: out,
                      child: const ColoredBox(
                        color: ShowOffPalette.surfaceDark,
                      ),
                    ),
                    CustomPaint(
                      painter: FallbackPainter(
                        view: view,
                        objects: visible,
                        stepNumbers: a.state?.stepNumbers ?? const <int, int>{},
                        replaced: a.draggedShape,
                        drawing: a.drawingShape,
                      ),
                    ),
                  ],
                  if (!_c.cameraTool)
                    CustomPaint(
                      painter: EditorChromePainter(
                        c: a,
                        view: view,
                        colors: colors,
                      ),
                    )
                  else
                    CustomPaint(
                      painter: _CameraPainter(
                        c: _c,
                        view: frame,
                        colors: colors,
                      ),
                    ),
                  if (a.textEdit != null)
                    EditorInlineText(
                      key: ValueKey(a.textEdit),
                      edit: a.textEdit!,
                      view: view,
                      onDone: (text) {
                        unawaited(a.commitText(text));
                        _focus.requestFocus();
                      },
                    ),
                  if (_c.dropHover)
                    IgnorePointer(
                      child: Container(
                        decoration: BoxDecoration(
                          color: colors.accent.withValues(alpha: 0.12),
                          border: Border.all(color: colors.accent, width: 2),
                        ),
                        alignment: Alignment.center,
                        child: Text(
                          _c.isStoryboard
                              ? 'Drop to import and add as slides'
                              : 'Drop to import and add to the end',
                          style: TextStyle(color: colors.accent),
                        ),
                      ),
                    ),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

/// The camera frame over the whole source frame, dimmed outside, with
/// handles.
class _CameraPainter extends CustomPainter {
  _CameraPainter({required this.c, required this.view, required this.colors})
    : frame = c.cameraFrame,
      handles = c.cameraHandles,
      source = c.document?.sourceRect;

  final VideoEditorController c;
  final EditorView view;
  final ShowOffColors colors;
  final PixelRect? frame;
  final Map<Handle, PixelPoint> handles;
  final PixelRect? source;

  @override
  void paint(Canvas canvas, Size size) {
    final f = frame, src = source;
    if (f == null || src == null) return;
    final r = view.rectToView(f);
    canvas.drawPath(
      Path.combine(
        PathOperation.difference,
        Path()..addRect(view.rectToView(src)),
        Path()..addRect(r),
      ),
      Paint()..color = ShowOffCanvas.scrim,
    );
    final thin = Paint()
      ..color = ShowOffCanvas.guide
      ..strokeWidth = 1;
    for (var i = 1; i < 3; i++) {
      final x = r.left + r.width * i / 3, y = r.top + r.height * i / 3;
      canvas
        ..drawLine(Offset(x, r.top), Offset(x, r.bottom), thin)
        ..drawLine(Offset(r.left, y), Offset(r.right, y), thin);
    }
    canvas.drawRect(
      r,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1.5
        ..color = ShowOffCanvas.handle,
    );
    for (final p in handles.values) {
      final h = Rect.fromCenter(center: view.toView(p), width: 8, height: 8);
      canvas
        ..drawRect(h, Paint()..color = ShowOffCanvas.handle)
        ..drawRect(
          h,
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.2
            ..color = colors.accent,
        );
    }
  }

  @override
  bool shouldRepaint(_CameraPainter old) => true;
}

/// Annotation tools, the camera tool, then the actions.
class _Toolbar extends StatelessWidget {
  const _Toolbar({
    required this.c,
    required this.onExport,
    required this.onTool,
    required this.onAdd,
  });

  final VideoEditorController c;
  final Future<void> Function() onExport;
  final ValueChanged<EditorTool> onTool;
  final VoidCallback onAdd;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final ready = c.ready;
    final a = c.annot;
    return Container(
      color: colors.bar,
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
      child: Row(
        children: [
          Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  for (final tool in videoAnnotTools)
                    EditorToolButton(
                      tool: tool,
                      keyLabel: videoToolKey(tool),
                      selected: !c.cameraTool && a?.tool == tool,
                      onTap: ready ? () => onTool(tool) : null,
                    ),
                  const SizedBox(width: 6),
                  _ToolChip(
                    icon: ShowOffIcons.crop,
                    label: 'Camera (crop and zoom)',
                    keys: '⇧C',
                    selected: c.cameraTool,
                    onTap: ready ? c.toggleCameraTool : null,
                  ),
                  _ToolChip(
                    icon: ShowOffIcons.mic,
                    label: 'Voiceover',
                    keys: '⌥V',
                    selected: c.voicePanel || c.recordingVoice,
                    onTap: ready ? c.toggleVoicePanel : null,
                  ),
                  if (!c.isStoryboard) ...[
                    const SizedBox(width: 6),
                    EditorIconAction(
                      icon: ShowOffIcons.addFromLibrary,
                      label: 'Add from the library at the end',
                      keys: '⇧⌘L',
                      onTap: ready ? onAdd : null,
                    ),
                    EditorIconAction(
                      icon: ShowOffIcons.importFiles,
                      label: 'Import files at the end',
                      keys: '⌘I',
                      onTap: ready ? c.pickImport : null,
                    ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(width: 8),
          EditorIconAction(
            icon: ShowOffIcons.undo,
            label: 'Undo',
            keys: '⌘Z',
            onTap: ready && c.canUndo ? c.undo : null,
          ),
          EditorIconAction(
            icon: ShowOffIcons.redo,
            label: 'Redo',
            keys: '⇧⌘Z',
            onTap: ready && c.canRedo ? c.redo : null,
          ),
          const SizedBox(width: 6),
          if (c.isShow)
            ActionButton(
              label: 'Edit Plan',
              shortcut: '⇧⌘P',
              onPressed: ready ? c.editPlan : null,
            ),
          if (c.isStoryboard)
            ActionButton(
              label: 'Narrate',
              shortcut: '⇧⌘R',
              onPressed: ready ? c.narrate : null,
            )
          else
            ActionButton(
              label: 'Auto Zoom',
              shortcut: 'Z',
              onPressed: ready ? c.autoZoom : null,
            ),
          ActionButton(
            label: 'Export…',
            shortcut: '⌘E',
            primary: true,
            onPressed: ready ? onExport : null,
          ),
          const SizedBox(width: 4),
          ActionButton(
            label: 'Export Again',
            shortcut: '⇧⌘E',
            onPressed: ready ? c.exportWithLast : null,
          ),
        ],
      ),
    );
  }
}

class _ToolChip extends StatelessWidget {
  const _ToolChip({
    required this.icon,
    required this.label,
    required this.keys,
    required this.selected,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final String keys;
  final bool selected;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return ShowOffTooltip(
      name: label,
      shortcut: keys,
      child: Semantics(
        button: true,
        selected: selected,
        label: '$label, key $keys',
        child: MouseRegion(
          cursor: SystemMouseCursors.click,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: onTap,
            child: Container(
              width: 38,
              height: 34,
              decoration: BoxDecoration(
                color: selected ? c.selection : null,
                borderRadius: BorderRadius.circular(controlRadius),
                border: Border.all(
                  color: selected ? c.accent : ShowOffPalette.transparent,
                ),
              ),
              child: ExcludeSemantics(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Icon(icon, size: 16, color: selected ? c.accent : c.text),
                    Text(
                      keys,
                      style: TextStyle(
                        fontSize: ShowOffFontSize.micro,
                        height: 1.1,
                        color: c.secondary,
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// What the camera tool does, in place of the style bar.
class _CameraBar extends StatelessWidget {
  const _CameraBar({required this.c});

  final VideoEditorController c;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final f = c.cameraFrame;
    final key = c.editsCameraKey;
    return Container(
      color: colors.bar,
      height: 36,
      padding: const EdgeInsets.symmetric(horizontal: 12),
      alignment: Alignment.centerLeft,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          children: [
            Text(
              '${key ? 'Camera key at the playhead' : 'Crop'}'
              '${f == null ? '' : ' ${f.w.round()} × ${f.h.round()} px'}. '
              'Drag the frame or its handles${key ? ' (the aspect is kept)' : ''}.',
              style: TextStyle(
                fontSize: ShowOffFontSize.caption,
                color: colors.secondary,
              ),
            ),
            const SizedBox(width: 8),
            ActionButton(
              label: 'Add Key',
              shortcut: '⌥K',
              onPressed: c.addCameraKey,
            ),
            ActionButton(label: 'Reset Crop', onPressed: c.resetCrop),
            ActionButton(
              label: 'Done',
              shortcut: 'Return',
              onPressed: c.toggleCameraTool,
            ),
          ],
        ),
      ),
    );
  }
}

/// Play, pause, shuttle, frame step, timecode, rate, timeline zoom and the
/// advanced toggle.
class _Transport extends StatelessWidget {
  const _Transport({required this.c});

  final VideoEditorController c;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final ready = c.ready;
    final small = TextStyle(
      fontSize: ShowOffFontSize.caption,
      color: colors.secondary,
    );
    final rate = c.rate;
    return Container(
      color: colors.bar,
      height: 36,
      padding: const EdgeInsets.symmetric(horizontal: 8),
      child: Row(
        children: [
          EditorIconAction(
            icon: ShowOffIcons.skipBack,
            label: 'To start',
            keys: 'Home',
            onTap: ready ? c.toStart : null,
          ),
          EditorIconAction(
            icon: ShowOffIcons.rewind,
            label: 'Play backwards, faster on each press',
            keys: 'J',
            onTap: ready ? () => c.shuttle(-1) : null,
          ),
          EditorIconAction(
            icon: ShowOffIcons.stepBack,
            label: 'Back one frame (⇧: one second)',
            keys: '←',
            onTap: ready ? () => c.step(-1) : null,
          ),
          EditorIconAction(
            icon: c.playing ? ShowOffIcons.pause : ShowOffIcons.play,
            label: c.playing ? 'Pause' : 'Play',
            keys: c.playing ? 'Space or K' : 'Space',
            onTap: ready ? c.togglePlay : null,
          ),
          EditorIconAction(
            icon: ShowOffIcons.stepForward,
            label: 'Forward one frame (⇧: one second)',
            keys: '→',
            onTap: ready ? () => c.step(1) : null,
          ),
          EditorIconAction(
            icon: ShowOffIcons.fastForward,
            label: 'Play forwards, faster on each press',
            keys: 'L',
            onTap: ready ? () => c.shuttle(1) : null,
          ),
          EditorIconAction(
            icon: ShowOffIcons.skipForward,
            label: 'To end',
            keys: 'End',
            onTap: ready ? c.toEnd : null,
          ),
          const SizedBox(width: 10),
          Semantics(
            label: 'Playhead',
            child: Text(
              '${formatTimecode(c.playheadUs)} / ${formatTimecode(c.durationUs)}',
              key: VideoEditorScreen.timecodeKey,
              style: ShowOffType.timecode,
            ),
          ),
          const SizedBox(width: 8),
          if (c.playing && rate != 1)
            Text(
              '${rate < 0 ? '◀' : '▶'} ${rate.abs() == rate.abs().roundToDouble() ? rate.abs().round() : rate.abs()}×',
              style: small.copyWith(color: colors.accent),
            ),
          const SizedBox(width: 12),
          Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  ActionButton(
                    label: 'Split',
                    shortcut: '⌘B',
                    onPressed: ready ? c.split : null,
                  ),
                  ActionButton(
                    label: 'Trim Start',
                    shortcut: 'Q',
                    onPressed: ready
                        ? () => c.trimToPlayhead(ClipEdge.start)
                        : null,
                  ),
                  ActionButton(
                    label: 'Trim End',
                    shortcut: 'W',
                    onPressed: ready
                        ? () => c.trimToPlayhead(ClipEdge.end)
                        : null,
                  ),
                  ActionButton(
                    label: 'Ripple Delete',
                    shortcut: '⇧⌫',
                    onPressed: ready && c.selectedClips.isNotEmpty
                        ? () => c.deleteSelection(ripple: true)
                        : null,
                  ),
                  ActionButton(
                    label: 'Marker',
                    shortcut: 'M',
                    onPressed: ready ? c.marker : null,
                  ),
                ],
              ),
            ),
          ),
          EditorIconAction(
            icon: ShowOffIcons.zoomOut,
            label: 'Zoom the timeline out',
            keys: '⌘-',
            onTap: ready ? () => c.zoomTimeline(1 / 1.5) : null,
          ),
          EditorIconAction(
            icon: ShowOffIcons.fit,
            label: 'Whole timeline',
            keys: '⌘0',
            onTap: ready ? c.fitTimeline : null,
          ),
          EditorIconAction(
            icon: ShowOffIcons.zoomIn,
            label: 'Zoom the timeline in',
            keys: '⌘+',
            onTap: ready ? () => c.zoomTimeline(1.5) : null,
          ),
          const SizedBox(width: 6),
          Semantics(
            toggled: c.advanced,
            label: 'Advanced timeline, key ⇧A',
            child: ActionButton(
              label: c.advanced ? 'Simple' : 'Advanced',
              shortcut: '⇧A',
              onPressed: ready ? c.toggleAdvanced : null,
            ),
          ),
        ],
      ),
    );
  }
}

/// Output size, what just happened, and Revert.
class _StatusBar extends StatelessWidget {
  const _StatusBar({required this.c, this.problem});

  final VideoEditorController c;

  /// A lasting problem (no live preview), shown when there is no notice.
  final String? problem;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final small = TextStyle(
      fontSize: ShowOffFontSize.caption,
      color: colors.secondary,
    );
    final d = c.document;
    return Container(
      color: colors.bar,
      height: 30,
      padding: const EdgeInsets.symmetric(horizontal: 12),
      child: Row(
        children: [
          if (d != null)
            Semantics(
              label: 'Output size',
              child: Text(
                '${d.outputWidthPx} × ${d.outputHeightPx} px',
                style: small,
              ),
            ),
          const SizedBox(width: 14),
          Expanded(
            child: c.notice != null
                ? Align(
                    alignment: Alignment.centerLeft,
                    child: BarMessage(c.notice!, error: c.noticeIsError),
                  )
                : problem != null
                ? Align(
                    alignment: Alignment.centerLeft,
                    child: BarMessage(problem!, warning: true),
                  )
                : !c.ready
                ? const SizedBox.shrink()
                : KeyHints(
                    c.isStoryboard
                        ? const [
                            ('Space', 'plays'),
                            ('⌥← ⌥→', 'move a slide'),
                            ('D', 'length'),
                            ('F', 'fill'),
                            ('⇧⌘R', 'narrate'),
                            ('⌥R', 'voiceover'),
                          ]
                        : c.isShow
                        ? const [
                            ('Space', 'plays'),
                            ('1–9', 'cut (playing) or switch (paused)'),
                            ('', 'drag a cut to roll'),
                            ('⌥[ ⌥]', 'roll by a frame'),
                            ('⇧⌘P', 'edit plan'),
                          ]
                        : const [
                            ('Space', 'plays'),
                            ('J K L', 'shuttle'),
                            ('⌘B', 'split'),
                            ('⇧⌫', 'ripple delete'),
                            ('⇧C', 'camera'),
                            ('Z', 'auto zoom'),
                            ('⌥R', 'voiceover'),
                          ],
                  ),
          ),
          ActionButton(
            label: 'Render Queue',
            shortcut: '⌥⌘E',
            onPressed: c.ready
                ? () => unawaited(c.core.uiRequest(UiAction.exportQueue))
                : null,
          ),
          ActionButton(
            label: 'Revert to Original',
            shortcut: '⌥⌘R',
            danger: true,
            onPressed: c.ready && c.canUndo ? c.revert : null,
          ),
        ],
      ),
    );
  }
}

/// ⌘R: a speed for the selected clips, each choice on a digit key.
class _SpeedSheet extends StatelessWidget {
  const _SpeedSheet({required this.current});

  final double current;

  @override
  Widget build(BuildContext context) {
    String n(double v) => v == v.roundToDouble() ? '${v.round()}' : '$v';
    return ShowOffSheet(
      title: 'Speed',
      width: 440,
      keys: {
        for (final (i, s) in speedChoices.indexed)
          SingleActivator(LogicalKeyboardKey(0x00000000031 + i)): () =>
              Navigator.of(context).pop(s),
      },
      actions: const [SheetCancel()],
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            'Press a digit, or click. The clip gets longer or shorter; '
            'later clips follow.',
            style: ShowOffType.body.copyWith(color: context.colors.secondary),
          ),
          const SizedBox(height: ShowOffSpace.md),
          Wrap(
            spacing: ShowOffSpace.xs,
            runSpacing: ShowOffSpace.xs,
            children: [
              for (final (i, s) in speedChoices.indexed)
                ActionButton(
                  label: '${n(s)}×',
                  shortcut: '${i + 1}',
                  primary: s == current,
                  onPressed: () => Navigator.of(context).pop(s),
                ),
            ],
          ),
        ],
      ),
    );
  }
}
