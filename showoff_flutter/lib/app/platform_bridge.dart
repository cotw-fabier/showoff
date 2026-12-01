import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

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
  static const _pick = MethodChannel('showoff/pick');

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

  /// `presenterEnter {window, display?}`: makes the window [window] (its
  /// `NSWindow` address) the narration presenter: borderless, above the
  /// menu bar, filling [display] (a `capture.content` display id; null for
  /// the display of the window in front). Null where unavailable.
  Future<PresenterDisplay?> presenterEnter(int window, {int? display}) async {
    try {
      final reply = await _app.invokeMapMethod<String, Object?>(
        'presenterEnter',
        {'window': window, 'display': ?display},
      );
      if (reply == null) return null;
      return (
        display: (reply['display'] as num?)?.toInt() ?? 0,
        width: (reply['width'] as num?)?.toDouble() ?? 0,
        height: (reply['height'] as num?)?.toDouble() ?? 0,
      );
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// `presenterExit {window}`: puts the window back as it was.
  Future<void> presenterExit(int window) async {
    try {
      await _app.invokeMethod<void>('presenterExit', {'window': window});
    } on MissingPluginException {
      // Nothing to undo.
    } on PlatformException {
      // The window is gone.
    }
  }

  /// `windowDisplay {window}`: the display holding most of the window.
  Future<int?> windowDisplay(int window) async {
    try {
      return await _app.invokeMethod<int>('windowDisplay', {'window': window});
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// `pickTarget {mode}` on `showoff/pick`: the capture overlay in pick
  /// mode ([mode] `display`, `window` or `region`; the user may switch).
  /// The chosen live source, or null when cancelled, refused (`busy`,
  /// `permission_denied`: Swift has said why) or unavailable.
  Future<SceneSource?> pickTarget(String mode) async {
    try {
      final reply = await _pick.invokeMapMethod<String, Object?>('pickTarget', {
        'mode': mode,
      });
      if (reply == null) return null;
      final source = SceneSource.fromJson(_plain(reply));
      return source.isLive ? source : null;
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    } on FormatException {
      return null;
    } on TypeError {
      return null;
    }
  }

  static Map<String, Object?> _plain(Map<Object?, Object?> map) => {
    for (final MapEntry(:key, :value) in map.entries)
      '$key': value is Map ? _plain(value) : value,
  };

  /// `registerStage {window, display?}`: makes [window] a show's stage (as
  /// `presenterEnter`, and from then on Swift orders it in and out on
  /// `show.state`). Null where unavailable.
  Future<PresenterDisplay?> registerStage(int window, {int? display}) async {
    try {
      final reply = await _app.invokeMapMethod<String, Object?>(
        'registerStage',
        {'window': window, 'display': ?display},
      );
      if (reply == null) return null;
      return (
        display: (reply['display'] as num?)?.toInt() ?? 0,
        width: (reply['width'] as num?)?.toDouble() ?? 0,
        height: (reply['height'] as num?)?.toDouble() ?? 0,
      );
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// `unregisterStage {window}`: the window is no longer a stage.
  Future<void> unregisterStage(int window) async {
    try {
      await _app.invokeMethod<void>('unregisterStage', {'window': window});
    } on MissingPluginException {
      // Nothing to undo.
    } on PlatformException {
      // The window is gone.
    }
  }

  /// `accessibilityStatus`: whether ShowOff may raise another app's exact
  /// window (Accessibility). Null where the runner cannot tell.
  Future<bool?> accessibilityGranted() async {
    try {
      final reply = await _app.invokeMethod<String>('accessibilityStatus');
      return switch (reply) {
        'granted' => true,
        'not_granted' => false,
        _ => null,
      };
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
    }
  }

  /// `requestAccessibility`: Swift explains, then shows the system prompt.
  /// Only ever called from a click. Returns the status after, if known.
  Future<bool?> requestAccessibility() async {
    try {
      final reply = await _app.invokeMethod<Object?>('requestAccessibility');
      if (reply == 'granted' || reply == true) return true;
      if (reply == 'not_granted' || reply == false) return false;
      return await accessibilityGranted();
    } on MissingPluginException {
      return null;
    } on PlatformException {
      return null;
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

/// The display a presenter window was put on (`presenterEnter`).
typedef PresenterDisplay = ({int display, double width, double height});

/// The bridge. Tests override it.
final platformBridgeProvider = Provider<PlatformBridge>(
  (ref) => const PlatformBridge(),
);
