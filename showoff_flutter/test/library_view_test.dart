import 'dart:async';
import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/import_center.dart';
import 'package:showoff_flutter/app/platform_bridge.dart';
import 'package:showoff_flutter/features/export/export_panel.dart';
import 'package:showoff_flutter/features/library/library_controller.dart';
import 'package:showoff_flutter/features/library/library_view.dart';
import 'package:showoff_flutter/ui/icons.dart';

import 'support.dart';

void main() {
  // Seeded titles, newest first: Safari, Xcode, Terminal, Finder, Keynote
  // (a video), Mail, Preview, Safari, Xcode, Terminal (a video), Finder,
  // Keynote.
  const newest = 'Safari: Flutter documentation';

  testWidgets('lists the library, newest first and selected', (tester) async {
    final core = FakeCore.seeded(count: 12);
    final container = await pumpWindow(tester, core, const LibraryView());

    expect(find.text('12 captures'), findsOneWidget);
    expect(find.text(newest), findsNWidgets(2));
    expect(find.text('Xcode: AppDelegate.swift'), findsNWidgets(2));
    // The two videos show their length.
    expect(find.text('0:43'), findsOneWidget);
    expect(find.text('1:28'), findsOneWidget);
    expect(container.read(libraryProvider).selectedId, core.items.first.id);
    // Every action shows its shortcut.
    for (final keys in [
      '⌘F',
      '⌘N',
      '⌘1',
      'Space',
      'Return',
      '⌘C',
      '⌘S',
      '⌘R',
      '⌘⌫',
    ]) {
      expect(find.text(keys), findsOneWidget, reason: keys);
    }
  });

  testWidgets('search narrows the grid and Esc clears it', (tester) async {
    final core = FakeCore.seeded(count: 12);
    await pumpWindow(tester, core, const LibraryView());

    await pressCommand(tester, LogicalKeyboardKey.keyF);
    await tester.enterText(find.byType(TextField), 'xcode');
    await tester.pumpAndSettle();
    expect(find.text('2 captures'), findsOneWidget);
    expect(find.text(newest), findsNothing);
    expect(find.text('Xcode: AppDelegate.swift'), findsNWidgets(2));

    await tester.enterText(find.byType(TextField), 'nothing like this');
    await tester.pumpAndSettle();
    expect(find.text('No captures match'), findsOneWidget);

    await press(tester, LogicalKeyboardKey.escape);
    expect(find.text('12 captures'), findsOneWidget);
    expect(find.text(newest), findsNWidgets(2));
    // Focus is back on the grid: an arrow moves the selection.
    await press(tester, LogicalKeyboardKey.arrowRight);
    expect(find.text('No captures match'), findsNothing);
  });

  testWidgets('the kind filter works by click and by shortcut', (tester) async {
    final core = FakeCore.seeded(count: 12);
    await pumpWindow(tester, core, const LibraryView());

    await tester.tap(find.text('Videos'));
    await tester.pumpAndSettle();
    expect(find.text('2 captures'), findsOneWidget);
    expect(find.text('Keynote: Quarterly review'), findsOneWidget);
    expect(find.text(newest), findsNothing);

    await pressCommand(tester, LogicalKeyboardKey.digit2);
    expect(find.text('10 captures'), findsOneWidget);
    expect(find.byIcon(ShowOffIcons.video), findsNothing);

    await pressCommand(tester, LogicalKeyboardKey.digit1);
    expect(find.text('12 captures'), findsOneWidget);
  });

  testWidgets('arrows move the selection by item and by row', (tester) async {
    final core = FakeCore.seeded(count: 12);
    // 980 wide: five columns.
    final container = await pumpWindow(tester, core, const LibraryView());
    String? selected() => container.read(libraryProvider).selectedId;
    final ids = [for (final item in core.items) item.id];

    await press(tester, LogicalKeyboardKey.arrowRight);
    expect(selected(), ids[1]);
    await press(tester, LogicalKeyboardKey.arrowDown);
    expect(selected(), ids[6]);
    await press(tester, LogicalKeyboardKey.arrowLeft);
    expect(selected(), ids[5]);
    await press(tester, LogicalKeyboardKey.arrowUp);
    expect(selected(), ids[0]);
    await press(tester, LogicalKeyboardKey.arrowUp);
    expect(selected(), ids[0], reason: 'stops at the first');
    await press(tester, LogicalKeyboardKey.end);
    expect(selected(), ids.last);
    await press(tester, LogicalKeyboardKey.home);
    expect(selected(), ids.first);
  });

  testWidgets('Space previews the selection and Return opens the editor', (
    tester,
  ) async {
    final core = FakeCore.seeded(count: 12);
    await pumpWindow(tester, core, const LibraryView());

    await press(tester, LogicalKeyboardKey.space);
    expect(semanticsLabelled('Preview of $newest'), findsOneWidget);
    expect(find.text('Close Preview'), findsOneWidget);
    // The preview follows the selection.
    await press(tester, LogicalKeyboardKey.arrowRight);
    expect(
      semanticsLabelled('Preview of Xcode: AppDelegate.swift'),
      findsOneWidget,
    );
    await press(tester, LogicalKeyboardKey.escape);
    expect(find.text('Close Preview'), findsNothing);

    await press(tester, LogicalKeyboardKey.enter);
    expect(core.uiRequests.single.action, UiAction.editorOpen);
    expect(core.uiRequests.single.args, {'id': core.items[1].id});
  });

  testWidgets('copy, save as and reveal act on the selection', (tester) async {
    final core = FakeCore.seeded(count: 3);
    final info = await core.info();
    final bridge = FakeBridge(savePath: '${info.dataDir}/chosen.png');
    await pumpWindow(tester, core, const LibraryView(), bridge: bridge);
    final id = core.items.first.id;

    await pressCommand(tester, LogicalKeyboardKey.keyC);
    expect(core.clipboard, [id]);
    expect(find.text('Copied “$newest”'), findsOneWidget);

    await pressCommand(tester, LogicalKeyboardKey.keyS);
    await tester.pump(PlatformBridge.panelKeyGrace);
    expect(bridge.suggestedNames, ['Safari- Flutter documentation.png']);
    expect(core.exported, ['${info.dataDir}/chosen.png']);
    expect(find.textContaining('Saved to '), findsOneWidget);

    await pressCommand(tester, LogicalKeyboardKey.keyR);
    expect(core.revealed, [id]);

    core.failNext = const CoreException(CoreErrorCode.io, 'disk full');
    await tester.tap(find.text('Copy'));
    await tester.pumpAndSettle();
    expect(find.text('Copy failed (io)'), findsOneWidget);
  });

  testWidgets('save as without a save panel uses the export folder', (
    tester,
  ) async {
    final core = FakeCore.seeded(count: 1);
    runnerWithoutPanels(tester);
    await pumpWindow(tester, core, const LibraryView());

    await pressCommand(tester, LogicalKeyboardKey.keyS);
    await tester.pump(PlatformBridge.panelKeyGrace);
    expect(core.exported.single, startsWith(core.settings.exportDir));
  });

  testWidgets('keys typed into a save panel do not act on the grid', (
    tester,
  ) async {
    final core = FakeCore.seeded(count: 3);
    final info = await core.info();
    final closePanel = Completer<void>();
    final bridge = FakeBridge(savePath: '${info.dataDir}/chosen.png')
      ..panelUpUntil = closePanel.future;
    await pumpWindow(tester, core, const LibraryView(), bridge: bridge);

    await pressCommand(tester, LogicalKeyboardKey.keyS);
    // The panel is up: Return confirms it, Delete and ⌘⌫ edit its name field.
    await press(tester, LogicalKeyboardKey.enter);
    await press(tester, LogicalKeyboardKey.delete);
    await pressCommand(tester, LogicalKeyboardKey.backspace);
    await press(tester, LogicalKeyboardKey.arrowRight);
    closePanel.complete();
    await tester.pumpAndSettle();
    // The Return that closed it can arrive just after.
    await press(tester, LogicalKeyboardKey.enter);

    expect(core.uiRequests, isEmpty, reason: 'no editor opened');
    expect(find.text('Undo'), findsNothing, reason: 'nothing deleted');
    expect(core.exported, ['${info.dataDir}/chosen.png']);
    expect(
      ProviderScope.containerOf(tester.element(find.byType(LibraryView)))
          .read(libraryProvider)
          .selectedId,
      core.items.first.id,
    );

    await tester.pump(PlatformBridge.panelKeyGrace);
    await press(tester, LogicalKeyboardKey.enter);
    expect(core.uiRequests.single.action, UiAction.editorOpen);
  });

  testWidgets('a status message takes no room from the actions', (
    tester,
  ) async {
    final core = FakeCore.seeded(count: 3);
    await pumpWindow(tester, core, const LibraryView());
    final before = tester.getRect(find.text('Delete'));

    await pressCommand(tester, LogicalKeyboardKey.keyC);
    expect(find.text('Copied “$newest”'), findsOneWidget);
    expect(tester.getRect(find.text('Delete')), before);
    expect(before.right, lessThan(980));

    // Delete is where it was and can be clicked, and Undo has its own place.
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    expect(find.text('Undo'), findsOneWidget);
    expect(tester.getRect(find.text('Delete')), before);
    await tester.tap(find.text('Undo'));
    await tester.pumpAndSettle();
    expect(find.text('3 captures'), findsOneWidget);
  });

  testWidgets('delete can be undone, and otherwise reaches the core', (
    tester,
  ) async {
    final core = FakeCore.seeded(count: 3);
    final container = await pumpWindow(tester, core, const LibraryView());
    final first = core.items.first;

    await pressCommand(tester, LogicalKeyboardKey.backspace);
    expect(find.text(newest), findsNothing);
    expect(find.text('2 captures'), findsOneWidget);
    expect(find.text('Undo'), findsOneWidget);
    expect(core.items, hasLength(3), reason: 'not deleted while undoable');
    expect(container.read(libraryProvider).selectedId, core.items[1].id);

    await pressCommand(tester, LogicalKeyboardKey.keyZ);
    expect(find.text(newest), findsOneWidget);
    expect(find.text('3 captures'), findsOneWidget);
    expect(container.read(libraryProvider).selectedId, first.id);

    await tester.ensureVisible(find.text('Delete'));
    await tester.tap(find.text('Delete'));
    await tester.pumpAndSettle();
    await tester.pump(LibraryController.undoWindow);
    await tester.pumpAndSettle();
    expect(core.items.map((i) => i.id), isNot(contains(first.id)));
    expect(find.text('Undo'), findsNothing);
    expect(find.text('2 captures'), findsOneWidget);
  });

  testWidgets('closing the window commits a pending delete', (tester) async {
    final core = FakeCore.seeded(count: 2);
    final container = await pumpWindow(tester, core, const LibraryView());
    final first = core.items.first.id;

    await pressCommand(tester, LogicalKeyboardKey.backspace);
    // The app's provider scope outlives its windows.
    await tester.pumpWidget(
      UncontrolledProviderScope(container: container, child: const SizedBox()),
    );
    await tester.pumpAndSettle();
    expect(core.items.map((i) => i.id), [isNot(first)]);
  });

  testWidgets('an edited capture shows its edited image, marked', (
    tester,
  ) async {
    final core = FakeCore.seeded(count: 3);
    await pumpWindow(tester, core, const LibraryView());
    expect(find.text('Edited'), findsNothing);
    final item = core.items.first;
    final session = await core.editOpen(item.id);
    await core.editApply(
      session.session,
      const EditCommand.add(StepShape(center: PixelPoint(20, 20))),
    );
    final edited = await core.editClose(session.session);
    await tester.pumpAndSettle();
    expect(find.text('Edited'), findsOneWidget);

    await press(tester, LogicalKeyboardKey.space);
    expect(find.textContaining('Edited · '), findsOneWidget);
    expect(
      find.byWidgetPredicate(
        (w) =>
            w is Image &&
            w.image is FileImage &&
            (w.image as FileImage).file.path == edited.mediaPath,
      ),
      findsOneWidget,
    );
    expect(edited.mediaPath, isNot(edited.sourcePath));

    // Edited again: the same files, rewritten. The tile reads them again.
    Key thumbKey() => tester
        .widgetList<Image>(find.byType(Image))
        .firstWhere(
          (w) =>
              w.image is FileImage &&
              (w.image as FileImage).file.path == edited.thumbPath,
        )
        .key!;
    await press(tester, LogicalKeyboardKey.escape);
    final before = thumbKey();
    final again = await core.editOpen(item.id);
    await core.editApply(again.session, const EditCommand.clear());
    await core.editApply(
      again.session,
      const EditCommand.add(StepShape(center: PixelPoint(40, 40))),
    );
    await core.editClose(again.session);
    await tester.pumpAndSettle();
    expect(thumbKey(), isNot(before));
  });

  testWidgets('a capture taken elsewhere appears at once', (tester) async {
    final core = FakeCore.seeded(count: 3);
    final container = await pumpWindow(tester, core, const LibraryView());
    final selected = container.read(libraryProvider).selectedId;

    await core.take(
      const CaptureTarget.region(1, CoreRect(x: 0, y: 0, w: 640, h: 400)),
    );
    await tester.pumpAndSettle();
    expect(find.text('Region 640 × 400'), findsOneWidget);
    expect(find.text('4 captures'), findsOneWidget);
    expect(container.read(libraryProvider).selectedId, selected);

    await core.libraryDelete(core.items.first.id);
    await tester.pumpAndSettle();
    expect(find.text('Region 640 × 400'), findsNothing);
    expect(find.text('3 captures'), findsOneWidget);
  });

  testWidgets('an empty library shows the capture shortcut', (tester) async {
    final core = FakeCore();
    await pumpWindow(tester, core, const LibraryView());

    expect(find.text('No captures yet'), findsOneWidget);
    expect(
      find.textContaining('Press ⇧⌘2 in any app to take one.'),
      findsOneWidget,
    );
    expect(find.text('Preview'), findsOneWidget);

    await pressCommand(tester, LogicalKeyboardKey.keyN);
    expect(core.uiRequests.single.action, UiAction.overlayOpen);

    await core.setSettings(const SettingsPatch(primaryShortcut: 'ctrl+alt+s'));
    await tester.pumpAndSettle();
    expect(
      find.textContaining('Press ⌃⌥S in any app to take one.'),
      findsOneWidget,
    );
  });

  testWidgets('a large library loads a page at a time', (tester) async {
    final core = FakeCore.seeded(count: 150);
    final container = await pumpWindow(tester, core, const LibraryView());
    int loaded() => container.read(libraryProvider).items.length;

    expect(find.text('150 captures'), findsOneWidget);
    expect(loaded(), LibraryController.pageSize);
    await press(tester, LogicalKeyboardKey.end);
    expect(loaded(), 2 * LibraryController.pageSize);
    await press(tester, LogicalKeyboardKey.end);
    await press(tester, LogicalKeyboardKey.end);
    expect(loaded(), 150);
    expect(container.read(libraryProvider).selectedId, core.items.last.id);
  });

  testWidgets('a narrow window still fits, with fewer columns', (tester) async {
    final core = FakeCore.seeded(count: 6);
    final container = await pumpWindow(
      tester,
      core,
      const LibraryView(),
      size: const Size(520, 360),
    );
    expect(tester.takeException(), isNull);
    // Two columns at this width.
    await press(tester, LogicalKeyboardKey.arrowDown);
    expect(container.read(libraryProvider).selectedId, core.items[2].id);
  });

  testWidgets('dragging a tile hands its file to the runner', (tester) async {
    final core = FakeCore.seeded(count: 2);
    final bridge = FakeBridge();
    await pumpWindow(tester, core, const LibraryView(), bridge: bridge);

    await tester.drag(find.text(newest).first, const Offset(60, 40));
    await tester.pumpAndSettle();
    expect(bridge.dragged, [
      [core.items.first.mediaPath],
    ]);
  });

  test('capture times read briefly', () {
    final now = DateTime(2026, 11, 30, 16);
    expect(
      formatCaptureTime(DateTime(2026, 11, 30, 9, 5), now: now),
      'Today 09:05',
    );
    expect(
      formatCaptureTime(DateTime(2026, 11, 29, 23, 59), now: now),
      'Yesterday 23:59',
    );
    expect(formatCaptureTime(DateTime(2026, 3, 2, 8), now: now), '2 Mar 08:00');
    expect(formatCaptureTime(DateTime(2025, 3, 2, 8), now: now), '2 Mar 2025');
    expect(formatBytes(2400000), '2.4 MB');
  });

  group('recordings', () {
    testWidgets('a video shows its length, edits in the video editor and '
        'opens in the player with ⌘O', (tester) async {
      final core = FakeCore.seeded(count: 2);
      final video = core.addItem(
        title: 'Screen recording',
        kind: CaptureKind.video,
        durationMs: 3723000,
      );
      final container = await pumpWindow(tester, core, const LibraryView());
      expect(container.read(libraryProvider).selectedId, video.id);
      expect(find.text('1:02:03'), findsOneWidget);
      expect(semanticsLabelled('Video, 1:02:03'), findsOneWidget);
      expect(find.text('Edit'), findsOneWidget);
      expect(find.text('Open in Player'), findsOneWidget);
      expect(find.text('Export…'), findsOneWidget);

      await press(tester, LogicalKeyboardKey.space);
      expect(find.textContaining('1:02:03 · '), findsWidgets);
      await press(tester, LogicalKeyboardKey.escape);

      await press(tester, LogicalKeyboardKey.enter);
      expect(core.uiRequests.single.action, UiAction.editorOpen);
      expect(core.uiRequests.single.args['id'], video.id);
      expect(core.opened, isEmpty);

      await pressCommand(tester, LogicalKeyboardKey.keyO);
      expect(core.opened, [video.id]);
      expect(find.textContaining('in the default player'), findsOneWidget);

      // A still has no player action.
      await press(tester, LogicalKeyboardKey.arrowRight);
      expect(find.text('Open in Player'), findsNothing);
      await pressCommand(tester, LogicalKeyboardKey.keyO);
      expect(core.opened, [video.id]);
    });

    testWidgets('copy, save as, reveal and delete work on a video', (
      tester,
    ) async {
      final core = FakeCore();
      final info = await core.info();
      final video = core.addItem(title: 'Clip', kind: CaptureKind.video);
      final bridge = FakeBridge(savePath: '${info.dataDir}/out.mp4');
      await pumpWindow(tester, core, const LibraryView(), bridge: bridge);

      await pressCommand(tester, LogicalKeyboardKey.keyC);
      expect(core.clipboard, [video.id]);
      await pressCommand(tester, LogicalKeyboardKey.keyS);
      await tester.pump(PlatformBridge.panelKeyGrace);
      expect(bridge.suggestedNames, ['Clip.mp4']);
      expect(core.exported, ['${info.dataDir}/out.mp4']);
      await pressCommand(tester, LogicalKeyboardKey.keyR);
      expect(core.revealed, [video.id]);

      await pressCommand(tester, LogicalKeyboardKey.backspace);
      await tester.pump(LibraryController.undoWindow);
      await tester.pumpAndSettle();
      expect(core.items, isEmpty);
      expect(find.text('No captures yet'), findsOneWidget);
    });

    testWidgets('a recovered recording is marked until it is opened', (
      tester,
    ) async {
      final core = FakeCore.seeded(count: 2);
      await pumpWindow(tester, core, const LibraryView());
      final item = core.addRecovered(title: 'Cut-off recording');
      await tester.pumpAndSettle();
      expect(find.text('Recovered'), findsOneWidget);
      expect(find.text('Dismiss Recovered'), findsNothing);

      // Select it (it is the newest), then open it in the player. (Opening
      // it in the editor acknowledges it too: the router does.)
      await press(tester, LogicalKeyboardKey.home);
      expect(find.text('Dismiss Recovered'), findsOneWidget);
      await pressCommand(tester, LogicalKeyboardKey.keyO);
      expect(core.opened, [item.id]);
      expect(core.items.firstWhere((i) => i.id == item.id).recovered, isFalse);
      expect(find.text('Recovered'), findsNothing);
      expect(find.text('Dismiss Recovered'), findsNothing);
    });

    testWidgets('a recovered mark can be dismissed by click or by ⌘D', (
      tester,
    ) async {
      final core = FakeCore();
      final older = core.addRecovered(title: 'Older');
      final newer = core.addRecovered(title: 'Newer');
      await pumpWindow(tester, core, const LibraryView());
      expect(find.text('Recovered'), findsNWidgets(2));

      // The newest is selected: ⌘D dismisses its mark.
      await pressCommand(tester, LogicalKeyboardKey.keyD);
      expect(core.items.firstWhere((i) => i.id == newer.id).recovered, isFalse);
      expect(find.text('Recovered'), findsOneWidget);
      expect(find.text('Kept “Newer”'), findsOneWidget);

      await tester.tap(semanticsLabelled('Dismiss recovered'));
      await tester.pumpAndSettle();
      expect(core.items.firstWhere((i) => i.id == older.id).recovered, isFalse);
      expect(find.text('Recovered'), findsNothing);
      expect(core.opened, isEmpty, reason: 'dismissed, not opened');
    });

    testWidgets('a recording finished elsewhere appears at once', (
      tester,
    ) async {
      final core = FakeCore.seeded(count: 1);
      await pumpWindow(tester, core, const LibraryView());
      await core.recordStart(const CaptureTarget.display(1));
      core.advanceRecording(const Duration(seconds: 5));
      await core.recordStop();
      await tester.pumpAndSettle();
      expect(find.text('Display recording'), findsOneWidget);
      expect(find.text('0:05'), findsOneWidget);
      expect(find.text('2 captures'), findsOneWidget);
    });

    test('lengths read briefly', () {
      expect(formatDuration(0), '0:00');
      expect(formatDuration(7400), '0:07');
      expect(formatDuration(750000), '12:30');
      expect(formatDuration(3723000), '1:02:03');
    });
  });

  group('edited recordings', () {
    Future<CaptureItem> edited(FakeCore core) async {
      final item = core.addItem(title: 'Demo', kind: CaptureKind.video);
      final s = await core.videoOpen(item.id);
      await core.videoApply(s.session, const SplitCommand(atUs: 1000000));
      return core.videoClose(s.session);
    }

    testWidgets('copy renders first; once exported the tile says so and a '
        'drag hands over the export', (tester) async {
      final core = FakeCore();
      final item = await edited(core);
      final bridge = FakeBridge();
      await pumpWindow(tester, core, const LibraryView(), bridge: bridge);
      expect(find.text('Edited'), findsOneWidget);
      await pressCommand(tester, LogicalKeyboardKey.keyC);
      expect(core.jobs.single.destination, JobDestination.clipboard);
      expect(find.textContaining('it is copied when done'), findsOneWidget);
      core.advanceExports(const Duration(seconds: 5));
      await tester.pumpAndSettle();
      expect(core.clipboard, [item.id]);
      expect(find.text('Exported'), findsOneWidget);
      await tester.drag(find.text('Demo'), const Offset(40, 0));
      await tester.pumpAndSettle();
      expect(bridge.dragged.single, [core.jobs.single.path]);
      await press(tester, LogicalKeyboardKey.space);
      expect(find.textContaining('Exported Demo'), findsOneWidget);
    });

    testWidgets('⇧⌘E opens the export panel; Export queues it', (tester) async {
      final core = FakeCore();
      final item = core.addItem(title: 'Demo', kind: CaptureKind.video);
      await pumpWindow(tester, core, const LibraryView());
      await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyE);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
      await tester.pumpAndSettle();
      expect(find.byType(ExportPanel), findsOneWidget);
      await tester.tap(find.byKey(ExportPanel.exportKey));
      await tester.pumpAndSettle();
      expect(core.jobs.single.itemId, item.id);
      expect(find.textContaining('⌥⌘E shows the exports'), findsOneWidget);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyE);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
      await tester.pumpAndSettle();
      expect(core.uiRequests.last.action, UiAction.exportQueue);
    });

    testWidgets('the context menu has Edit, Open in Default Player and '
        'Export', (tester) async {
      final core = FakeCore();
      final item = core.addItem(title: 'Demo', kind: CaptureKind.video);
      await pumpWindow(tester, core, const LibraryView());
      await tester.tap(find.text('Demo'), buttons: kSecondaryButton);
      await tester.pumpAndSettle();
      expect(find.text('Export…'), findsWidgets);
      await tester.tap(find.text('Open in Default Player'));
      await tester.pumpAndSettle();
      expect(core.opened, [item.id]);
      await tester.tap(find.text('Demo'), buttons: kSecondaryButton);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Edit').last);
      await tester.pumpAndSettle();
      expect(core.uiRequests.single.args['id'], item.id);
    });
  });

  group('storyboards and imports', () {
    Future<void> metaKey(
      WidgetTester tester,
      LogicalKeyboardKey key, {
      bool shift = false,
    }) async {
      await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
      if (shift) await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyEvent(key);
      if (shift) await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
      await tester.pumpAndSettle();
    }

    Future<void> clickWith(
      WidgetTester tester,
      String title,
      LogicalKeyboardKey modifier,
    ) async {
      await tester.sendKeyDownEvent(modifier);
      await tester.tap(find.text(title).first);
      // The tile waits to see whether it is a double click.
      await tester.pump(const Duration(milliseconds: 500));
      await tester.sendKeyUpEvent(modifier);
      await tester.pumpAndSettle();
    }

    testWidgets('⌘-click picks several; ⇧⌘N makes a storyboard of them in '
        'that order and opens it', (tester) async {
      final core = FakeCore.seeded(count: 4);
      final container = await pumpWindow(tester, core, const LibraryView());
      final titles = [for (final i in core.items) i.title];
      await clickWith(tester, titles[2], LogicalKeyboardKey.metaLeft);
      await clickWith(tester, titles[1], LogicalKeyboardKey.metaLeft);
      // The first selected capture is picked too.
      expect(container.read(libraryProvider).marked, [
        core.items[0].id,
        core.items[2].id,
        core.items[1].id,
      ]);
      expect(semanticsLabelled('${titles[2]}, picked 2'), findsOneWidget);
      expect(find.text('New Storyboard (3)'), findsOneWidget);

      await metaKey(tester, LogicalKeyboardKey.keyN, shift: true);
      final board = core.items.firstWhere(
        (i) => i.kind == CaptureKind.storyboard,
      );
      expect(board.slides, 3);
      expect(core.savedProjects[board.id]!.slides.map((c) => c.media), [
        'slide-1',
        'slide-2',
        'slide-3',
      ]);
      expect(core.uiRequests.last.action, UiAction.editorOpen);
      expect(core.uiRequests.last.args['id'], board.id);
      expect(find.textContaining('it opens in the editor'), findsOneWidget);
      expect(container.read(libraryProvider).marked, isEmpty);
      expect(find.text('3 slides · 0:15'), findsOneWidget);
    });

    testWidgets('⇧-click picks a range oldest first; Esc drops the picks', (
      tester,
    ) async {
      final core = FakeCore.seeded(count: 4);
      final container = await pumpWindow(tester, core, const LibraryView());
      await clickWith(
        tester,
        core.items[2].title,
        LogicalKeyboardKey.shiftLeft,
      );
      expect(container.read(libraryProvider).marked, [
        core.items[2].id,
        core.items[1].id,
        core.items[0].id,
      ]);
      await press(tester, LogicalKeyboardKey.escape);
      expect(container.read(libraryProvider).marked, isEmpty);
      await metaKey(tester, LogicalKeyboardKey.keyA);
      expect(container.read(libraryProvider).marked, hasLength(4));
    });

    testWidgets('⌘4 shows storyboards; Narrate opens the presenter', (
      tester,
    ) async {
      final core = FakeCore.seeded(count: 3);
      final board = await core.storyboardCreate([core.items.first.id]);
      await pumpWindow(tester, core, const LibraryView());
      await metaKey(tester, LogicalKeyboardKey.digit4);
      expect(find.text('1 capture'), findsOneWidget);
      expect(find.text(board.title), findsWidgets);
      expect(find.text('Narrate'), findsOneWidget);
      await tester.tap(find.text('Narrate'));
      await tester.pumpAndSettle();
      expect(core.uiRequests.last.action, UiAction.narrateOpen);
      expect(core.uiRequests.last.args['id'], board.id);
      await metaKey(tester, LogicalKeyboardKey.keyR, shift: true);
      expect(
        core.uiRequests.where((r) => r.action == UiAction.narrateOpen),
        hasLength(2),
      );
    });

    testWidgets('⌘I asks the runner for the open panel', (tester) async {
      final core = FakeCore.seeded(count: 1);
      await pumpWindow(tester, core, const LibraryView());
      await metaKey(tester, LogicalKeyboardKey.keyI);
      expect(core.uiRequests.single.action, UiAction.importPick);
      expect(find.text('Import…'), findsOneWidget);
    });

    testWidgets('files dropped on the grid are imported and selected', (
      tester,
    ) async {
      final dir = Directory.systemTemp.createTempSync('showoff-lib-drop-');
      addTearDown(() => dir.deleteSync(recursive: true));
      final png = File('${dir.path}/photo.png')..writeAsBytesSync([1, 2]);
      final pdf = File('${dir.path}/paper.pdf')..writeAsBytesSync([1, 2]);
      final core = FakeCore.seeded(count: 2);
      final container = await pumpWindow(tester, core, const LibraryView());
      final center = container.read(importCenterProvider);
      final at = tester.getCenter(find.byType(GridView));
      final args = {
        'view': tester.view.viewId,
        'window': 1,
        'x': at.dx,
        'y': at.dy,
      };
      await center.handleCall('dropEnter', {
        ...args,
        'paths': [png.path],
      });
      await tester.pump();
      expect(find.text('Drop to import into the library'), findsOneWidget);
      await center.handleCall('drop', {
        ...args,
        'paths': [png.path, pdf.path],
      });
      await tester.pumpAndSettle();
      expect(find.text('Drop to import into the library'), findsNothing);
      final imported = core.items.firstWhere((i) => i.source.isImport);
      expect(container.read(libraryProvider).selectedId, imported.id);
      expect(find.textContaining('Imported 1 file'), findsOneWidget);
      expect(find.textContaining('paper.pdf'), findsOneWidget);
      expect(find.text('Imported'), findsOneWidget);
    });
  });
}
