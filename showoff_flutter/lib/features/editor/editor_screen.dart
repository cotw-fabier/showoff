import 'dart:async';
import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';
import '../../app/platform_bridge.dart';
import '../../app/texture_bridge.dart';
import '../../ui/bar_message.dart';
import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';
import 'editor_controller.dart';
import 'editor_tools.dart';
import 'fallback_painter.dart';

/// The still editor: one window per capture. The picture is the core's
/// (a `Texture`); everything around and over it is drawn here. Every tool
/// and action has a key, shown beside it.
class EditorScreen extends ConsumerStatefulWidget {
  /// Creates the editor for the capture [id]. [onClose] closes its window.
  const EditorScreen({super.key, required this.id, this.onClose});

  /// The capture.
  final String id;

  /// Closes the window (Esc with nothing selected).
  final VoidCallback? onClose;

  /// The canvas the picture is drawn in.
  static const canvasKey = ValueKey('editor canvas');

  /// The field text is typed in over the picture.
  static const textFieldKey = ValueKey('editor text field');

  @override
  ConsumerState<EditorScreen> createState() => _EditorScreenState();
}

class _EditorScreenState extends ConsumerState<EditorScreen> {
  late final EditorController _c;
  final _focus = FocusNode(debugLabel: 'editor');
  StreamSubscription<CoreEvent>? _events;
  int? _texture;
  String? _textureProblem;
  late final TextureBridge _textures;
  DateTime _lastDown = DateTime(0);
  Offset _lastDownAt = Offset.zero;
  double _pinchStart = 1;
  MouseCursor _cursor = MouseCursor.defer;

  @override
  void initState() {
    super.initState();
    final styles = ref.read(toolStylesProvider.notifier);
    _textures = ref.read(textureBridgeProvider);
    _c = EditorController(
      core: ref.read(coreProvider),
      id: widget.id,
      styles: styles.of,
      onStyleDefault: styles.change,
      frameOnlyInSelect: true,
    )..addListener(_changed);
    _events = ref.read(coreProvider).events.listen((event) {
      if (event is EditClosed &&
          event.session == _c.state?.session &&
          _c.ready) {
        _c.endedElsewhere();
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
      await _c.core.editAttachTexture(_c.state!.session, result.id!);
      if (!mounted) return;
      setState(() => _texture = result.id);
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

  void _changed() {
    if (mounted) setState(() {});
  }

  @override
  void dispose() {
    unawaited(_events?.cancel());
    final texture = _texture;
    final textures = _textures;
    // The session goes first; the texture after it has stopped presenting.
    unawaited(
      _c.close().whenComplete(() {
        if (texture != null) unawaited(textures.dispose(texture));
      }),
    );
    _c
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
    if (event is KeyUpEvent || PlatformBridge.panelHasTheKeys || _typing) {
      return KeyEventResult.ignored;
    }
    final keys = HardwareKeyboard.instance;
    final meta = keys.isMetaPressed, shift = keys.isShiftPressed;
    final key = event.logicalKey;
    final repeat = event is KeyRepeatEvent;
    if (keys.isControlPressed || keys.isAltPressed) {
      return KeyEventResult.ignored;
    }
    if (meta) {
      if (repeat && key != LogicalKeyboardKey.keyZ) {
        return KeyEventResult.ignored;
      }
      final action = switch (key) {
        LogicalKeyboardKey.keyZ when shift => _c.redo,
        LogicalKeyboardKey.keyZ => _c.undo,
        LogicalKeyboardKey.keyC => _c.copy,
        LogicalKeyboardKey.keyA => () async => _c.selectAll(),
        LogicalKeyboardKey.keyS when shift => _saveAs,
        LogicalKeyboardKey.keyS => _c.save,
        LogicalKeyboardKey.keyR when shift => _c.revert,
        LogicalKeyboardKey.digit0 => () async => _c.zoomToFit(),
        LogicalKeyboardKey.digit1 => () async => _c.zoomToActual(),
        LogicalKeyboardKey.equal ||
        LogicalKeyboardKey.add ||
        LogicalKeyboardKey.numpadAdd => () async => _c.zoomStep(1),
        LogicalKeyboardKey.minus ||
        LogicalKeyboardKey.numpadSubtract => () async => _c.zoomStep(-1),
        _ => null,
      };
      if (action == null) return KeyEventResult.ignored;
      unawaited(action());
      return KeyEventResult.handled;
    }
    final step = shift ? 10.0 : 1.0;
    switch (key) {
      case LogicalKeyboardKey.arrowLeft:
        unawaited(_c.nudge(-step, 0));
      case LogicalKeyboardKey.arrowRight:
        unawaited(_c.nudge(step, 0));
      case LogicalKeyboardKey.arrowUp:
        unawaited(_c.nudge(0, -step));
      case LogicalKeyboardKey.arrowDown:
        unawaited(_c.nudge(0, step));
      case _ when repeat:
        return KeyEventResult.ignored;
      case LogicalKeyboardKey.escape:
        _escape();
      case LogicalKeyboardKey.backspace || LogicalKeyboardKey.delete:
        unawaited(_c.deleteSelected());
      case LogicalKeyboardKey.bracketLeft:
        unawaited(_c.reorder(-1));
      case LogicalKeyboardKey.bracketRight:
        unawaited(_c.reorder(1));
      case LogicalKeyboardKey.enter || LogicalKeyboardKey.numpadEnter:
        if (_c.tool == EditorTool.crop) {
          _c.finishCrop();
        } else {
          _c.editSelectedText();
        }
      default:
        final tool = EditorTool.values.where((t) => t.key == key).firstOrNull;
        if (tool == null || shift) return KeyEventResult.ignored;
        _c.setTool(tool);
    }
    return KeyEventResult.handled;
  }

  void _escape() {
    if (_c.dragging) return;
    if (_c.tool == EditorTool.crop) {
      _c.finishCrop();
    } else if (_c.selection.isNotEmpty) {
      _c.select(null);
    } else if (_c.tool != EditorTool.select) {
      _c.setTool(EditorTool.select);
    } else {
      widget.onClose?.call();
    }
  }

  Future<void> _saveAs() async {
    final item = _c.item;
    if (item == null) return;
    final settings = await _c.core.getSettings().then<Settings?>(
      (s) => s,
      onError: (_) => null,
    );
    final ext = settings?.stillFormat == StillFormat.jpeg
        ? 'jpg'
        : settings?.stillFormat.name ?? 'png';
    final choice = await ref
        .read(platformBridgeProvider)
        .chooseSavePath(
          suggestedName: '${item.title.replaceAll(RegExp('[/:]'), '-')}.$ext',
          directory: settings?.exportDir,
        );
    if (!choice.available) {
      await _c.save();
    } else if (choice.path != null) {
      await _c.save(path: choice.path);
    }
    if (mounted) _focus.requestFocus();
  }

  // Pointer.

  void _down(PointerDownEvent e) {
    if (e.buttons != kPrimaryButton) return;
    _focus.requestFocus();
    final now = DateTime.now();
    final double =
        now.difference(_lastDown) < kDoubleTapTimeout &&
        (e.localPosition - _lastDownAt).distance < kDoubleTapSlop;
    _lastDown = now;
    _lastDownAt = e.localPosition;
    unawaited(
      _c.pointerDown(
        e.localPosition,
        doubleClick: double,
        shift: HardwareKeyboard.instance.isShiftPressed,
      ),
    );
  }

  void _hover(PointerHoverEvent e) {
    final handle = _c.handleAt(e.localPosition);
    final cursor = switch (handle) {
      Handle.topLeft ||
      Handle.bottomRight => SystemMouseCursors.resizeUpLeftDownRight,
      Handle.topRight ||
      Handle.bottomLeft => SystemMouseCursors.resizeUpRightDownLeft,
      Handle.top || Handle.bottom => SystemMouseCursors.resizeUpDown,
      Handle.left || Handle.right => SystemMouseCursors.resizeLeftRight,
      Handle.from || Handle.to || Handle.tip => SystemMouseCursors.move,
      null when _c.tool == EditorTool.text => SystemMouseCursors.text,
      null when _c.tool.draws || _c.tool == EditorTool.crop =>
        SystemMouseCursors.precise,
      null => MouseCursor.defer,
    };
    if (cursor != _cursor) setState(() => _cursor = cursor);
  }

  void _signal(PointerSignalEvent e) {
    if (e is PointerScrollEvent) {
      if (HardwareKeyboard.instance.isMetaPressed) {
        _c.zoomBy(e.scrollDelta.dy < 0 ? 1.1 : 1 / 1.1, focus: e.localPosition);
      } else {
        _c.panBy(-e.scrollDelta);
      }
    } else if (e is PointerScaleEvent) {
      _c.zoomBy(e.scale, focus: e.localPosition);
    }
  }

  @override
  Widget build(BuildContext context) {
    _c.devicePixelRatio = MediaQuery.devicePixelRatioOf(context);
    final colors = context.colors;
    return Focus(
      focusNode: _focus,
      autofocus: true,
      onKeyEvent: _onKey,
      child: Column(
        children: [
          ExcludeFocus(
            child: _Toolbar(c: _c, onSaveAs: _saveAs),
          ),
          Divider(height: 1, thickness: 1, color: colors.border),
          EditorStyleBar(c: _c),
          Divider(height: 1, thickness: 1, color: colors.border),
          Expanded(child: _canvas(colors)),
          Divider(height: 1, thickness: 1, color: colors.border),
          ExcludeFocus(
            child: _StatusBar(
              c: _c,
              problem: _textureProblem == null
                  ? null
                  : 'Approximate preview: $_textureProblem. '
                        'Copy and Save still render the real picture.',
            ),
          ),
        ],
      ),
    );
  }

  Widget _canvas(ShowOffColors colors) {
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
    if (!_c.ready) return ColoredBox(color: colors.well);
    return LayoutBuilder(
      builder: (context, constraints) {
        _c.setViewport(constraints.biggest);
        final view = _c.view;
        final doc = _c.document!;
        final cropping = _c.tool == EditorTool.crop;
        final out = view.rectToView(doc.outputRect);
        return Listener(
          key: EditorScreen.canvasKey,
          onPointerDown: _down,
          onPointerMove: (e) => _c.pointerMove(
            e.localPosition,
            constrain: HardwareKeyboard.instance.isShiftPressed,
            fromCenter: HardwareKeyboard.instance.isAltPressed,
          ),
          onPointerUp: (e) => unawaited(_c.pointerUp(e.localPosition)),
          onPointerCancel: (e) => unawaited(_c.pointerUp(e.localPosition)),
          onPointerHover: _hover,
          onPointerSignal: _signal,
          onPointerPanZoomStart: (_) => _pinchStart = 1,
          onPointerPanZoomUpdate: (e) {
            if (e.scale != _pinchStart) {
              _c.zoomBy(e.scale / _pinchStart, focus: e.localPosition);
              _pinchStart = e.scale;
            }
            if (e.panDelta != Offset.zero) _c.panBy(e.panDelta);
          },
          child: MouseRegion(
            cursor: _cursor,
            child: ClipRect(
              child: Stack(
                fit: StackFit.expand,
                children: [
                  ColoredBox(color: colors.well),
                  // While cropping the whole image is on show: the source
                  // around the rendered output.
                  if (cropping || _texture == null)
                    _SourceImage(item: _c.item!, view: view, clip: !cropping),
                  if (_texture != null)
                    Positioned.fromRect(
                      rect: out,
                      child: Texture(
                        textureId: _texture!,
                        filterQuality: _c.zoomPercent == 100
                            ? FilterQuality.none
                            : FilterQuality.medium,
                      ),
                    )
                  else
                    CustomPaint(
                      painter: FallbackPainter(
                        view: view,
                        objects: doc.objects,
                        stepNumbers: _c.state?.stepNumbers ?? const {},
                        changed: _c.draggedShapes,
                        drawing: _c.drawingShape,
                      ),
                    ),
                  CustomPaint(
                    painter: EditorChromePainter(
                      c: _c,
                      view: view,
                      colors: colors,
                    ),
                  ),
                  if (_c.textEdit != null)
                    EditorInlineText(
                      key: ValueKey(_c.textEdit),
                      edit: _c.textEdit!,
                      view: view,
                      onDone: (text) {
                        unawaited(_c.commitText(text));
                        _focus.requestFocus();
                      },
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

/// The capture as taken, under the picture: shown whole while cropping, and
/// as the base of the fallback picture.
class _SourceImage extends StatelessWidget {
  const _SourceImage({
    required this.item,
    required this.view,
    required this.clip,
  });

  final CaptureItem item;
  final EditorView view;
  final bool clip;

  @override
  Widget build(BuildContext context) {
    final base = view.rectToView(
      PixelRect(0, 0, item.widthPx.toDouble(), item.heightPx.toDouble()),
    );
    final image = Positioned.fromRect(
      rect: base,
      child: Image.file(
        File(item.sourcePath),
        fit: BoxFit.fill,
        gaplessPlayback: true,
        filterQuality: FilterQuality.medium,
        excludeFromSemantics: true,
        errorBuilder: (context, _, _) => const SizedBox.shrink(),
      ),
    );
    if (!clip) return Stack(fit: StackFit.expand, children: [image]);
    return ClipRect(
      clipper: _RectClipper(view.rectToView(view.area)),
      child: Stack(fit: StackFit.expand, children: [image]),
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

/// The selection frame and its handles, the marquee, and the crop frame.
class EditorChromePainter extends CustomPainter {
  EditorChromePainter({
    required this.c,
    required this.view,
    required this.colors,
  }) : bounds = c.selectedBounds,
       handles = c.handles,
       marquee = c.marquee,
       crop = c.tool == EditorTool.crop ? c.cropDraft : null,
       cropHandles = c.cropHandles;

  final EditorController c;
  final EditorView view;
  final ShowOffColors colors;
  final PixelRect? bounds;
  final Map<Handle, PixelPoint> handles;
  final PixelRect? marquee;
  final PixelRect? crop;
  final Map<Handle, PixelPoint> cropHandles;

  @override
  void paint(Canvas canvas, Size size) {
    final accent = colors.accent;
    if (crop != null) {
      final frame = view.rectToView(crop!);
      final whole = view.rectToView(view.area);
      canvas.drawPath(
        Path.combine(
          PathOperation.difference,
          Path()..addRect(whole),
          Path()..addRect(frame),
        ),
        Paint()..color = ShowOffCanvas.scrim,
      );
      final thin = Paint()
        ..color = ShowOffCanvas.guide
        ..strokeWidth = 1;
      for (var i = 1; i < 3; i++) {
        final x = frame.left + frame.width * i / 3;
        final y = frame.top + frame.height * i / 3;
        canvas
          ..drawLine(Offset(x, frame.top), Offset(x, frame.bottom), thin)
          ..drawLine(Offset(frame.left, y), Offset(frame.right, y), thin);
      }
      canvas.drawRect(
        frame,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.5
          ..color = ShowOffCanvas.handle,
      );
      for (final p in cropHandles.values) {
        _square(canvas, view.toView(p), accent);
      }
      return;
    }
    final m = marquee;
    if (m != null) {
      final r = view.rectToView(m);
      canvas
        ..drawRect(
          r,
          Paint()..color = accent.withValues(alpha: ShowOffCanvas.marqueeFill),
        )
        ..drawRect(
          r.deflate(0.5),
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1
            ..color = accent,
        );
    }
    final b = bounds;
    if (b == null) return;
    final r = view.rectToView(b).inflate(1.5);
    canvas
      ..drawRect(
        r,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 3
          ..color = ShowOffCanvas.halo,
      )
      ..drawRect(
        r,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.2
          ..color = accent,
      );
    for (final MapEntry(:key, :value) in handles.entries) {
      final at = view.toView(value);
      if (key == Handle.from || key == Handle.to || key == Handle.tip) {
        canvas
          ..drawCircle(at, 5, Paint()..color = ShowOffCanvas.handle)
          ..drawCircle(
            at,
            5,
            Paint()
              ..style = PaintingStyle.stroke
              ..strokeWidth = 1.5
              ..color = accent,
          );
      } else {
        _square(canvas, at, accent);
      }
    }
  }

  void _square(Canvas canvas, Offset at, Color accent) {
    final r = Rect.fromCenter(center: at, width: 8, height: 8);
    canvas
      ..drawRect(r, Paint()..color = ShowOffCanvas.handle)
      ..drawRect(
        r,
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.2
          ..color = accent,
      );
  }

  @override
  bool shouldRepaint(EditorChromePainter old) => true;
}

/// The field text is typed in, over the picture where the text will be.
class EditorInlineText extends StatefulWidget {
  const EditorInlineText({
    super.key,
    required this.edit,
    required this.view,
    required this.onDone,
  });

  final TextEdit edit;
  final EditorView view;
  final ValueChanged<String> onDone;

  @override
  State<EditorInlineText> createState() => _EditorInlineTextState();
}

class _EditorInlineTextState extends State<EditorInlineText> {
  late final _text = TextEditingController(text: widget.edit.initial);
  late final _node = FocusNode(onKeyEvent: _onKey);
  var _done = false;

  @override
  void initState() {
    super.initState();
    _text.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _text.text.length,
    );
    _node.addListener(() {
      if (!_node.hasFocus) _finish();
    });
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _node.requestFocus();
    });
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final enter =
        event.logicalKey == LogicalKeyboardKey.enter ||
        event.logicalKey == LogicalKeyboardKey.numpadEnter;
    if (event.logicalKey == LogicalKeyboardKey.escape ||
        (enter && !HardwareKeyboard.instance.isShiftPressed)) {
      _finish();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  void _finish() {
    if (_done) return;
    _done = true;
    widget.onDone(_text.text);
  }

  @override
  void dispose() {
    _done = true;
    _text.dispose();
    _node.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final v = widget.view;
    final shape = widget.edit.shape;
    final (
      Offset at,
      double size,
      double? width,
      Color color,
    ) = switch (shape) {
      TextShape() => (
        v.toView(shape.origin),
        shape.fontSize * v.scale,
        shape.width == null ? null : shape.width! * v.scale,
        Color(shape.color.argb),
      ),
      CalloutShape() => (
        v.toView(
          PixelPoint(
            shape.rect.normalized().x + shape.fontSize * calloutPadding,
            shape.rect.normalized().y + shape.fontSize * calloutPadding,
          ),
        ),
        shape.fontSize * v.scale,
        (shape.rect.normalized().w - 2 * shape.fontSize * calloutPadding) *
            v.scale,
        Color(shape.color.argb),
      ),
      _ => (Offset.zero, 14.0, null, ShowOffPalette.mediaBlack),
    };
    final background = shape is CalloutShape
        ? Color(shape.fill.argb)
        : context.colors.surface.withValues(alpha: 0.92);
    return Positioned(
      key: EditorScreen.textFieldKey,
      left: at.dx - 3,
      top: at.dy - 3,
      child: Container(
        constraints: BoxConstraints(
          minWidth: width ?? 60,
          maxWidth: width == null ? 900 : width + 6,
        ),
        padding: const EdgeInsets.all(3),
        decoration: BoxDecoration(
          color: background,
          border: Border.all(color: context.colors.accent),
          borderRadius: BorderRadius.circular(ShowOffRadius.xs),
        ),
        child: IntrinsicWidth(
          child: TextField(
            controller: _text,
            focusNode: _node,
            maxLines: null,
            keyboardType: TextInputType.multiline,
            cursorColor: color,
            style: TextStyle(
              fontSize: size.clamp(6, 400),
              height: textLineHeight,
              color: color,
            ),
            decoration: const InputDecoration.collapsed(
              hintText: 'Type, then Return',
              filled: false,
            ),
          ),
        ),
      ),
    );
  }
}

/// The tools, then the actions on the result.
class _Toolbar extends StatelessWidget {
  const _Toolbar({required this.c, required this.onSaveAs});

  final EditorController c;
  final VoidCallback onSaveAs;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final ready = c.ready;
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
                  for (final tool in EditorTool.values)
                    EditorToolButton(
                      tool: tool,
                      selected: c.tool == tool,
                      onTap: ready ? () => c.setTool(tool) : null,
                    ),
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
          ActionButton(
            label: 'Copy',
            shortcut: '⌘C',
            onPressed: ready ? c.copy : null,
          ),
          ActionButton(
            label: 'Save',
            shortcut: '⌘S',
            primary: true,
            onPressed: ready ? c.save : null,
          ),
          const SizedBox(width: 4),
          ActionButton(
            label: 'Save As',
            shortcut: '⇧⌘S',
            onPressed: ready ? onSaveAs : null,
          ),
        ],
      ),
    );
  }
}

/// A toolbar button for one tool, showing its key.
class EditorToolButton extends StatelessWidget {
  const EditorToolButton({
    super.key,
    required this.tool,
    required this.selected,
    required this.onTap,
    this.keyLabel,
    this.onFloat = false,
  });

  /// The tool.
  final EditorTool tool;

  /// Whether it is the armed tool.
  final bool selected;

  /// Arms the tool.
  final VoidCallback? onTap;

  /// The key shown, when a window binds the tool to another key than its
  /// own ([EditorTool.keyLabel]).
  final String? keyLabel;

  /// Drawn on a float (the presenter's bar): float colours in either
  /// appearance, and the accent fill for the armed tool.
  final bool onFloat;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final keyLabel = this.keyLabel ?? tool.keyLabel;
    final fill = onFloat ? c.floatAccent : c.selection;
    final edge = onFloat ? c.floatAccent : c.accent;
    final icon = selected
        ? (onFloat ? c.onFloatAccent : c.accent)
        : (onFloat ? c.floatText : c.text);
    final keyColor = selected && onFloat
        ? c.onFloatAccent
        : (onFloat ? c.floatSecondary : c.secondary);
    return ShowOffTooltip(
      name: tool.label,
      shortcut: keyLabel,
      child: Semantics(
        button: true,
        selected: selected,
        label: '${tool.label}, key $keyLabel',
        child: MouseRegion(
          cursor: SystemMouseCursors.click,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: onTap,
            child: Container(
              width: 38,
              height: 34,
              margin: const EdgeInsets.only(right: 2),
              decoration: BoxDecoration(
                color: selected ? fill : null,
                borderRadius: BorderRadius.circular(controlRadius),
                border: Border.all(
                  color: selected ? edge : ShowOffPalette.transparent,
                ),
              ),
              child: ExcludeSemantics(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  children: [
                    Icon(tool.icon, size: 16, color: icon),
                    Text(
                      keyLabel,
                      style: TextStyle(
                        fontSize: ShowOffFontSize.micro,
                        height: 1.1,
                        color: keyColor,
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

/// A toolbar icon button with a tooltip naming its key.
class EditorIconAction extends StatelessWidget {
  const EditorIconAction({
    super.key,
    required this.icon,
    required this.label,
    required this.keys,
    required this.onTap,
  });

  final IconData icon;
  final String label;
  final String keys;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final enabled = onTap != null;
    return ShowOffTooltip(
      name: label,
      shortcut: keys,
      child: Semantics(
        button: true,
        enabled: enabled,
        label: label,
        child: MouseRegion(
          cursor: enabled ? SystemMouseCursors.click : MouseCursor.defer,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: onTap,
            child: SizedBox(
              width: 30,
              height: controlHeight,
              child: Icon(
                icon,
                size: 17,
                color: enabled ? c.text : c.secondary.withValues(alpha: 0.5),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// The style of the selection or of the armed tool; or what the crop tool
/// does.
class EditorStyleBar extends StatelessWidget {
  const EditorStyleBar({super.key, required this.c});

  final EditorController c;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final small = TextStyle(
      fontSize: ShowOffFontSize.caption,
      color: colors.secondary,
    );
    Widget body;
    if (c.tool == EditorTool.crop) {
      final draft = c.cropDraft;
      body = Row(
        children: [
          Text(
            draft == null
                ? 'Drag to crop.'
                : 'Crop ${draft.w.round()} × ${draft.h.round()} px. '
                      'Drag the frame or its handles.',
            style: small,
          ),
          const SizedBox(width: 8),
          ActionButton(
            label: 'Reset Crop',
            onPressed: c.document?.crop == null ? null : c.resetCrop,
          ),
          ActionButton(
            label: 'Done',
            shortcut: 'Return',
            onPressed: c.finishCrop,
          ),
        ],
      );
    } else {
      final current = c.currentStyle;
      if (current == null) {
        body = Text(
          c.tool != EditorTool.select
              ? ''
              : c.selection.isNotEmpty
              ? '${c.selection.length} selected. Drag to move, a handle '
                    'to resize (⇧ keeps proportion, ⌥ from the centre). '
                    '⌫ deletes, [ and ] reorder.'
              : 'Click to select, ⇧-click to add, drag across to select '
                    'several, ⌘A all. Arrows nudge (⇧ 10 px), ⌫ deletes, '
                    '[ and ] reorder, Return edits text.',
          style: small,
        );
      } else {
        body = _styleControls(context, current);
      }
    }
    return Container(
      color: colors.bar,
      height: 36,
      padding: const EdgeInsets.symmetric(horizontal: 12),
      alignment: Alignment.centerLeft,
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: body,
      ),
    );
  }

  Widget _styleControls(BuildContext context, EditorStyleSubject subject) {
    final (:tool, style: s, :controls, :count) = subject;
    final colors = context.colors;
    Widget label(String text) => Padding(
      padding: const EdgeInsets.only(right: 6, left: 10),
      child: Text(
        text,
        style: TextStyle(
          fontSize: ShowOffFontSize.caption,
          color: colors.secondary,
        ),
      ),
    );
    String n(double v) => v == v.roundToDouble() ? '${v.round()}' : '$v';
    return Row(
      children: [
        Text(
          count > 1
              ? '$count selected'
              : count == 1
              ? 'Selected ${tool.label.toLowerCase()}'
              : tool.label,
          style: const TextStyle(
            fontSize: ShowOffFontSize.body,
            fontWeight: FontWeight.w600,
          ),
        ),
        if (controls.contains(StyleControl.color)) ...[
          label('Colour'),
          for (final colour in editorPalette)
            _Swatch(
              color: colour,
              selected: colour.withAlpha(255) == s.color.withAlpha(255),
              onTap: () => c.changeStyle(StyleChange(color: colour)),
            ),
          _CustomColour(
            color: s.color,
            onColour: (colour) => c.changeStyle(StyleChange(color: colour)),
          ),
        ],
        if (controls.contains(StyleControl.width)) ...[
          label('Width'),
          Segmented<double>(
            segments: [for (final w in editorWidths) (w, n(w), null)],
            selected: s.width,
            onSelected: (w) => c.changeStyle(StyleChange(width: w)),
          ),
        ],
        if (controls.contains(StyleControl.fontSize)) ...[
          label('Size'),
          Segmented<double>(
            segments: [for (final w in editorFontSizes) (w, n(w), null)],
            selected: s.fontSize,
            onSelected: (w) => c.changeStyle(StyleChange(fontSize: w)),
          ),
        ],
        if (controls.contains(StyleControl.fill)) ...[
          label(tool == EditorTool.text ? 'Background' : 'Fill'),
          Segmented<bool>(
            segments: const [(false, 'None', null), (true, 'On', null)],
            selected: s.fill,
            onSelected: (f) => c.changeStyle(StyleChange(fill: f)),
          ),
        ],
        if (controls.contains(StyleControl.blurRadius)) ...[
          label('Radius'),
          Segmented<double>(
            segments: [for (final w in editorBlurRadii) (w, n(w), null)],
            selected: s.blurRadius,
            onSelected: (w) => c.changeStyle(StyleChange(blurRadius: w)),
          ),
        ],
        if (controls.contains(StyleControl.cellSize)) ...[
          label('Cell'),
          Segmented<double>(
            segments: [for (final w in editorCellSizes) (w, n(w), null)],
            selected: s.cellSize,
            onSelected: (w) => c.changeStyle(StyleChange(cellSize: w)),
          ),
        ],
        if (controls.contains(StyleControl.dim)) ...[
          label('Dim'),
          Segmented<double>(
            segments: [
              for (final w in editorDims) (w, '${(w * 100).round()} %', null),
            ],
            selected: s.dim,
            onSelected: (w) => c.changeStyle(StyleChange(dim: w)),
          ),
        ],
      ],
    );
  }
}

class _Swatch extends StatelessWidget {
  const _Swatch({
    required this.color,
    required this.selected,
    required this.onTap,
  });

  final AnnotColor color;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Semantics(
      button: true,
      selected: selected,
      label: 'Colour ${color.hex.substring(0, 7)}',
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: GestureDetector(
          onTap: onTap,
          child: Container(
            width: 20,
            height: 20,
            margin: const EdgeInsets.only(right: 4),
            decoration: BoxDecoration(
              color: Color(color.argb),
              shape: BoxShape.circle,
              border: Border.all(
                color: selected ? c.accent : c.border,
                width: selected ? 2.5 : 1,
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// "Custom": a `#rrggbb` field.
class _CustomColour extends StatefulWidget {
  const _CustomColour({required this.color, required this.onColour});

  final AnnotColor color;
  final ValueChanged<AnnotColor> onColour;

  @override
  State<_CustomColour> createState() => _CustomColourState();
}

class _CustomColourState extends State<_CustomColour> {
  late final _text = TextEditingController(
    text: widget.color.hex.substring(0, 7),
  );

  @override
  void didUpdateWidget(_CustomColour old) {
    super.didUpdateWidget(old);
    if (old.color != widget.color) {
      _text.text = widget.color.hex.substring(0, 7);
    }
  }

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return SizedBox(
      width: 78,
      height: controlHeight,
      child: TextField(
        controller: _text,
        style: const TextStyle(fontSize: ShowOffFontSize.body),
        decoration: const InputDecoration(hintText: '#rrggbb'),
        onSubmitted: (value) {
          final colour = AnnotColor.tryParse(value);
          if (colour != null) widget.onColour(colour);
        },
      ),
    );
  }
}

/// Output size, zoom, what just happened, and Revert.
class _StatusBar extends StatelessWidget {
  const _StatusBar({required this.c, this.problem});

  final EditorController c;

  /// A lasting problem (no live preview), shown when there is no notice.
  final String? problem;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final small = TextStyle(
      fontSize: ShowOffFontSize.caption,
      color: colors.secondary,
    );
    final size = c.outputSize;
    return Container(
      color: colors.bar,
      height: 30,
      padding: const EdgeInsets.symmetric(horizontal: 12),
      child: Row(
        children: [
          if (c.ready)
            Semantics(
              label: 'Output size',
              child: Text('${size.width} × ${size.height} px', style: small),
            ),
          const SizedBox(width: 14),
          if (c.ready) ...[
            EditorIconAction(
              icon: ShowOffIcons.remove,
              label: 'Zoom Out',
              keys: '⌘-',
              onTap: () => c.zoomStep(-1),
            ),
            SizedBox(
              width: 72,
              child: Text(
                c.fit ? 'Fit ${c.zoomPercent} %' : '${c.zoomPercent} %',
                textAlign: TextAlign.center,
                style: small,
              ),
            ),
            EditorIconAction(
              icon: ShowOffIcons.add,
              label: 'Zoom In',
              keys: '⌘+',
              onTap: () => c.zoomStep(1),
            ),
            const SizedBox(width: 4),
            ShowOffTooltip.entries(
              entries: const [('Fit', '⌘0'), ('100 %', '⌘1')],
              child: const KeyHints([('⌘0', 'fit'), ('⌘1', 'actual size')]),
            ),
          ],
          const SizedBox(width: ShowOffSpace.lg),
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
                : const SizedBox.shrink(),
          ),
          ActionButton(
            label: 'Revert to Original',
            shortcut: '⇧⌘R',
            danger: true,
            onPressed: c.ready && (c.document?.hasEdits ?? false)
                ? c.revert
                : null,
          ),
        ],
      ),
    );
  }
}
