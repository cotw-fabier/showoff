import 'package:flutter/widgets.dart';

/// An open top-level window, as the rest of the app sees it. The real one is
/// in `window_host.dart`, the only file that touches Flutter's windowing API;
/// tests substitute their own.
abstract interface class WindowHandle {
  /// Whether the window has been destroyed (closed by the user or by
  /// [close]).
  bool get isDestroyed;

  /// Puts the window on screen, makes it key and brings the app forward.
  void show();

  /// Destroys the window.
  void close();

  /// The `NSWindow` address, as the runner names windows on `showoff/app`
  /// and `showoff/files`; 0 where there is none (tests).
  int get nativeHandle;
}

/// Opens top-level windows.
abstract interface class WindowOpener {
  /// Opens a window showing what [builder] builds.
  WindowHandle open({
    required Size size,
    required WidgetBuilder builder,
    String? title,
    BoxConstraints? constraints,
  });
}
