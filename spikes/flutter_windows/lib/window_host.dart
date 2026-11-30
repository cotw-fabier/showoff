// The whole windowing surface the spike uses, in one file. This is the shape
// proposed for `showoff_flutter/lib/app/window/`: nothing else in the app
// imports `package:flutter/src/widgets/_window*.dart`.
//
// ignore_for_file: invalid_use_of_internal_member, implementation_imports

import 'dart:ffi' hide Size;

import 'package:ffi/ffi.dart';
import 'package:flutter/src/widgets/_window.dart';
import 'package:flutter/src/widgets/_window_macos.dart';
import 'package:flutter/widgets.dart';

/// One open top-level window.
class SpikeWindow {
  SpikeWindow._(this.builder);

  final WidgetBuilder builder;
  final Key key = UniqueKey();
  late final WindowController controller;

  /// Raw `NSWindow*`. Valid until the window is destroyed.
  Pointer<Void> get nsWindow => (controller as BaseWindowControllerMacOS).windowHandle;
  int get viewId => controller.rootView.viewId;

  // AppKit calls the upstream API does not offer (there is no show/hide).
  bool get isVisible => _msgSendBool(nsWindow, _sel('isVisible'));
  void orderOut() => _msgSendId(nsWindow, _sel('orderOut:'), nullptr);
  void orderFront() => _msgSendId(nsWindow, _sel('orderFront:'), nullptr);
  void makeKeyAndOrderFront() => _msgSendId(nsWindow, _sel('makeKeyAndOrderFront:'), nullptr);
  void performClose() => _msgSendId(nsWindow, _sel('performClose:'), nullptr);
}

class _Delegate with WindowControllerDelegate {
  _Delegate(this.host, this.window, this.onCloseRequested);
  final WindowHost host;
  final SpikeWindow window;
  final bool Function(SpikeWindow)? onCloseRequested;

  @override
  void onWindowCloseRequested(WindowController controller) {
    // Return false from the hook to veto (e.g. hide instead of destroy).
    if (onCloseRequested?.call(window) ?? true) {
      controller.destroy();
    }
  }

  @override
  void onWindowDestroyed() {
    super.onWindowDestroyed();
    host._remove(window);
  }
}

/// Owns the list of windows and is the listenable the root widget rebuilds on.
class WindowHost extends ChangeNotifier {
  final List<SpikeWindow> _windows = <SpikeWindow>[];
  List<SpikeWindow> get windows => List<SpikeWindow>.unmodifiable(_windows);

  SpikeWindow open({
    required Size size,
    required WidgetBuilder builder,
    String? title,
    BoxConstraints? constraints,
    bool Function(SpikeWindow)? onCloseRequested,
  }) {
    final window = SpikeWindow._(builder);
    // The constructor creates the NSWindow and the FlutterView synchronously.
    // The window is shown by the embedder when its first frame is presented.
    window.controller = WindowController(
      size: size,
      constraints: constraints,
      title: title,
      delegate: _Delegate(this, window, onCloseRequested),
    );
    _windows.add(window);
    notifyListeners();
    return window;
  }

  void close(SpikeWindow window) => window.controller.destroy();

  void _remove(SpikeWindow window) {
    if (_windows.remove(window)) {
      notifyListeners();
    }
  }
}

/// Root widget: pass to `runWidget`. An empty list is a valid state (agent app
/// with no window).
class WindowHostRoot extends StatelessWidget {
  const WindowHostRoot({super.key, required this.host});
  final WindowHost host;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: host,
      builder: (BuildContext context, Widget? _) => ViewCollection(
        views: <Widget>[
          for (final SpikeWindow w in host.windows)
            Window(key: w.key, controller: w.controller, child: Builder(builder: w.builder)),
        ],
      ),
    );
  }
}

// --- minimal Objective-C runtime access ---

final DynamicLibrary _process = DynamicLibrary.process();
final Pointer<Void> Function(Pointer<Utf8>) _selRegisterName = _process
    .lookupFunction<Pointer<Void> Function(Pointer<Utf8>), Pointer<Void> Function(Pointer<Utf8>)>(
      'sel_registerName',
    );
final bool Function(Pointer<Void>, Pointer<Void>) _msgSendBool = _process
    .lookupFunction<
      Bool Function(Pointer<Void>, Pointer<Void>),
      bool Function(Pointer<Void>, Pointer<Void>)
    >('objc_msgSend');
final void Function(Pointer<Void>, Pointer<Void>, Pointer<Void>) _msgSendId = _process
    .lookupFunction<
      Void Function(Pointer<Void>, Pointer<Void>, Pointer<Void>),
      void Function(Pointer<Void>, Pointer<Void>, Pointer<Void>)
    >('objc_msgSend');

final Map<String, Pointer<Void>> _selectors = <String, Pointer<Void>>{};
Pointer<Void> _sel(String name) => _selectors.putIfAbsent(name, () {
  final Pointer<Utf8> s = name.toNativeUtf8();
  final Pointer<Void> sel = _selRegisterName(s);
  malloc.free(s);
  return sel;
});
