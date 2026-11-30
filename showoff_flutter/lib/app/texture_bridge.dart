import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

/// A texture id, or why there is none.
typedef TextureResult = ({int? id, String? problem});

/// The Swift runner's external textures (`showoff/texture`): the editor's
/// picture is rendered by the core into an IOSurface and shown through one.
class TextureBridge {
  /// Creates the bridge.
  const TextureBridge();

  static const _channel = MethodChannel('showoff/texture');

  /// `create {}`: registers a texture with the engine.
  Future<TextureResult> create() async {
    try {
      final id = await _channel.invokeMethod<int>(
        'create',
        const <String, Object?>{},
      );
      if (id == null) return (id: null, problem: 'no texture id came back');
      return (id: id, problem: null);
    } on MissingPluginException {
      return (id: null, problem: 'the texture plugin is missing');
    } on PlatformException catch (e) {
      return (id: null, problem: e.message ?? e.code);
    }
  }

  /// `dispose {texture}`.
  Future<void> dispose(int texture) async {
    try {
      await _channel.invokeMethod<void>('dispose', {'texture': texture});
    } on MissingPluginException {
      // Nothing was created.
    } on PlatformException {
      // Already gone.
    }
  }
}

/// The bridge. Tests override it.
final textureBridgeProvider = Provider<TextureBridge>(
  (ref) => const TextureBridge(),
);
