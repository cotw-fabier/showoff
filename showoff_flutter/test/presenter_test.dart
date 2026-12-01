import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/texture_bridge.dart';
import 'package:showoff_flutter/features/editor/editor_tools.dart';
import 'package:showoff_flutter/features/narrate/narrate_bridge.dart';
import 'package:showoff_flutter/features/narrate/notes_panel.dart';
import 'package:showoff_flutter/features/narrate/presenter_screen.dart';

import 'support.dart';

class _Textures extends TextureBridge {
  _Textures([this.id = 7]);

  final int? id;
  final disposed = <int>[];

  @override
  Future<TextureResult> create() async => id == null
      ? (id: null, problem: 'no textures in this test')
      : (id: id, problem: null);

  @override
  Future<void> dispose(int texture) async => disposed.add(texture);
}

void main() {
  /// A storyboard of two stills (the second with notes), and the presenter
  /// on it.
  Future<(FakeCore, String, List<PresenterEnd>)> start(
    WidgetTester tester, {
    int countdownS = 0,
    TextureBridge? textures,
  }) async {
    final core = FakeCore();
    final a = core.addItem(title: 'One');
    final b = core.addItem(title: 'Two');
    final board = await core.storyboardCreate([a.id, b.id]);
    final s = await core.videoOpen(board.id);
    await core.videoApply(
      s.session,
      ClipNotesCommand(clip: s.document!.slides[1].id, notes: 'Say two'),
    );
    final ends = <PresenterEnd>[];
    await pumpWindow(
      tester,
      core,
      PresenterScreen(
        id: board.id,
        onClose: ends.add,
        countdownS: countdownS,
        ticks: false,
      ),
      size: const Size(1280, 800),
      textures: textures ?? _Textures(),
    );
    return (core, board.id, ends);
  }

  Future<void> key(WidgetTester tester, LogicalKeyboardKey k) async {
    await tester.sendKeyEvent(k);
    await tester.pumpAndSettle();
  }

  testWidgets('counts down, then the keys move through the slides', (
    tester,
  ) async {
    final (core, _, ends) = await start(tester, countdownS: 3);
    expect(core.narrationTexture, 7);
    expect(find.byKey(const ValueKey('presenter.countdown')), findsOneWidget);
    expect(find.text('3'), findsOneWidget);
    // Keys other than Esc wait for the countdown.
    await key(tester, LogicalKeyboardKey.arrowRight);
    expect(core.narration!.slide, 0);

    core.advanceNarration(const Duration(seconds: 3));
    await tester.pumpAndSettle();
    expect(find.byKey(const ValueKey('presenter.countdown')), findsNothing);
    expect(find.text('Slide 1 of 2'), findsOneWidget);

    core.advanceNarration(const Duration(seconds: 2));
    await key(tester, LogicalKeyboardKey.space);
    expect(core.narration!.slide, 1);
    expect(find.text('Slide 2 of 2'), findsOneWidget);
    core.advanceNarration(const Duration(seconds: 1));
    await key(tester, LogicalKeyboardKey.arrowLeft);
    expect(core.narration!.slide, 0);
    core.advanceNarration(const Duration(seconds: 1));
    await key(tester, LogicalKeyboardKey.arrowRight);

    await key(tester, LogicalKeyboardKey.keyP);
    expect(core.narration!.state, NarratePhase.paused);
    expect(find.textContaining('Paused'), findsWidgets);
    await key(tester, LogicalKeyboardKey.keyP);
    expect(core.narration!.state, NarratePhase.live);

    core.advanceNarration(const Duration(seconds: 1));
    // → on the last slide ends the pass and keeps it.
    await key(tester, LogicalKeyboardKey.arrowRight);
    expect(core.narration, isNull);
    expect(ends, [PresenterEnd.kept]);
    expect(core.lastNarration!.shown.map((s) => s.media), [
      'slide-1',
      'slide-2',
      'slide-1',
      'slide-2',
    ]);
  });

  testWidgets('draws live with the pen, C clears, Esc ends and keeps', (
    tester,
  ) async {
    final (core, id, ends) = await start(tester);
    core.advanceNarration(const Duration(milliseconds: 500));
    // Pen is armed at first; tools take the still editor's keys.
    final canvas = find.byKey(PresenterScreen.canvasKey);
    final centre = tester.getCenter(canvas);
    final gesture = await tester.startGesture(centre);
    for (var i = 1; i <= 5; i++) {
      await gesture.moveBy(const Offset(12, 6));
      await tester.pump(const Duration(milliseconds: 20));
    }
    await gesture.up();
    await tester.pumpAndSettle();
    expect(core.narrationLive!.objects.single.shape, isA<FreehandShape>());
    expect(core.narration!.annotations, 1);

    await key(tester, LogicalKeyboardKey.keyC);
    expect(core.narrationLive!.objects, isEmpty);

    await key(tester, LogicalKeyboardKey.keyR);
    final r = await tester.startGesture(centre);
    await r.moveBy(const Offset(80, 50));
    await tester.pump(const Duration(milliseconds: 20));
    await r.up();
    await tester.pumpAndSettle();
    expect(core.narrationLive!.objects.single.shape, isA<RectangleShape>());

    core.advanceNarration(const Duration(seconds: 2));
    // The first Esc lets go of the rectangle just drawn.
    await key(tester, LogicalKeyboardKey.escape);
    expect(ends, isEmpty);
    await key(tester, LogicalKeyboardKey.escape);
    expect(ends, [PresenterEnd.kept]);
    final doc = core.videoSessions.values.single.document;
    expect(
      doc.annotations.objects.map((o) => o.shape.runtimeType),
      containsAll([FreehandShape, RectangleShape]),
    );
    expect(doc.voiceTrack, isNotNull);
    expect(id, isNotEmpty);
  });

  testWidgets('⌘. discards the pass; the texture is let go', (tester) async {
    final textures = _Textures(9);
    final (core, _, ends) = await start(tester, textures: textures);
    core.advanceNarration(const Duration(seconds: 3));
    await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.period);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
    await tester.pumpAndSettle();
    expect(ends, [PresenterEnd.discarded]);
    expect(core.narration, isNull);
    expect(
      core.videoSessions.values.single.canUndo,
      isTrue,
      reason: 'only the notes edit',
    );
    await tester.pumpWidget(const SizedBox());
    expect(textures.disposed, [9]);
  });

  testWidgets('every key is shown', (tester) async {
    await start(tester);
    for (final tool in presenterTools) {
      expect(
        find.bySemanticsLabel('${tool.label}, key ${presenterToolKey(tool)}'),
        findsOneWidget,
      );
    }
    expect(presenterToolKey(EditorTool.pen), '⇧P');
    expect(presenterToolKey(EditorTool.callout), '⇧C');
    for (final label in ['Slides', 'Clear', 'Pause', 'End', 'Discard']) {
      expect(find.text(label), findsOneWidget);
    }
  });

  testWidgets('a microphone refusal is said, and Esc closes', (tester) async {
    final core = FakeCore()..microphone = Permission.denied;
    final a = core.addItem();
    final board = await core.storyboardCreate([a.id]);
    final ends = <PresenterEnd>[];
    await pumpWindow(
      tester,
      core,
      PresenterScreen(id: board.id, onClose: ends.add, ticks: false),
      textures: _Textures(),
    );
    expect(find.textContaining('may not use the microphone'), findsOneWidget);
    await key(tester, LogicalKeyboardKey.escape);
    expect(ends, [PresenterEnd.failed]);
  });

  testWidgets('a recording cannot be narrated', (tester) async {
    final core = FakeCore();
    final v = core.addItem(kind: CaptureKind.video);
    await pumpWindow(
      tester,
      core,
      PresenterScreen(id: v.id, onClose: (_) {}, ticks: false),
      textures: _Textures(),
    );
    expect(find.text('Only a storyboard can be narrated.'), findsOneWidget);
  });

  testWidgets('the notes panel follows the pass and closes after it', (
    tester,
  ) async {
    final core = FakeCore();
    final a = core.addItem();
    final b = core.addItem();
    final board = await core.storyboardCreate([a.id, b.id]);
    final s = await core.videoOpen(board.id);
    await core.videoApply(
      s.session,
      ClipNotesCommand(clip: s.document!.slides[1].id, notes: 'Next up'),
    );
    var closed = 0;
    await pumpWindow(
      tester,
      core,
      NotesPanel(onClose: () => closed++),
      size: const Size(420, 360),
    );
    expect(find.textContaining('Waiting'), findsOneWidget);
    await core.narrateStart(s.session, 1, countdownS: 0);
    await tester.pumpAndSettle();
    expect(find.text('Slide 1 of 2'), findsOneWidget);
    expect(find.text('No notes.'), findsOneWidget);
    expect(find.text('Next up'), findsOneWidget);
    await core.narrateNext(s.session);
    await tester.pumpAndSettle();
    expect(find.text('Next up'), findsOneWidget);
    expect(find.text('This is the last slide.'), findsOneWidget);
    await core.narrateCancel(s.session);
    await tester.pumpAndSettle();
    expect(closed, 1);
  });

  test('a slide is fitted or filled, centred', () {
    expect(
      slideRect(1920, 1080, 960, 1080),
      const Rect.fromLTWH(480, 0, 960, 1080),
    );
    expect(
      slideRect(1920, 1080, 1000, 1000, fill: true),
      const Rect.fromLTWH(0, -420, 1920, 1920),
    );
    expect(formatElapsed(83000), '01:23');
    expect(formatElapsed(3723000), '1:02:03');
  });
}
