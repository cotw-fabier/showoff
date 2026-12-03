import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/platform_bridge.dart';
import 'package:showoff_flutter/features/settings/settings_view.dart';

import 'support.dart';

void main() {
  // Tall enough that every section is built.
  const size = Size(600, 4200);
  final shortcut = find.byKey(const ValueKey('settings.shortcut'));

  testWidgets('shows the settings', (tester) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    expect(find.widgetWithText(TextField, 'cmd+shift+2'), findsOneWidget);
    expect(find.textContaining('Now ⇧⌘2.'), findsOneWidget);
    expect(find.widgetWithText(TextField, core.settings.exportDir), findsOne);
    expect(find.widgetWithText(TextField, core.settings.libraryDir), findsOne);
    final boxes = tester.widgetList<Checkbox>(find.byType(Checkbox));
    // Copy, save, thumbnail, open screenshots, open recordings; pointer in
    // screenshots; system audio, mic; pointer in recordings; clicks, keys;
    // click rings, hide idle cursor; mute the voice track; live fading,
    // keep drawings.
    expect(boxes.map((b) => b.value), [
      true,
      false,
      true,
      false,
      false,
      false,
      true,
      false,
      true,
      true,
      false,
      true,
      false,
      true,
      false,
      true,
    ]);
    expect(find.text('90'), findsOneWidget);
    expect(find.text('Granted'), findsNWidgets(3));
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
    expect(core.permissionRequests, [PermissionKind.screenRecording]);
    await tester.pumpAndSettle();
    expect(find.text('Denied'), findsOneWidget);
    expect(find.textContaining('System Settings'), findsOneWidget);

    // The user turns it on in System Settings and comes back.
    core.screenRecording = Permission.granted;
    await tester.tap(
      find.byKey(const ValueKey('permission.recheck.screen_recording')),
    );
    await tester.pumpAndSettle();
    expect(find.text('Granted'), findsNWidgets(3));
    expect(find.text('Request Access'), findsNothing);
  });

  testWidgets('a core without settings says so', (tester) async {
    final core = FakeCore()
      ..failNext = const CoreException(CoreErrorCode.unsupported, 'not yet');
    await pumpWindow(tester, core, const SettingsView(), size: size);
    expect(find.textContaining('Settings are unavailable'), findsOneWidget);
  });

  testWidgets('the capture bar settings reach the core', (tester) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    await tester.tap(find.text('Open screenshots in the editor'));
    await tester.tap(find.text('Open recordings in the editor'));
    await tester.tap(find.text('Show the pointer in screenshots'));
    final delay = find.byKey(const ValueKey('settings.stillDelayS'));
    await tester.tap(find.descendant(of: delay, matching: find.text('10 s')));
    await tester.pumpAndSettle();
    var s = core.settings;
    expect(s.openEditorAfterStill, isTrue);
    expect(s.openEditorAfterRecording, isTrue);
    expect(s.stillCursor, isTrue);
    expect(s.stillDelayS, 10);
    expect(find.textContaining('no thumbnail is shown'), findsOneWidget);

    for (final key in [
      'settings.shortcutScreenshotOpen',
      'settings.shortcutRecordOpen',
      'settings.shortcutTextOpen',
    ]) {
      final field = tester.widget<TextField>(find.byKey(ValueKey(key)));
      expect(field.controller!.text, isEmpty, reason: '$key is unbound');
      expect(field.decoration!.hintText, 'Not set');
    }
    final video = find.byKey(const ValueKey('settings.shortcutRecordOpen'));
    await tester.enterText(video, 'cmd+shift+5');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    final still = find.byKey(const ValueKey('settings.shortcutScreenshotOpen'));
    await tester.enterText(still, 'cmd+shift+3');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    s = core.settings;
    expect(s.shortcutRecordOpen, 'cmd+shift+5');
    expect(s.shortcutScreenshotOpen, 'cmd+shift+3');

    await tester.enterText(video, '');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(core.settings.shortcutRecordOpen, isNull);
  });

  testWidgets('the text shortcut reaches the core and can be unset', (
    tester,
  ) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    expect(find.text('Text shortcut'), findsOneWidget);
    expect(
      find.textContaining('Text copies the words in the area'),
      findsOneWidget,
    );
    final text = find.byKey(const ValueKey('settings.shortcutTextOpen'));
    await tester.enterText(text, 'cmd+shift+6');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(core.settings.shortcutTextOpen, 'cmd+shift+6');

    // A key the core refuses is not stored.
    await tester.enterText(text, 'not a key');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(core.settings.shortcutTextOpen, 'cmd+shift+6');

    await tester.enterText(text, '');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(core.settings.shortcutTextOpen, isNull);
  });

  group('recording', () {
    testWidgets('shows every recording setting at its default', (tester) async {
      final core = FakeCore();
      await pumpWindow(tester, core, const SettingsView(), size: size);

      expect(find.text('Recording'), findsOneWidget);
      for (final label in [
        'HEVC',
        'H.264',
        '60 fps',
        '30 fps',
        'Record system audio',
        'Show the pointer in new recordings',
        'Record the microphone',
        'Record clicks and scrolling',
        'Record keystrokes',
        'System default (MacBook Pro Microphone)',
      ]) {
        expect(find.text(label), findsOneWidget, reason: label);
      }
      final countdown = find.byKey(const ValueKey('settings.recordCountdownS'));
      for (final label in ['Off', '3 s', '5 s', '10 s']) {
        expect(
          find.descendant(of: countdown, matching: find.text(label)),
          findsOneWidget,
          reason: label,
        );
      }
      expect(
        find.textContaining('Keystrokes are recorded only when this is on'),
        findsOneWidget,
      );
      for (final key in [
        'settings.shortcutRecordStop',
        'settings.shortcutRecordPause',
        'settings.shortcutRecordMarker',
      ]) {
        final field = tester.widget<TextField>(find.byKey(ValueKey(key)));
        expect(field.controller!.text, isEmpty, reason: '$key is unbound');
        expect(field.decoration!.hintText, 'Not set');
      }
      expect(find.textContaining('None is set at first'), findsOneWidget);
    });

    testWidgets('codec, frame rate, countdown and toggles reach the core', (
      tester,
    ) async {
      final core = FakeCore();
      await pumpWindow(tester, core, const SettingsView(), size: size);

      final countdown = find.byKey(const ValueKey('settings.recordCountdownS'));
      await tester.tap(find.text('H.264'));
      await tester.tap(find.text('30 fps'));
      await tester.tap(
        find.descendant(of: countdown, matching: find.text('5 s')),
      );
      await tester.tap(find.text('Record system audio'));
      await tester.tap(find.text('Record clicks and scrolling'));
      await tester.tap(find.text('Record keystrokes'));
      await tester.pumpAndSettle();

      final s = core.settings;
      expect(s.recordCodec, RecordCodec.h264);
      expect(s.recordFps, 30);
      expect(s.recordCountdownS, 5);
      expect(s.recordSystemAudio, isFalse);
      expect(s.recordClicks, isFalse);
      expect(s.recordKeys, isTrue);

      await tester.tap(
        find.descendant(of: countdown, matching: find.text('10 s')),
      );
      await tester.pumpAndSettle();
      expect(core.settings.recordCountdownS, 10);
      await tester.tap(
        find.descendant(of: countdown, matching: find.text('Off')),
      );
      await tester.pumpAndSettle();
      expect(core.settings.recordCountdownS, 0);

      await tester.tap(find.text('Show the pointer in new recordings'));
      await tester.pumpAndSettle();
      expect(core.settings.recordCursor, isFalse);
    });

    testWidgets('turning the mic on asks for Microphone access the first '
        'time', (tester) async {
      final core = FakeCore()
        ..microphone = Permission.unknown
        ..permissionAfterRequest = Permission.denied;
      await pumpWindow(tester, core, const SettingsView(), size: size);

      await tester.tap(find.text('Record the microphone'));
      await tester.pumpAndSettle();
      expect(core.settings.recordMic, isTrue);
      expect(core.permissionRequests, [PermissionKind.microphone]);
      expect(find.textContaining('Microphone access is denied'), findsOne);

      // Off and on again: denied now, so it does not ask again.
      await tester.tap(find.text('Record the microphone'));
      await tester.tap(find.text('Record the microphone'));
      await tester.pumpAndSettle();
      expect(core.permissionRequests, hasLength(1));
    });

    testWidgets('the mic device list follows audio.devices', (tester) async {
      final core = FakeCore();
      await pumpWindow(tester, core, const SettingsView(), size: size);
      final picker = find.byKey(const ValueKey('settings.micDevice'));

      await tester.tap(picker);
      await tester.pumpAndSettle();
      await tester.tap(find.text('USB Microphone').last);
      await tester.pumpAndSettle();
      expect(core.settings.recordMicDevice, core.audioInputs.last.id);

      // A new device appears and becomes the default; the USB one goes.
      core.setAudioInputs(const [
        AudioDevice(
          id: 'headset',
          name: 'AirPods',
          isDefault: true,
          channels: 1,
        ),
      ]);
      await tester.pumpAndSettle();
      expect(find.text('A device that is not connected'), findsOneWidget);
      expect(find.textContaining('Until it is connected again'), findsOne);

      await tester.tap(picker);
      await tester.pumpAndSettle();
      expect(find.text('AirPods'), findsWidgets);
      await tester.tap(find.text('System default (AirPods)').last);
      await tester.pumpAndSettle();
      expect(core.settings.recordMicDevice, isNull);
      expect(find.text('A device that is not connected'), findsNothing);
    });

    testWidgets('a recording shortcut is set, refused, and unset', (
      tester,
    ) async {
      final core = FakeCore();
      await pumpWindow(tester, core, const SettingsView(), size: size);
      final stop = find.byKey(const ValueKey('settings.shortcutRecordStop'));

      await tester.enterText(stop, 'cmd+shift+9');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      expect(core.settings.shortcutRecordStop, 'cmd+shift+9');

      await tester.enterText(stop, 'not a key');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      expect(core.settings.shortcutRecordStop, 'cmd+shift+9');
      expect(find.textContaining('Not accepted'), findsWidgets);

      await tester.enterText(stop, '');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      expect(core.settings.shortcutRecordStop, isNull);

      await core.setSettings(
        const SettingsPatch(shortcutRecordMarker: Change('ctrl+alt+m')),
      );
      await tester.pumpAndSettle();
      expect(find.widgetWithText(TextField, 'ctrl+alt+m'), findsOneWidget);
    });

    testWidgets('each permission has its row and its own request', (
      tester,
    ) async {
      final core = FakeCore()
        ..microphone = Permission.unknown
        ..inputMonitoring = Permission.denied
        ..permissionAfterRequest = Permission.granted;
      await pumpWindow(tester, core, const SettingsView(), size: size);

      expect(find.text('Screen Recording'), findsOneWidget);
      expect(find.text('Microphone'), findsNWidgets(2)); // picker row too
      expect(find.text('Input Monitoring'), findsOneWidget);
      expect(find.text('Not requested yet'), findsOneWidget);
      expect(find.text('Denied'), findsOneWidget);
      expect(
        find.textContaining('Privacy & Security, Input Monitoring'),
        findsOneWidget,
      );
      expect(
        find.textContaining(
          'Input Monitoring is denied, so recordings keep '
          'the cursor only',
        ),
        findsOneWidget,
      );

      await tester.tap(
        find.byKey(const ValueKey('permission.request.input_monitoring')),
      );
      await tester.pumpAndSettle();
      await tester.tap(
        find.byKey(const ValueKey('permission.request.microphone')),
      );
      await tester.pumpAndSettle();
      expect(core.permissionRequests, [
        PermissionKind.inputMonitoring,
        PermissionKind.microphone,
      ]);
      expect(find.text('Granted'), findsNWidgets(3));
    });
  });

  testWidgets('the editor defaults and the default video preset reach the '
      'core', (tester) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);
    expect(find.text('1.0×'), findsOneWidget);
    expect(find.text('50 %'), findsOneWidget);
    await tester.tap(find.text('Show rings at clicks'));
    await tester.tap(find.text('Hide the cursor when it stops moving'));
    await tester.pumpAndSettle();
    expect(core.settings.editorClickRings, isFalse);
    expect(core.settings.editorHideIdleCursor, isTrue);

    final slider = find.descendant(
      of: find.byKey(const ValueKey('settings.editorCursorSize')),
      matching: find.byType(Slider),
    );
    await tester.drag(slider, const Offset(400, 0));
    await tester.pumpAndSettle();
    expect(core.settings.editorCursorSize, 3);

    expect(find.text('MP4 – source'), findsOneWidget);
    await tester.tap(find.byKey(const ValueKey('settings.exportPreset')));
    await tester.pumpAndSettle();
    await tester.tap(find.text('GIF – 480p 10 fps').last);
    await tester.pumpAndSettle();
    expect(core.settings.exportPreset, 'gif-480p');
  });

  testWidgets('the storyboard and narration settings reach the core', (
    tester,
  ) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    expect(find.text('Storyboards and narration'), findsOneWidget);
    Future<void> pick(String key, String item) async {
      await tester.tap(find.byKey(ValueKey(key)));
      await tester.pumpAndSettle();
      await tester.tap(find.text(item).last);
      await tester.pumpAndSettle();
    }

    await pick('settings.slideImageMs', '8 seconds');
    expect(core.settings.slideImageMs, 8000);
    await pick('settings.voicePrerollMs', 'None');
    expect(core.settings.voicePrerollMs, 0);
    await tester.tap(find.text('Mute the voice track while recording a take'));
    await tester.pumpAndSettle();
    expect(core.settings.voiceMuteTrack, isFalse);

    expect(find.text('The display the library is on'), findsOneWidget);
    await pick('settings.narrateDisplay', 'Fake Display (main)');
    expect(core.settings.narrateDisplay, 1);
    await pick('settings.narrateDisplay', 'The display the library is on');
    expect(core.settings.narrateDisplay, isNull);
  });

  testWidgets('the live annotation settings reach the core', (tester) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const SettingsView(), size: size);

    expect(find.text('Drawing on the screen'), findsOneWidget);
    expect(find.widgetWithText(TextField, 'ctrl+alt+a'), findsOneWidget);
    expect(find.textContaining('Now ⌃⌥A, from any app'), findsOneWidget);
    expect(find.textContaining('⌃⌥C clears them'), findsOneWidget);

    // The shortcut takes the capture shortcut's flow: typed, Return,
    // checked by the core.
    final field = find.byKey(const ValueKey('settings.liveDrawShortcut'));
    await tester.enterText(field, 'ctrl+alt+d');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(core.settings.liveDrawShortcut, 'ctrl+alt+d');
    expect(find.textContaining('Now ⌃⌥D, from any app'), findsOneWidget);
    await tester.enterText(field, 'not a key');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await tester.pumpAndSettle();
    expect(core.settings.liveDrawShortcut, 'ctrl+alt+d');
    expect(find.textContaining('Not accepted'), findsWidgets);

    // The session keys follow the show shortcut modifiers.
    await core.setSettings(const SettingsPatch(showHotkeyMods: 'ctrl+shift'));
    await tester.pumpAndSettle();
    expect(find.textContaining('⌃⇧C clears them'), findsOneWidget);

    await tester.tap(find.text('Strokes fade away by themselves'));
    await tester.pumpAndSettle();
    expect(core.settings.liveFade, isTrue);

    Future<void> pick(String key, String item) async {
      await tester.tap(find.byKey(ValueKey(key)));
      await tester.pumpAndSettle();
      await tester.tap(find.text(item).last);
      await tester.pumpAndSettle();
    }

    await pick('settings.liveFadeHoldMs', '5 seconds');
    expect(core.settings.liveFadeHoldMs, 5000);
    await pick('settings.liveFadeOutMs', '1 second');
    expect(core.settings.liveFadeOutMs, 1000);
    await pick('settings.liveLensSize', '360 points across');
    expect(core.settings.liveLensSize, 360);
    await pick('settings.liveSpotlightSize', '300 points across');
    expect(core.settings.liveSpotlightSize, 300);

    await tester.tap(find.byKey(const ValueKey('swatch.#0a84ffff')));
    await tester.pumpAndSettle();
    expect(core.settings.liveColor, AnnotColor.blue);
    expect(find.bySemanticsLabel('Colour 5, #0a84ff'), findsOneWidget);

    await tester.tap(
      find.descendant(
        of: find.byKey(const ValueKey('settings.liveWidth')),
        matching: find.text('10 pt'),
      ),
    );
    await tester.pumpAndSettle();
    expect(core.settings.liveWidth, 10);

    // The lens slider: dragged to its right end, 4×.
    final slider = find.descendant(
      of: find.byKey(const ValueKey('settings.liveLensZoom')),
      matching: find.byType(Slider),
    );
    expect(find.text('2×'), findsOneWidget);
    await tester.drag(slider, const Offset(600, 0));
    await tester.pumpAndSettle();
    expect(core.settings.liveLensZoom, 4);
    expect(find.text('4×'), findsOneWidget);

    await tester.tap(find.text('Keep drawings in recordings and shows'));
    await tester.pumpAndSettle();
    expect(core.settings.liveKeepInRecording, isFalse);
  });
}
