import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/appearance.dart';
import '../app/platform_bridge.dart';
import 'theme.dart';

/// The root of every ShowOff window: theme (light and dark, following the
/// system, in the system's accent and accessibility options) and ⌘W to
/// close.
class WindowFrame extends StatelessWidget {
  /// Creates the frame around [child].
  const WindowFrame({
    super.key,
    required this.title,
    required this.child,
    this.onClose,
    this.appearance,
  });

  /// The window's title.
  final String title;

  /// The window's content.
  final Widget child;

  /// Closes the window; ⌘W calls it.
  final VoidCallback? onClose;

  /// Where the accent and accessibility flags come from;
  /// [AppearanceSource.instance] by default. Tests pass their own.
  final ValueListenable<Appearance>? appearance;

  @override
  Widget build(BuildContext context) {
    return ValueListenableBuilder<Appearance>(
      valueListenable: appearance ?? AppearanceSource.instance,
      builder: (context, appearance, _) => _app(appearance),
    );
  }

  Widget _app(Appearance appearance) {
    return MaterialApp(
      title: title,
      debugShowCheckedModeBanner: false,
      theme: showOffTheme(Brightness.light, appearance),
      darkTheme: showOffTheme(Brightness.dark, appearance),
      // Theme changes (an accent switched in System Settings) apply at once.
      themeAnimationDuration: Duration.zero,
      home: CallbackShortcuts(
        bindings: {
          if (onClose != null)
            const SingleActivator(LogicalKeyboardKey.keyW, meta: true): () {
              // Not from under a native sheet: that ⌘W was typed into it.
              if (!PlatformBridge.panelHasTheKeys) onClose!();
            },
        },
        child: Scaffold(body: child),
      ),
    );
  }
}
