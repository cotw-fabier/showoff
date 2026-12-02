import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';
import '../../app/import_center.dart';
import '../../app/platform_bridge.dart';
import '../../app/shortcuts.dart';
import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';
import '../export/export_panel.dart';
import '../settings/settings_controller.dart';
import 'library_controller.dart';

const _gridPadding = 16.0;
const _gridSpacing = 12.0;
const _minTileWidth = 172.0;
const _captionHeight = 42.0;

/// The library window: a grid of captures with search, a kind filter, a
/// Quick Look style preview and the quick actions. Everything is reachable
/// from the keyboard, and every shortcut is on screen.
class LibraryView extends ConsumerStatefulWidget {
  /// Creates the page.
  const LibraryView({super.key});

  @override
  ConsumerState<LibraryView> createState() => _LibraryViewState();
}

class _LibraryViewState extends ConsumerState<LibraryView> {
  final _gridFocus = FocusNode(debugLabel: 'library grid');
  final _searchFocus = FocusNode(debugLabel: 'library search');
  final _search = TextEditingController();
  final _scroll = ScrollController();
  StreamSubscription<CoreEvent>? _events;
  var _columns = 1;
  var _rowExtent = 1.0;
  var _previewing = false;
  var _dropHover = false;

  // Bumped when a capture's files are rewritten in place (an edit), so its
  // images are read again: an evicted cache entry alone does not make an
  // `Image` showing the same path load it again.
  final _generation = <String, int>{};

  LibraryController get _controller => ref.read(libraryProvider.notifier);
  LibraryState get _state => ref.read(libraryProvider);

  @override
  void initState() {
    super.initState();
    _searchFocus.onKeyEvent = _onSearchKey;
    _scroll.addListener(() {
      if (_scroll.position.extentAfter < 600) unawaited(_controller.loadMore());
    });
    // A capture's files are rewritten in place when it is edited, and the
    // image cache is keyed by path.
    _events = ref.read(coreProvider).events.listen((event) {
      if (event is! LibraryChanged) return;
      if (event.reason == LibraryChangeReason.added ||
          event.reason == LibraryChangeReason.removed) {
        return;
      }
      for (final item in _state.items) {
        if (event.id != null && event.id != item.id) continue;
        unawaited(FileImage(File(item.thumbPath)).evict());
        unawaited(FileImage(File(item.mediaPath)).evict());
        _generation[item.id] = (_generation[item.id] ?? 0) + 1;
      }
      if (mounted) setState(() {});
    });
  }

  @override
  void dispose() {
    unawaited(_events?.cancel());
    _gridFocus.dispose();
    _searchFocus.dispose();
    _search.dispose();
    _scroll.dispose();
    super.dispose();
  }

  // Selection and actions.

  void _withSelected(void Function(CaptureItem item) action) {
    final item = _state.selected;
    if (item != null) action(item);
  }

  void _move(int delta) {
    _controller.moveSelection(delta);
    _revealSelection();
  }

  void _moveTo(int index) {
    _controller.selectIndex(index);
    _revealSelection();
  }

  void _revealSelection() {
    final index = _state.selectedIndex;
    if (index < 0 || !_scroll.hasClients) return;
    final position = _scroll.position;
    final top = _gridPadding + (index ~/ _columns) * _rowExtent;
    final bottom = top + _rowExtent;
    if (top - _gridPadding < position.pixels) {
      position.jumpTo(top - _gridPadding);
    } else if (bottom > position.pixels + position.viewportDimension) {
      position.jumpTo(
        (bottom - position.viewportDimension).clamp(
          0,
          position.maxScrollExtent,
        ),
      );
    }
  }

  void _focusSearch() {
    setState(() => _previewing = false);
    _searchFocus.requestFocus();
    _search.selection = TextSelection(
      baseOffset: 0,
      extentOffset: _search.text.length,
    );
  }

  void _clearSearch() {
    _search.clear();
    unawaited(_controller.setQuery(''));
  }

  void _togglePreview() {
    if (_state.selected == null) return;
    setState(() => _previewing = !_previewing);
  }

  void _setKind(CaptureKind? kind) => unawaited(_controller.setKind(kind));

  Future<void> _export(CaptureItem item) async {
    if (!item.kind.isTimeline) return;
    if (item.kind == CaptureKind.show && !item.isRecordedShow) return;
    final job = await showExportPanel(context, itemId: item.id);
    if (job != null) _controller.exportQueued(job);
  }

  void _openInPlayer(CaptureItem item) {
    if (item.kind == CaptureKind.video) {
      unawaited(_controller.openInPlayer(item));
    }
  }

  Future<void> _contextMenu(CaptureItem item, Offset at) async {
    if (!_state.marked.contains(item.id)) _controller.select(item.id);
    final video = item.kind == CaptureKind.video;
    final storyboard = item.kind == CaptureKind.storyboard;
    final slides = _state.slideCandidates;
    final overlay =
        Overlay.of(context).context.findRenderObject()! as RenderBox;
    final local = overlay.globalToLocal(at);
    PopupMenuItem<VoidCallback> entry(
      String label,
      String keys,
      VoidCallback action,
    ) => PopupMenuItem(
      value: action,
      height: 30,
      child: Row(
        children: [
          Expanded(
            child: Text(
              label,
              style: const TextStyle(fontSize: ShowOffFontSize.body),
            ),
          ),
          const SizedBox(width: 16),
          Keycap(keys),
        ],
      ),
    );
    final action = await showMenu<VoidCallback>(
      context: context,
      position: RelativeRect.fromLTRB(
        local.dx,
        local.dy,
        overlay.size.width - local.dx,
        overlay.size.height - local.dy,
      ),
      items: [
        entry('Edit', '⌘E', () => _controller.openInEditor(item)),
        if (storyboard)
          entry('Narrate', '⇧⌘R', () => _controller.narrate(item)),
        if (item.kind == CaptureKind.show)
          entry('Edit Plan', '⇧⌘R', () => _controller.editPlan(item)),
        if (item.kind == CaptureKind.still || video)
          entry(
            slides.length > 1 ? 'New Show of ${slides.length}' : 'New Show',
            '⌥⌘N',
            () => unawaited(_controller.newShow()),
          ),
        if (video)
          entry('Open in Default Player', '⌘O', () => _openInPlayer(item)),
        if (video || storyboard || item.isRecordedShow)
          entry('Export…', '⇧⌘E', () => unawaited(_export(item))),
        if (slides.isNotEmpty)
          entry(
            slides.length == 1
                ? 'New Storyboard'
                : 'New Storyboard of ${slides.length}',
            '⇧⌘N',
            () => unawaited(_controller.newStoryboard()),
          ),
        entry('Copy', '⌘C', () => _controller.copy(item)),
        entry('Save As…', '⌘S', () => _controller.saveAs(item)),
        entry('Reveal in Finder', '⌘R', () => _controller.reveal(item)),
        entry('Delete', '⌘⌫', () => _controller.delete(item)),
      ],
    );
    action?.call();
  }

  // Keys.

  Map<ShortcutActivator, VoidCallback> get _shortcuts {
    const on = SingleActivator.new;
    // A key typed into a native panel is the panel's, even when the view
    // under it hears it too.
    return _unlessPanel({
      on(LogicalKeyboardKey.keyF, meta: true): _focusSearch,
      on(LogicalKeyboardKey.keyN, meta: true): _controller.newCapture,
      on(LogicalKeyboardKey.keyN, meta: true, shift: true): () =>
          unawaited(_controller.newStoryboard()),
      on(LogicalKeyboardKey.keyN, meta: true, alt: true): () =>
          unawaited(_controller.newShow()),
      on(LogicalKeyboardKey.digit5, meta: true): () =>
          _setKind(CaptureKind.show),
      on(LogicalKeyboardKey.keyI, meta: true): _controller.pickImport,
      on(LogicalKeyboardKey.keyA, meta: true): _controller.markAll,
      on(LogicalKeyboardKey.keyR, meta: true, shift: true): () =>
          _withSelected((item) => unawaited(_controller.narrate(item))),
      on(LogicalKeyboardKey.digit4, meta: true): () =>
          _setKind(CaptureKind.storyboard),
      on(LogicalKeyboardKey.comma, meta: true): _controller.openSettings,
      on(LogicalKeyboardKey.digit1, meta: true): () => _setKind(null),
      on(LogicalKeyboardKey.digit2, meta: true): () =>
          _setKind(CaptureKind.still),
      on(LogicalKeyboardKey.digit3, meta: true): () =>
          _setKind(CaptureKind.video),
      on(LogicalKeyboardKey.keyC, meta: true): () =>
          _withSelected(_controller.copy),
      on(LogicalKeyboardKey.keyS, meta: true): () =>
          _withSelected(_controller.saveAs),
      on(LogicalKeyboardKey.keyR, meta: true): () =>
          _withSelected(_controller.reveal),
      on(LogicalKeyboardKey.keyE, meta: true): () =>
          _withSelected(_controller.openInEditor),
      on(LogicalKeyboardKey.keyE, meta: true, shift: true): () =>
          _withSelected((item) => unawaited(_export(item))),
      on(LogicalKeyboardKey.keyE, meta: true, alt: true): _controller.openQueue,
      on(LogicalKeyboardKey.keyO, meta: true): () =>
          _withSelected(_openInPlayer),
      on(LogicalKeyboardKey.keyD, meta: true): () => _withSelected((item) {
        if (item.recovered) unawaited(_controller.dismissRecovered(item));
      }),
      on(LogicalKeyboardKey.backspace, meta: true): () =>
          _withSelected(_controller.delete),
      on(LogicalKeyboardKey.keyZ, meta: true): _controller.undoDelete,
    });
  }

  static Map<ShortcutActivator, VoidCallback> _unlessPanel(
    Map<ShortcutActivator, VoidCallback> bindings,
  ) => {
    for (final MapEntry(:key, :value) in bindings.entries)
      key: () {
        if (!PlatformBridge.panelHasTheKeys) value();
      },
  };

  // Unmodified keys act on the grid only while the grid itself has the
  // focus, so they still type into the search field.
  KeyEventResult _onGridKey(FocusNode node, KeyEvent event) {
    if (!node.hasPrimaryFocus || event is KeyUpEvent) {
      return KeyEventResult.ignored;
    }
    // A key typed into a native panel is the panel's: it must not move the
    // focus out of the grid either (an arrow would traverse to a button,
    // which the panel's Return would then press).
    if (PlatformBridge.panelHasTheKeys) {
      return HardwareKeyboard.instance.isMetaPressed
          ? KeyEventResult.ignored
          : KeyEventResult.handled;
    }
    final keys = HardwareKeyboard.instance;
    if (keys.isMetaPressed || keys.isControlPressed || keys.isAltPressed) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.arrowRight) {
      _move(1);
    } else if (key == LogicalKeyboardKey.arrowLeft) {
      _move(-1);
    } else if (key == LogicalKeyboardKey.arrowDown) {
      _move(_columns);
    } else if (key == LogicalKeyboardKey.arrowUp) {
      _move(-_columns);
    } else if (key == LogicalKeyboardKey.home) {
      _moveTo(0);
    } else if (key == LogicalKeyboardKey.end) {
      _moveTo(_state.items.length - 1);
    } else if (event is KeyRepeatEvent) {
      return KeyEventResult.ignored;
    } else if (key == LogicalKeyboardKey.space) {
      _togglePreview();
    } else if (key == LogicalKeyboardKey.enter ||
        key == LogicalKeyboardKey.numpadEnter) {
      _withSelected(_controller.openInEditor);
    } else if (key == LogicalKeyboardKey.delete) {
      _withSelected(_controller.delete);
    } else if (key == LogicalKeyboardKey.slash) {
      _focusSearch();
    } else if (key == LogicalKeyboardKey.escape) {
      if (_previewing) {
        setState(() => _previewing = false);
      } else if (_state.marked.isNotEmpty) {
        _controller.clearMarks();
      } else if (_state.query.isNotEmpty) {
        _clearSearch();
      } else {
        return KeyEventResult.ignored;
      }
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  KeyEventResult _onSearchKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent) return KeyEventResult.ignored;
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.escape) {
      if (_search.text.isNotEmpty) _clearSearch();
      _gridFocus.requestFocus();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowDown ||
        key == LogicalKeyboardKey.enter) {
      _gridFocus.requestFocus();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    final state = ref.watch(libraryProvider);
    final c = context.colors;
    final selected = state.selected;
    return CallbackShortcuts(
      bindings: _shortcuts,
      child: Focus(
        focusNode: _gridFocus,
        autofocus: true,
        onKeyEvent: _onGridKey,
        child: Column(
          children: [
            _Toolbar(
              search: _search,
              searchFocus: _searchFocus,
              state: state,
              onQuery: (text) => unawaited(_controller.setQuery(text)),
              onKind: _setKind,
              onNewCapture: _controller.newCapture,
              onImport: _controller.pickImport,
            ),
            Divider(height: 1, thickness: 1, color: c.border),
            Expanded(
              child: Stack(
                children: [
                  Positioned.fill(
                    child: FileDropRegion(
                      onHover: (over) => setState(() => _dropHover = over),
                      onDrop: (paths) =>
                          unawaited(_controller.importFiles(paths)),
                      child: _body(state),
                    ),
                  ),
                  if (_dropHover)
                    Positioned.fill(
                      child: IgnorePointer(
                        child: Container(
                          key: const ValueKey('library.dropTarget'),
                          margin: const EdgeInsets.all(6),
                          decoration: BoxDecoration(
                            color: c.accent.withValues(alpha: 0.08),
                            border: Border.all(color: c.accent, width: 2),
                            borderRadius: BorderRadius.circular(
                              ShowOffRadius.md,
                            ),
                          ),
                          alignment: Alignment.center,
                          child: Text(
                            'Drop to import into the library',
                            style: TextStyle(
                              color: c.accent,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                      ),
                    ),
                  if (_previewing && selected != null)
                    Positioned.fill(
                      child: _Preview(
                        item: selected,
                        generation: _generation[selected.id] ?? 0,
                        onClose: () => setState(() => _previewing = false),
                      ),
                    ),
                ],
              ),
            ),
            Divider(height: 1, thickness: 1, color: c.border),
            _ActionBar(
              selected: selected,
              previewing: _previewing,
              onPreview: _togglePreview,
              controller: _controller,
              onExport: (item) => unawaited(_export(item)),
              slides: state.slideCandidates.length,
              onNewStoryboard: () => unawaited(_controller.newStoryboard()),
            ),
            const _ImportProgressBar(),
            _StatusBar(state: state, onUndo: _controller.undoDelete),
          ],
        ),
      ),
    );
  }

  Widget _body(LibraryState state) {
    if (!state.loaded) return const SizedBox.shrink();
    if (state.items.isEmpty) {
      return state.isFiltered
          ? const _EmptyState(
              title: 'No captures match',
              detail: 'Esc clears the search. ⌘1 shows every kind.',
            )
          : _NoCaptures(onNewCapture: _controller.newCapture);
    }
    return LayoutBuilder(
      builder: (context, constraints) {
        final usable = constraints.maxWidth - 2 * _gridPadding + _gridSpacing;
        _columns = (usable ~/ (_minTileWidth + _gridSpacing)).clamp(1, 24);
        final tileWidth = usable / _columns - _gridSpacing;
        final tileHeight = tileWidth * 0.625 + _captionHeight;
        _rowExtent = tileHeight + _gridSpacing;
        return GridView.builder(
          controller: _scroll,
          padding: const EdgeInsets.all(_gridPadding),
          gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: _columns,
            mainAxisExtent: tileHeight,
            crossAxisSpacing: _gridSpacing,
            mainAxisSpacing: _gridSpacing,
          ),
          itemCount: state.items.length,
          itemBuilder: (context, index) {
            final item = state.items[index];
            final marked = state.marked.contains(item.id);
            return _Tile(
              key: ValueKey(item.id),
              item: item,
              generation: _generation[item.id] ?? 0,
              selected: item.id == state.selectedId || marked,
              marked: marked ? state.marked.indexOf(item.id) + 1 : null,
              onSelect: () {
                _gridFocus.requestFocus();
                final keys = HardwareKeyboard.instance;
                if (keys.isMetaPressed) {
                  _controller.toggleMark(item.id);
                } else if (keys.isShiftPressed) {
                  _controller.markRange(item.id);
                } else {
                  _controller.select(item.id);
                }
              },
              onOpen: () => _controller.openInEditor(item),
              onDismissRecovered: () =>
                  unawaited(_controller.dismissRecovered(item)),
              onContextMenu: (at) => unawaited(_contextMenu(item, at)),
              onDrag: () => unawaited(
                ref.read(platformBridgeProvider).startFileDrag([
                  LibraryController.dragPath(item),
                ]),
              ),
            );
          },
        );
      },
    );
  }
}

class _Toolbar extends StatelessWidget {
  const _Toolbar({
    required this.search,
    required this.searchFocus,
    required this.state,
    required this.onQuery,
    required this.onKind,
    required this.onNewCapture,
    required this.onImport,
  });

  final VoidCallback onImport;
  final TextEditingController search;
  final FocusNode searchFocus;
  final LibraryState state;
  final ValueChanged<String> onQuery;
  final ValueChanged<CaptureKind?> onKind;
  final VoidCallback onNewCapture;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    // A narrow window drops the filter's key legends (the shortcuts still
    // work).
    final width = MediaQuery.sizeOf(context).width;
    final roomy = width >= 900;
    final wide = width >= 760;
    return Container(
      color: c.bar,
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
      child: Row(
        children: [
          Flexible(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 260),
              child: TextField(
                controller: search,
                focusNode: searchFocus,
                onChanged: onQuery,
                style: const TextStyle(fontSize: ShowOffFontSize.body),
                decoration: InputDecoration(
                  hintText: 'Search',
                  prefixIcon: Icon(
                    ShowOffIcons.search,
                    size: 16,
                    color: c.secondary,
                  ),
                  prefixIconConstraints: const BoxConstraints(
                    minWidth: 28,
                    minHeight: controlHeight,
                  ),
                  suffixIcon: const Padding(
                    padding: EdgeInsets.only(right: 6),
                    child: Keycap('⌘F'),
                  ),
                  suffixIconConstraints: const BoxConstraints(),
                ),
              ),
            ),
          ),
          const SizedBox(width: 10),
          Flexible(
            flex: 3,
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Segmented<CaptureKind?>(
                selected: state.kind,
                onSelected: onKind,
                segments: [
                  (null, 'All', roomy ? '⌘1' : null),
                  (CaptureKind.still, 'Stills', roomy ? '⌘2' : null),
                  (CaptureKind.video, 'Videos', roomy ? '⌘3' : null),
                  (CaptureKind.storyboard, 'Storyboards', roomy ? '⌘4' : null),
                  (CaptureKind.show, 'Shows', roomy ? '⌘5' : null),
                ],
              ),
            ),
          ),
          const Spacer(),
          const SizedBox(width: 12),
          if (wide)
            ActionButton(label: 'Import…', shortcut: '⌘I', onPressed: onImport),
          ActionButton(
            label: 'New Capture',
            shortcut: '⌘N',
            primary: true,
            onPressed: onNewCapture,
          ),
        ],
      ),
    );
  }
}

class _Tile extends StatelessWidget {
  const _Tile({
    super.key,
    required this.item,
    required this.generation,
    required this.selected,
    this.marked,
    required this.onSelect,
    required this.onOpen,
    required this.onDismissRecovered,
    required this.onContextMenu,
    required this.onDrag,
  });

  final CaptureItem item;
  final int generation;
  final bool selected;

  /// Its place among the marked captures (1 is the first slide), if marked.
  final int? marked;
  final VoidCallback onSelect;
  final VoidCallback onOpen;
  final VoidCallback onDismissRecovered;
  final ValueChanged<Offset> onContextMenu;
  final VoidCallback onDrag;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Semantics(
      label: marked == null ? item.title : '${item.title}, picked $marked',
      selected: selected,
      button: true,
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: (_) => onSelect(),
        onDoubleTap: onOpen,
        onSecondaryTapDown: (details) => onContextMenu(details.globalPosition),
        onPanStart: (_) => onDrag(),
        child: Container(
          decoration: BoxDecoration(
            color: selected ? c.selection : null,
            borderRadius: BorderRadius.circular(ShowOffRadius.sm),
            border: Border.all(
              width: 2,
              color: selected ? c.accent : ShowOffPalette.transparent,
            ),
          ),
          padding: const EdgeInsets.all(4),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    _Thumbnail(path: item.thumbPath, generation: generation),
                    if (item.kind == CaptureKind.video)
                      Align(
                        alignment: Alignment.bottomLeft,
                        child: _Badge(
                          item.durationMs == null
                              ? 'Video'
                              : formatDuration(item.durationMs!),
                          icon: ShowOffIcons.video,
                          semanticsLabel: item.durationMs == null
                              ? 'Video'
                              : 'Video, ${formatDuration(item.durationMs!)}',
                        ),
                      ),
                    if (item.kind == CaptureKind.storyboard)
                      Align(
                        alignment: Alignment.bottomLeft,
                        child: _Badge(
                          [
                            '${item.slides ?? 0} '
                                '${item.slides == 1 ? 'slide' : 'slides'}',
                            if (item.durationMs != null)
                              formatDuration(item.durationMs!),
                          ].join(' · '),
                          icon: ShowOffIcons.storyboard,
                          semanticsLabel:
                              'Storyboard, ${item.slides ?? 0} slides',
                        ),
                      ),
                    if (item.kind == CaptureKind.show)
                      Align(
                        alignment: Alignment.bottomLeft,
                        child: _Badge(
                          [
                            '${item.scenes ?? 0} '
                                '${item.scenes == 1 ? 'scene' : 'scenes'}',
                            if (item.isRecordedShow)
                              formatDuration(item.durationMs!)
                            else
                              'not recorded',
                          ].join(' · '),
                          icon: ShowOffIcons.show,
                          semanticsLabel:
                              'Show, ${item.scenes ?? 0} scenes'
                              '${item.isRecordedShow ? ', recorded' : ''}',
                        ),
                      ),
                    if (item.source.isImport)
                      const Align(
                        alignment: Alignment.topLeft,
                        child: _Badge('Imported', icon: ShowOffIcons.imported),
                      ),
                    if (marked != null)
                      Align(
                        alignment: Alignment.topRight,
                        child: _MarkBadge(marked!),
                      ),
                    if (item.recovered)
                      Align(
                        alignment: Alignment.topLeft,
                        child: _RecoveredBadge(onDismiss: onDismissRecovered),
                      ),
                    if (item.edited)
                      const Align(
                        alignment: Alignment.bottomRight,
                        child: _Badge('Edited'),
                      ),
                    if (marked == null &&
                        item.kind.isTimeline &&
                        (item.edited || item.kind == CaptureKind.storyboard) &&
                        item.exportIsCurrent)
                      const Align(
                        alignment: Alignment.topRight,
                        child: _Badge(
                          'Exported',
                          icon: ShowOffIcons.exported,
                          semanticsLabel: 'Exported since the last edit',
                        ),
                      ),
                  ],
                ),
              ),
              const SizedBox(height: 4),
              Text(
                item.title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: const TextStyle(
                  fontSize: ShowOffFontSize.body,
                  fontWeight: FontWeight.w500,
                ),
              ),
              Text(
                '${formatCaptureTime(item.created)} · '
                '${item.widthPx} × ${item.heightPx}',
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: ShowOffFontSize.caption,
                  color: c.secondary,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _Thumbnail extends StatelessWidget {
  const _Thumbnail({required this.path, required this.generation});

  final String path;
  final int generation;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return ClipRRect(
      borderRadius: BorderRadius.circular(ShowOffRadius.xs),
      child: ColoredBox(
        color: c.well,
        child: Image.file(
          File(path),
          key: ValueKey((path, generation)),
          fit: BoxFit.contain,
          gaplessPlayback: true,
          filterQuality: FilterQuality.medium,
          excludeFromSemantics: true,
          errorBuilder: (context, _, _) => Center(
            child: Icon(ShowOffIcons.image, size: 20, color: c.secondary),
          ),
        ),
      ),
    );
  }
}

class _Badge extends StatelessWidget {
  const _Badge(this.label, {this.icon, this.semanticsLabel});

  final String label;
  final IconData? icon;
  final String? semanticsLabel;

  @override
  Widget build(BuildContext context) {
    return Semantics(
      label: semanticsLabel,
      container: semanticsLabel != null,
      child: Container(
        margin: const EdgeInsets.all(4),
        padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
        decoration: BoxDecoration(
          color: ShowOffPalette.floatBg,
          borderRadius: BorderRadius.circular(ShowOffRadius.xs),
        ),
        child: ExcludeSemantics(
          excluding: semanticsLabel != null,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              if (icon != null) ...[
                Icon(icon, size: 11, color: ShowOffPalette.floatText),
                const SizedBox(width: 3),
              ],
              Flexible(
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: ShowOffType.micro.copyWith(
                    color: ShowOffPalette.floatText,
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Marks a recording finished after a crash, until it is opened or this is
/// dismissed.
class _RecoveredBadge extends StatelessWidget {
  const _RecoveredBadge({required this.onDismiss});

  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Container(
      margin: const EdgeInsets.all(4),
      padding: const EdgeInsets.only(left: 6, right: 2),
      decoration: BoxDecoration(
        color: c.accent,
        borderRadius: BorderRadius.circular(ShowOffRadius.xs),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(
            'Recovered',
            style: ShowOffType.micro.copyWith(color: c.onAccent),
          ),
          Semantics(
            button: true,
            label: 'Dismiss recovered',
            child: MouseRegion(
              cursor: SystemMouseCursors.click,
              // A raw listener: the tile's double-tap recogniser would
              // otherwise hold this tap back.
              child: Listener(
                behavior: HitTestBehavior.opaque,
                onPointerUp: (_) => onDismiss(),
                child: Padding(
                  padding: const EdgeInsets.all(2),
                  child: Icon(ShowOffIcons.close, size: 11, color: c.onAccent),
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _EmptyState extends StatelessWidget {
  const _EmptyState({required this.title, required this.detail, this.action});

  final String title;
  final String detail;
  final Widget? action;

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    return Center(
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(title, style: text.titleMedium),
          const SizedBox(height: 6),
          Text(
            detail,
            textAlign: TextAlign.center,
            style: TextStyle(color: context.colors.secondary),
          ),
          if (action != null) ...[const SizedBox(height: 14), action!],
        ],
      ),
    );
  }
}

class _NoCaptures extends ConsumerWidget {
  const _NoCaptures({required this.onNewCapture});

  final VoidCallback onNewCapture;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final shortcut = ref.watch(settingsProvider).value?.primaryShortcut;
    return _EmptyState(
      title: 'No captures yet',
      detail: shortcut == null
          ? 'Take one from the menu bar, or with New Capture. '
                'Drop images or videos here, or press ⌘I, to import them.'
          : 'Press ${formatAccelerator(shortcut)} in any app to take one. '
                'Drop images or videos here, or press ⌘I, to import them.',
      action: ActionButton(
        label: 'New Capture',
        shortcut: '⌘N',
        onPressed: onNewCapture,
      ),
    );
  }
}

class _Preview extends StatelessWidget {
  const _Preview({
    required this.item,
    required this.generation,
    required this.onClose,
  });

  final CaptureItem item;
  final int generation;
  final VoidCallback onClose;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final still = item.kind == CaptureKind.still;
    final source = [
      item.source.app,
      item.source.windowTitle,
    ].whereType<String>().join(', ');
    return GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: onClose,
      child: Semantics(
        label: 'Preview of ${item.title}',
        container: true,
        child: ColoredBox(
          color: c.well.withValues(alpha: 0.97),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(24, 20, 24, 12),
            child: Column(
              children: [
                Expanded(
                  child: Image.file(
                    // No video player here: a recording shows its poster.
                    File(
                      still || item.kind == CaptureKind.storyboard
                          ? item.mediaPath
                          : item.thumbPath,
                    ),
                    key: ValueKey((item.mediaPath, generation)),
                    fit: BoxFit.contain,
                    gaplessPlayback: true,
                    filterQuality: FilterQuality.medium,
                    excludeFromSemantics: true,
                    errorBuilder: (context, _, _) => Center(
                      child: Text(
                        'This capture cannot be shown.',
                        style: TextStyle(color: c.secondary),
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 10),
                Text(
                  item.title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 2),
                Text(
                  [
                    formatCaptureTime(item.created),
                    if (item.recovered) 'Recovered',
                    if (item.edited) 'Edited',
                    if (item.edited &&
                        item.kind == CaptureKind.video &&
                        item.exportIsCurrent)
                      'Exported ${item.exportedPath!.split('/').last}',
                    if (item.slides != null)
                      '${item.slides} ${item.slides == 1 ? 'slide' : 'slides'}',
                    if (item.source.originalName != null)
                      'Imported from ${item.source.originalName}',
                    if (item.durationMs != null)
                      formatDuration(item.durationMs!),
                    '${item.widthPx} × ${item.heightPx} px',
                    formatBytes(item.bytes),
                    if (source.isNotEmpty) source,
                  ].join(' · '),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: ShowOffFontSize.caption,
                    color: c.secondary,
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

class _ActionBar extends StatelessWidget {
  const _ActionBar({
    required this.selected,
    required this.previewing,
    required this.onPreview,
    required this.controller,
    required this.onExport,
    required this.slides,
    required this.onNewStoryboard,
  });

  final int slides;
  final VoidCallback onNewStoryboard;
  final CaptureItem? selected;
  final bool previewing;
  final VoidCallback onPreview;
  final LibraryController controller;
  final ValueChanged<CaptureItem> onExport;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final item = selected;
    VoidCallback? on(void Function(CaptureItem) action) =>
        item == null ? null : () => action(item);
    return Container(
      color: c.bar,
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 5),
      child: Row(
        children: [
          Expanded(
            child: SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: [
                  // With several picked; one capture's is in its menu.
                  if (slides > 1)
                    ActionButton(
                      label: 'New Storyboard ($slides)',
                      shortcut: '⇧⌘N',
                      primary: true,
                      onPressed: onNewStoryboard,
                    ),
                  ActionButton(
                    label: previewing ? 'Close Preview' : 'Preview',
                    shortcut: 'Space',
                    onPressed: item == null ? null : onPreview,
                  ),
                  ActionButton(
                    label: 'Edit',
                    shortcut: 'Return',
                    onPressed: on(controller.openInEditor),
                  ),
                  if (item?.kind == CaptureKind.show)
                    ActionButton(
                      label: 'Edit Plan',
                      shortcut: '⇧⌘R',
                      primary: !(item?.isRecordedShow ?? false),
                      onPressed: on(controller.editPlan),
                    ),
                  if (item?.kind == CaptureKind.storyboard)
                    ActionButton(
                      label: 'Narrate',
                      shortcut: '⇧⌘R',
                      primary: true,
                      onPressed: on(controller.narrate),
                    ),
                  if (item?.kind == CaptureKind.video)
                    ActionButton(
                      label: 'Open in Player',
                      shortcut: '⌘O',
                      onPressed: on(controller.openInPlayer),
                    ),
                  if ((item?.kind.isTimeline ?? false) &&
                      (item!.kind != CaptureKind.show || item.isRecordedShow))
                    ActionButton(
                      label: 'Export…',
                      shortcut: '⇧⌘E',
                      onPressed: on(onExport),
                    ),
                  ActionButton(
                    label: 'Copy',
                    shortcut: '⌘C',
                    onPressed: on(controller.copy),
                  ),
                  ActionButton(
                    label: 'Save As',
                    shortcut: '⌘S',
                    onPressed: on(controller.saveAs),
                  ),
                  ActionButton(
                    label: 'Reveal',
                    shortcut: '⌘R',
                    onPressed: on(controller.reveal),
                  ),
                  ActionButton(
                    label: 'Delete',
                    shortcut: '⌘⌫',
                    danger: true,
                    onPressed: on(controller.delete),
                  ),
                  if (item != null && item.recovered)
                    ActionButton(
                      label: 'Dismiss Recovered',
                      shortcut: '⌘D',
                      onPressed: on(controller.dismissRecovered),
                    ),
                  ActionButton(
                    label: 'Exports',
                    shortcut: '⌥⌘E',
                    onPressed: controller.openQueue,
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// The bottom line of the window: what just happened, with Undo when it can
/// be taken back, and how many captures match. It has its own row so that a
/// message never takes room from the actions above it.
class _StatusBar extends StatelessWidget {
  const _StatusBar({required this.state, required this.onUndo});

  final LibraryState state;
  final VoidCallback onUndo;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final notice = state.notice;
    final small = TextStyle(
      fontSize: ShowOffFontSize.caption,
      color: c.secondary,
    );
    return Container(
      color: c.bar,
      height: 26,
      padding: const EdgeInsets.symmetric(horizontal: 14),
      child: Row(
        children: [
          Expanded(
            child: Row(
              children: [
                if (notice != null)
                  Flexible(
                    child: Semantics(
                      liveRegion: true,
                      child: Text(
                        notice.text,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: notice.isError
                            ? small.copyWith(color: c.danger)
                            : small,
                      ),
                    ),
                  ),
                if (notice != null && notice.canUndo) ...[
                  const SizedBox(width: 8),
                  _UndoLink(onUndo: onUndo),
                ],
              ],
            ),
          ),
          if (state.loaded) ...[
            const SizedBox(width: 12),
            Text(
              state.total == 1 ? '1 capture' : '${state.total} captures',
              style: small,
            ),
          ],
        ],
      ),
    );
  }
}

/// A marked capture's place in the coming storyboard.
class _MarkBadge extends StatelessWidget {
  const _MarkBadge(this.n);

  final int n;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Container(
      margin: const EdgeInsets.all(4),
      width: 20,
      height: 20,
      alignment: Alignment.center,
      decoration: BoxDecoration(color: c.accent, shape: BoxShape.circle),
      child: Text(
        '$n',
        style: TextStyle(
          fontSize: ShowOffFontSize.caption,
          fontWeight: FontWeight.w600,
          color: c.onAccent,
        ),
      ),
    );
  }
}

/// The import under way: which file, and how far.
class _ImportProgressBar extends ConsumerWidget {
  const _ImportProgressBar();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final center = ref.watch(importCenterProvider);
    return ListenableBuilder(
      listenable: center,
      builder: (context, _) {
        final p = center.progress;
        if (p == null && !center.busy) return const SizedBox.shrink();
        final c = context.colors;
        final name = p?.path.split('/').last ?? '';
        final text = p == null
            ? 'Importing…'
            : 'Importing ${p.done + 1 > p.total ? p.total : p.done + 1} of '
                  '${p.total}: $name';
        return Container(
          key: const ValueKey('library.importProgress'),
          color: c.bar,
          padding: const EdgeInsets.fromLTRB(14, 4, 14, 2),
          child: Row(
            children: [
              Expanded(
                child: Semantics(
                  liveRegion: true,
                  child: Text(
                    text,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(
                      fontSize: ShowOffFontSize.caption,
                      color: c.secondary,
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 10),
              SizedBox(
                width: 160,
                child: LinearProgressIndicator(
                  value: p?.fraction,
                  minHeight: 4,
                  borderRadius: BorderRadius.circular(ShowOffRadius.xs),
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

class _UndoLink extends StatelessWidget {
  const _UndoLink({required this.onUndo});

  final VoidCallback onUndo;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Semantics(
      button: true,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: onUndo,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                'Undo',
                style: TextStyle(
                  fontSize: ShowOffFontSize.caption,
                  fontWeight: FontWeight.w600,
                  color: c.accent,
                ),
              ),
              const SizedBox(width: 5),
              const Keycap('⌘Z'),
            ],
          ),
        ),
      ),
    );
  }
}

const _months = [
  'Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', //
  'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec',
];

/// When a capture was taken, briefly: `Today 15:35`, `Yesterday 09:02`,
/// `28 Nov 15:35`, or with the year when it is not [now]'s.
String formatCaptureTime(DateTime time, {DateTime? now}) {
  now ??= DateTime.now();
  String two(int n) => n.toString().padLeft(2, '0');
  final clock = '${two(time.hour)}:${two(time.minute)}';
  final days = DateTime(
    now.year,
    now.month,
    now.day,
  ).difference(DateTime(time.year, time.month, time.day)).inDays;
  if (days == 0) return 'Today $clock';
  if (days == 1) return 'Yesterday $clock';
  final date = '${time.day} ${_months[time.month - 1]}';
  return time.year == now.year ? '$date $clock' : '$date ${time.year}';
}

/// A recording's length: `0:07`, `12:30`, `1:02:03`.
String formatDuration(int ms) {
  final total = ms ~/ 1000;
  final h = total ~/ 3600;
  final m = total % 3600 ~/ 60;
  final s = (total % 60).toString().padLeft(2, '0');
  return h > 0 ? '$h:${m.toString().padLeft(2, '0')}:$s' : '$m:$s';
}

/// A file size, briefly.
String formatBytes(int bytes) {
  if (bytes < 1000) return '$bytes B';
  if (bytes < 1000 * 1000) return '${(bytes / 1000).round()} KB';
  return '${(bytes / 1e6).toStringAsFixed(1)} MB';
}
