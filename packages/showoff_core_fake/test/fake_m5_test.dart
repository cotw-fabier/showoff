import 'dart:convert';
import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:test/test.dart';

// The fake's show timeline against `-3`'s samples: the take builds what
// `show.json` holds (program, audio, media offsets, angles, scenes), and
// the angle commands keep their promises.

final _samples = Directory(
  '../../rust/crates/showoff-timeline/tests/samples',
).absolute.path;

Map<String, Object?> _map(String name) =>
    (jsonDecode(File('$_samples/$name').readAsStringSync()) as Map)
        .cast<String, Object?>();

String _clip(VideoClip c) =>
    '${c.media} ${c.startUs} ${c.sourceInUs}-${c.sourceOutUs}'
    '${c.hold ? ' hold' : ''} ${c.scene ?? ''}';

void main() {
  final take = ShowTake.fromJson(_map('show_take.json'));
  final sample = VideoDocument.fromJson(_map('show.json'));
  final (built, _) = applyVideoCommand(
    freshShowDocument(take.plan),
    ShowTakeCommand(take),
  );

  test('the take builds the program of show.json', () {
    expect(built.program.map(_clip), sample.program.map(_clip));
    expect(built.isShow, isTrue);
    expect(built.durationUs, sample.durationUs);
  });

  test('media offsets, angles, scenes and audio match show.json', () {
    for (final m in sample.media) {
      expect(built.mediaOf(m.id)?.showOffsetUs, m.showOffsetUs, reason: m.id);
      expect(built.mediaOf(m.id)?.instanceOf, m.instanceOf, reason: m.id);
      expect(built.mediaOf(m.id)?.angle, m.angle, reason: m.id);
    }
    expect(
      built.angles.map((a) => '${a.id} ${a.media} ${a.label} ${a.scenes}'),
      sample.angles.map((a) => '${a.id} ${a.media} ${a.label} ${a.scenes}'),
    );
    expect(
      built.scenes.map(
        (s) => '${s.id} ${s.key} ${s.kind} ${s.media} ${s.angle}',
      ),
      sample.scenes.map(
        (s) => '${s.id} ${s.key} ${s.kind} ${s.media} ${s.angle}',
      ),
    );
    String audio(VideoDocument d) => [
      for (final t in d.audioTracks)
        '${t.role} ${t.clips.map(_clip).join(',')}',
    ].join(' | ');
    expect(audio(built), audio(sample));
    expect(built.markers.single.tUs, 12000000);
    final annotations = [
      for (final o in built.annotations.objects)
        '${o.media} ${o.inUs} ${o.outUs}',
    ];
    expect(annotations, [
      for (final o in sample.annotations.objects)
        '${o.media} ${o.inUs} ${o.outUs}',
    ]);
  });

  test('switch keeps the span, cut adds a cut, roll keeps the length', () {
    final first = built.program.first;
    final (switched, _) = applyVideoCommand(
      built,
      SwitchAngleCommand(clip: first.id, to: const AngleRef.angle('a2')),
    );
    final now = switched.program.first;
    expect(
      (now.id, now.startUs, now.endUs),
      (first.id, first.startUs, first.endUs),
    );
    expect(now.media, 'src-2');
    // Show time 0 is before src-2's first frame: the head is clamped.
    expect(now.sourceInUs, 0);
    final (same, _) = applyVideoCommand(
      switched,
      SwitchAngleCommand(clip: first.id, to: const AngleRef.angle('a2')),
    );
    expect(identical(same, switched), isTrue);

    final (cut, _) = applyVideoCommand(
      built,
      const CutCommand(atUs: 5000000, to: AngleRef.angle('a3')),
    );
    expect(cut.program, hasLength(built.program.length + 1));
    expect(cut.durationUs, built.durationUs);
    final right = cut.program.firstWhere((c) => c.startUs == 5000000);
    expect(right.media, 'src-3');
    expect(right.sourceInUs + 10000, 5000000);

    final (rolled, _) = applyVideoCommand(
      built,
      RollCommand(clip: first.id, edgeUs: 2500000),
    );
    expect(rolled.clip(first.id)!.endUs, 2500000);
    expect(rolled.durationUs, built.durationUs);
    final next = rolled.program[1];
    expect(next.startUs, 2500000);
    expect(next.sourceInUs + 8000, 2500000);
    // Clamped: the live clip cannot start before its source 0.
    final (clamped, _) = applyVideoCommand(
      built,
      RollCommand(clip: first.id, edgeUs: 1),
    );
    expect(clamped.program[1].sourceInUs, greaterThanOrEqualTo(0));

    final (toSlide, _) = applyVideoCommand(
      built,
      SwitchAngleCommand(
        clip: built.program[1].id,
        to: const AngleRef.scene('scene-1'),
      ),
    );
    final slide = toSlide.program[1];
    expect(toSlide.mediaOf(slide.media)!.root, 'm-title');
    expect(slide.sourceInUs, 3000000); // its show time
    expect(slide.scene, 'scene-1');
  });

  test('angle commands are refused outside a show', () {
    final doc = freshStoryboardDocument(const []);
    expect(
      () => applyVideoCommand(doc, const RollCommand(clip: 1, edgeUs: 1)),
      throwsA(isA<CoreException>()),
    );
  });
}
