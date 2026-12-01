import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// The answer to a panel: [available] is false where the runner does not
/// implement the method yet, and [path] is null when the user cancelled.
typedef PanelChoice = ({bool available, String? path});

/// AppKit services the Swift runner provides on the `showoff/app` channel.
///
/// Every method here is a Request to the runner (see
/// `docs/notes/20261130153507-6.md`). Until the runner implements one, the
/// call reports "unavailable" and the caller falls back.
class PlatformBridge {
  /// Creates the bridge.
  const PlatformBridge();

  static const _app = MethodChannel('showoff/app');

  static var _panelsUp = 0;

  /// How long after a panel closes its keys can still arrive: the key-up of
  /// the Return that confirmed it comes after the panel has gone.
  static const panelKeyGrace = Duration(milliseconds: 400);

  /// Whether a native panel or sheet is up, or was until a moment ago.
  ///
  /// AppKit gives a sheet's keys to the sheet, but the Flutter view under it
  /// still hears some of them (seen: the Return that confirms a save sheet).
  /// Windows must not act on keys while this is true.
  static bool get panelHasTheKeys => _panelsUp > 0;

  /// Asks the runner for [method], a panel. Tests override this.
  Future<PanelChoice> showPanel(
    String method,
    Map<String, Object?> args,
  ) async {
    try {
      final path = await _app.invokeMethod<String>(method, args);
      return (available: true, path: path);
    } on MissingPluginException {
      return (available: false, path: null);
    }
  }

  Future<PanelChoice> _panel(String method, Map<String, Object?> args) async {
    _panelsUp++;
    try {
      return await showPanel(method, args);
    } finally {
      Timer(panelKeyGrace, () => _panelsUp--);
    }
  }

  /// `chooseSavePath`: an `NSSavePanel`. Returns the chosen file path.
  Future<PanelChoice> chooseSavePath({
    required String suggestedName,
    String? directory,
  }) => _panel('chooseSavePath', {
    'suggestedName': suggestedName,
    'directory': ?directory,
  });

  /// `chooseDirectory`: an `NSOpenPanel` for one folder.
  Future<PanelChoice> chooseDirectory({String? directory}) =>
      _panel('chooseDirectory', {'directory': ?directory});

  /// `revealPath`: shows the file at [path] selected in Finder. False where
  /// the runner does not implement it yet.
  Future<bool> revealPath(String path) async {
    try {
      await _app.invokeMethod<void>('revealPath', {'path': path});
      return true;
    } on MissingPluginException {
      return false;
    }
  }

  /// `startFileDrag`: begins an AppKit dragging session carrying the files at
  /// [paths] from the current mouse event. False where unavailable.
  Future<bool> startFileDrag(List<String> paths) async {
    try {
      await _app.invokeMethod<void>('startFileDrag', {'paths': paths});
      return true;
    } on MissingPluginException {
      return false;
    }
  }
}

/// The bridge. Tests override it.
final platformBridgeProvider = Provider<PlatformBridge>(
  (ref) => const PlatformBridge(),
);
