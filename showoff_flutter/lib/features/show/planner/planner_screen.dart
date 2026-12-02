import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../../app/core_provider.dart';
import '../../../app/platform_bridge.dart';
import '../../../ui/controls.dart';
import '../../../ui/empty_state.dart';
import '../../../ui/icons.dart';
import '../../../ui/theme.dart';
import '../../video_editor/library_picker.dart';
import '../accessibility_row.dart';
import '../stage/stage_screen.dart' show sceneIcon;

/// The show planner (wave 20261201054417, goal 1): the scenes of the show
/// [id] in order, each a slide, a clip, a display, a window or a region,
/// with a label, a number key, notes and fill; whether each live scene can
/// be shown now; the output size and the stage display; and Go Live.
///
/// Keys: `↑` / `↓` select, `⌥↑` / `⌥↓` move the selected scene, `⌫` removes
/// it, `⇧⌘L` adds from the library, `⌘1` / `⌘2` / `⌘3` add a display, a
/// window or a region (picked on screen), `⇧⌘R` goes live, `⌘E` opens the
/// recorded show in the editor.
class ShowPlannerScreen extends ConsumerStatefulWidget {
  /// Creates the planner.
  const ShowPlannerScreen({
    super.key,
    required this.id,
    required this.onGoLive,
    this.onClose,
  });

  /// The show.
  final String id;

  /// Opens the stage for the show (the router's).
  final void Function(String id) onGoLive;

  /// Closes the window.
  final VoidCallback? onClose;

  /// The Go Live button.
  static const goLiveKey = ValueKey('planner.goLive');

  /// The row of scene [id].
  static ValueKey<String> sceneKey(String id) => ValueKey('planner.scene $id');

  @override
  ConsumerState<ShowPlannerScreen> createState() => _ShowPlannerScreenState();
}

class _ShowPlannerScreenState extends ConsumerState<ShowPlannerScreen> {
  late final CoreApi _core;
  late final PlatformBridge _bridge;
  late final AppLifecycleListener _lifecycle;
  StreamSubscription<CoreEvent>? _events;
  final _focus = FocusNode(debugLabel: 'planner');

  ShowInfo? _info;
  CaptureItem? _item;
  List<CaptureDisplay> _displays = const [];
  String? _selected;
  String? _status;
  bool _statusIsError = false;
  String? _problem;
  bool _live = false;
  bool _picking = false;
  bool _selecting = false;

  final _title = TextEditingController();
  final _label = TextEditingController();
  final _notes = TextEditingController();
  final _titleFocus = FocusNode(debugLabel: 'planner.title');
  final _labelFocus = FocusNode(debugLabel: 'planner.label');
  final _notesFocus = FocusNode(debugLabel: 'planner.notes');

  @override
  void initState() {
    super.initState();
    _core = ref.read(coreProvider);
    _bridge = ref.read(platformBridgeProvider);
    _events = _core.events.listen(_onEvent);
    _lifecycle = AppLifecycleListener(onResume: () => unawaited(_load()));
    for (final (focus, commit) in [
      (_titleFocus, _commitTitle),
      (_labelFocus, _commitLabel),
      (_notesFocus, _commitNotes),
    ]) {
      focus.addListener(() {
        if (!focus.hasFocus && !_selecting) unawaited(commit());
      });
    }
    unawaited(_load());
    unawaited(_loadDisplays());
  }

  @override
  void dispose() {
    unawaited(_events?.cancel());
    _lifecycle.dispose();
    _focus.dispose();
    for (final c in [_title, _label, _notes]) {
      c.dispose();
    }
    for (final f in [_titleFocus, _labelFocus, _notesFocus]) {
      f.dispose();
    }
    super.dispose();
  }

  void _onEvent(CoreEvent event) {
    switch (event) {
      case LibraryChanged(:final id) when id == widget.id:
        if (event.reason == LibraryChangeReason.removed) {
          setState(() => _problem = 'This show was deleted.');
        } else {
          unawaited(_load());
        }
      case ShowStateChanged(:final state):
        final live = state?.id == widget.id;
        if (live != _live) setState(() => _live = live);
      default:
        break;
    }
  }

  Future<void> _load() async {
    try {
      final info = await _core.showGet(widget.id);
      final item = await _core.libraryGet(widget.id);
      if (!mounted) return;
      setState(() {
        _info = info;
        _item = item;
        _problem = null;
        if (_selected == null || info.plan.scene(_selected!) == null) {
          _selected = info.plan.scenes.firstOrNull?.id;
        }
      });
      _syncFields();
    } on CoreException catch (e) {
      if (!mounted) return;
      setState(
        () => _problem = e.code == CoreErrorCode.notFound
            ? 'This show is no longer in the library.'
            : 'The plan could not be read: ${e.message}',
      );
    }
  }

  Future<void> _loadDisplays() async {
    try {
      final content = await _core.captureContent();
      if (mounted) setState(() => _displays = content.displays);
    } on CoreException {
      // Only "the settings' display" is offered.
    }
  }

  void _syncFields() {
    final plan = _info?.plan;
    if (plan == null) return;
    if (!_titleFocus.hasFocus) _title.text = plan.title;
    final scene = _scene;
    if (!_labelFocus.hasFocus) _label.text = scene?.label ?? '';
    if (!_notesFocus.hasFocus) _notes.text = scene?.notes ?? '';
  }

  Scene? get _scene => _selected == null ? null : _info?.plan.scene(_selected!);

  void _say(String text, {bool error = false}) {
    if (!mounted) return;
    setState(() {
      _status = text;
      _statusIsError = error;
    });
  }

  Future<ShowInfo?> _edit(PlanCommand command, {String? done}) async {
    if (_live) {
      _say('The show is live; change the plan after it.', error: true);
      return null;
    }
    try {
      final info = await _core.showEdit(widget.id, command);
      if (!mounted) return info;
      setState(() => _info = info);
      _syncFields();
      if (done != null) _say(done);
      return info;
    } on CoreException catch (e) {
      _say('Not changed: ${e.message}', error: true);
      return null;
    }
  }

  // Edits.

  Future<void> _commitTitle() async {
    final plan = _info?.plan;
    final text = _title.text.trim();
    if (plan == null || text.isEmpty || text == plan.title) return;
    await _edit(PlanTitleCommand(text));
  }

  Future<void> _commitLabel() async {
    final scene = _scene;
    final text = _label.text.trim();
    if (scene == null || text.isEmpty || text == scene.label) return;
    await _edit(SetSceneCommand(scene: scene.id, label: text));
  }

  Future<void> _commitNotes() async {
    final scene = _scene;
    final text = _notes.text.trim();
    if (scene == null || text == (scene.notes ?? '')) return;
    await _edit(
      SetSceneCommand(
        scene: scene.id,
        notes: Change(text.isEmpty ? null : text),
      ),
    );
  }

  /// Selects scene [id], saving the label and notes typed for the one
  /// before first.
  Future<void> _select(String? id) async {
    _selecting = true;
    try {
      _labelFocus.unfocus();
      _notesFocus.unfocus();
      await _commitLabel();
      await _commitNotes();
    } finally {
      _selecting = false;
    }
    if (!mounted) return;
    setState(() => _selected = id);
    _label.text = _scene?.label ?? '';
    _notes.text = _scene?.notes ?? '';
    _focus.requestFocus();
  }

  void _selectBy(int delta) {
    final scenes = _info?.plan.scenes ?? const <Scene>[];
    if (scenes.isEmpty) return;
    final at = scenes.indexWhere((s) => s.id == _selected);
    final to = (at < 0 ? 0 : at + delta).clamp(0, scenes.length - 1);
    unawaited(_select(scenes[to].id));
  }

  Future<void> _move(int delta) async {
    final scenes = _info?.plan.scenes ?? const <Scene>[];
    final at = scenes.indexWhere((s) => s.id == _selected);
    if (at < 0) return;
    final to = at + delta;
    if (to < 0 || to >= scenes.length) return;
    await _edit(ReorderSceneCommand(scene: scenes[at].id, index: to));
  }

  Future<void> _reorder(int from, int to) async {
    final scenes = _info?.plan.scenes ?? const <Scene>[];
    if (from < 0 || from >= scenes.length) return;
    if (to == from) return;
    await _edit(ReorderSceneCommand(scene: scenes[from].id, index: to));
  }

  Future<void> _remove() async {
    final scene = _scene;
    if (scene == null) return;
    final scenes = _info!.plan.scenes;
    final at = scenes.indexOf(scene);
    final info = await _edit(
      RemoveSceneCommand(scene.id),
      done: 'Removed “${scene.label}”',
    );
    if (info == null || !mounted) return;
    final rest = info.plan.scenes;
    setState(
      () => _selected = rest.isEmpty
          ? null
          : rest[at.clamp(0, rest.length - 1)].id,
    );
    _syncFields();
  }

  Future<void> _setKey(int? key) async {
    final scene = _scene;
    if (scene == null || key == scene.key) return;
    await _edit(SetSceneCommand(scene: scene.id, key: Change(key)));
  }

  Future<void> _setFill(bool fill) async {
    final scene = _scene;
    if (scene == null) return;
    await _edit(SetSceneCommand(scene: scene.id, fill: fill));
  }

  int get _insertAt {
    final scenes = _info?.plan.scenes ?? const <Scene>[];
    final at = scenes.indexWhere((s) => s.id == _selected);
    return at < 0 ? scenes.length : at + 1;
  }

  Future<void> _added(ShowInfo? before, ShowInfo? after) async {
    if (after == null || !mounted) return;
    final old = {for (final s in before?.plan.scenes ?? const <Scene>[]) s.id};
    final fresh = after.plan.scenes.where((s) => !old.contains(s.id));
    if (fresh.isNotEmpty) {
      setState(() => _selected = fresh.last.id);
      _syncFields();
    }
  }

  Future<void> _addFromLibrary() async {
    if (_live) return;
    final ids = await showLibraryPicker(
      context,
      core: _core,
      exclude: widget.id,
    );
    if (ids == null || ids.isEmpty) return;
    final items = <String>[];
    var skipped = 0;
    for (final id in ids) {
      try {
        final item = await _core.libraryGet(id);
        if (item.kind == CaptureKind.still || item.kind == CaptureKind.video) {
          items.add(id);
        } else {
          skipped++;
        }
      } on CoreException {
        skipped++;
      }
    }
    if (items.isEmpty) {
      _say('Only stills and videos can be scenes.', error: true);
      return;
    }
    final before = _info;
    final after = await _edit(
      AddScenesCommand(ids: items, atIndex: _insertAt),
      done:
          'Added ${items.length} '
          '${items.length == 1 ? 'scene' : 'scenes'}'
          '${skipped > 0 ? '; left out $skipped that cannot be scenes' : ''}',
    );
    await _added(before, after);
  }

  Future<void> _pick(String mode) async {
    if (_live || _picking) return;
    setState(() => _picking = true);
    _say(switch (mode) {
      'display' => 'Click a display, or press Esc.',
      'window' => 'Click a window, or press Esc.',
      _ => 'Drag a region, or press Esc.',
    });
    final SceneSource? source;
    try {
      source = await _bridge.pickTarget(mode);
    } finally {
      if (mounted) setState(() => _picking = false);
    }
    if (source == null) {
      _say('Nothing picked.');
      return;
    }
    final before = _info;
    final after = await _edit(
      AddScenesCommand(live: [source], atIndex: _insertAt),
      done: 'Added a ${source.kind.name} scene',
    );
    await _added(before, after);
  }

  Future<void> _pickAgain() async {
    final scene = _scene;
    if (scene == null || !scene.isLive || _live || _picking) return;
    setState(() => _picking = true);
    final SceneSource? source;
    try {
      source = await _bridge.pickTarget(scene.kind.name);
    } finally {
      if (mounted) setState(() => _picking = false);
    }
    if (source == null) return;
    await _edit(
      SceneSourceCommand(scene: scene.id, source: source),
      done: 'Picked “${scene.label}” again',
    );
  }

  void _goLive() {
    final info = _info;
    if (info == null || _live) return;
    if (info.plan.scenes.isEmpty) {
      _say('Add a scene first.', error: true);
      return;
    }
    final missing = [
      for (final s in info.plan.scenes)
        if (!info.isAvailable(s.id)) s.label,
    ];
    if (missing.isNotEmpty) {
      _say(
        'Cannot go live: ${missing.join(', ')} '
        '${missing.length == 1 ? 'is' : 'are'} not available. '
        'Pick ${missing.length == 1 ? 'it' : 'them'} again or remove '
        '${missing.length == 1 ? 'it' : 'them'}.',
        error: true,
      );
      return;
    }
    widget.onGoLive(widget.id);
    _say('Going live…');
  }

  Future<void> _openEditor() async {
    if (!(_info?.recorded ?? false)) {
      _say('Record the show first (⇧⌘R).', error: true);
      return;
    }
    try {
      await _core.uiRequest(UiAction.editorOpen, args: {'id': widget.id});
    } on CoreException catch (e) {
      _say('Could not open the editor: ${e.message}', error: true);
    }
  }

  // Keys.

  bool get _typing {
    final context = FocusManager.instance.primaryFocus?.context;
    if (context == null) return false;
    return context.widget is EditableText ||
        context.findAncestorWidgetOfExactType<EditableText>() != null;
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    if (PlatformBridge.panelHasTheKeys) return KeyEventResult.handled;
    final keys = HardwareKeyboard.instance;
    final key = event.logicalKey;
    final meta = keys.isMetaPressed;
    final shift = keys.isShiftPressed;
    final alt = keys.isAltPressed;
    if (meta && shift && key == LogicalKeyboardKey.keyR) {
      _goLive();
      return KeyEventResult.handled;
    }
    if (meta && shift && key == LogicalKeyboardKey.keyL) {
      unawaited(_addFromLibrary());
      return KeyEventResult.handled;
    }
    if (meta && !shift && !alt) {
      switch (key) {
        case LogicalKeyboardKey.digit1:
          unawaited(_pick('display'));
          return KeyEventResult.handled;
        case LogicalKeyboardKey.digit2:
          unawaited(_pick('window'));
          return KeyEventResult.handled;
        case LogicalKeyboardKey.digit3:
          unawaited(_pick('region'));
          return KeyEventResult.handled;
        case LogicalKeyboardKey.keyE:
          unawaited(_openEditor());
          return KeyEventResult.handled;
        case LogicalKeyboardKey.keyW:
          widget.onClose?.call();
          return KeyEventResult.handled;
      }
    }
    if (_typing) {
      if (key == LogicalKeyboardKey.escape) {
        _focus.requestFocus();
        return KeyEventResult.handled;
      }
      return KeyEventResult.ignored;
    }
    if (meta) return KeyEventResult.ignored;
    switch (key) {
      case LogicalKeyboardKey.arrowUp when alt:
        unawaited(_move(-1));
      case LogicalKeyboardKey.arrowDown when alt:
        unawaited(_move(1));
      case LogicalKeyboardKey.arrowUp:
        _selectBy(-1);
      case LogicalKeyboardKey.arrowDown:
        _selectBy(1);
      case LogicalKeyboardKey.backspace || LogicalKeyboardKey.delete:
        unawaited(_remove());
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  // Layout.

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final info = _info;
    return Focus(
      focusNode: _focus,
      autofocus: true,
      onKeyEvent: _onKey,
      child: ColoredBox(
        color: c.window,
        child: _problem != null
            ? Center(
                child: Text(_problem!, style: TextStyle(color: c.secondary)),
              )
            : info == null
            ? const SizedBox.shrink()
            : Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _header(info),
                  Divider(height: 1, color: c.border),
                  Expanded(
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Expanded(flex: 5, child: _sceneList(info)),
                        VerticalDivider(width: 1, color: c.border),
                        SizedBox(
                          width: 300,
                          child: ColoredBox(
                            color: c.bar,
                            child: _details(info),
                          ),
                        ),
                      ],
                    ),
                  ),
                  Divider(height: 1, color: c.border),
                  _footer(info),
                ],
              ),
      ),
    );
  }

  Widget _header(ShowInfo info) {
    final c = context.colors;
    final plan = info.plan;
    final out = plan.output;
    final presets = <(String, String)>[
      ('${out.width}x${out.height}', '${out.width} × ${out.height}'),
      for (final d in _displays)
        (
          '${(d.frame.w * d.scale).round() ~/ 2 * 2}x'
              '${(d.frame.h * d.scale).round() ~/ 2 * 2}',
          '${d.name}: ${(d.frame.w * d.scale).round()} × '
              '${(d.frame.h * d.scale).round()}',
        ),
      ('3840x2160', '3840 × 2160 (4K)'),
      ('2560x1440', '2560 × 1440'),
      ('1920x1080', '1920 × 1080'),
      ('1280x720', '1280 × 720'),
    ];
    final seen = <String>{};
    final sizes = [
      for (final p in presets)
        if (seen.add(p.$1)) p,
    ];
    final stage = plan.stageDisplay ?? -1;
    return Container(
      color: c.bar,
      padding: const EdgeInsets.fromLTRB(16, 10, 16, 10),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: TextField(
                  key: const ValueKey('planner.title'),
                  controller: _title,
                  focusNode: _titleFocus,
                  enabled: !_live,
                  style: const TextStyle(
                    fontSize: ShowOffFontSize.title,
                    fontWeight: FontWeight.w600,
                  ),
                  decoration: const InputDecoration(
                    isDense: true,
                    border: InputBorder.none,
                    hintText: 'Show title',
                  ),
                  onSubmitted: (_) => _focus.requestFocus(),
                ),
              ),
              if (info.recorded)
                ActionButton(
                  label: 'Open Editor',
                  shortcut: '⌘E',
                  onPressed: () => unawaited(_openEditor()),
                ),
              const SizedBox(width: 6),
              ActionButton(
                key: ShowPlannerScreen.goLiveKey,
                label: _live
                    ? 'Live now'
                    : info.recorded
                    ? 'Go Live Again'
                    : 'Go Live',
                shortcut: '⇧⌘R',
                primary: true,
                onPressed: _live || plan.scenes.isEmpty ? null : _goLive,
              ),
            ],
          ),
          const SizedBox(height: 6),
          Row(
            children: [
              Text('Output', style: TextStyle(color: c.secondary)),
              const SizedBox(width: 8),
              SizedBox(
                width: 210,
                child: PickerBox<String>(
                  key: const ValueKey('planner.output'),
                  enabled: !_live,
                  selected: '${out.width}x${out.height}',
                  items: sizes,
                  onSelected: (v) {
                    final [w, h] = [for (final p in v.split('x')) int.parse(p)];
                    unawaited(_edit(PlanOutputCommand(width: w, height: h)));
                  },
                ),
              ),
              const SizedBox(width: 16),
              Text('Stage', style: TextStyle(color: c.secondary)),
              const SizedBox(width: 8),
              SizedBox(
                width: 230,
                child: PickerBox<int>(
                  key: const ValueKey('planner.stage'),
                  enabled: !_live,
                  selected: stage,
                  items: [
                    (-1, 'The display in Settings'),
                    for (final d in _displays)
                      (d.id, d.main ? '${d.name} (main)' : d.name),
                    if (stage != -1 && !_displays.any((d) => d.id == stage))
                      (stage, 'A display that is not connected'),
                  ],
                  onSelected: (v) => unawaited(
                    _edit(PlanStageDisplayCommand(v < 0 ? null : v)),
                  ),
                ),
              ),
              const Spacer(),
              if (info.recorded && info.durationUs != null)
                Text(
                  'Recorded, ${_duration(info.durationUs! ~/ 1000)}. '
                  'Going live again replaces the take.',
                  style: TextStyle(
                    color: c.secondary,
                    fontSize: ShowOffFontSize.caption,
                  ),
                ),
            ],
          ),
          if (plan.scenes.any((s) => s.kind == SceneKind.window)) ...[
            const SizedBox(height: 6),
            const AccessibilityRow(hideWhenGranted: true),
          ],
          if (_live) ...[
            const SizedBox(height: 6),
            Text(
              'This show is live. The plan can be changed after it.',
              key: const ValueKey('planner.live'),
              style: TextStyle(
                color: c.danger,
                fontSize: ShowOffFontSize.caption,
              ),
            ),
          ],
        ],
      ),
    );
  }

  Widget _sceneList(ShowInfo info) {
    final scenes = info.plan.scenes;
    if (scenes.isEmpty) {
      return const EmptyState(
        heading: 'No scenes yet',
        body:
            'Add slides and clips from the library, or a display, window '
            'or region to show live.',
        action: 'adds from the library',
        shortcut: '⇧⌘L',
      );
    }
    return ReorderableListView.builder(
      buildDefaultDragHandles: false,
      padding: const EdgeInsets.symmetric(vertical: 6),
      itemCount: scenes.length,
      onReorderItem: (from, to) => unawaited(_reorder(from, to)),
      itemBuilder: (context, i) {
        final scene = scenes[i];
        final available = info.availability(scene.id);
        return _SceneRow(
          key: ShowPlannerScreen.sceneKey(scene.id),
          index: i,
          scene: scene,
          bundle: _item?.bundlePath,
          available: available?.available ?? true,
          reason: available?.reason,
          selected: scene.id == _selected,
          onTap: () => unawaited(_select(scene.id)),
        );
      },
    );
  }

  Widget _details(ShowInfo info) {
    final c = context.colors;
    final scene = _scene;
    if (scene == null) {
      return Center(
        child: Text('Select a scene.', style: TextStyle(color: c.secondary)),
      );
    }
    final available = info.availability(scene.id);
    final takenBy = {
      for (final s in info.plan.scenes)
        if (s.key != null && s.id != scene.id) s.key!: s.label,
    };
    return ListView(
      padding: const EdgeInsets.all(ShowOffSpace.lg),
      children: [
        Row(
          children: [
            Icon(sceneIcon(scene.kind), size: 16, color: c.secondary),
            const SizedBox(width: ShowOffSpace.sm),
            Expanded(
              child: Text(
                _kindLabel(scene),
                style: ShowOffType.title.copyWith(color: c.text),
              ),
            ),
          ],
        ),
        const SizedBox(height: ShowOffSpace.lg),
        _label2('Label'),
        TextField(
          key: const ValueKey('planner.label'),
          controller: _label,
          focusNode: _labelFocus,
          enabled: !_live,
          decoration: const InputDecoration(isDense: true),
          onSubmitted: (_) => _focus.requestFocus(),
        ),
        const SizedBox(height: ShowOffSpace.md),
        _label2('Key'),
        PickerBox<int>(
          key: const ValueKey('planner.key'),
          enabled: !_live,
          selected: scene.key ?? 0,
          items: [
            (0, 'None'),
            for (var k = 1; k <= 9; k++)
              (k, takenBy[k] == null ? '$k' : '$k  (moves from ${takenBy[k]})'),
          ],
          onSelected: (k) => unawaited(_setKey(k == 0 ? null : k)),
        ),
        const SizedBox(height: ShowOffSpace.md),
        Row(
          children: [
            Expanded(child: _label2('Fill the frame (crop) instead of fit')),
            Switch(
              key: const ValueKey('planner.fill'),
              value: scene.fill,
              onChanged: _live ? null : (v) => unawaited(_setFill(v)),
            ),
          ],
        ),
        const SizedBox(height: 8),
        _label2('Notes'),
        TextField(
          key: const ValueKey('planner.notes'),
          controller: _notes,
          focusNode: _notesFocus,
          enabled: !_live,
          minLines: 3,
          maxLines: 8,
          decoration: const InputDecoration(
            isDense: true,
            hintText: 'What to say (shown on the HUD, never recorded)',
          ),
        ),
        if (available != null && !available.available) ...[
          const SizedBox(height: 12),
          Text(
            available.reason ?? 'Not available now.',
            style: TextStyle(
              color: c.danger,
              fontSize: ShowOffFontSize.caption,
            ),
          ),
        ],
        const SizedBox(height: ShowOffSpace.xl),
        Wrap(
          spacing: ShowOffSpace.sm,
          runSpacing: ShowOffSpace.xs,
          children: [
            if (scene.isLive)
              ActionButton(
                key: const ValueKey('planner.pickAgain'),
                label: 'Pick Again…',
                onPressed: _live || _picking
                    ? null
                    : () => unawaited(_pickAgain()),
              ),
            ActionButton(
              label: 'Move Up',
              shortcut: '⌥↑',
              onPressed: _live ? null : () => unawaited(_move(-1)),
            ),
            ActionButton(
              label: 'Move Down',
              shortcut: '⌥↓',
              onPressed: _live ? null : () => unawaited(_move(1)),
            ),
            ActionButton(
              key: const ValueKey('planner.remove'),
              label: 'Remove',
              shortcut: '⌫',
              danger: true,
              onPressed: _live ? null : () => unawaited(_remove()),
            ),
          ],
        ),
      ],
    );
  }

  Widget _label2(String text) => Padding(
    padding: const EdgeInsets.only(bottom: 4),
    child: Text(
      text,
      style: TextStyle(
        color: context.colors.secondary,
        fontSize: ShowOffFontSize.caption,
      ),
    ),
  );

  Widget _footer(ShowInfo info) {
    final c = context.colors;
    final busy = _live || _picking;
    return Container(
      color: c.bar,
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
      child: Row(
        children: [
          ActionButton(
            key: const ValueKey('planner.addLibrary'),
            label: 'Add from Library…',
            shortcut: '⇧⌘L',
            onPressed: busy ? null : () => unawaited(_addFromLibrary()),
          ),
          ActionButton(
            key: const ValueKey('planner.addDisplay'),
            label: 'Display…',
            shortcut: '⌘1',
            onPressed: busy ? null : () => unawaited(_pick('display')),
          ),
          ActionButton(
            key: const ValueKey('planner.addWindow'),
            label: 'Window…',
            shortcut: '⌘2',
            onPressed: busy ? null : () => unawaited(_pick('window')),
          ),
          ActionButton(
            key: const ValueKey('planner.addRegion'),
            label: 'Region…',
            shortcut: '⌘3',
            onPressed: busy ? null : () => unawaited(_pick('region')),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Semantics(
              liveRegion: true,
              child: Text(
                _status ?? _summary(info),
                key: const ValueKey('planner.status'),
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  color: _statusIsError ? c.danger : c.secondary,
                  fontSize: ShowOffFontSize.caption,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  String _summary(ShowInfo info) {
    final scenes = info.plan.scenes;
    final live = scenes.where((s) => s.isLive).length;
    final missing = scenes.where((s) => !info.isAvailable(s.id)).length;
    return [
      '${scenes.length} ${scenes.length == 1 ? 'scene' : 'scenes'}',
      if (live > 0) '$live live',
      if (missing > 0) '$missing not available',
    ].join(' · ');
  }

  String _kindLabel(Scene scene) => switch (scene.source) {
    SlideSceneSource() => 'Slide',
    ClipSceneSource(:final media) =>
      'Clip, ${_duration(media.durationUs ~/ 1000)}',
    DisplaySceneSource(:final display) => 'Display $display, live',
    WindowSceneSource(:final appName, :final title) =>
      'Window${appName == null ? '' : ' of $appName'}'
          '${title == null || title.isEmpty ? '' : ': $title'}, live',
    RegionSceneSource(:final display, :final rect) =>
      'Region ${rect.w.round()} × ${rect.h.round()} pt on display '
          '$display, live',
  };
}

String _duration(int ms) {
  final s = (ms / 1000).round();
  return '${s ~/ 60}:${(s % 60).toString().padLeft(2, '0')}';
}

/// One scene in the planner's list.
class _SceneRow extends StatelessWidget {
  const _SceneRow({
    super.key,
    required this.index,
    required this.scene,
    required this.bundle,
    required this.available,
    required this.reason,
    required this.selected,
    required this.onTap,
  });

  final int index;
  final Scene scene;
  final String? bundle;
  final bool available;
  final String? reason;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final image = switch (scene.source) {
      SlideSceneSource(:final media) when bundle != null =>
        media.path.startsWith('/') ? media.path : '$bundle/${media.path}',
      _ => null,
    };
    return Semantics(
      selected: selected,
      button: true,
      label:
          '${scene.label}, ${scene.kind.name}'
          '${scene.key == null ? '' : ', key ${scene.key}'}'
          '${available ? '' : ', not available'}',
      child: GestureDetector(
        onTap: onTap,
        behavior: HitTestBehavior.opaque,
        child: Container(
          margin: const EdgeInsets.symmetric(horizontal: 8, vertical: 2),
          padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
          decoration: BoxDecoration(
            color: selected ? c.selection : null,
            borderRadius: BorderRadius.circular(ShowOffRadius.sm),
          ),
          child: Row(
            children: [
              ReorderableDragStartListener(
                index: index,
                child: Icon(
                  ShowOffIcons.dragHandle,
                  size: 16,
                  color: c.secondary,
                ),
              ),
              const SizedBox(width: 6),
              SizedBox(
                width: 28,
                child: scene.key == null
                    ? const SizedBox.shrink()
                    : Keycap('${scene.key}'),
              ),
              Container(
                width: 64,
                height: 40,
                decoration: BoxDecoration(
                  color: c.well,
                  borderRadius: BorderRadius.circular(ShowOffRadius.xs),
                ),
                clipBehavior: Clip.antiAlias,
                child: image != null && File(image).existsSync()
                    ? Image.file(
                        File(image),
                        fit: BoxFit.cover,
                        cacheWidth: 128,
                        errorBuilder: (_, _, _) =>
                            Icon(sceneIcon(scene.kind), color: c.secondary),
                      )
                    : Icon(sceneIcon(scene.kind), color: c.secondary),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      scene.label,
                      overflow: TextOverflow.ellipsis,
                      style: const TextStyle(fontWeight: FontWeight.w500),
                    ),
                    Text(
                      [
                        switch (scene.kind) {
                          SceneKind.slide => 'Slide',
                          SceneKind.clip => 'Clip',
                          SceneKind.display => 'Display, live',
                          SceneKind.window => 'Window, live',
                          SceneKind.region => 'Region, live',
                        },
                        if (scene.fill) 'Fill',
                        if (scene.notes != null) 'Notes',
                      ].join(' · '),
                      style: TextStyle(
                        color: c.secondary,
                        fontSize: ShowOffFontSize.caption,
                      ),
                    ),
                  ],
                ),
              ),
              if (!available)
                ShowOffTooltip(
                  name: reason ?? 'Not available now',
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      Icon(ShowOffIcons.error, size: 15, color: c.danger),
                      const SizedBox(width: 4),
                      ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 180),
                        child: Text(
                          reason ?? 'Not available',
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            color: c.danger,
                            fontSize: ShowOffFontSize.caption,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
            ],
          ),
        ),
      ),
    );
  }
}
