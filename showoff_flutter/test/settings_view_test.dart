import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/platform_bridge.dart';
import 'package:showoff_flutter/features/settings/settings_view.dart';

import 'support.dart';

void main() {
  const size = Size(600, 760);
  final shortcut = find.byKey(const ValueKey('settings.shortcut'));

  testWidgets('shows the settings', (tester) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    expect(find.widgetWithText(TextField, 'cmd+shift+2'), findsOneWidget);
    expect(find.textContaining('Now ⇧⌘2.'), findsOneWidget);
    expect(find.widgetWithText(TextField, core.settings.exportDir), findsOne);
    expect(find.widgetWithText(TextField, core.settings.libraryDir), findsOne);
    final boxes = tester.widgetList<Checkbox>(find.byType(Checkbox));
    expect(boxes.map((b) => b.value), [true, false, true]);
    expect(find.text('90'), findsOneWidget);
    expect(find.text('Granted'), findsOneWidget);
    expect(find.text('Request Access'), findsNothing);
  });

  testWidgets('toggles, format and retention reach the core', (tester) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    await tester.tap(find.text('Copy to the clipboard'));
    await tester.tap(find.text('Save a file to the export folder'));
    await tester.tap(find.text('JPEG'));
    await tester.tap(find.text('30 days'));
    await tester.pumpAndSettle();

    expect(core.settings.copyAfterCapture, isFalse);
    expect(core.settings.saveAfterCapture, isTrue);
    expect(core.settings.stillFormat, StillFormat.jpeg);
    expect(core.settings.retentionDays, 30);
    expect(find.textContaining('removed after 30 days'), findsOneWidget);

    await tester.tap(find.text('Forever'));
    await tester.pumpAndSettle();
    expect(core.settings.retentionDays, isNull);
  });

  testWidgets('the shortcut is edited as text and checked by the core', (
    tester,
  ) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    await tester.enterText(shortcut, 'ctrl+alt+s');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(core.settings.primaryShortcut, 'ctrl+alt+s');
    expect(find.textContaining('Now ⌃⌥S.'), findsOneWidget);

    await tester.enterText(shortcut, 'not a key');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(core.settings.primaryShortcut, 'ctrl+alt+s');
    expect(find.textContaining('Not accepted'), findsWidgets);
  });

  testWidgets('a folder is set by typing or by choosing', (tester) async {
    final core = FakeCore();
    final bridge = FakeBridge(directory: '/tmp/chosen');
    await pumpWindow(
      tester,
      core,
      const SettingsView(),
      size: size,
      bridge: bridge,
    );

    await tester.enterText(
      find.byKey(const ValueKey('settings.exportDir')),
      '/tmp/typed',
    );
    // Leaving the field applies it.
    await tester.sendKeyEvent(LogicalKeyboardKey.tab);
    await tester.pumpAndSettle();
    expect(core.settings.exportDir, '/tmp/typed');

    await tester.tap(find.text('Choose…').last);
    await tester.pumpAndSettle();
    await tester.pump(PlatformBridge.panelKeyGrace);
    expect(core.settings.libraryDir, '/tmp/chosen');
    expect(find.widgetWithText(TextField, '/tmp/chosen'), findsOneWidget);
  });

  testWidgets('a change made elsewhere shows up', (tester) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    await core.setSettings(
      const SettingsPatch(primaryShortcut: 'cmd+shift+5', jpegQuality: 61),
    );
    await tester.pumpAndSettle();
    expect(find.widgetWithText(TextField, 'cmd+shift+5'), findsOneWidget);
    expect(find.text('61'), findsOneWidget);
  });

  testWidgets('a missing permission can be requested', (tester) async {
    final core = FakeCore()
      ..screenRecording = Permission.unknown
      ..permissionAfterRequest = Permission.denied;
    await pumpWindow(tester, core, const SettingsView(), size: size);

    expect(find.text('Not requested yet'), findsOneWidget);
    await tester.tap(find.text('Request Access'));
    await tester.pumpAndSettle();
    expect(find.text('Denied'), findsOneWidget);
    expect(find.textContaining('System Settings'), findsOneWidget);

    // The user turns it on in System Settings and comes back.
    core.screenRecording = Permission.granted;
    await tester.tap(find.text('Check Again'));
    await tester.pumpAndSettle();
    expect(find.text('Granted'), findsOneWidget);
    expect(find.text('Request Access'), findsNothing);
  });

  testWidgets('a core without settings says so', (tester) async {
    final core = FakeCore()
      ..failNext = const CoreException(CoreErrorCode.unsupported, 'not yet');
    await pumpWindow(tester, core, const SettingsView(), size: size);
    expect(find.textContaining('Settings are unavailable'), findsOneWidget);
  });
}
