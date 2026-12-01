import 'dart:convert';
import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:test/test.dart';

// M5's shapes: `-3`'s checked-in samples (the plan, its commands, the take,
// the show document, the angle commands) and `-1`'s wire shapes for the
// show session (`docs/notes/20261201054417-1.md`).

final _samples = Directory(
  '../../rust/crates/showoff-timeline/tests/samples',
).absolute.path;

Object? _read(String name) =>
    jsonDecode(File('$_samples/$name').readAsStringSync());

Map<String, Object?> _map(String name) =>
    (_read(name)! as Map).cast<String, Object?>();

/// Structural equality where 400 and 400.0 are the same number, and a
/// `#rrggbb` colour is the opaque `#rrggbbff`.
bool _same(Object? a, Object? b) {
  if (a is Map && b is Map) {
    // An empty list written or left out means the same (`streams`).
    bool empty(Object? v) => v is List && v.isEmpty;
    final keys = {...a.keys, ...b.keys};
    return keys.every(
      (k) =>
          (a.containsKey(k) && b.containsKey(k) && _same(a[k], b[k])) ||
          (!a.containsKey(k) && empty(b[k])) ||
          (!b.containsKey(k) && empty(a[k])),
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
  group('the -3 M5 samples', () {
    test('the plan reads and writes back unchanged', () {
      final json = _map('show_plan.json');
      final plan = ShowPlan.fromJson(json);
      expect(plan.title, 'Quarterly demo');
      expect(plan.output, const ShowOutput(width: 1920, height: 1080));
      expect(plan.stageDisplay, 2);
      expect(plan.nextScene, 6);
      expect(plan.scenes.map((s) => s.kind), [
        SceneKind.slide,
        SceneKind.clip,
        SceneKind.display,
        SceneKind.window,
        SceneKind.region,
      ]);
      final clip = plan.scenes[1].source as ClipSceneSource;
      expect((clip.inUs, clip.outUs), (1000000, 4000000));
      final window = plan.scenes[3].source as WindowSceneSource;
      expect(window.appBundleId, 'com.apple.dt.Xcode');
      final region = plan.scenes[4].source as RegionSceneSource;
      expect(region.rect, const CoreRect(x: 0, y: 0, w: 960, h: 540));
      expect(plan.sceneForKey(3)!.id, 'scene-3');
      expect(_same(_plain(plan.toJson()), json), isTrue);
    });

    test('every plan command reads and writes back to the same meaning', () {
      final list = _read('plan_commands.json')! as List;
      for (final raw in list) {
        final json = (raw as Map).cast<String, Object?>();
        final command = PlanCommand.fromJson(json);
        expect(_same(_plain(command.toJson()), json), isTrue, reason: '$json');
      }
      expect(
        PlanCommand.fromJson((list[5] as Map).cast()),
        isA<SetSceneCommand>()
            .having((c) => c.key?.value, 'key', 9)
            .having((c) => c.notes?.value, 'notes', 'Smile.'),
      );
      final cleared = PlanCommand.fromJson((list[7] as Map).cast());
      expect(
        cleared,
        isA<SetSceneCommand>()
            .having((c) => c.key, 'key', isNotNull)
            .having((c) => c.key!.value, 'key value', isNull),
      );
      expect(
        PlanCommand.fromJson((list[8] as Map).cast()),
        isA<PlanTitleCommand>().having((c) => c.title, 'title', 'Q4 demo'),
      );
    });

    test('the take reads and writes back unchanged', () {
      final json = _map('show_take.json');
      final take = ShowTake.fromJson(json);
      expect(take.durationUs, 20000000);
      expect(take.sources.map((s) => s.angle), ['a1', 'a2', 'a3']);
      expect(take.sources.first.media.showOffsetUs, 8000);
      expect(take.audioFrom, 'src-1');
      expect(take.switches, hasLength(6));
      expect(take.annotations.last.atVisit, 1);
      expect(take.markers.single.label, 'good bit');
      // Annotation objects fill in their style defaults on the way back.
      final back = _plain(take.toJson())! as Map;
      expect(
        _same(
          {...back}..remove('annotations'),
          {...json}..remove('annotations'),
        ),
        isTrue,
      );
      final sample = (json['annotations']! as List)
          .cast<Map<String, Object?>>();
      for (final (i, a) in take.annotations.indexed) {
        expect(
          a.object,
          AnnotObject.fromJson(sample[i]['object']! as Map<String, Object?>),
        );
      }
    });

    test('the show document reads, with angles and scenes', () {
      final json = _map('show.json');
      final doc = VideoDocument.fromJson(json);
      expect(doc.isShow, isTrue);
      expect(doc.isStoryboard, isFalse);
      expect(doc.primary, isNull);
      expect(doc.angles.map((a) => a.id), ['a1', 'a2', 'a3']);
      expect(doc.angle('a2')!.media, 'src-2');
      expect(doc.angleOfMedia('src-1')!.id, 'a1');
      expect(doc.scenes, hasLength(5));
      expect(doc.sceneInfo('scene-3')!.angle, 'a1');
      expect(doc.sceneForKey(2)!.kind, SceneKind.clip);
      expect(doc.mediaOf('src-1')!.isLiveSource, isTrue);
      expect(doc.mediaOf('m-teaser')!.showOffsetUs, 6000000);
      expect(doc.program.map((c) => c.scene), [
        'scene-1',
        'scene-3',
        'scene-2',
        'scene-2',
        'scene-4',
        'scene-1',
        'scene-3',
        'scene-3',
      ]);
      final back = _plain(doc.toJson())! as Map;
      final a = {...back}..remove('annotations');
      final b = {...json}..remove('annotations');
      expect(_same(a, b), isTrue);
    });

    test('every M5 command reads and writes back to the same meaning', () {
      final list = _read('commands_m5.json')! as List;
      final kinds = <Type>[];
      for (final raw in list) {
        final json = (raw as Map).cast<String, Object?>();
        final command = VideoCommand.fromJson(json);
        kinds.add(command.runtimeType);
        if (command is ShowTakeCommand) continue; // checked above
        expect(_same(_plain(command.toJson()), json), isTrue, reason: '$json');
      }
      expect(kinds.toSet(), {SwitchAngleCommand, CutCommand, RollCommand});
      expect(
        VideoCommand.fromJson((list[1] as Map).cast()),
        isA<SwitchAngleCommand>().having(
          (c) => c.to,
          'to',
          const AngleRef.scene('scene-1'),
        ),
      );
    });
  });

  group('-1 wire shapes', () {
    test('show items, settings, info and state', () {
      final settings = Settings.fromJson({
        'primary_shortcut': 'cmd+shift+2',
        'copy_after_capture': true,
        'save_after_capture': false,
        'show_thumbnail': true,
        'still_format': 'png',
        'jpeg_quality': 90,
        'export_dir': '/x',
        'library_dir': '/y',
        'show_stage_display': null,
        'show_source_fps': 60,
        'show_countdown_s': 3,
        'show_hotkey_mods': 'ctrl+alt',
      });
      expect(settings.showStageDisplay, isNull);
      expect(settings.showSourceFps, 60);
      expect(settings.showCountdownS, 3);
      expect(settings.showHotkeyMods, 'ctrl+alt');
      expect(
        const SettingsPatch(
          showStageDisplay: Change(null),
          showSourceFps: 30,
        ).toJson(),
        {'show_stage_display': null, 'show_source_fps': 30},
      );

      final info = ShowInfo.fromJson({
        'id': '01S',
        'plan': _map('show_plan.json'),
        'scenes': [
          {'scene': 'scene-1', 'available': true},
          {
            'scene': 'scene-4',
            'available': false,
            'reason': 'the window Docs is not open',
          },
        ],
        'recorded': true,
        'duration_us': 5000000,
      });
      expect(info.isAvailable('scene-1'), isTrue);
      expect(info.isAvailable('scene-4'), isFalse);
      expect(info.isAvailable('scene-9'), isTrue);
      expect(info.durationUs, 5000000);

      final state = ShowState.fromJson({
        'show': 3,
        'id': '01S',
        'state': 'live',
        'scene': 'scene-4',
        'scene_index': 1,
        'scenes': 4,
        'scene_kind': 'window',
        'stage': 'hidden',
        'activate_pid': 812,
        'elapsed_ms': 2500,
        'scene_elapsed_ms': 400,
        'sources': [
          {
            'angle': 'a1',
            'label': 'Editor',
            'fps': 59.5,
            'dropped': 0,
            'ok': true,
          },
        ],
        'annotations': 0,
        'notes': 'show the build',
        'next_scene': 'Diagram',
        'hotkeys_failed': <String>[],
      });
      expect(state.state, ShowPhase.live);
      expect(state.stage, StageVisibility.hidden);
      expect(state.isLive, isTrue);
      expect(state.activatePid, 812);
      expect(state.sources.single.fps, 59.5);

      final event = CoreEvent.fromWire('show.state', {'state': null});
      expect(event, isA<ShowStateChanged>().having((e) => e.state, 's', null));
      expect(
        CoreEvent.fromWire('library.changed', {
          'reason': 'show_recorded',
          'id': '01S',
        }),
        isA<LibraryChanged>().having(
          (e) => e.reason,
          'reason',
          LibraryChangeReason.showRecorded,
        ),
      );
      final grid = AnglesInfo.fromJson({
        'angles': [
          {
            'angle': 'a1',
            'label': 'Editor',
            'rect': {'x': 0, 'y': 0, 'width': 480, 'height': 270},
          },
        ],
        'width': 960,
        'height': 540,
      });
      expect(grid.angles.single.width, 480);
      expect(CaptureKind.fromWire('show'), CaptureKind.show);
      expect(
        CoreErrorCode.fromWire('source_unavailable'),
        CoreErrorCode.sourceUnavailable,
      );
      expect(showoffAbiVersion, 7);
      expect(const AddScenesCommand(ids: ['01A']).toJson(), {
        'op': 'add_scenes',
        'ids': ['01A'],
      });
    });
  });
}
