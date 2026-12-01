import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/core_provider.dart';
import 'package:showoff_flutter/app/shortcuts.dart';
import 'package:showoff_flutter/app/ui_router.dart';
import 'package:showoff_flutter/app/window/windows.dart';
import 'package:showoff_flutter/features/editor/editor_screen.dart';
import 'package:showoff_flutter/features/library/library_view.dart';
import 'package:showoff_flutter/features/settings/settings_view.dart';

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

void main() {
  late FakeCore core;
  late _Windows windows;
  late UiRouter router;

  setUp(() {
    core = FakeCore.seeded(count: 2);
    windows = _Windows();
    router = UiRouter(core: core, windows: windows)..start();
  });
  tearDown(() async {
    await router.dispose();
    await core.close();
  });

  // editor.open looks the capture up first (a recording goes to the
  // player), so the router answers after a round trip to the core, whose
  // stream was made outside the test's fake clock.
  Future<void> routed(WidgetTester tester) async {
    await tester.runAsync(() => Future<void>.delayed(Duration.zero));
    await tester.pump();
  }

  Future<void> show(WidgetTester tester, _Window window) async {
    tester.view.physicalSize = const Size(900, 640);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      ProviderScope(
        overrides: [coreProvider.overrideWithValue(core)],
        child: Builder(builder: window.builder),
      ),
    );
    await tester.pumpAndSettle();
  }

  testWidgets('the app starts with no window', (tester) async {
    await tester.pump();
    expect(windows.opened, isEmpty);
    expect(core.hotkeys, isEmpty, reason: 'Swift owns the global shortcut');
  });

  testWidgets('library.open opens the library, once', (tester) async {
    await core.uiRequest(UiAction.libraryOpen);
    await tester.pump();
    expect(windows.opened.single.title, 'ShowOff');

    await core.uiRequest(UiAction.libraryOpen);
    await tester.pump();
    expect(windows.opened, hasLength(1));
    expect(windows.opened.single.shown, 1, reason: 'brought forward');

    await show(tester, windows.opened.single);
    expect(find.byType(LibraryView), findsOneWidget);
    expect(find.text('2 captures'), findsOneWidget);
  });

  testWidgets('settings.open opens settings beside the library', (
    tester,
  ) async {
    await core.uiRequest(UiAction.libraryOpen);
    await core.uiRequest(UiAction.settingsOpen);
    await tester.pump();
    expect(windows.opened.map((w) => w.title), ['ShowOff', 'ShowOff Settings']);

    await show(tester, windows.opened.last);
    expect(find.byType(SettingsView), findsOneWidget);
  });

  testWidgets('editor.open opens one editor per capture, with a session', (
    tester,
  ) async {
    final first = core.items.first;
    final second = core.items.last;
    await core.uiRequest(UiAction.editorOpen, args: {'id': first.id});
    await core.uiRequest(UiAction.editorOpen, args: {'id': first.id});
    await core.uiRequest(UiAction.editorOpen, args: {'id': second.id});
    await routed(tester);
    expect(windows.opened, hasLength(2), reason: 'one editor per capture');
    expect(windows.opened.first.shown, 1);

    await show(tester, windows.opened.first);
    expect(find.byType(EditorScreen), findsOneWidget);
    expect(core.sessions.values.single.id, first.id);
    expect(find.text('320 × 200 px'), findsOneWidget);

    // Closing the window closes the session.
    await tester.pumpWidget(const SizedBox());
    await tester.pumpAndSettle();
    expect(core.sessions, isEmpty);
    expect(core.editCalls.last.op, 'edit.close');
  });

  testWidgets('Esc with nothing selected closes the editor window', (
    tester,
  ) async {
    await core.uiRequest(
      UiAction.editorOpen,
      args: {'id': core.items.first.id},
    );
    await routed(tester);
    await show(tester, windows.opened.single);
    await tester.sendKeyEvent(LogicalKeyboardKey.escape);
    await tester.pump();
    expect(windows.opened.single.isDestroyed, isTrue);
  });

  testWidgets('editor.open on a recording opens the video editor, once, '
      'and acknowledges a recovered one', (tester) async {
    final video = core.addItem(title: 'Clip', kind: CaptureKind.video);
    final recovered = core.addRecovered();
    await core.uiRequest(UiAction.editorOpen, args: {'id': video.id});
    await core.uiRequest(UiAction.editorOpen, args: {'id': recovered.id});
    await core.uiRequest(UiAction.editorOpen, args: {'id': video.id});
    await routed(tester);
    expect(windows.opened.map((w) => w.title), [
      'ShowOff Editor',
      'ShowOff Editor',
    ]);
    expect(windows.opened.first.shown, 1);
    expect(core.opened, isEmpty, reason: 'not the default player');
    expect((await core.libraryGet(recovered.id)).recovered, isFalse);
    expect(core.sessions, isEmpty);
  });

  testWidgets('editor.open on a storyboard opens the video editor', (
    tester,
  ) async {
    final board = await core.storyboardCreate([core.items.first.id]);
    await core.uiRequest(UiAction.editorOpen, args: {'id': board.id});
    await routed(tester);
    expect(windows.opened.single.title, 'ShowOff Editor');
    expect(core.sessions, isEmpty, reason: 'not the still editor');
  });

  testWidgets('narrate.open opens one presenter; with one display no notes '
      'window; import.pick is the runner\'s', (tester) async {
    final board = await core.storyboardCreate([core.items.first.id]);
    await core.uiRequest(UiAction.narrateOpen, args: {'id': board.id});
    await core.uiRequest(UiAction.narrateOpen, args: {'id': board.id});
    await core.uiRequest(UiAction.importPick);
    await core.uiRequest(UiAction.narrateOpen);
    await routed(tester);
    await routed(tester);
    expect(windows.opened.map((w) => w.title), ['ShowOff Presenter']);
    expect(windows.opened.single.shown, 1);
  });

  testWidgets('export.queue opens the render queue window', (tester) async {
    await core.uiRequest(UiAction.exportQueue);
    await core.uiRequest(UiAction.exportQueue);
    await routed(tester);
    expect(windows.opened.single.title, 'ShowOff Exports');
    expect(windows.opened.single.shown, 1);
    await show(tester, windows.opened.single);
    expect(find.textContaining('No exports yet'), findsOneWidget);
  });

  testWidgets('a closed window opens again', (tester) async {
    await core.uiRequest(UiAction.libraryOpen);
    await tester.pump();
    windows.opened.single.close();

    await core.uiRequest(UiAction.libraryOpen);
    await tester.pump();
    expect(windows.opened, hasLength(2));
    expect(windows.opened.last.shown, 0);
  });

  testWidgets('requests for other front-ends are ignored', (tester) async {
    await core.uiRequest(UiAction.overlayOpen, args: {'mode': 'window'});
    await core.uiRequest(UiAction.editorOpen);
    await core.uiRequest('from.the.future');
    await routed(tester);
    expect(windows.opened, isEmpty);
  });

  test('accelerators are written with the usual glyphs', () {
    expect(formatAccelerator('cmd+shift+2'), '⇧⌘2');
    expect(formatAccelerator('ctrl+alt+shift+cmd+f5'), '⌃⌥⇧⌘F5');
    expect(formatAccelerator('cmd+space'), '⌘Space');
    expect(formatAccelerator('cmd+enter'), '⌘↩');
    expect(formatAccelerator('nonsense+q'), 'nonsense+q');
  });
}
