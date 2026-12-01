import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import '../ui/theme.dart';

/// The system accent and accessibility display options, from the runner, kept
/// current.
///
/// Contract (wave 20261201183521): Dart calls `appearance` on `showoff/app`
/// and the runner calls `appearanceChanged` with the same map whenever the
/// system colours or the display options change. Where the runner does not
/// answer (tests, an engine without the channel) the value stays
/// [Appearance.fallback].
class AppearanceSource extends ValueNotifier<Appearance> {
  /// Creates a source holding [Appearance.fallback].
  AppearanceSource([MethodChannel? channel])
    : _channel = channel ?? const MethodChannel('showoff/app'),
      super(Appearance.fallback);

  /// The one source every window reads.
  static final instance = AppearanceSource();

  final MethodChannel _channel;

  /// Listens for `appearanceChanged` and asks for the current appearance.
  ///
  /// This is the only Dart handler on `showoff/app`; any other method the
  /// runner sends is answered "not implemented".
  Future<void> attach() async {
    _channel.setMethodCallHandler((call) async {
      if (call.method != 'appearanceChanged') {
        throw MissingPluginException(call.method);
      }
      final args = call.arguments;
      if (args is Map) value = Appearance.fromMap(args);
      return null;
    });
    await refresh();
  }

  /// Asks the runner for the appearance now; falls back when it cannot say.
  Future<void> refresh() async {
    try {
      final reply = await _channel.invokeMethod<Object?>('appearance');
      value = reply is Map ? Appearance.fromMap(reply) : Appearance.fallback;
    } on MissingPluginException {
      value = Appearance.fallback;
    } on PlatformException {
      value = Appearance.fallback;
    }
  }

  /// Stops listening.
  void detach() => _channel.setMethodCallHandler(null);
}
