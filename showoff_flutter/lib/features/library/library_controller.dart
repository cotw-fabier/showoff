import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';
import '../../app/import_center.dart';
import '../../app/platform_bridge.dart';

/// A line in the library's status area.
class LibraryNotice {
  /// Creates the notice.
  const LibraryNotice(this.text, {this.isError = false, this.canUndo = false});

  /// What happened.
  final String text;

  /// Whether it is a failure.
  final bool isError;

  /// Whether ⌘Z takes it back.
  final bool canUndo;
}

/// What the library window shows.
class LibraryState {
  /// Creates the state.
  const LibraryState({
    this.items = const [],
    this.total = 0,
    this.query = '',
    this.kind,
    this.selectedId,
    this.loaded = false,
    this.notice,
    this.marked = const [],
  });

  /// The captures loaded so far, newest first, without one awaiting undo.
  final List<CaptureItem> items;

  /// How many captures match in all.
  final int total;

  /// The search text.
  final String query;

  /// The kind shown; null for all.
  final CaptureKind? kind;

  /// The selected capture.
  final String? selectedId;

  /// Whether the first page has arrived.
  final bool loaded;

  /// The latest status line.
  final LibraryNotice? notice;

  /// The captures picked for a storyboard (⌘-click, ⇧-click, ⌘A), in the
  /// order they become slides. Empty when only [selectedId] is chosen.
  final List<String> marked;

  /// What an action on "the selection" acts on: the marked captures, or
  /// the selected one.
  List<CaptureItem> get selection {
    if (marked.isEmpty) return [?selected];
    final byId = {for (final i in items) i.id: i};
    return [for (final id in marked) ?byId[id]];
  }

  /// The selection without storyboards and shows: what a new storyboard
  /// or show is made of.
  List<CaptureItem> get slideCandidates => [
    for (final i in selection)
      if (i.kind == CaptureKind.still || i.kind == CaptureKind.video) i,
  ];

  /// Whether a search or a kind filter is in effect.
  bool get isFiltered => query.isNotEmpty || kind != null;

  /// Whether more captures can be loaded.
  bool get hasMore => items.length < total;

  /// The position of the selected capture, or -1.
  int get selectedIndex => selectedId == null
      ? -1
      : items.indexWhere((item) => item.id == selectedId);

  /// The selected capture, if any.
  CaptureItem? get selected {
    final index = selectedIndex;
    return index < 0 ? null : items[index];
  }

  LibraryState _copy({
    List<CaptureItem>? items,
    int? total,
    String? query,
    CaptureKind? Function()? kind,
    String? Function()? selectedId,
    bool? loaded,
    LibraryNotice? Function()? notice,
    List<String>? marked,
  }) => LibraryState(
    items: items ?? this.items,
    total: total ?? this.total,
    query: query ?? this.query,
    kind: kind == null ? this.kind : kind(),
    selectedId: selectedId == null ? this.selectedId : selectedId(),
    loaded: loaded ?? this.loaded,
    notice: notice == null ? this.notice : notice(),
    marked: marked ?? this.marked,
  );
}

/// Loads the library a page at a time, keeps it current from
/// `library.changed`, and carries out the quick actions.
class LibraryController extends Notifier<LibraryState> {
  /// Captures per `library.list` call.
  static const pageSize = 60;

  /// How long a delete can be undone before it reaches the core.
  static const undoWindow = Duration(seconds: 6);

  late CoreApi _core;
  var _generation = 0;
  var _loadingMore = false;
  CaptureItem? _pendingDelete;
  Timer? _deleteTimer;

  @override
  LibraryState build() {
    _core = ref.watch(coreProvider);
    final events = _core.events.listen((event) {
      if (event is LibraryChanged) unawaited(refresh());
    });
    // Imports from anywhere but an editor (drops here or elsewhere, the open
    // panel) say how they went here.
    final imports = ref.read(importCenterProvider).results.listen((outcome) {
      if (outcome.openIn == null) showImport(outcome);
    });
    ref.onDispose(() {
      unawaited(events.cancel());
      unawaited(imports.cancel());
      // Closing the window ends the chance to undo.
      _commitDelete();
    });
    unawaited(Future.microtask(refresh));
    return const LibraryState();
  }

  LibraryQuery _query({required int limit, int offset = 0}) => LibraryQuery(
    query: state.query,
    kind: state.kind,
    limit: limit,
    offset: offset,
  );

  List<CaptureItem> _visible(List<CaptureItem> items) {
    final hidden = _pendingDelete?.id;
    return hidden == null
        ? items
        : [
            for (final item in items)
              if (item.id != hidden) item,
          ];
  }

  /// Reloads what is on screen: as many captures as are loaded now, from the
  /// newest.
  Future<void> refresh() async {
    final generation = ++_generation;
    final hidden = _pendingDelete == null ? 0 : 1;
    final want = state.items.length + hidden;
    try {
      final page = await _core.libraryList(
        _query(limit: want < pageSize ? pageSize : want),
      );
      if (!ref.mounted || generation != _generation) return;
      final visible = _visible(page.items);
      _show(
        visible,
        page.total - (page.items.length - visible.length),
        state.selectedIndex,
      );
    } on CoreException catch (e) {
      if (!ref.mounted || generation != _generation) return;
      state = state._copy(
        loaded: true,
        notice: () => LibraryNotice(
          'Could not load the library (${e.code.wire})',
          isError: true,
        ),
      );
    }
  }

  // Keeps the selection on the same capture; if it has gone, on the one that
  // took its place; with none yet, on the newest, so the keyboard works at
  // once.
  void _show(List<CaptureItem> items, int total, int previousIndex) {
    String? selected = state.selectedId;
    if (items.isEmpty) {
      selected = null;
    } else if (selected == null || !items.any((i) => i.id == selected)) {
      final index = previousIndex < 0
          ? 0
          : previousIndex.clamp(0, items.length - 1);
      selected = items[index].id;
    }
    final present = {for (final i in items) i.id};
    state = state._copy(
      items: items,
      total: total,
      selectedId: () => selected,
      loaded: true,
      marked: [
        for (final id in state.marked)
          if (present.contains(id)) id,
      ],
    );
  }

  /// Loads the next page, if there is one.
  Future<void> loadMore() async {
    if (_loadingMore || !state.hasMore) return;
    _loadingMore = true;
    final generation = _generation;
    try {
      final hidden = _pendingDelete == null ? 0 : 1;
      final page = await _core.libraryList(
        _query(limit: pageSize, offset: state.items.length + hidden),
      );
      if (!ref.mounted || generation != _generation) return;
      final known = {for (final item in state.items) item.id};
      state = state._copy(
        items: [
          ...state.items,
          for (final item in _visible(page.items))
            if (!known.contains(item.id)) item,
        ],
      );
    } on CoreException {
      // The next scroll or change tries again.
    } finally {
      _loadingMore = false;
    }
  }

  /// Searches for [text].
  Future<void> setQuery(String text) {
    if (text == state.query) return Future.value();
    state = state._copy(query: text, items: const []);
    return refresh();
  }

  /// Shows only [kind]; null shows all.
  Future<void> setKind(CaptureKind? kind) {
    if (kind == state.kind) return Future.value();
    state = state._copy(kind: () => kind, items: const []);
    return refresh();
  }

  /// Selects the capture [id] alone (the marks go).
  void select(String id) {
    if (id != state.selectedId || state.marked.isNotEmpty) {
      state = state._copy(selectedId: () => id, marked: const []);
    }
  }

  /// ⌘-click: adds [id] to the marked captures, or takes it out.
  void toggleMark(String id) {
    final marked = [...state.marked];
    if (marked.isEmpty && state.selectedId != null && state.selectedId != id) {
      marked.add(state.selectedId!);
    }
    if (!marked.remove(id)) marked.add(id);
    state = state._copy(selectedId: () => id, marked: marked);
  }

  /// ⇧-click: marks every capture from the selected one to [id], oldest
  /// first (slides in the order they were taken).
  void markRange(String id) {
    final items = state.items;
    final from = state.selectedIndex < 0 ? 0 : state.selectedIndex;
    final to = items.indexWhere((i) => i.id == id);
    if (to < 0) return;
    final lo = from < to ? from : to, hi = from < to ? to : from;
    final range = [for (var i = hi; i >= lo; i--) items[i].id];
    final marked = [
      for (final m in state.marked)
        if (!range.contains(m)) m,
      ...range,
    ];
    state = state._copy(selectedId: () => id, marked: marked);
  }

  /// ⌘A: marks every loaded capture, oldest first.
  void markAll() {
    if (state.items.isEmpty) return;
    state = state._copy(marked: [for (final i in state.items.reversed) i.id]);
  }

  /// Takes every mark away (the selection stays).
  void clearMarks() {
    if (state.marked.isNotEmpty) state = state._copy(marked: const []);
  }

  /// Moves the selection by [delta] captures, stopping at either end.
  void moveSelection(int delta) =>
      selectIndex(state.selectedIndex < 0 ? 0 : state.selectedIndex + delta);

  /// Selects the capture at [index], clamped to what is loaded.
  void selectIndex(int index) {
    if (state.items.isEmpty) return;
    final clamped = index.clamp(0, state.items.length - 1);
    final id = state.items[clamped].id;
    if (id != state.selectedId) state = state._copy(selectedId: () => id);
    if (clamped >= state.items.length - 12) unawaited(loadMore());
  }

  void _notify(String text, {bool isError = false, bool canUndo = false}) {
    if (!ref.mounted) return;
    state = state._copy(
      notice: () => LibraryNotice(text, isError: isError, canUndo: canUndo),
    );
  }

  Future<void> _run(String what, Future<String> Function() action) async {
    try {
      _notify(await action());
    } on CoreException catch (e) {
      _notify('$what failed (${e.code.wire})', isError: true);
    }
  }

  /// Whether [item] is an edited recording whose edit has not been exported
  /// since it last changed: copying or saving it renders first.
  /// A storyboard always renders unless its export is current.
  static bool needsRender(CaptureItem item) => switch (item.kind) {
    CaptureKind.video => item.edited && !item.exportIsCurrent,
    CaptureKind.storyboard || CaptureKind.show => !item.exportIsCurrent,
    CaptureKind.still => false,
  };

  /// The file a drag of [item] hands over: an edited recording's or a
  /// storyboard's current export, otherwise its media.
  static String dragPath(CaptureItem item) =>
      item.kind.isTimeline &&
          (item.edited || item.kind == CaptureKind.storyboard) &&
          item.exportIsCurrent
      ? item.exportedPath!
      : item.mediaPath;

  /// Copies [item] to the clipboard. An edited recording with no current
  /// export is rendered with the default preset first (a queued export).
  Future<void> copy(CaptureItem item) => _run('Copy', () async {
    await _core.export(ExportRequest.clipboard(item.id));
    return needsRender(item)
        ? 'Exporting “${item.title}”; it is copied when done'
        : 'Copied “${item.title}”';
  });

  /// Saves [item] where the user chooses, or to the export folder where the
  /// runner has no save panel yet. A still in the format of the settings; a
  /// recording as its MP4.
  Future<void> saveAs(CaptureItem item) => _run('Save', () async {
    final settings = await _core.getSettings();
    final format = item.kind == CaptureKind.still ? settings.stillFormat : null;
    final extension = format?.name ?? 'mp4';
    final choice = await ref
        .read(platformBridgeProvider)
        .chooseSavePath(
          suggestedName:
              '${item.title.replaceAll(RegExp('[/:]'), '-')}.$extension',
          directory: settings.exportDir,
        );
    if (choice.available && choice.path == null) return 'Save cancelled';
    final path = choice.path;
    if (needsRender(item)) {
      await _core.exportEnqueue(ExportEnqueue(id: item.id, path: path));
      return 'Exporting “${item.title}”';
    }
    final result = await _core.export(
      ExportRequest(
        id: item.id,
        destination: ExportDestination.file,
        format: format,
        path: path,
      ),
    );
    return 'Saved to ${result.path ?? settings.exportDir}';
  });

  /// Shows [item] in Finder.
  Future<void> reveal(CaptureItem item) => _run('Reveal', () async {
    await _core.libraryReveal(item.id);
    return 'Shown in Finder';
  });

  /// Opens [item] in its editor: a still in the still editor, a recording
  /// in the video editor (which acknowledges a recovered one).
  Future<void> openInEditor(CaptureItem item) => _run('Open', () async {
    await _core.uiRequest(UiAction.editorOpen, args: {'id': item.id});
    return 'Opened “${item.title}”';
  });

  /// Opens a recording in the default player. Opening a recovered one
  /// acknowledges it.
  Future<void> openInPlayer(CaptureItem item) => _run('Open', () async {
    await _core.libraryOpen(item.id);
    if (item.recovered) await _core.libraryAckRecovered(item.id);
    return 'Opened “${item.title}” in the default player';
  });

  /// Makes a storyboard of the selection (marked captures in their order,
  /// or the selected one) and opens it in the video editor.
  Future<void> newStoryboard() async {
    final items = state.slideCandidates;
    if (items.isEmpty) {
      _notify(
        'Select captures or imports for the storyboard first '
        '(⌘-click picks several)',
      );
      return;
    }
    await _run('New storyboard', () async {
      final board = await _core.storyboardCreate([for (final i in items) i.id]);
      if (ref.mounted) {
        state = state._copy(selectedId: () => board.id, marked: const []);
      }
      await _core.uiRequest(UiAction.editorOpen, args: {'id': board.id});
      return 'Made “${board.title}”; it opens in the editor';
    });
  }

  /// Makes a show of the selection (marked captures in their order, or the
  /// selected one; none makes an empty show) and opens its planner.
  Future<void> newShow() => _run('New show', () async {
    final items = state.slideCandidates;
    final show = await _core.showCreate([for (final i in items) i.id]);
    if (ref.mounted) {
      state = state._copy(selectedId: () => show.id, marked: const []);
    }
    await _core.uiRequest(UiAction.showOpen, args: {'id': show.id});
    return 'Made “${show.title}”; plan it, then Go Live (⇧⌘R)';
  });

  /// Opens the planner of the show [item].
  Future<void> editPlan(CaptureItem item) => _run('Plan', () async {
    await _core.uiRequest(UiAction.showOpen, args: {'id': item.id});
    return 'Opened the plan of “${item.title}”';
  });

  /// Opens the presenter for the storyboard [item].
  Future<void> narrate(CaptureItem item) async {
    if (item.kind == CaptureKind.show) {
      // A show goes live from its planner.
      await editPlan(item);
      return;
    }
    if (item.kind != CaptureKind.storyboard) {
      _notify('Only a storyboard can be narrated. ⇧⌘N makes one.');
      return;
    }
    await _run('Narrate', () async {
      await _core.uiRequest(UiAction.narrateOpen, args: {'id': item.id});
      return 'Narrating “${item.title}”. Esc ends it.';
    });
  }

  /// Asks the runner for the open panel; what is picked is imported.
  Future<void> pickImport() => _run('Import', () async {
    await _core.uiRequest(UiAction.importPick);
    return 'Choose images or videos to import';
  });

  /// Imports the files at [paths] (dropped on the window) and selects the
  /// first new item.
  Future<void> importFiles(List<String> paths) async {
    if (paths.isEmpty) return;
    final n = paths.length;
    _notify('Importing $n ${n == 1 ? 'file' : 'files'}…');
    // The outcome comes back through the center's results.
    await ref.read(importCenterProvider).importPaths(paths);
  }

  /// Says how an import went and selects what it brought in.
  void showImport(ImportOutcome outcome) {
    if (!ref.mounted) return;
    final first = outcome.result.items.firstOrNull;
    if (first != null) state = state._copy(selectedId: () => first.id);
    final text = outcome.summary;
    if (text.isNotEmpty) {
      _notify(
        text,
        isError: outcome.error != null || outcome.result.failed.isNotEmpty,
      );
    }
    unawaited(refresh());
  }

  /// Opens the render queue window.
  Future<void> openQueue() => _run('Exports', () async {
    await _core.uiRequest(UiAction.exportQueue);
    return 'Exports';
  });

  /// Says that an export of [job] was queued.
  void exportQueued(ExportJob job) =>
      _notify('Exporting “${job.label}”. ⌥⌘E shows the exports.');

  /// Clears the recovered mark of [item] without opening it.
  Future<void> dismissRecovered(CaptureItem item) => _run('Dismiss', () async {
    await _core.libraryAckRecovered(item.id);
    return 'Kept “${item.title}”';
  });

  /// Opens the capture overlay.
  Future<void> newCapture() => _run('New capture', () async {
    await _core.uiRequest(UiAction.overlayOpen);
    return 'Choose what to capture';
  });

  /// Opens the settings window.
  Future<void> openSettings() => _run('Settings', () async {
    await _core.uiRequest(UiAction.settingsOpen);
    return 'Settings';
  });

  /// Takes [item] off screen now and deletes it from the library when
  /// [undoWindow] has passed without [undoDelete].
  void delete(CaptureItem item) {
    _commitDelete();
    final index = state.selectedIndex;
    final before = state.items.length;
    _pendingDelete = item;
    _deleteTimer = Timer(undoWindow, _commitDelete);
    final visible = _visible(state.items);
    _show(visible, state.total - (before - visible.length), index);
    _notify('Deleted “${item.title}”', canUndo: true);
  }

  /// Puts back the capture [delete] removed, if there is still time.
  void undoDelete() {
    final item = _pendingDelete;
    if (item == null) return;
    _deleteTimer?.cancel();
    _pendingDelete = null;
    state = state._copy(selectedId: () => item.id);
    _notify('Restored “${item.title}”');
    unawaited(refresh());
  }

  void _commitDelete() {
    final item = _pendingDelete;
    _deleteTimer?.cancel();
    _deleteTimer = null;
    _pendingDelete = null;
    if (item == null) return;
    final core = _core;
    unawaited(() async {
      try {
        await core.libraryDelete(item.id);
      } on CoreException catch (e) {
        // Gone already is what was wanted.
        if (e.code == CoreErrorCode.notFound) return;
        _notify(
          'Could not delete “${item.title}” (${e.code.wire})',
          isError: true,
        );
        if (ref.mounted) unawaited(refresh());
      }
    }());
    if (ref.mounted && state.notice?.canUndo == true) {
      state = state._copy(
        notice: () => LibraryNotice('Deleted “${item.title}”'),
      );
    }
  }
}

/// The library window's state. Lives while a library window is open.
final libraryProvider =
    NotifierProvider.autoDispose<LibraryController, LibraryState>(
      LibraryController.new,
    );
