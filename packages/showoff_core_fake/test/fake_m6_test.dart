import 'dart:convert';
import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:test/test.dart';

// The fake's live annotation session: what conformance cannot see (owners,
// fading on the fake clock, text typing, select and drag, cancel, the lens,
// the recording flag) and the M6 document additions (`live_take`, live
// sources in a show take).

var _ns = 0;

Future<LiveGestureReply> _g(
  FakeCore core,
  GesturePhase phase,
  double x,
  double y, {
  bool shift = false,
}) => core.liveGesture(
  LiveGesture(
    phase: phase,
    point: PixelPoint(x, y),
    hostNs: _ns += 16000000,
    shift: shift,
  ),
);

Future<void> _stroke(FakeCore core, PixelPoint a, PixelPoint b) async {
  await _g(core, GesturePhase.begin, a.x, a.y);
  await _g(core, GesturePhase.move, (a.x + b.x) / 2, (a.y + b.y) / 2);
  await _g(core, GesturePhase.move, b.x, b.y);
  await _g(core, GesturePhase.end, b.x, b.y);
}

void main() {
  late FakeCore core;
  setUp(() => core = FakeCore());
  tearDown(() => core.close());

  test('the session starts from the settings', () async {
    await core.setSettings(
      const SettingsPatch(
        liveColor: AnnotColor.blue,
        liveWidth: 10,
        liveFade: true,
      ),
    );
    final s = await core.liveStart();
    expect(s.color, AnnotColor.blue);
    expect(s.width, 10);
    expect(s.fade, isTrue);
    expect(s.tool, LiveTool.pen);
    expect(core.liveState!.state, LiveMode.drawing);
  });

  test(
    'a stroke over window 100 belongs to it, elsewhere to the display',
    () async {
      await core.liveStart();
      await _stroke(
        core,
        const PixelPoint(300, 300),
        const PixelPoint(400, 350),
      );
      await _stroke(core, const PixelPoint(10, 10), const PixelPoint(60, 40));
      final scene = await core.liveScene();
      expect(scene.objects.map((o) => o.owner), const [
        LiveOwner.window(100),
        LiveOwner.display(1),
      ]);
      final pen = core.liveDocument!.objects.first.shape as FreehandShape;
      expect(pen.points.first, const PixelPoint(300, 300));
      expect(pen.points.last, const PixelPoint(400, 350));
      expect(scene.objects.first.prims, everyElement(isA<PolygonPrim>()));
    },
  );

  test('each tool builds its shape; shift squares a box', () async {
    await core.liveStart();
    final kinds = <String>[];
    for (final tool in [
      LiveTool.arrow,
      LiveTool.line,
      LiveTool.rectangle,
      LiveTool.ellipse,
      LiveTool.highlight,
      LiveTool.spotlight,
    ]) {
      await core.liveTool(tool: tool);
      await _stroke(
        core,
        const PixelPoint(500, 500),
        const PixelPoint(600, 560),
      );
      kinds.add(core.liveDocument!.objects.last.shape.kind);
    }
    expect(kinds, [
      'arrow',
      'line',
      'rectangle',
      'ellipse',
      'highlight',
      'spotlight',
    ]);
    await core.liveTool(tool: LiveTool.rectangle);
    await _g(core, GesturePhase.begin, 0, 0);
    await _g(core, GesturePhase.move, 100, 40, shift: true);
    await _g(core, GesturePhase.end, 100, 40, shift: true);
    final box = core.liveDocument!.objects.last.shape as RectangleShape;
    expect(box.rect, const PixelRect(0, 0, 100, 100));
    final prims = (await core.liveScene()).objects;
    expect(prims[4].prims.single, isA<PolygonPrim>());
    expect((prims[4].prims.single as PolygonPrim).blend, PrimBlend.translucent);
    expect(prims[5].prims.single, isA<MattePrim>());
    // One undo step per gesture.
    expect(core.liveState!.objects, 7);
    await core.liveUndo();
    expect(core.liveState!.objects, 6);
  });

  test(
    'a click with a drawing tool adds nothing; cancel takes it back',
    () async {
      await core.liveStart();
      await _g(core, GesturePhase.begin, 5, 5);
      await _g(core, GesturePhase.end, 5, 5);
      expect(core.liveState!.objects, 0);
      expect(core.liveState!.canUndo, isFalse);
      await _g(core, GesturePhase.begin, 5, 5);
      await _g(core, GesturePhase.move, 50, 50);
      final cancelled = await _g(core, GesturePhase.cancel, 50, 50);
      expect(cancelled.state.objects, 0);
      expect(cancelled.state.canUndo, isFalse);
    },
  );

  test('text and callout are typed into through live.annot', () async {
    await core.liveStart();
    await core.liveTool(tool: LiveTool.text);
    final r = await _g(core, GesturePhase.begin, 200, 200);
    final id = r.state.editingText!;
    final shape = core.liveDocument!.object(id)!.shape as TextShape;
    final typed = await core.liveAnnot(
      EditCommand.update(id, shape.copyWith(text: 'Look here')),
    );
    expect(typed.touched, [id]);
    expect(typed.state.editingText, isNull);
    final prim = (await core.liveScene()).objects.single.prims.single;
    expect((prim as TextPrim).text, 'Look here');
    await core.liveTool(tool: LiveTool.step);
    await _g(core, GesturePhase.begin, 700, 300);
    expect(core.liveState!.editingText, isNull);
    expect(core.liveDocument!.objects.last.shape, isA<StepShape>());
  });

  test('select picks the topmost object and a drag moves it', () async {
    await core.liveStart();
    await _stroke(core, const PixelPoint(10, 10), const PixelPoint(90, 10));
    final id = core.liveDocument!.objects.single.id;
    await core.liveTool(tool: LiveTool.select);
    await _g(core, GesturePhase.begin, 50, 10);
    expect((await core.liveScene()).selection, [id]);
    await _g(core, GesturePhase.move, 60, 30);
    await _g(core, GesturePhase.end, 60, 30);
    final pen = core.liveDocument!.objects.single.shape as FreehandShape;
    expect(pen.points.first, const PixelPoint(20, 30));
    await core.liveUndo();
    final back = core.liveDocument!.objects.single.shape as FreehandShape;
    expect(back.points.first, const PixelPoint(10, 10));
    await _g(core, GesturePhase.begin, 800, 800);
    expect((await core.liveScene()).selection, isEmpty);
  });

  test('fading strokes leave on the clock; the empty screen ends it', () async {
    await core.setSettings(
      const SettingsPatch(liveFadeHoldMs: 1000, liveFadeOutMs: 200),
    );
    await core.liveStart();
    await core.liveTool(fade: true);
    await _stroke(core, const PixelPoint(10, 10), const PixelPoint(90, 10));
    final fade = (await core.liveScene()).objects.single.fade!;
    expect((fade.startMs, fade.holdMs, fade.outMs), (0, 1000, 200));
    await core.liveTool(fade: false);
    await _stroke(core, const PixelPoint(10, 50), const PixelPoint(90, 50));
    expect((await core.liveScene()).objects.last.fade, isNull);
    core.advanceLive(const Duration(milliseconds: 1100));
    expect(core.liveState!.objects, 2);
    core.advanceLive(const Duration(milliseconds: 100));
    expect(core.liveState!.objects, 1);

    await core.liveClear();
    await core.liveTool(fade: true);
    await _stroke(core, const PixelPoint(10, 10), const PixelPoint(90, 10));
    await core.liveMode(LiveMode.pointing);
    expect(core.liveState, isNotNull, reason: 'a stroke is still shown');
    final ended = core.events.firstWhere(
      (e) => e is LiveStateChanged && e.state == null,
    );
    core.advanceLive(const Duration(seconds: 2));
    await ended;
    expect(core.liveState, isNull);
  });

  test('the lens streams the fake display while on', () async {
    await core.liveStart(mode: LiveMode.pointing, pointer: LivePointer.lens);
    final lens = await core.liveLens(on: true);
    expect((lens.width, lens.height), (3024, 1964));
    expect(core.liveLensToken, lens.token);
    await core.liveLens(on: false, token: lens.token);
    expect(core.liveLensToken, isNull);
    core.screenRecording = Permission.denied;
    await expectLater(
      core.liveLens(on: true),
      throwsA(
        isA<CoreException>().having(
          (e) => e.code,
          'code',
          CoreErrorCode.permissionDenied,
        ),
      ),
    );
  });

  test('pointer samples are kept; recording follows a recording', () async {
    await core.liveStart();
    expect(core.liveState!.recording, isFalse);
    await core.livePointer(const PixelPoint(3, 4), 99);
    expect(core.livePointerSamples.single.hostNs, 99);
    await core.recordStart(const CaptureTarget.display(1));
    expect((await core.liveTool()).recording, isTrue);
    await core.setSettings(const SettingsPatch(liveKeepInRecording: false));
    expect((await core.liveTool()).recording, isFalse);
    await core.recordDiscard();
  });

  test('hotkeys that failed are reported', () async {
    core.liveHotkeysFailed = const ['ctrl+alt+c'];
    expect((await core.liveStart()).hotkeysFailed, ['ctrl+alt+c']);
  });

  test('settings out of range are refused', () async {
    for (final bad in const [
      SettingsPatch(liveWidth: 0),
      SettingsPatch(liveFadeHoldMs: -1),
      SettingsPatch(liveLensSize: 10),
      SettingsPatch(liveSpotlightSize: 5000),
    ]) {
      await expectLater(
        core.setSettings(bad),
        throwsA(isA<CoreException>()),
        reason: '${bad.toJson()}',
      );
    }
  });

  test('live_take adds drawn-live objects in one step', () {
    final doc = freshVideoDocument(
      core.addItem(kind: CaptureKind.video, durationMs: 10000),
      core.settings,
    );
    final laser = AnnotObject.fromJson({
      'id': 0,
      'kind': 'laser',
      'points': [
        {'x': 10, 'y': 10, 't_us': 1000000},
        {'x': 20, 'y': 10, 't_us': 1016000},
      ],
      'in_us': 1000000,
      'out_us': 2000000,
      'live': {
        'owner': {'display': 1},
      },
    });
    final (next, touched) = applyVideoCommand(doc, LiveTakeCommand([laser]));
    expect(touched, hasLength(1));
    final o = next.annotations.object(touched.single)!;
    expect(o.drawnLive, isTrue);
    expect(o.inUs, 1000000);
    // An update (a new colour) keeps it drawn live.
    final (after, _) = applyVideoCommand(
      next,
      AnnotCommand(
        EditCommand.update(
          o.id,
          (o.shape as LaserShape).copyWith(color: AnnotColor.blue),
        ),
      ),
    );
    expect(after.annotations.object(o.id)!.drawnLive, isTrue);
    expect(after.annotations.object(o.id)!.outUs, 2000000);
  });

  test('live-source annotations land on their source, in its time', () {
    final take = ShowTake.fromJson(
      (jsonDecode(
                File(
                  '../../rust/crates/showoff-timeline/tests/samples/'
                  'show_take_live.json',
                ).readAsStringSync(),
              )
              as Map)
          .cast<String, Object?>(),
    );
    final (doc, _) = applyVideoCommand(
      freshShowDocument(take.plan),
      ShowTakeCommand(take),
    );
    final live = [
      for (final o in doc.annotations.objects)
        if (o.drawnLive) o,
    ];
    expect(live, hasLength(2));
    String mediaOf(String angle) =>
        take.sources.firstWhere((s) => s.angle == angle).media.id;
    final laser = live.firstWhere((o) => o.shape is LaserShape);
    expect(laser.media, mediaOf('a1'));
    expect((laser.inUs, laser.outUs), (4000000 - 8000, 4600000 - 8000));
    expect((laser.shape as LaserShape).points.first.tUs, 0);
    final rect = live.firstWhere((o) => o.shape is RectangleShape);
    expect(rect.media, mediaOf('a2'));
    expect(rect.liveOwner, const LiveOwner.window(4711));
    expect(rect.keys['x']!.map((k) => k.tUs), [
      12000000 - 12000,
      13000000 - 12000,
    ]);
  });
}
