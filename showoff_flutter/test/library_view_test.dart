import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/platform_bridge.dart';
import 'package:showoff_flutter/features/library/library_controller.dart';
import 'package:showoff_flutter/features/library/library_view.dart';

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
    expect(find.text('Video'), findsNWidgets(2));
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
    expect(find.text('Video'), findsNothing);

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
    expect(find.text('Press ⇧⌘2 in any app to take one.'), findsOneWidget);
    expect(find.text('Preview'), findsOneWidget);

    await pressCommand(tester, LogicalKeyboardKey.keyN);
    expect(core.uiRequests.single.action, UiAction.overlayOpen);

    await core.setSettings(const SettingsPatch(primaryShortcut: 'ctrl+alt+s'));
    await tester.pumpAndSettle();
    expect(find.text('Press ⌃⌥S in any app to take one.'), findsOneWidget);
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
}
