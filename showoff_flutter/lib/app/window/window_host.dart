// The only file in the app that touches Flutter's windowing API.
//
// That API is first-party but master-only, `@internal`, and still being
// renamed (spec section 4.3). Everything else goes through [WindowHost], so an
// upstream change is a change to this file. Shape proven by spike 2
// (docs/notes/20261130141126-5.md).
//
// ignore_for_file: invalid_use_of_internal_member, implementation_imports

import 'dart:ffi' hide Size;

import 'package:ffi/ffi.dart';
import 'package:flutter/services.dart';
import 'package:flutter/src/widgets/_window.dart';
import 'package:flutter/src/widgets/_window_macos.dart';
import 'package:flutter/widgets.dart';

import 'windows.dart';

/// One open top-level window.
class AppWindow implements WindowHandle {
  AppWindow._(this._builder);

  final WidgetBuilder _builder;
  final Key _key = UniqueKey();
  late final WindowController _controller;

  Pointer<Void> get _nsWindow =>
      (_controller as BaseWindowControllerMacOS).windowHandle;

  @override
  bool get isDestroyed => _controller.isDestroyed;

  /// Whether the window is on screen. Upstream has no show or hide, so this
  /// and the two methods below go to the `NSWindow` directly.
  bool get isVisible => _msgSendBool(_nsWindow, _sel('isVisible'));

  /// Takes the window off screen without destroying it. Flutter keeps
  /// rendering it, so it shows current content when brought back.
  void hide() => _msgSendId(_nsWindow, _sel('orderOut:'), nullptr);

  @override
  void show() {
    _msgSendId(_nsWindow, _sel('makeKeyAndOrderFront:'), nullptr);
    _activateApp();
  }

  @override
  void close() => _controller.destroy();

  @override
  int get nativeHandle => isDestroyed ? 0 : _nsWindow.address;
}

class _Delegate with WindowControllerDelegate {
  _Delegate(this._host, this._window);

  final WindowHost _host;
  final AppWindow _window;

  @override
  void onWindowDestroyed() {
    super.onWindowDestroyed();
    _host._remove(_window);
  }
}

/// Owns the app's windows. No window at all is a normal state: ShowOff is an
/// agent app.
class WindowHost extends ChangeNotifier implements WindowOpener {
  static const _app = MethodChannel('showoff/app');

  final _windows = <AppWindow>[];

  /// The open windows.
  List<AppWindow> get windows => List.unmodifiable(_windows);

  /// Opens a window. It appears when its first frame is presented.
  @override
  AppWindow open({
    required Size size,
    required WidgetBuilder builder,
    String? title,
    BoxConstraints? constraints,
  }) {
    final window = AppWindow._(builder);
    window._controller = WindowController(
      size: size,
      constraints: constraints,
      title: title,
      delegate: _Delegate(this, window),
    );
    // Upstream centres every new window, so a second one would cover the
    // first exactly. Step it down and right from the newest one instead, the
    // way AppKit cascades document windows (it also keeps it on screen).
    final newest = _windows.lastOrNull;
    if (newest != null && !newest.isDestroyed) {
      final next = _cascade(newest._nsWindow, _sel(_cascadeSel), _zeroPoint);
      _cascade(window._nsWindow, _sel(_cascadeSel), next);
    }
    _windows.add(window);
    _changed();
    // The Dock-icon call activates the app for its first window only. A
    // window asked for from the status item while another is already open
    // must come to the front too.
    if (_windows.length > 1) _activateApp();
    return window;
  }

  void _remove(AppWindow window) {
    if (_windows.remove(window)) _changed();
  }

  void _changed() {
    // Dock icon while a window is open, none otherwise.
    _app.invokeMethod<void>('setDockIconVisible', _windows.isNotEmpty).ignore();
    notifyListeners();
  }
}

/// The root widget. Pass it to `runWidget`.
class WindowHostRoot extends StatelessWidget {
  /// Creates the root for [host]'s windows.
  const WindowHostRoot({super.key, required this.host});

  /// The windows to show.
  final WindowHost host;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: host,
      builder: (context, _) => ViewCollection(
        views: [
          for (final window in host.windows)
            Window(
              key: window._key,
              controller: window._controller,
              child: Builder(builder: window._builder),
            ),
        ],
      ),
    );
  }
}

// Minimal Objective-C runtime access, for the AppKit calls upstream lacks.

final _process = DynamicLibrary.process();
final _selRegisterName = _process
    .lookupFunction<
      Pointer<Void> Function(Pointer<Utf8>),
      Pointer<Void> Function(Pointer<Utf8>)
    >('sel_registerName');
final _msgSendBool = _process
    .lookupFunction<
      Bool Function(Pointer<Void>, Pointer<Void>),
      bool Function(Pointer<Void>, Pointer<Void>)
    >('objc_msgSend');
final _msgSendId = _process
    .lookupFunction<
      Void Function(Pointer<Void>, Pointer<Void>, Pointer<Void>),
      void Function(Pointer<Void>, Pointer<Void>, Pointer<Void>)
    >('objc_msgSend');

final _getClass = _process
    .lookupFunction<
      Pointer<Void> Function(Pointer<Utf8>),
      Pointer<Void> Function(Pointer<Utf8>)
    >('objc_getClass');
final _msgSendGet = _process
    .lookupFunction<
      Pointer<Void> Function(Pointer<Void>, Pointer<Void>),
      Pointer<Void> Function(Pointer<Void>, Pointer<Void>)
    >('objc_msgSend');
final _msgSendVoid = _process
    .lookupFunction<
      Void Function(Pointer<Void>, Pointer<Void>),
      void Function(Pointer<Void>, Pointer<Void>)
    >('objc_msgSend');

/// `[NSApp activate]`: brings the app in front of the one the user was in.
void _activateApp() {
  final name = 'NSApplication'.toNativeUtf8();
  final app = _msgSendGet(_getClass(name), _sel('sharedApplication'));
  malloc.free(name);
  if (app != nullptr) _msgSendVoid(app, _sel('activate'));
}

/// `NSPoint`.
final class _NSPoint extends Struct {
  @Double()
  external double x;

  @Double()
  external double y;
}

const _cascadeSel = 'cascadeTopLeftFromPoint:';

// `-[NSWindow cascadeTopLeftFromPoint:]`. Given the zero point it leaves the
// window where it is and returns where the next one should go; given that
// point it moves the window there.
final _cascade = _process
    .lookupFunction<
      _NSPoint Function(Pointer<Void>, Pointer<Void>, _NSPoint),
      _NSPoint Function(Pointer<Void>, Pointer<Void>, _NSPoint)
    >('objc_msgSend');

final _NSPoint _zeroPoint = () {
  final point = calloc<_NSPoint>();
  return point.ref;
}();

final _selectors = <String, Pointer<Void>>{};
Pointer<Void> _sel(String name) => _selectors.putIfAbsent(name, () {
  final cString = name.toNativeUtf8();
  final selector = _selRegisterName(cString);
  malloc.free(cString);
  return selector;
});
