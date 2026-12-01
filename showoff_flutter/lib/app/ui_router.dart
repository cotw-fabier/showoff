import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../features/editor/editor_screen.dart';
import '../features/export/export_panel.dart';
import '../features/export/render_queue_view.dart';
import '../features/library/library_view.dart';
import '../features/narrate/notes_panel.dart';
import '../features/narrate/presenter_screen.dart';
import '../features/settings/settings_view.dart';
import '../features/show/planner/planner_screen.dart';
import '../features/show/stage/stage_screen.dart';
import '../features/video_editor/video_editor_screen.dart';
import '../ui/window_frame.dart';
import 'platform_bridge.dart';
import 'window/windows.dart';

/// Opens the Flutter windows other front-ends ask for with `ui.request`
/// (`library.open`, `settings.open`, `editor.open`, `export.queue`,
/// `narrate.open`, `show.open`, `show.stage`). One window per destination: asking again brings the
/// existing one forward. `editor.open` opens a still in the still editor and
/// a recording, a storyboard or a recorded show in the video editor (a show
/// never recorded opens its planner). `import.pick` is the runner's (it
/// shows the open panel).
class UiRouter {
  /// Creates the router. Call [start] to begin listening.
  UiRouter({
    required this.core,
    required this.windows,
    this.bridge = const PlatformBridge(),
  });

  /// The runner's services (the presenter window).
  final PlatformBridge bridge;

  /// Where requests arrive from.
  final CoreApi core;

  /// What opens the windows.
  final WindowOpener windows;

  final _open = <String, WindowHandle>{};
  StreamSubscription<CoreEvent>? _events;

  /// Begins handling `ui.requested` events.
  void start() {
    _events ??= core.events.listen((event) {
      if (event is UiRequested) handle(event);
    });
  }

  /// Stops listening. Open windows stay open.
  Future<void> dispose() async => _events?.cancel();

  /// Acts on one request. Actions meant for another front-end, and ones this
  /// version does not know, are ignored.
  void handle(UiRequested request) {
    switch (request.action) {
      case UiAction.libraryOpen:
        _present(
          'library',
          title: 'ShowOff',
          size: const Size(980, 640),
          constraints: const BoxConstraints(minWidth: 580, minHeight: 360),
          child: (_) => const LibraryView(),
        );
      case UiAction.settingsOpen:
        _present(
          'settings',
          title: 'ShowOff Settings',
          size: const Size(600, 620),
          constraints: const BoxConstraints(minWidth: 520, minHeight: 420),
          child: (_) => const SettingsView(),
        );
      case UiAction.editorOpen:
        final id = request.args['id'];
        if (id is! String || id.isEmpty) return;
        unawaited(_openEditor(id));
      case UiAction.narrateOpen:
        final id = request.args['id'];
        if (id is! String || id.isEmpty) return;
        unawaited(_openPresenter(id));
      case UiAction.showOpen:
        final id = request.args['id'];
        if (id is! String || id.isEmpty) return;
        openPlanner(id);
      case UiAction.showStage:
        // The stage of a running show is ours already; bring it forward.
        for (final MapEntry(:key, :value) in _open.entries) {
          if (key.startsWith('stage:') && !value.isDestroyed) value.show();
        }
      case UiAction.exportQueue:
        _present(
          'export.queue',
          title: 'ShowOff Exports',
          size: const Size(560, 420),
          constraints: const BoxConstraints(minWidth: 420, minHeight: 240),
          child: (_) => const RenderQueueView(),
        );
    }
  }

  /// A still opens in the still editor, a recording in the video editor;
  /// opening a recovered recording acknowledges it.
  Future<void> _openEditor(String id) async {
    CaptureItem? item;
    try {
      item = await core.libraryGet(id);
    } on CoreException {
      // The editor says what is wrong with the capture.
    }
    if (item != null && item.kind == CaptureKind.show && !item.isRecordedShow) {
      openPlanner(id);
      return;
    }
    if (item != null && item.kind.isTimeline) {
      _present(
        'editor:$id',
        title: 'ShowOff Editor',
        size: const Size(1280, 840),
        constraints: const BoxConstraints(minWidth: 960, minHeight: 640),
        child: (close) => VideoEditorScreen(
          id: id,
          onClose: close,
          onExport: (context) => showExportPanel(context, itemId: id),
        ),
      );
      if (item.recovered) {
        try {
          await core.libraryAckRecovered(id);
        } on CoreException {
          // The badge stays; the library can dismiss it.
        }
      }
      return;
    }
    _present(
      'editor:$id',
      title: 'ShowOff Editor',
      size: const Size(1100, 760),
      constraints: const BoxConstraints(minWidth: 720, minHeight: 420),
      child: (close) => EditorScreen(id: id, onClose: close),
    );
  }

  /// Opens (or brings forward) the planner of the show [id].
  void openPlanner(String id) {
    _present(
      'show:$id',
      title: 'ShowOff Show Plan',
      size: const Size(980, 640),
      constraints: const BoxConstraints(minWidth: 820, minHeight: 440),
      child: (close) => ShowPlannerScreen(
        id: id,
        onClose: close,
        onGoLive: (id) => unawaited(openStage(id)),
      ),
    );
  }

  /// Opens the stage for the show [id] and makes it the stage (Swift orders
  /// it in and out from then on; decision 8). When the show is stopped
  /// here the result opens in the editor; stopped elsewhere, Swift asks
  /// for the editor itself.
  Future<void> openStage(String id) async {
    final key = 'stage:$id';
    final existing = _open[key];
    if (existing != null && !existing.isDestroyed) {
      existing.show();
      return;
    }
    int? display;
    try {
      final plan = (await core.showGet(id)).plan;
      display =
          plan.stageDisplay ?? (await core.getSettings()).showStageDisplay;
    } on CoreException {
      // The display of the window in front.
    }
    late final WindowHandle window;
    window = _present(
      key,
      title: 'ShowOff Stage',
      size: const Size(1280, 800),
      constraints: const BoxConstraints(minWidth: 480, minHeight: 300),
      child: (close) => StageScreen(
        id: id,
        onClose: (end, result) {
          final handle = window.nativeHandle;
          if (handle != 0) unawaited(bridge.unregisterStage(handle));
          close();
          if (end == StageEnd.recorded) {
            unawaited(
              core
                  .uiRequest(UiAction.editorOpen, args: {'id': id})
                  .catchError((_) {}),
            );
          }
        },
      ),
    );
    final handle = window.nativeHandle;
    if (handle != 0) {
      unawaited(bridge.registerStage(handle, display: display));
    }
  }

  /// Whether the window [key] is open.
  bool isOpen(String key) => !(_open[key]?.isDestroyed ?? true);

  /// The presenter for the storyboard [id], filling the display the
  /// settings name (else the library's), with the speaker's notes in a
  /// window on the library's display when there is another display.
  Future<void> _openPresenter(String id) async {
    final key = 'narrate:$id';
    final existing = _open[key];
    if (existing != null && !existing.isDestroyed) {
      existing.show();
      return;
    }
    var displays = 1;
    int? display;
    try {
      displays = (await core.captureContent()).displays.length;
      display = (await core.getSettings()).narrateDisplay;
    } on CoreException {
      // One display, the library's.
    }
    final notesKey = 'narrate.notes:$id';
    // The notes first: a new window cascades from the newest, which is on
    // the library's display.
    if (displays > 1) {
      _present(
        notesKey,
        title: 'ShowOff Notes',
        size: const Size(420, 360),
        constraints: const BoxConstraints(minWidth: 300, minHeight: 220),
        child: (close) => NotesPanel(onClose: close),
      );
    }
    final releaseSession = !isOpen('editor:$id');
    final window = _present(
      key,
      title: 'ShowOff Presenter',
      size: const Size(1280, 800),
      constraints: const BoxConstraints(minWidth: 480, minHeight: 300),
      child: (close) => PresenterScreen(
        id: id,
        releaseSession: releaseSession,
        onClose: (end) {
          close();
          final notes = _open[notesKey];
          if (notes != null && !notes.isDestroyed) notes.close();
          // The pass is the timeline now: show it.
          if (end == PresenterEnd.kept) {
            unawaited(
              core
                  .uiRequest(UiAction.editorOpen, args: {'id': id})
                  .catchError((_) {}),
            );
          }
        },
      ),
    );
    final handle = window.nativeHandle;
    if (handle != 0) {
      unawaited(bridge.presenterEnter(handle, display: display));
    }
  }

  WindowHandle _present(
    String key, {
    required String title,
    required Size size,
    required BoxConstraints constraints,
    required Widget Function(VoidCallback close) child,
  }) {
    final existing = _open[key];
    if (existing != null && !existing.isDestroyed) {
      existing.show();
      return existing;
    }
    _open.removeWhere((_, window) => window.isDestroyed);
    late final WindowHandle window;
    window = windows.open(
      size: size,
      title: title,
      constraints: constraints,
      builder: (context) => WindowFrame(
        title: title,
        onClose: () => window.close(),
        child: child(() => window.close()),
      ),
    );
    _open[key] = window;
    return window;
  }
}
