import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/core_provider.dart';
import 'package:showoff_flutter/app/platform_bridge.dart';
import 'package:showoff_flutter/app/texture_bridge.dart';
import 'package:showoff_flutter/ui/window_frame.dart';

/// A runner with panels: answers with [savePath] and [directory], and records
/// what was dragged.
class FakeBridge extends PlatformBridge {
  FakeBridge({this.savePath, this.directory});

  String? savePath;
  String? directory;
  final suggestedNames = <String>[];
  final dragged = <List<String>>[];

  /// If set, a panel stays up until this completes.
  Future<void>? panelUpUntil;

  @override
  Future<PanelChoice> showPanel(
    String method,
    Map<String, Object?> args,
  ) async {
    await panelUpUntil;
    if (method == 'chooseSavePath') {
      suggestedNames.add(args['suggestedName']! as String);
      return (available: true, path: savePath);
    }
    return (available: true, path: directory);
  }

  @override
  Future<bool> startFileDrag(List<String> paths) async {
    dragged.add(paths);
    return true;
  }

  /// Paths shown in Finder with `revealPath`.
  final revealedPaths = <String>[];

  @override
  Future<bool> revealPath(String path) async {
    revealedPaths.add(path);
    return true;
  }
}

/// Shows [child] as a ShowOff window of [size] over [core].
Future<ProviderContainer> pumpWindow(
  WidgetTester tester,
  FakeCore core,
  Widget child, {
  Size size = const Size(980, 640),
  PlatformBridge? bridge,
  TextureBridge? textures,
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  addTearDown(core.close);
  final container = ProviderContainer(
    overrides: [
      coreProvider.overrideWithValue(core),
      if (bridge != null) platformBridgeProvider.overrideWithValue(bridge),
      if (textures != null) textureBridgeProvider.overrideWithValue(textures),
    ],
  );
  addTearDown(container.dispose);
  await tester.pumpWidget(
    UncontrolledProviderScope(
      container: container,
      child: WindowFrame(title: 'Test', child: child),
    ),
  );
  await tester.pumpAndSettle();
  return container;
}

/// The `Semantics` widget labelled [label].
Finder semanticsLabelled(String label) => find.byWidgetPredicate(
  (widget) => widget is Semantics && widget.properties.label == label,
);

/// Makes the `showoff/app` channel answer as a runner that implements none of
/// the requested methods (every call is "not implemented").
void runnerWithoutPanels(WidgetTester tester) {
  tester.binding.defaultBinaryMessenger.setMockMessageHandler(
    'showoff/app',
    (message) async => null,
  );
  addTearDown(
    () => tester.binding.defaultBinaryMessenger.setMockMessageHandler(
      'showoff/app',
      null,
    ),
  );
}

/// Presses ⌘ and [key] together.
Future<void> pressCommand(WidgetTester tester, LogicalKeyboardKey key) async {
  await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
  await tester.sendKeyEvent(key);
  await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
  await tester.pumpAndSettle();
}

/// Presses [key] alone.
Future<void> press(WidgetTester tester, LogicalKeyboardKey key) async {
  await tester.sendKeyEvent(key);
  await tester.pumpAndSettle();
}
