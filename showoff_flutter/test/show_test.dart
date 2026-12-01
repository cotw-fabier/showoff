import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/core_provider.dart';
import 'package:showoff_flutter/app/platform_bridge.dart';
import 'package:showoff_flutter/app/texture_bridge.dart';
import 'package:showoff_flutter/app/ui_router.dart';
import 'package:showoff_flutter/app/window/windows.dart';
import 'package:showoff_flutter/features/library/library_view.dart';
import 'package:showoff_flutter/features/settings/settings_view.dart';
import 'package:showoff_flutter/features/show/accessibility_row.dart';
import 'package:showoff_flutter/features/show/planner/planner_screen.dart';
import 'package:showoff_flutter/features/show/stage/stage_screen.dart';
import 'package:showoff_flutter/features/video_editor/library_picker.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_screen.dart';

import 'support.dart';

/// The runner of these tests: pick mode answers [picks] in turn, and the
/// Accessibility permission is [accessibility].
class _ShowBridge extends FakeBridge {
  final picks = <SceneSource?>[];
  final pickModes = <String>[];
  bool? accessibility = false;
  var accessibilityRequests = 0;
  final registered = <int>[];

  @override
  Future<SceneSource?> pickTarget(String mode) async {
    pickModes.add(mode);
    return picks.isEmpty ? null : picks.removeAt(0);
  }

  @override
  Future<bool?> accessibilityGranted() async => accessibility;

  @override
  Future<bool?> requestAccessibility() async {
    accessibilityRequests++;
    accessibility = true;
    return true;
  }

  @override
  Future<PresenterDisplay?> registerStage(int window, {int? display}) async {
    registered.add(window);
    return null;
  }
}

class _Textures extends TextureBridge {
  @override
  Future<TextureResult> create() async => (id: 9, problem: null);

  @override
  Future<void> dispose(int texture) async {}
}

/// A show of two stills ("One", "Two") and a clip ("Clip").
Future<(FakeCore, String)> _show() async {
  final core = FakeCore();
  final a = core.addItem(title: 'One');
  final b = core.addItem(title: 'Two');
  final c = core.addItem(
    title: 'Clip',
    kind: CaptureKind.video,
    durationMs: 3000,
  );
  final show = await core.showCreate([a.id, b.id, c.id], title: 'Demo');
  return (core, show.id);
}

Future<void> _key(WidgetTester tester, LogicalKeyboardKey k) async {
  await tester.sendKeyEvent(k);
  await tester.pumpAndSettle();
}

Future<void> _chord(
  WidgetTester tester,
  List<LogicalKeyboardKey> held,
  LogicalKeyboardKey k,
) async {
  for (final h in held) {
    await tester.sendKeyDownEvent(h);
  }
  await tester.sendKeyEvent(k);
  for (final h in held.reversed) {
    await tester.sendKeyUpEvent(h);
  }
  await tester.pumpAndSettle();
}

void main() {
  group('planner', () {
    Future<(FakeCore, String, _ShowBridge, List<String>)> plan(
      WidgetTester tester, {
      Future<void> Function(FakeCore core, String id)? before,
    }) async {
      final (core, id) = (await tester.runAsync(_show))!;
      if (before != null) await tester.runAsync(() => before(core, id));
      final bridge = _ShowBridge();
      final live = <String>[];
      await pumpWindow(
        tester,
        core,
        ShowPlannerScreen(id: id, onGoLive: live.add),
        size: const Size(1100, 900),
        bridge: bridge,
      );
      return (core, id, bridge, live);
    }

    testWidgets('lists the scenes with their keys, and edits them by key', (
      tester,
    ) async {
      final (core, id, _, _) = await plan(tester);
      final scenes = core.showPlans[id]!.scenes;
      expect(scenes.map((s) => s.label), ['One', 'Two', 'Clip']);
      for (final s in scenes) {
        expect(find.byKey(ShowPlannerScreen.sceneKey(s.id)), findsOneWidget);
      }
      expect(find.text('3 scenes'), findsOneWidget);

      // The first is selected; ⌥↓ moves it down, ↓ selects the next.
      await _chord(tester, [
        LogicalKeyboardKey.altLeft,
      ], LogicalKeyboardKey.arrowDown);
      expect(core.showPlans[id]!.scenes.map((s) => s.label), [
        'Two',
        'One',
        'Clip',
      ]);
      await _key(tester, LogicalKeyboardKey.arrowDown);
      // "Clip" is selected now; ⌫ removes it.
      await _key(tester, LogicalKeyboardKey.backspace);
      expect(core.showPlans[id]!.scenes.map((s) => s.label), ['Two', 'One']);
      expect(find.textContaining('Removed “Clip”'), findsOneWidget);
    });

    testWidgets('label, key, fill and notes of the selected scene', (
      tester,
    ) async {
      final (core, id, _, _) = await plan(tester);
      final first = core.showPlans[id]!.scenes.first;
      await tester.enterText(
        find.byKey(const ValueKey('planner.label')),
        'Opening',
      );
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await tester.pumpAndSettle();
      expect(core.showPlans[id]!.scene(first.id)!.label, 'Opening');

      await tester.tap(find.byKey(const ValueKey('planner.fill')));
      await tester.pumpAndSettle();
      expect(core.showPlans[id]!.scene(first.id)!.fill, isTrue);

      await tester.tap(find.byKey(const ValueKey('planner.key')));
      await tester.pumpAndSettle();
      await tester.tap(find.textContaining('7').last);
      await tester.pumpAndSettle();
      expect(core.showPlans[id]!.scene(first.id)!.key, 7);

      await tester.tap(find.byKey(const ValueKey('planner.notes')));
      await tester.pumpAndSettle();
      await tester.enterText(
        find.byKey(const ValueKey('planner.notes')),
        'Say hello',
      );
      // Leaving the field saves it.
      await tester.tap(find.byKey(ShowPlannerScreen.sceneKey(first.id)));
      await tester.pumpAndSettle();
      expect(core.showPlans[id]!.scene(first.id)!.notes, 'Say hello');
    });

    testWidgets('live scenes are picked on screen, with their availability', (
      tester,
    ) async {
      final (core, id, bridge, live) = await plan(tester);
      bridge.picks.addAll([
        const SceneSource.display(1),
        const SceneSource.window(
          100,
          appBundleId: 'com.apple.Safari',
          appName: 'Safari',
          title: 'Flutter documentation',
        ),
        null,
      ]);
      await pressCommand(tester, LogicalKeyboardKey.digit1);
      await pressCommand(tester, LogicalKeyboardKey.digit2);
      await pressCommand(tester, LogicalKeyboardKey.digit3);
      expect(bridge.pickModes, ['display', 'window', 'region']);
      expect(find.text('Nothing picked.'), findsOneWidget);
      final scenes = core.showPlans[id]!.scenes;
      expect(scenes.map((s) => s.kind), [
        SceneKind.slide,
        SceneKind.display,
        SceneKind.window,
        SceneKind.slide,
        SceneKind.clip,
      ]);
      expect(scenes[2].label, 'Safari: Flutter documentation');

      // The window closes: the planner says so (on the next read) and will
      // not go live.
      core.closedWindows.add(100);
      await tester.runAsync(
        () => core.showEdit(id, const PlanTitleCommand('Demo 2')),
      );
      await tester.pumpAndSettle();
      expect(find.text('The window is closed.'), findsWidgets);
      await _chord(tester, [
        LogicalKeyboardKey.metaLeft,
        LogicalKeyboardKey.shiftLeft,
      ], LogicalKeyboardKey.keyR);
      expect(live, isEmpty);
      expect(find.textContaining('Cannot go live'), findsOneWidget);

      core.closedWindows.clear();
      await tester.runAsync(
        () => core.showEdit(id, const PlanTitleCommand('Demo 3')),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(ShowPlannerScreen.goLiveKey));
      await tester.pumpAndSettle();
      expect(live, [id]);
    });

    testWidgets('a window scene offers Accessibility, asked only on a click', (
      tester,
    ) async {
      final (_, _, bridge, _) = await plan(
        tester,
        before: (core, id) => core.showEdit(
          id,
          const AddScenesCommand(live: [SceneSource.window(100)]),
        ),
      );
      expect(find.byKey(AccessibilityRow.allowKey), findsOneWidget);
      expect(bridge.accessibilityRequests, 0);
      await tester.tap(find.byKey(AccessibilityRow.allowKey));
      await tester.pumpAndSettle();
      expect(bridge.accessibilityRequests, 1);
      expect(find.byKey(AccessibilityRow.allowKey), findsNothing);
    });

    testWidgets('⇧⌘L adds library items after the selected scene', (
      tester,
    ) async {
      final (core, id, _, _) = await plan(tester);
      final extra = core.addItem(title: 'Extra');
      await _chord(tester, [
        LogicalKeyboardKey.metaLeft,
        LogicalKeyboardKey.shiftLeft,
      ], LogicalKeyboardKey.keyL);
      await tester.tap(find.byKey(LibraryPicker.tileKey(extra.id)));
      await tester.pumpAndSettle();
      await _key(tester, LogicalKeyboardKey.enter);
      final scenes = core.showPlans[id]!.scenes;
      expect(scenes.map((s) => s.label), ['One', 'Extra', 'Two', 'Clip']);
      expect(scenes[1].key, 4);
      expect(find.text('Added 1 scene'), findsOneWidget);
    });

    testWidgets('no window scene, no Accessibility row', (tester) async {
      await plan(tester);
      expect(find.byKey(AccessibilityRow.allowKey), findsNothing);
    });
  });

  group('stage', () {
    Future<(FakeCore, String, List<(StageEnd, ShowResult?)>)> stage(
      WidgetTester tester, {
      int countdownS = 0,
      bool withDisplay = false,
    }) async {
      final (core, id) = (await tester.runAsync(_show))!;
      if (withDisplay) {
        await tester.runAsync(
          () => core.showEdit(
            id,
            const AddScenesCommand(live: [SceneSource.display(1)]),
          ),
        );
      }
      final ends = <(StageEnd, ShowResult?)>[];
      await pumpWindow(
        tester,
        core,
        StageScreen(
          id: id,
          countdownS: countdownS,
          ticks: false,
          onClose: (end, result) => ends.add((end, result)),
        ),
        size: const Size(1280, 800),
        textures: _Textures(),
      );
      return (core, id, ends);
    }

    testWidgets('counts down, then keys switch scenes, Esc asks to stop', (
      tester,
    ) async {
      final (core, id, ends) = await stage(
        tester,
        countdownS: 3,
        withDisplay: true,
      );
      expect(core.showTexture, 9);
      expect(core.showState!.state, ShowPhase.countdown);
      expect(find.byKey(const ValueKey('stage.countdown')), findsOneWidget);
      core.advanceShow(const Duration(seconds: 3));
      await tester.pumpAndSettle();
      expect(find.byKey(const ValueKey('stage.countdown')), findsNothing);
      expect(core.showState!.sceneIndex, 0);

      core.advanceShow(const Duration(seconds: 1));
      await _key(tester, LogicalKeyboardKey.digit2);
      expect(core.showState!.sceneIndex, 1);
      core.advanceShow(const Duration(seconds: 1));
      await _key(tester, LogicalKeyboardKey.arrowRight);
      expect(core.showState!.sceneIndex, 2);
      core.advanceShow(const Duration(seconds: 1));
      // Key 4 is the display: the stage says it is hidden.
      await _key(tester, LogicalKeyboardKey.digit4);
      expect(core.showState!.sceneKind, SceneKind.display);
      expect(core.showState!.stage, StageVisibility.hidden);
      expect(find.byKey(const ValueKey('stage.live')), findsOneWidget);
      core.advanceShow(const Duration(seconds: 1));
      await _key(tester, LogicalKeyboardKey.arrowLeft);
      expect(core.showState!.sceneIndex, 2);
      // A key no scene has is said.
      await _key(tester, LogicalKeyboardKey.digit9);
      expect(find.text('No scene has the key 9.'), findsOneWidget);

      await _key(tester, LogicalKeyboardKey.escape);
      expect(find.byKey(const ValueKey('stage.ask')), findsOneWidget);
      await _key(tester, LogicalKeyboardKey.escape);
      expect(find.byKey(const ValueKey('stage.ask')), findsNothing);
      expect(core.showState, isNotNull);
      await _key(tester, LogicalKeyboardKey.escape);
      await _key(tester, LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();
      expect(core.showState, isNull);
      expect(ends.single.$1, StageEnd.recorded);
      expect(ends.single.$2!.item.id, id);
      expect(ends.single.$2!.sources, 1);
      final take = core.lastShowTake!;
      expect(take.switches.map((s) => s.scene).toList(), hasLength(5));
    });

    testWidgets('Esc during the countdown cancels; nothing is recorded', (
      tester,
    ) async {
      final (core, id, ends) = await stage(tester, countdownS: 3);
      await _key(tester, LogicalKeyboardKey.escape);
      expect(core.showState, isNull);
      expect(ends.single.$1, StageEnd.cancelled);
      expect(core.savedProjects[id], isNull);
    });

    testWidgets('drawing on a slide goes to show.annot; C clears; P pauses', (
      tester,
    ) async {
      final (core, _, _) = await stage(tester);
      core.advanceShow(const Duration(milliseconds: 500));
      final canvas = tester.getRect(find.byKey(StageScreen.canvasKey));
      final g = await tester.startGesture(canvas.center);
      for (var i = 1; i <= 6; i++) {
        await g.moveBy(const Offset(20, 10));
        await tester.pump();
      }
      await g.up();
      await tester.pumpAndSettle();
      expect(core.showLive!.objects, hasLength(1));
      expect(core.showState!.annotations, 1);
      await _key(tester, LogicalKeyboardKey.keyC);
      expect(core.showLive!.objects, isEmpty);
      await _key(tester, LogicalKeyboardKey.keyP);
      expect(core.showState!.state, ShowPhase.paused);
      expect(find.text('Paused  ·  P to go on'), findsOneWidget);
      await _key(tester, LogicalKeyboardKey.keyP);
      expect(core.showState!.state, ShowPhase.live);
    });

    testWidgets('a show stopped elsewhere closes the stage', (tester) async {
      final (core, _, ends) = await stage(tester);
      core.advanceShow(const Duration(seconds: 2));
      await tester.runAsync(() => core.showStop(core.showState!.show));
      await tester.pumpAndSettle();
      expect(ends.single.$1, StageEnd.ended);
    });

    testWidgets('a show that cannot start says why', (tester) async {
      final (core, id) = (await tester.runAsync(_show))!;
      await tester.runAsync(
        () => core.showEdit(
          id,
          const AddScenesCommand(live: [SceneSource.window(4242)]),
        ),
      );
      final ends = <StageEnd>[];
      await pumpWindow(
        tester,
        core,
        StageScreen(id: id, ticks: false, onClose: (e, _) => ends.add(e)),
        size: const Size(1280, 800),
        textures: _Textures(),
      );
      expect(find.byKey(const ValueKey('stage.failure')), findsOneWidget);
      expect(find.textContaining('cannot be shown'), findsOneWidget);
      await _key(tester, LogicalKeyboardKey.escape);
      expect(ends, [StageEnd.ended]);
    });
  });

  group('library', () {
    testWidgets('⌥⌘N makes a show of the selection and opens its plan', (
      tester,
    ) async {
      final core = FakeCore.seeded(count: 3);
      await pumpWindow(tester, core, const LibraryView());
      await _chord(tester, [
        LogicalKeyboardKey.metaLeft,
        LogicalKeyboardKey.altLeft,
      ], LogicalKeyboardKey.keyN);
      final show = core.items.firstWhere((i) => i.kind == CaptureKind.show);
      expect(show.scenes, 1);
      expect(core.uiRequests.last.action, UiAction.showOpen);
      expect(core.uiRequests.last.args['id'], show.id);
      expect(find.textContaining('1 scene · not recorded'), findsOneWidget);

      await pressCommand(tester, LogicalKeyboardKey.digit5);
      expect(find.text('Shows'), findsOneWidget);
    });
  });

  group('router', () {
    late FakeCore core;
    late _Windows windows;
    late UiRouter router;
    late _ShowBridge bridge;

    setUp(() {
      core = FakeCore();
      windows = _Windows();
      bridge = _ShowBridge();
      router = UiRouter(core: core, windows: windows, bridge: bridge)..start();
    });
    tearDown(() async {
      await router.dispose();
      await core.close();
    });

    Future<void> routed(WidgetTester tester) async {
      await tester.runAsync(() => Future<void>.delayed(Duration.zero));
      await tester.pump();
    }

    Future<void> build(WidgetTester tester, _Window window) async {
      tester.view.physicalSize = const Size(1280, 800);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(
        ProviderScope(
          overrides: [
            coreProvider.overrideWithValue(core),
            platformBridgeProvider.overrideWithValue(bridge),
            textureBridgeProvider.overrideWithValue(_Textures()),
          ],
          child: Builder(builder: window.builder),
        ),
      );
      await tester.pumpAndSettle();
    }

    testWidgets('show.open and editor.open of a new show open the planner', (
      tester,
    ) async {
      final item = (await tester.runAsync(() => core.showCreate(const [])))!;
      router.handle(
        UiRequested(action: UiAction.showOpen, args: {'id': item.id}),
      );
      expect(windows.opened.single.title, 'ShowOff Show Plan');
      router.handle(
        UiRequested(action: UiAction.editorOpen, args: {'id': item.id}),
      );
      await routed(tester);
      // The same planner comes forward.
      expect(windows.opened, hasLength(1));
      expect(windows.opened.single.shown, 1);
      await build(tester, windows.opened.single);
      expect(find.byType(ShowPlannerScreen), findsOneWidget);
    });

    testWidgets('Go Live opens the stage; its stop opens the editor', (
      tester,
    ) async {
      final s = core.addItem(title: 'Slide');
      final item = (await tester.runAsync(() => core.showCreate([s.id])))!;
      await tester.runAsync(() => router.openStage(item.id));
      final stage = windows.opened.single;
      expect(stage.title, 'ShowOff Stage');
      await core.setSettings(const SettingsPatch(showCountdownS: 0));
      await build(tester, stage);
      expect(core.showState!.state, ShowPhase.live);
      core.advanceShow(const Duration(seconds: 2));
      await _key(tester, LogicalKeyboardKey.escape);
      await _key(tester, LogicalKeyboardKey.enter);
      await routed(tester);
      expect(stage.isDestroyed, isTrue);
      final open = core.uiRequests.where(
        (r) => r.action == UiAction.editorOpen,
      );
      expect(open.single.args['id'], item.id);
      // The recorded show opens in the video editor.
      router.handle(open.single);
      await routed(tester);
      await routed(tester);
      expect(windows.opened.last.title, 'ShowOff Editor');
      await build(tester, windows.opened.last);
      expect(find.byType(VideoEditorScreen), findsOneWidget);
    });
  });

  group('settings', () {
    testWidgets('the live show rows change the settings', (tester) async {
      final core = FakeCore();
      final bridge = _ShowBridge()..accessibility = true;
      await pumpWindow(
        tester,
        core,
        const SettingsView(),
        size: const Size(700, 2600),
        bridge: bridge,
      );
      final list = find.byType(Scrollable).first;
      await tester.scrollUntilVisible(
        find.text('Live sources record at'),
        200,
        scrollable: list,
      );
      await tester.tap(find.text('30 per second'));
      await tester.pumpAndSettle();
      expect(core.settings.showSourceFps, 30);
      await tester.tap(find.byKey(const ValueKey('settings.showCountdownS')));
      await tester.pumpAndSettle();
      await tester.tap(find.text('5 seconds').last);
      await tester.pumpAndSettle();
      expect(core.settings.showCountdownS, 5);
      expect(
        find.byKey(const ValueKey('accessibility.granted')),
        findsOneWidget,
      );
      expect(bridge.accessibilityRequests, 0);
    });
  });
}

class _Window implements WindowHandle {
  _Window(this.title, this.builder);

  final String? title;
  final WidgetBuilder builder;
  var shown = 0;

  @override
  var isDestroyed = false;

  @override
  void show() => shown++;

  @override
  void close() => isDestroyed = true;

  @override
  int get nativeHandle => 0;
}

class _Windows implements WindowOpener {
  final opened = <_Window>[];

  @override
  WindowHandle open({
    required Size size,
    required WidgetBuilder builder,
    String? title,
    BoxConstraints? constraints,
  }) {
    final window = _Window(title, builder);
    opened.add(window);
    return window;
  }
}
