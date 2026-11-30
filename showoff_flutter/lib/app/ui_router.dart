import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../features/editor/editor_screen.dart';
import '../features/library/library_view.dart';
import '../features/settings/settings_view.dart';
import '../ui/window_frame.dart';
import 'window/windows.dart';

/// Opens the Flutter windows other front-ends ask for with `ui.request`
/// (`library.open`, `settings.open`, `editor.open`). One window per
/// destination: asking again brings the existing one forward.
class UiRouter {
  /// Creates the router. Call [start] to begin listening.
  UiRouter({required this.core, required this.windows});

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
        _present(
          'editor:$id',
          title: 'ShowOff Editor',
          size: const Size(1100, 760),
          constraints: const BoxConstraints(minWidth: 720, minHeight: 420),
          child: (close) => EditorScreen(id: id, onClose: close),
        );
    }
  }

  void _present(
    String key, {
    required String title,
    required Size size,
    required BoxConstraints constraints,
    required Widget Function(VoidCallback close) child,
  }) {
    final existing = _open[key];
    if (existing != null && !existing.isDestroyed) {
      existing.show();
      return;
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
  }
}
