import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/platform_bridge.dart';
import 'theme.dart';

/// The root of every ShowOff window: theme (light and dark, following the
/// system) and ⌘W to close.
class WindowFrame extends StatelessWidget {
  /// Creates the frame around [child].
  const WindowFrame({
    super.key,
    required this.title,
    required this.child,
    this.onClose,
  });

  /// The window's title.
  final String title;

  /// The window's content.
  final Widget child;

  /// Closes the window; ⌘W calls it.
  final VoidCallback? onClose;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: title,
      debugShowCheckedModeBanner: false,
      theme: showOffTheme(Brightness.light),
      darkTheme: showOffTheme(Brightness.dark),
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
