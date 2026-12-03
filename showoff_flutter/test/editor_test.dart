import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/platform_bridge.dart';
import 'package:showoff_flutter/app/texture_bridge.dart';
import 'package:showoff_flutter/features/editor/editor_controller.dart';
import 'package:showoff_flutter/features/editor/editor_screen.dart';
import 'package:showoff_flutter/features/editor/editor_tools.dart';

import 'support.dart';

/// A runner whose texture plugin answers with [id], or is missing.
class _Textures extends TextureBridge {
  _Textures([this.id]);

  final int? id;
  final disposed = <int>[];

  @override
  Future<TextureResult> create() async => id == null
      ? (id: null, problem: 'the texture plugin is missing')
      : (id: id, problem: null);

  @override
  Future<void> dispose(int texture) async => disposed.add(texture);
}

class _EngineDown extends FakeCore {
  _EngineDown() : super();

  @override
  Future<EditState> editOpen(String id) async => throw const CoreException(
    CoreErrorCode.engine,
    'opening the GPU: no adapter',
  );
}

/// The field text is typed in over the picture.
final inlineField = find.descendant(
  of: find.byKey(EditorScreen.textFieldKey),
  matching: find.byType(EditableText),
);

void main() {
  late FakeCore core;
  late CaptureItem item;
  var closed = 0;

  setUp(() {
    core = FakeCore.seeded(count: 2);
    item = core.items.first;
    closed = 0;
  });

  Future<void> open(
    WidgetTester tester, {
    TextureBridge? textures,
    FakeBridge? bridge,
  }) async {
    await pumpWindow(
      tester,
      core,
      EditorScreen(id: item.id, onClose: () => closed++),
      size: const Size(1100, 760),
      bridge: bridge,
      textures: textures ?? _Textures(),
    );
  }

  /// The view position of base-image pixel ([x], [y]). The 320 x 200 fake
  /// capture is shown at 100 %, centred (device pixel ratio 1).
  Offset at(WidgetTester tester, double x, double y) {
    final canvas = find.byKey(EditorScreen.canvasKey);
    final origin = tester.getTopLeft(canvas);
    final size = tester.getSize(canvas);
    return origin +
        Offset(
          ((size.width - 320) / 2).roundToDouble() + x,
          ((size.height - 200) / 2).roundToDouble() + y,
        );
  }

  Future<void> drag(
    WidgetTester tester,
    Offset from,
    Offset to, {
    int steps = 6,
  }) async {
    final gesture = await tester.startGesture(from);
    await tester.pump();
    for (var i = 1; i <= steps; i++) {
      await gesture.moveTo(Offset.lerp(from, to, i / steps)!);
      await tester.pump(const Duration(milliseconds: 16));
    }
    await gesture.up();
    await tester.pumpAndSettle();
  }

  Future<void> click(WidgetTester tester, Offset where) async {
    await tester.tapAt(where);
    await tester.pumpAndSettle();
  }

  EditState stateNow() => core.sessions.values.single.state();

  AnnotDocument doc() => core.sessions.values.single.document;

  /// Adds [shapes] through the core before the editor shows them.
  Future<List<int>> seed(List<AnnotShape> shapes) async {
    final s = await core.editOpen(item.id);
    final ids = <int>[];
    for (final shape in shapes) {
      ids.add(
        (await core.editApply(s.session, EditCommand.add(shape))).touched!,
      );
    }
    core.editCalls.clear();
    return ids;
  }

  Future<void> key(WidgetTester tester, LogicalKeyboardKey k) =>
      press(tester, k);

  group('drawing', () {
    final drags = {
      LogicalKeyboardKey.keyA: 'arrow',
      LogicalKeyboardKey.keyL: 'line',
      LogicalKeyboardKey.keyR: 'rectangle',
      LogicalKeyboardKey.keyO: 'ellipse',
      LogicalKeyboardKey.keyP: 'freehand',
      LogicalKeyboardKey.keyH: 'highlight',
      LogicalKeyboardKey.keyS: 'spotlight',
      LogicalKeyboardKey.keyB: 'blur',
      LogicalKeyboardKey.keyX: 'pixelate',
      LogicalKeyboardKey.keyC: 'callout',
    };
    for (final MapEntry(key: k, value: kind) in drags.entries) {
      testWidgets('its key and a drag draw a $kind as one gesture', (
        tester,
      ) async {
        await open(tester);
        await key(tester, k);
        await drag(tester, at(tester, 40, 40), at(tester, 160, 120));
        if (kind == 'callout') {
          // A new callout opens the text field; Esc leaves it empty.
          expect(inlineField, findsOneWidget);
          await tester.sendKeyEvent(LogicalKeyboardKey.escape);
          await tester.pumpAndSettle();
        }
        final applies = core.editCalls.where((c) => c.op == 'edit.apply');
        expect(applies.first.command, isA<AddCommand>());
        expect((applies.first.command! as AddCommand).shape.kind, kind);
        expect(
          applies.skip(1).map((c) => c.command),
          everyElement(isA<UpdateCommand>()),
        );
        expect(applies.map((c) => c.gesture).toSet(), hasLength(1));
        expect(applies.first.gesture, isNotNull);
        expect(core.editCalls.last.op, 'edit.end_gesture');
        expect(doc().objects.single.shape.kind, kind);
        final box = doc().objects.single.shape.estimatedBounds();
        expect(box.x, lessThanOrEqualTo(41));
        expect(box.right, greaterThanOrEqualTo(159));
        // The tool stays armed, and what was drawn is selected.
        expect(stateNow().canUndo, isTrue);
      });
    }

    testWidgets('N and a click place numbered steps', (tester) async {
      await open(tester);
      await key(tester, LogicalKeyboardKey.keyN);
      await click(tester, at(tester, 30, 30));
      await click(tester, at(tester, 90, 30));
      final adds = core.appliedCommands.whereType<AddCommand>().toList();
      expect(adds.map((c) => c.shape.kind), ['step', 'step']);
      expect((adds.last.shape as StepShape).center, const PixelPoint(90, 30));
      expect(doc().stepNumbers().values, [1, 2]);
    });

    testWidgets('T, a click and typing add a text', (tester) async {
      await open(tester);
      await key(tester, LogicalKeyboardKey.keyT);
      await click(tester, at(tester, 50, 60));
      expect(inlineField, findsOneWidget);
      await tester.enterText(inlineField, 'Hello');
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();
      final add = core.appliedCommands.single as AddCommand;
      final text = add.shape as TextShape;
      expect(text.text, 'Hello');
      expect(text.origin, const PixelPoint(50, 60));
      expect(inlineField, findsNothing);
    });

    testWidgets('a callout takes its text in the bubble', (tester) async {
      await open(tester);
      await key(tester, LogicalKeyboardKey.keyC);
      await drag(tester, at(tester, 40, 20), at(tester, 200, 80));
      await tester.enterText(inlineField, 'Look here');
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();
      expect(core.appliedCommands.last, isA<UpdateCommand>());
      expect((doc().objects.single.shape as CalloutShape).text, 'Look here');
    });
  });

  group('selection', () {
    const rect = RectangleShape(
      rect: PixelRect(40, 40, 100, 60),
      fill: AnnotColor.blue,
    );

    testWidgets('a click selects, a drag moves, one undo step', (tester) async {
      final [id] = await seed([rect]);
      await open(tester);
      await click(tester, at(tester, 90, 70));
      expect(core.editCalls.where((c) => c.op == 'edit.hit_test'), isNotEmpty);
      // The style bar now speaks of the selection.
      expect(find.text('Selected rectangle'), findsOneWidget);
      core.editCalls.clear();
      await drag(tester, at(tester, 90, 70), at(tester, 120, 90));
      final updates = core.editCalls.where((c) => c.op == 'edit.apply');
      expect(updates, isNotEmpty);
      expect(updates.map((c) => c.gesture).toSet(), hasLength(1));
      expect(
        (doc().object(id)!.shape as RectangleShape).rect,
        const PixelRect(70, 60, 100, 60),
      );
      await pressCommand(tester, LogicalKeyboardKey.keyZ);
      expect(
        (doc().object(id)!.shape as RectangleShape).rect,
        rect.rect,
        reason: 'the whole drag is one undo step',
      );
      await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.keyZ);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
      await tester.pumpAndSettle();
      expect(
        (doc().object(id)!.shape as RectangleShape).rect,
        const PixelRect(70, 60, 100, 60),
      );
    });

    testWidgets('a corner handle resizes', (tester) async {
      final [id] = await seed([rect]);
      await open(tester);
      await click(tester, at(tester, 90, 70));
      // The bottom-right handle sits on the frame (bounds include half the
      // 6 px stroke).
      await drag(tester, at(tester, 143, 103), at(tester, 183, 123));
      expect(
        (doc().object(id)!.shape as RectangleShape).rect,
        const PixelRect(40, 40, 140, 80),
      );
    });

    testWidgets('arrows nudge, ⌫ deletes, [ and ] reorder', (tester) async {
      final [a, b] = await seed([
        rect,
        rect.copyWith(rect: const PixelRect(200, 40, 60, 60)),
      ]);
      await open(tester);
      await click(tester, at(tester, 90, 70));
      await key(tester, LogicalKeyboardKey.arrowRight);
      expect(core.appliedCommands.last, isA<MoveCommand>());
      expect((core.appliedCommands.last as MoveCommand).dx, 1);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
      await tester.sendKeyEvent(LogicalKeyboardKey.arrowDown);
      await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
      await tester.pumpAndSettle();
      expect((core.appliedCommands.last as MoveCommand).dy, 10);
      await key(tester, LogicalKeyboardKey.bracketRight);
      expect(doc().objects.map((o) => o.id), [b, a]);
      await key(tester, LogicalKeyboardKey.bracketLeft);
      expect(doc().objects.map((o) => o.id), [a, b]);
      await key(tester, LogicalKeyboardKey.backspace);
      expect(core.appliedCommands.last, isA<RemoveCommand>());
      expect(doc().objects.map((o) => o.id), [b]);
    });

    testWidgets('Return edits the selected text', (tester) async {
      final [id] = await seed([
        const TextShape(origin: PixelPoint(40, 40), text: 'Old'),
      ]);
      await open(tester);
      await click(tester, at(tester, 50, 55));
      await key(tester, LogicalKeyboardKey.enter);
      await tester.enterText(inlineField, 'New words');
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await tester.pumpAndSettle();
      expect((doc().object(id)!.shape as TextShape).text, 'New words');
      // Typing in the field never reached the tool keys.
      expect(find.text('Selected text'), findsOneWidget);
    });

    testWidgets('a style change applies to the selection and becomes the '
        "tool's default", (tester) async {
      final [id] = await seed([rect]);
      await open(tester);
      await click(tester, at(tester, 90, 70));
      const green = AnnotColor(0x30, 0xd1, 0x58);
      await tester.tap(semanticsLabelled('Colour #30d158'));
      await tester.pumpAndSettle();
      final shape = doc().object(id)!.shape as RectangleShape;
      expect(shape.stroke.color, green);
      expect(shape.fill, fillFor(green));
      await tester.tap(find.text('16'));
      await tester.pumpAndSettle();
      expect((doc().object(id)!.shape as RectangleShape).stroke.width, 16);

      await key(tester, LogicalKeyboardKey.escape); // deselect
      await key(tester, LogicalKeyboardKey.keyR);
      await drag(tester, at(tester, 10, 120), at(tester, 60, 180));
      final drawn = doc().objects.last.shape as RectangleShape;
      expect(drawn.stroke.color, green);
      expect(drawn.stroke.width, 16);
    });
  });

  group('frame and selection set', () {
    const a = RectangleShape(
      rect: PixelRect(40, 40, 100, 60),
      fill: AnnotColor.blue,
    );
    final b = a.copyWith(rect: const PixelRect(200, 40, 60, 60));

    /// What the chrome painter is drawing now.
    EditorChromePainter chrome(WidgetTester tester) =>
        tester
                .widget<CustomPaint>(
                  find.byWidgetPredicate(
                    (w) => w is CustomPaint && w.painter is EditorChromePainter,
                  ),
                )
                .painter!
            as EditorChromePainter;

    List<int> selection(WidgetTester tester) => chrome(tester).c.selection;

    Future<void> withKey(
      WidgetTester tester,
      LogicalKeyboardKey modifier,
      Future<void> Function() body,
    ) async {
      await tester.sendKeyDownEvent(modifier);
      await body();
      await tester.sendKeyUpEvent(modifier);
      await tester.pumpAndSettle();
    }

    RectangleShape rectOf(int id) => doc().object(id)!.shape as RectangleShape;

    testWidgets('a pen shows no frame while drawing or after; V selects '
        'the stroke', (tester) async {
      await open(tester);
      await key(tester, LogicalKeyboardKey.keyP);
      final from = at(tester, 40, 40), to = at(tester, 160, 120);
      final gesture = await tester.startGesture(from);
      await tester.pump();
      for (var i = 1; i <= 6; i++) {
        await gesture.moveTo(Offset.lerp(from, to, i / 6)!);
        await tester.pump(const Duration(milliseconds: 16));
        expect(chrome(tester).bounds, isNull, reason: 'step $i');
        expect(chrome(tester).handles, isEmpty);
      }
      await gesture.up();
      await tester.pumpAndSettle();
      final id = doc().objects.single.id;
      expect(chrome(tester).bounds, isNull);
      expect(chrome(tester).handles, isEmpty);
      expect(selection(tester), isEmpty);
      // The style bar still sets the pen's style.
      expect(find.text('Pen'), findsOneWidget);
      expect(find.text('Selected pen'), findsNothing);

      await key(tester, LogicalKeyboardKey.keyV);
      expect(selection(tester), [id]);
      expect(chrome(tester).bounds, isNotNull);
      expect(chrome(tester).handles.keys, containsAll(Handle.box));
      expect(find.text('Selected pen'), findsOneWidget);
    });

    testWidgets('a drawing tool hides the selection; Select brings it back', (
      tester,
    ) async {
      final [id, _] = await seed([a, b]);
      await open(tester);
      await click(tester, at(tester, 90, 70));
      expect(selection(tester), [id]);
      await key(tester, LogicalKeyboardKey.keyR);
      expect(chrome(tester).bounds, isNull);
      expect(find.text('Rectangle'), findsOneWidget);
      await key(tester, LogicalKeyboardKey.keyV);
      expect(selection(tester), [id]);
    });

    testWidgets('⇧-click adds and takes out; a plain click selects only one', (
      tester,
    ) async {
      final [ia, ib] = await seed([a, b]);
      await open(tester);
      await click(tester, at(tester, 90, 70));
      await withKey(
        tester,
        LogicalKeyboardKey.shiftLeft,
        () => click(tester, at(tester, 230, 70)),
      );
      expect(selection(tester), [ia, ib]);
      expect(find.text('2 selected'), findsOneWidget);
      // One frame around both, with the eight box handles.
      expect(chrome(tester).bounds, const PixelRect(37, 37, 226, 66));
      expect(chrome(tester).handles.keys.toSet(), Handle.box.toSet());
      await withKey(
        tester,
        LogicalKeyboardKey.shiftLeft,
        () => click(tester, at(tester, 90, 70)),
      );
      expect(selection(tester), [ib]);
      // ⇧-click on nothing changes nothing.
      await withKey(
        tester,
        LogicalKeyboardKey.shiftLeft,
        () => click(tester, at(tester, 20, 180)),
      );
      expect(selection(tester), [ib]);
      await click(tester, at(tester, 90, 70));
      expect(selection(tester), [ia]);
      await click(tester, at(tester, 20, 180));
      expect(selection(tester), isEmpty);
    });

    testWidgets('a drag from empty canvas selects what it touches; with ⇧ '
        'it adds', (tester) async {
      final c = a.copyWith(rect: const PixelRect(40, 130, 60, 40));
      final [ia, ib, ic] = await seed([a, b, c]);
      await open(tester);
      final from = at(tester, 20, 20), to = at(tester, 210, 110);
      final gesture = await tester.startGesture(from);
      await tester.pump();
      for (var i = 1; i <= 4; i++) {
        await gesture.moveTo(Offset.lerp(from, to, i / 4)!);
        await tester.pump(const Duration(milliseconds: 16));
      }
      expect(chrome(tester).marquee, const PixelRect(20, 20, 190, 90));
      await gesture.up();
      await tester.pumpAndSettle();
      expect(chrome(tester).marquee, isNull);
      expect(selection(tester), [ia, ib]);
      expect(core.appliedCommands, isEmpty, reason: 'selecting edits nothing');

      await withKey(
        tester,
        LogicalKeyboardKey.shiftLeft,
        () => drag(tester, at(tester, 10, 190), at(tester, 60, 150)),
      );
      expect(selection(tester), [ia, ib, ic]);

      // Without ⇧ a new marquee replaces the selection.
      await drag(tester, at(tester, 10, 190), at(tester, 60, 150));
      expect(selection(tester), [ic]);
    });

    testWidgets('clicking again on the same spot reaches the object beneath', (
      tester,
    ) async {
      final [ia, ib] = await seed([
        a,
        a.copyWith(rect: const PixelRect(80, 60, 100, 60)),
      ]);
      await open(tester);
      final spot = at(tester, 100, 80);
      await click(tester, spot);
      expect(selection(tester), [ib], reason: 'the top one first');
      await click(tester, spot);
      expect(selection(tester), [ia]);
      await click(tester, spot);
      expect(selection(tester), [ib], reason: 'and round again');
      // A click elsewhere on the object starts from the top again.
      await click(tester, at(tester, 60, 50));
      expect(selection(tester), [ia]);
    });

    testWidgets('dragging a group moves every member, one undo step', (
      tester,
    ) async {
      final [ia, ib] = await seed([a, b]);
      await open(tester);
      await pressCommand(tester, LogicalKeyboardKey.keyA);
      expect(selection(tester), [ia, ib]);
      await drag(tester, at(tester, 90, 70), at(tester, 120, 90));
      final applies = core.editCalls.where((c) => c.op == 'edit.apply');
      expect(applies.map((c) => c.gesture).toSet(), hasLength(1));
      expect(rectOf(ia).rect, const PixelRect(70, 60, 100, 60));
      expect(rectOf(ib).rect, const PixelRect(230, 60, 60, 60));
      expect(selection(tester), [ia, ib]);
      await pressCommand(tester, LogicalKeyboardKey.keyZ);
      expect(rectOf(ia).rect, a.rect);
      expect(rectOf(ib).rect, b.rect);
    });

    testWidgets('a group handle scales every member, one undo step', (
      tester,
    ) async {
      final [ia, ib] = await seed([a, b]);
      await open(tester);
      await pressCommand(tester, LogicalKeyboardKey.keyA);
      // The frame is (37, 37, 226, 66); its bottom-right handle doubles it.
      await drag(tester, at(tester, 263, 103), at(tester, 489, 169));
      expect(rectOf(ia).rect, const PixelRect(43, 43, 200, 120));
      expect(rectOf(ib).rect, const PixelRect(363, 43, 120, 120));
      // Stroke widths stay.
      expect(rectOf(ia).stroke.width, 6);
      await pressCommand(tester, LogicalKeyboardKey.keyZ);
      expect(rectOf(ia).rect, a.rect);
      expect(rectOf(ib).rect, b.rect);
    });

    testWidgets('⇧ keeps a box in proportion, ⌥ resizes from its centre', (
      tester,
    ) async {
      final [id] = await seed([a]);
      await open(tester);
      await click(tester, at(tester, 90, 70));
      await withKey(
        tester,
        LogicalKeyboardKey.shiftLeft,
        () => drag(tester, at(tester, 143, 103), at(tester, 243, 103)),
      );
      expect(rectOf(id).rect, const PixelRect(40, 40, 200, 120));
      await pressCommand(tester, LogicalKeyboardKey.keyZ);
      await withKey(
        tester,
        LogicalKeyboardKey.altLeft,
        () => drag(tester, at(tester, 143, 103), at(tester, 153, 113)),
      );
      expect(rectOf(id).rect, const PixelRect(30, 30, 120, 80));
    });

    testWidgets('a pen stroke has box handles that scale its points', (
      tester,
    ) async {
      final [id] = await seed([
        const FreehandShape(
          points: [
            PixelPoint(40, 40),
            PixelPoint(90, 60),
            PixelPoint(140, 100),
          ],
        ),
      ]);
      await open(tester);
      await click(tester, at(tester, 90, 60));
      expect(selection(tester), [id]);
      expect(chrome(tester).handles.keys.toSet(), Handle.box.toSet());
      // Bounds are the points' box grown by half the 6 px stroke.
      await drag(tester, at(tester, 143, 103), at(tester, 243, 163));
      final stroke = doc().object(id)!.shape as FreehandShape;
      expect(stroke.points, const [
        PixelPoint(40, 40),
        PixelPoint(140, 80),
        PixelPoint(240, 160),
      ]);
      expect(stroke.stroke.width, 6);
    });

    testWidgets('⌫ and a style change act on the whole set, one step each', (
      tester,
    ) async {
      final [ia, ib] = await seed([a, b]);
      await open(tester);
      await pressCommand(tester, LogicalKeyboardKey.keyA);
      expect(find.text('2 selected'), findsOneWidget);
      const green = AnnotColor(0x30, 0xd1, 0x58);
      await tester.tap(semanticsLabelled('Colour #30d158'));
      await tester.pumpAndSettle();
      expect(rectOf(ia).stroke.color, green);
      expect(rectOf(ib).stroke.color, green);
      await pressCommand(tester, LogicalKeyboardKey.keyZ);
      expect(rectOf(ia).stroke.color, a.stroke.color);
      expect(rectOf(ib).stroke.color, a.stroke.color);

      await pressCommand(tester, LogicalKeyboardKey.keyA);
      await key(tester, LogicalKeyboardKey.arrowRight);
      expect(rectOf(ia).rect.x, 41);
      expect(rectOf(ib).rect.x, 201);
      await key(tester, LogicalKeyboardKey.backspace);
      expect(doc().objects, isEmpty);
      await pressCommand(tester, LogicalKeyboardKey.keyZ);
      expect(doc().objects.map((o) => o.id), [ia, ib]);
    });

    testWidgets('[ and ] move a set through the paint order together', (
      tester,
    ) async {
      final c = a.copyWith(rect: const PixelRect(40, 130, 60, 40));
      final d = a.copyWith(rect: const PixelRect(200, 130, 60, 40));
      final [ia, ib, ic, id] = await seed([a, b, c, d]);
      await open(tester);
      await click(tester, at(tester, 90, 70));
      await withKey(
        tester,
        LogicalKeyboardKey.shiftLeft,
        () => click(tester, at(tester, 70, 150)),
      );
      expect(selection(tester), [ia, ic]);
      await key(tester, LogicalKeyboardKey.bracketRight);
      expect(doc().objects.map((o) => o.id), [ib, ia, id, ic]);
      await key(tester, LogicalKeyboardKey.bracketRight);
      expect(doc().objects.map((o) => o.id), [ib, id, ia, ic]);
      await key(tester, LogicalKeyboardKey.bracketRight);
      expect(doc().objects.map((o) => o.id), [ib, id, ia, ic]);
      await pressCommand(tester, LogicalKeyboardKey.keyZ);
      expect(doc().objects.map((o) => o.id), [ib, ia, id, ic]);
      await key(tester, LogicalKeyboardKey.bracketLeft);
      await key(tester, LogicalKeyboardKey.bracketLeft);
      expect(doc().objects.map((o) => o.id), [ia, ic, ib, id]);
    });

    testWidgets('⌘A from a drawing tool arms Select; Esc clears, then closes', (
      tester,
    ) async {
      final ids = await seed([a, b]);
      await open(tester);
      await key(tester, LogicalKeyboardKey.keyR);
      await pressCommand(tester, LogicalKeyboardKey.keyA);
      expect(chrome(tester).c.tool, EditorTool.select);
      expect(selection(tester), ids);
      await key(tester, LogicalKeyboardKey.escape);
      expect(selection(tester), isEmpty);
      expect(closed, 0);
      await key(tester, LogicalKeyboardKey.escape);
      expect(closed, 1);
    });
  });

  testWidgets('K crops; the output size follows; Return leaves', (
    tester,
  ) async {
    await open(tester);
    expect(find.text('320 × 200 px'), findsOneWidget);
    await key(tester, LogicalKeyboardKey.keyK);
    await drag(tester, at(tester, 20, 30), at(tester, 220, 130));
    final crop = core.appliedCommands.single as SetCropCommand;
    expect(crop.crop, const PixelRect(20, 30, 200, 100));
    expect(find.text('200 × 100 px'), findsOneWidget);
    await key(tester, LogicalKeyboardKey.enter);
    expect(find.textContaining('Click to select'), findsOneWidget);
    await pressCommand(tester, LogicalKeyboardKey.keyZ);
    expect(find.text('320 × 200 px'), findsOneWidget);
  });

  testWidgets('every tool has its key, shown on its button', (tester) async {
    await open(tester);
    for (final tool in EditorTool.values.reversed) {
      await key(tester, tool.key);
      expect(
        tester
            .widget<Semantics>(
              semanticsLabelled('${tool.label}, key ${tool.keyLabel}'),
            )
            .properties
            .selected,
        isTrue,
        reason: tool.label,
      );
      expect(find.text(tool.keyLabel), findsWidgets);
    }
    // Esc returns to select, then closes.
    await key(tester, LogicalKeyboardKey.keyA);
    await key(tester, LogicalKeyboardKey.escape);
    expect(
      tester
          .widget<Semantics>(semanticsLabelled('Select, key V'))
          .properties
          .selected,
      isTrue,
    );
    expect(closed, 0);
    await key(tester, LogicalKeyboardKey.escape);
    expect(closed, 1);
  });

  testWidgets('⌘1, ⌘+, ⌘- and ⌘0 zoom', (tester) async {
    await open(tester);
    expect(find.text('Fit 100 %'), findsOneWidget);
    await pressCommand(tester, LogicalKeyboardKey.equal);
    expect(find.text('125 %'), findsOneWidget);
    await pressCommand(tester, LogicalKeyboardKey.minus);
    expect(find.text('100 %'), findsOneWidget);
    await pressCommand(tester, LogicalKeyboardKey.digit0);
    expect(find.text('Fit 100 %'), findsOneWidget);
    await pressCommand(tester, LogicalKeyboardKey.digit1);
    expect(find.text('100 %'), findsOneWidget);
  });

  testWidgets('⌘C copies and ⌘S saves through export.run', (tester) async {
    await seed([const StepShape(center: PixelPoint(20, 20))]);
    await open(tester);
    await pressCommand(tester, LogicalKeyboardKey.keyC);
    expect(core.clipboard, [item.id]);
    expect(find.text('Copied to the clipboard.'), findsOneWidget);
    await pressCommand(tester, LogicalKeyboardKey.keyS);
    expect(core.exported, hasLength(1));
    expect(find.textContaining('Saved “'), findsOneWidget);
  });

  testWidgets('⇧⌘S saves where the panel says', (tester) async {
    final bridge = FakeBridge(savePath: '${core.settings.exportDir}/mine.png');
    await open(tester, bridge: bridge);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.keyS);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
    await tester.pumpAndSettle();
    expect(bridge.suggestedNames.single, endsWith('.png'));
    expect(core.exported.single, endsWith('/mine.png'));
    // Keys typed into the panel stay ignored for a moment after it closes.
    await tester.pump(PlatformBridge.panelKeyGrace * 2);
  });

  testWidgets('revert takes everything back in one undoable step', (
    tester,
  ) async {
    await seed([
      const StepShape(center: PixelPoint(20, 20)),
      const StepShape(center: PixelPoint(60, 20)),
    ]);
    await open(tester);
    await tester.tap(find.text('Revert to Original'));
    await tester.pumpAndSettle();
    expect(doc().objects, isEmpty);
    await pressCommand(tester, LogicalKeyboardKey.keyZ);
    expect(doc().objects, hasLength(2));
  });

  testWidgets('the texture is attached when the plugin is there', (
    tester,
  ) async {
    final textures = _Textures(77);
    await open(tester, textures: textures);
    expect(core.sessions.values.single.texture, 77);
    expect(find.byType(Texture), findsOneWidget);
    expect(find.textContaining('Approximate preview'), findsNothing);
    await tester.pumpWidget(const SizedBox());
    await tester.pumpAndSettle();
    expect(core.sessions, isEmpty, reason: 'closing closes the session');
    expect(textures.disposed, [77]);
  });

  testWidgets('without the plugin the window says so and still works', (
    tester,
  ) async {
    await open(tester);
    expect(find.byType(Texture), findsNothing);
    expect(
      find.textContaining('Approximate preview: the texture plugin is missing'),
      findsOneWidget,
    );
  });

  testWidgets('an engine failure is explained, not a blank window', (
    tester,
  ) async {
    core = _EngineDown()..addItem();
    item = core.items.first;
    await open(tester);
    expect(
      find.textContaining('The editing engine could not start.'),
      findsOneWidget,
    );
  });

  testWidgets('a deleted capture ends the editor', (tester) async {
    await open(tester);
    await core.libraryDelete(item.id);
    await tester.pumpAndSettle();
    expect(find.text('This capture was deleted.'), findsOneWidget);
  });
}
