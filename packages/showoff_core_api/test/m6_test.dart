import 'dart:convert';
import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:test/test.dart';

// M6's shapes, from the contract (`docs/notes/WAVE_20261201065826.md`):
// the live settings, `LiveState`, `LiveScene` and its primitives,
// `LiveGeometry`, the `live.*` events, the `laser` shape, `Object.live`, the
// live-source take annotation and `live_take`.

Object? _read(String path) =>
    jsonDecode(File('../../rust/crates/$path').readAsStringSync());

Map<String, Object?> _map(String path) =>
    (_read(path)! as Map).cast<String, Object?>();

/// Structural equality where 400 and 400.0 are the same number, and a
/// `#rrggbb` colour is the opaque `#rrggbbff`.
bool _same(Object? a, Object? b) {
  if (a is Map && b is Map) {
    final keys = {...a.keys, ...b.keys};
    return keys.every(
      (k) => a.containsKey(k) && b.containsKey(k) && _same(a[k], b[k]),
    );
  }
  if (a is List && b is List) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (!_same(a[i], b[i])) return false;
    }
    return true;
  }
  if (a is num && b is num) return a == b;
  if (a is String && b is String && a.startsWith('#') && b.startsWith('#')) {
    String full(String s) => s.length == 7 ? '${s}ff' : s;
    return full(a.toLowerCase()) == full(b.toLowerCase());
  }
  return a == b;
}

Object? _plain(Object? v) => jsonDecode(jsonEncode(v));

void main() {
  group('the -3 M6 samples', () {
    test('the laser object reads and writes back unchanged', () {
      final json = _map('showoff-annot/tests/samples/laser_object.json');
      final o = AnnotObject.fromJson(json);
      final laser = o.shape as LaserShape;
      expect(laser.points, hasLength(12));
      expect(laser.points[1].tUs, 16667);
      expect((laser.width, laser.trailMs), (12.0, 400));
      expect(o.inUs, 2000000);
      expect(o.drawnLive, isTrue);
      expect(o.liveOwner, const LiveOwner.display(1));
      expect(_same(_plain(o.toJson()), json), isTrue, reason: '${o.toJson()}');
    });

    test('an object drawn live over a window reads back unchanged', () {
      final json = _map('showoff-annot/tests/samples/live_object.json');
      final o = AnnotObject.fromJson(json);
      expect(o.shape, isA<FreehandShape>());
      expect(o.liveOwner, const LiveOwner.window(4711));
      expect(_same(_plain(o.toJson()), json), isTrue, reason: '${o.toJson()}');
    });

    test('every display list decodes, with no unknown primitive', () {
      final entries = _read('showoff-annot/tests/samples/prims.json')! as List;
      expect(entries, isNotEmpty);
      final kinds = <String>{};
      for (final e in entries.cast<Map<String, Object?>>()) {
        final object = AnnotObject.fromJson(
          (e['object']! as Map).cast<String, Object?>(),
        );
        expect(object.shape, isNot(isA<UnknownShape>()));
        for (final raw in (e['prims']! as List).cast<Map<String, Object?>>()) {
          final prim = LivePrim.fromJson(raw);
          expect(prim, isNot(isA<UnknownPrim>()), reason: '$raw');
          kinds.add(prim.kind);
          expect(
            _same(_plain(prim.toJson()), raw),
            isTrue,
            reason: '${prim.toJson()}\n$raw',
          );
        }
      }
      expect(
        kinds,
        containsAll(['polygon', 'rect', 'ellipse', 'text', 'matte', 'dot']),
      );
    });

    test('a take with live-source annotations reads back', () {
      final json = _map('showoff-timeline/tests/samples/show_take_live.json');
      final take = ShowTake.fromJson(json);
      final live = take.annotations.where((a) => a.isLiveSource).toList();
      expect(live.map((a) => a.source), ['a1', 'a2']);
      expect(live.first.object.shape, isA<LaserShape>());
      expect(live.first.scene, isNull);
      expect(
        take.annotations.where((a) => !a.isLiveSource).map((a) => a.scene),
        everyElement(isNotNull),
      );
      // Written back, each reads as the same entry (defaults written out).
      final back = ShowTake.fromJson(
        (_plain(take.toJson())! as Map).cast<String, Object?>(),
      );
      for (final (i, a) in back.annotations.indexed) {
        final b = take.annotations[i];
        expect(
          (a.source, a.scene, a.inUs, a.outUs),
          (b.source, b.scene, b.inUs, b.outUs),
        );
        expect(a.object, b.object);
      }
    });
  });

  test('the live settings decode, default when absent and patch', () {
    final base = {
      'primary_shortcut': 'cmd+shift+2',
      'copy_after_capture': true,
      'save_after_capture': false,
      'show_thumbnail': true,
      'still_format': 'png',
      'jpeg_quality': 90,
      'export_dir': '/e',
      'library_dir': '/l',
      'retention_days': null,
    };
    final older = Settings.fromJson(base);
    expect(older.liveDrawShortcut, 'ctrl+alt+a');
    expect(older.liveFade, isFalse);
    expect(older.liveFadeHoldMs, 2500);
    expect(older.liveFadeOutMs, 500);
    expect(older.liveColor, const AnnotColor(0xff, 0x3b, 0x30));
    expect(older.liveWidth, 6);
    expect(older.liveLensZoom, 2);
    expect(older.liveLensSize, 280);
    expect(older.liveSpotlightSize, 220);
    expect(older.liveKeepInRecording, isTrue);

    final s = Settings.fromJson({
      ...base,
      'live_draw_shortcut': 'ctrl+alt+d',
      'live_fade': true,
      'live_fade_hold_ms': 3000,
      'live_fade_out_ms': 700,
      'live_color': '#0a84ffff',
      'live_width': 9,
      'live_lens_zoom': 3.5,
      'live_lens_size': 300,
      'live_spotlight_size': 260,
      'live_keep_in_recording': false,
    });
    expect(s.liveDrawShortcut, 'ctrl+alt+d');
    expect(s.liveFade, isTrue);
    expect(s.liveFadeHoldMs, 3000);
    expect(s.liveFadeOutMs, 700);
    expect(s.liveColor, AnnotColor.blue);
    expect(s.liveWidth, 9.0);
    expect(s.liveLensZoom, 3.5);
    expect(s.liveLensSize, 300);
    expect(s.liveSpotlightSize, 260);
    expect(s.liveKeepInRecording, isFalse);

    expect(
      const SettingsPatch(
        liveDrawShortcut: 'ctrl+alt+a',
        liveFade: true,
        liveFadeHoldMs: 1,
        liveFadeOutMs: 2,
        liveColor: AnnotColor.blue,
        liveWidth: 4,
        liveLensZoom: 1.5,
        liveLensSize: 200,
        liveSpotlightSize: 100,
        liveKeepInRecording: false,
      ).toJson(),
      {
        'live_draw_shortcut': 'ctrl+alt+a',
        'live_fade': true,
        'live_fade_hold_ms': 1,
        'live_fade_out_ms': 2,
        'live_color': '#0a84ffff',
        'live_width': 4.0,
        'live_lens_zoom': 1.5,
        'live_lens_size': 200,
        'live_spotlight_size': 100,
        'live_keep_in_recording': false,
      },
    );
    expect(const SettingsPatch().toJson(), isEmpty);
  });

  test('LiveState decodes the contract shape and writes it back', () {
    final json = {
      'state': 'drawing',
      'tool': 'arrow',
      'color': '#ff3b30ff',
      'width': 6,
      'fade': true,
      'pointer': 'laser',
      'objects': 3,
      'can_undo': true,
      'can_redo': false,
      'recording': true,
      'hotkeys_failed': ['ctrl+alt+c'],
      'editing_text': 7,
    };
    final s = LiveState.fromJson(json);
    expect(s.state, LiveMode.drawing);
    expect(s.drawing, isTrue);
    expect(s.tool, LiveTool.arrow);
    expect(s.color, AnnotColor.red);
    expect(s.width, 6);
    expect(s.fade, isTrue);
    expect(s.pointer, LivePointer.laser);
    expect(s.objects, 3);
    expect(s.canUndo, isTrue);
    expect(s.canRedo, isFalse);
    expect(s.recording, isTrue);
    expect(s.hotkeysFailed, ['ctrl+alt+c']);
    expect(s.editingText, 7);
    expect(LiveState.fromJson(s.toJson()).toJson(), s.toJson());

    final odd = LiveState.fromJson({
      'state': 'hovering',
      'tool': 'pen',
      'color': '#000000',
      'width': 2.5,
      'pointer': 'wand',
    });
    expect(odd.state, LiveMode.pointing);
    expect(odd.pointer, LivePointer.none);
    expect(odd.editingText, isNull);
    expect(odd.hotkeysFailed, isEmpty);
  });

  test('LiveScene decodes every primitive and keeps unknown ones', () {
    final scene = LiveScene.fromJson({
      'objects': [
        {
          'id': 4,
          'owner': {'window': 812},
          'prims': [
            {
              'kind': 'polygon',
              'points': [
                [1, 2],
                [3.5, 4],
                [5, 6],
              ],
              'fill': '#ff3b30ff',
            },
            {
              'kind': 'polygon',
              'points': [
                [0, 0],
                [1, 0],
                [1, 1],
              ],
              'fill': '#ffe60066',
              'blend': 'translucent',
            },
            {
              'kind': 'ellipse',
              'rect': {'x': 10, 'y': 20, 'w': 30, 'h': 40},
              'stroke': {'color': '#0a84ffff', 'width': 4},
            },
            {
              'kind': 'text',
              'rect': {'x': 0, 'y': 0, 'w': 100, 'h': 40},
              'text': 'Hi',
              'font': 'Inter',
              'size': 32,
              'color': '#ffffffff',
              'align': 'center',
            },
          ],
          'fade': {'start_ms': 1000, 'hold_ms': 2500, 'out_ms': 500},
        },
        {
          'id': 5,
          'owner': {'display': 1},
          'prims': [
            {
              'kind': 'matte',
              'dim': 0.6,
              'holes': [
                {
                  'rect': {'x': 1, 'y': 2, 'w': 3, 'h': 4},
                  'shape': 'ellipse',
                  'corner_radius': 0,
                },
                {
                  'rect': {'x': 5, 'y': 6, 'w': 7, 'h': 8},
                  'shape': 'rect',
                  'corner_radius': 12,
                },
              ],
            },
            {
              'kind': 'dot',
              'center': {'x': 50, 'y': 60},
              'radius': 6,
              'color': '#ff3b30ff',
              'glow': true,
            },
            {'kind': 'sparkle', 'n': 3},
          ],
        },
        {'id': 6, 'prims': <Object?>[]},
      ],
      'selection': [5],
    });
    expect(scene.objects, hasLength(3));
    expect(scene.selection, [5]);
    final a = scene.object(4)!;
    expect(a.owner, const LiveOwner.window(812));
    expect(a.fade!.startMs, 1000);
    expect(a.fade!.holdMs, 2500);
    expect(a.fade!.outMs, 500);
    final poly = a.prims[0] as PolygonPrim;
    expect(poly.points, const [
      PixelPoint(1, 2),
      PixelPoint(3.5, 4),
      PixelPoint(5, 6),
    ]);
    expect(poly.blend, PrimBlend.normal);
    expect((a.prims[1] as PolygonPrim).blend, PrimBlend.translucent);
    final ellipse = a.prims[2] as EllipsePrim;
    expect(ellipse.rect, const PixelRect(10, 20, 30, 40));
    expect(ellipse.fill, isNull);
    expect(ellipse.stroke!.width, 4);
    final text = a.prims[3] as TextPrim;
    expect(text.text, 'Hi');
    expect(text.align, 'center');
    final b = scene.object(5)!;
    expect(b.owner, const LiveOwner.display(1));
    expect(b.fade, isNull);
    final matte = b.prims[0] as MattePrim;
    expect(matte.dim, 0.6);
    expect(matte.holes[0].shape, RegionShape.ellipse);
    expect(matte.holes[1].shape, RegionShape.rectangle);
    expect(matte.holes[1].cornerRadius, 12);
    final dot = b.prims[1] as DotPrim;
    expect(dot.center, const PixelPoint(50, 60));
    expect(dot.glow, isTrue);
    expect(b.prims[2], isA<UnknownPrim>());
    expect(b.prims[2].toJson(), {'kind': 'sparkle', 'n': 3});
    expect(scene.object(6)!.owner, isNull);

    // Written back, it decodes the same.
    final again = LiveScene.fromJson(scene.toJson());
    expect(again.toJson(), scene.toJson());
  });

  test('LiveGeometry decodes clips written {x,y,width,height}', () {
    final g = LiveGeometry.fromJson({
      'windows': [
        {
          'window': 812,
          'dx': 40,
          'dy': -12.5,
          'visible': true,
          'clip': [
            {'x': 100, 'y': 50, 'width': 600, 'height': 400},
          ],
        },
        {'window': 9, 'dx': 0, 'dy': 0, 'visible': false, 'clip': <Object?>[]},
      ],
    });
    expect(g.windows.first.window, 812);
    expect(g.windows.first.dx, 40);
    expect(g.windows.first.dy, -12.5);
    expect(g.windows.first.clip.single, const PixelRect(100, 50, 600, 400));
    expect(g.windows.last.visible, isFalse);
    expect(LiveGeometry.fromJson(g.toJson()).toJson(), g.toJson());
  });

  test('the live events decode from the wire', () {
    final state = CoreEvent.fromWire('live.state', {
      'state': {
        'state': 'pointing',
        'tool': 'pen',
        'color': '#ff3b30ff',
        'width': 6,
        'fade': false,
        'pointer': 'spotlight',
        'objects': 0,
        'can_undo': false,
        'can_redo': false,
        'recording': false,
        'hotkeys_failed': <Object?>[],
      },
    });
    expect((state! as LiveStateChanged).state!.pointer, LivePointer.spotlight);
    final ended = CoreEvent.fromWire('live.state', {'state': null});
    expect((ended! as LiveStateChanged).state, isNull);
    final scene = CoreEvent.fromWire('live.scene', {
      'objects': <Object?>[],
      'selection': <Object?>[],
    });
    expect((scene! as LiveSceneChanged).scene.objects, isEmpty);
    final geometry = CoreEvent.fromWire('live.geometry', {
      'windows': <Object?>[],
    });
    expect(geometry, isA<LiveGeometryChanged>());
  });

  test('the live payloads have the contract shape', () {
    expect(
      const LiveGesture(
        phase: GesturePhase.begin,
        point: PixelPoint(10, 20),
        hostNs: 123,
        shift: true,
      ).toJson(),
      {
        'phase': 'begin',
        'point': {'x': 10.0, 'y': 20.0},
        'host_ns': 123,
        'shift': true,
      },
    );
    final reply = LiveGestureReply.fromJson({
      'state': {'state': 'drawing', 'tool': 'pen', 'color': '#ff3b30ff'},
      'scene_changed': true,
    });
    expect(reply.sceneChanged, isTrue);
    final annot = LiveAnnotReply.fromJson({
      'state': {'state': 'drawing', 'tool': 'pen', 'color': '#ff3b30ff'},
      'touched': [3],
    });
    expect(annot.touched, [3]);
    final lens = LiveLens.fromJson({
      'token': 77,
      'width': 3024,
      'height': 1964,
    });
    expect((lens.token, lens.width, lens.height), (77, 3024, 1964));
  });

  test('the laser shape round-trips and knows its geometry', () {
    final json = {
      'id': 9,
      'kind': 'laser',
      'points': [
        {'x': 10, 'y': 10, 't_us': 0},
        {'x': 50, 'y': 10, 't_us': 16000},
        {'x': 50, 'y': 60, 't_us': 33000},
      ],
      'color': '#ff3b30ff',
      'width': 12,
      'trail_ms': 400,
      'in_us': 1000000,
      'out_us': 3000000,
      'live': {
        'owner': {'window': 812},
      },
    };
    final o = AnnotObject.fromJson(json);
    final laser = o.shape as LaserShape;
    expect(laser.points, hasLength(3));
    expect(laser.points[1].tUs, 16000);
    expect(laser.trailMs, 400);
    expect(laser.width, 12);
    expect(o.inUs, 1000000);
    expect(o.drawnLive, isTrue);
    expect(o.liveOwner, const LiveOwner.window(812));
    final back = o.toJson();
    expect(back['live'], json['live']);
    expect(back['trail_ms'], 400);
    expect((back['points']! as List).first, {'x': 10.0, 'y': 10.0, 't_us': 0});

    expect(laser.hit(const PixelPoint(30, 12), 0), isTrue);
    expect(laser.hit(const PixelPoint(30, 40), 2), isFalse);
    expect(laser.estimatedBounds(), const PixelRect(4, 4, 52, 62));
    final moved = laser.translate(5, 5);
    expect(moved.points.first.point, const PixelPoint(15, 15));
    expect(moved.points.first.tUs, 0);
    final restyled = laser.copyWith(color: AnnotColor.blue, trailMs: 800);
    expect(restyled.toJson()['color'], '#0a84ffff');
    expect(restyled.trailMs, 800);
    // Defaults when left out.
    final bare = AnnotShape.fromJson({'kind': 'laser'}) as LaserShape;
    expect((bare.width, bare.trailMs), (12.0, 400));
    expect(bare.points, isEmpty);
  });

  test('objects not drawn live say so, with or without an owner', () {
    final plain = AnnotObject.fromJson({
      'id': 1,
      'kind': 'line',
      'from': {'x': 0, 'y': 0},
      'to': {'x': 1, 'y': 1},
    });
    expect(plain.drawnLive, isFalse);
    expect(plain.liveOwner, isNull);
    final ownerless = AnnotObject.fromJson({
      'id': 2,
      'kind': 'freehand',
      'points': <Object?>[],
      'live': <String, Object?>{},
    });
    expect(ownerless.drawnLive, isTrue);
    expect(ownerless.liveOwner, isNull);
    final display = AnnotObject.fromJson({
      'id': 3,
      'kind': 'freehand',
      'points': <Object?>[],
      'live': {
        'owner': {'display': 2},
      },
    });
    expect(display.liveOwner, const LiveOwner.display(2));
  });

  test('a take annotation may name a live source', () {
    final a = ShowTakeAnnotation.fromJson({
      'source': 'angle-1',
      'object': {
        'id': 1,
        'kind': 'freehand',
        'points': <Object?>[],
        'live': <String, Object?>{},
      },
      'in_us': 100,
      'out_us': 900,
    });
    expect(a.source, 'angle-1');
    expect(a.isLiveSource, isTrue);
    expect(a.scene, isNull);
    expect(a.toJson().containsKey('scene'), isFalse);
    expect(a.toJson().containsKey('at_visit'), isFalse);
    expect(a.toJson()['source'], 'angle-1');
    final stage = ShowTakeAnnotation.fromJson({
      'scene': 'scene-1',
      'at_visit': 1,
      'object': {'id': 1, 'kind': 'freehand', 'points': <Object?>[]},
      'in_us': 0,
      'out_us': 10,
    });
    expect(stage.isLiveSource, isFalse);
    expect(stage.toJson()['at_visit'], 1);
  });

  test('live_take writes its objects and decodes back', () {
    final o = AnnotObject.fromJson({
      'id': 0,
      'kind': 'laser',
      'points': [
        {'x': 1, 'y': 2, 't_us': 0},
      ],
      'media': 'source-1',
      'in_us': 10,
      'out_us': 20,
      'live': <String, Object?>{},
    });
    final json = LiveTakeCommand([o]).toJson();
    expect(json['op'], 'live_take');
    expect((json['objects']! as List).single, o.toJson());
    final back = VideoCommand.fromJson(json) as LiveTakeCommand;
    expect(back.objects.single.drawnLive, isTrue);
  });
}
