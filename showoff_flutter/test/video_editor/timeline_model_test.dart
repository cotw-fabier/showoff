import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_flutter/features/video_editor/timeline_layout.dart';
import 'package:showoff_flutter/features/video_editor/timeline_model.dart';

import 'support.dart';

/// `-3`'s checked-in sample: 5.0 to 6.0 s of source cut out and the rest at
/// 2x; an arrow from 1 to 4 s, a text from 7 s; auto zoom keys; markers at
/// 3.2 and 9.5 s.
VideoDocument sample() => VideoDocument.fromJson(
  (jsonDecode(
    File('../rust/crates/showoff-timeline/tests/samples/document.json')
        .readAsStringSync(),
  ) as Map).cast(),
);

void main() {
  test('time map through a cut and a 2x clip', () {
    final d = sample();
    final m = d.timeMap;
    expect(m.clips.map((c) => c.id), [4, 7]);
    expect(m.toSource(2000000), 2000000);
    expect(m.toSource(6000000), 8000000);
    expect(m.toTimeline(5500000), isEmpty); // cut away
    expect(m.toTimeline(8000000), [6000000]);
    expect(m.spans(1000000, 4000000), [(1000000, 4000000)]);
    // The text from 7 s to the end shows from 5.5 s on the timeline.
    expect(m.spans(7000000, null), [(5500000, d.durationUs)]);
    expect(m.firstTimeline(5500000), 5000000);
  });

  test('camera and key evaluation follow showoff-annot (cubic eases)', () {
    final d = sample();
    // Before the first key, the first key's view.
    expect(d.cameraAt(0).w, 3440);
    // Halfway from 2.0 to 2.6 s with ease_in_out: halfway.
    final mid = d.cameraAt(2300000);
    expect(mid.w, closeTo((3440 + 1720) / 2, 0.5));
    // Hold from 2.6 to 4.0 s.
    expect(d.cameraAt(3000000).w, 1720);
    final arrow = d.annotation(10)!;
    final opacity = arrow.keys[AnnotProp.opacity]!;
    // ease_out at u = 0.5: 1 - 0.5^3.
    expect(keyValueAt(opacity, 1150000, 1), closeTo(0.875, 1e-9));
    expect(keyValueAt(opacity, 2000000, 1), 1);
    expect(keyValueAt(const [], 0, 0.7), 0.7);
    expect(annotKeyTimes(arrow), [1000000, 1300000, 3700000, 4000000]);
    expect(annotLabel(d.annotation(11)!), 'Click Save');
    expect(annotLabel(arrow), 'Arrow');
  });

  test('edit points include clip edges and markers on the timeline', () {
    final d = sample();
    // Marker 9.5 s source is 6.75 s on the timeline.
    expect(d.editPoints, containsAll([0, 5000000, 3200000, 6750000]));
  });

  test('layout rows and hit testing', () {
    final d = sample();
    final l = TimelineLayout(
      doc: d,
      width: 1116,
      pxPerSecond: 100,
      scrollUs: 0,
    );
    // The simple view: one video row, annotations, camera, system and mic.
    expect(l.rows.map((r) => r.label), [
      'Video',
      'Annotations',
      'Camera',
      'System audio',
      'Microphone',
      'Voice',
    ]);
    final video = l.row(RowKind.video)!;
    final y = TimelineLayout.ruler + video.top + video.height / 2;
    expect(l.hitAt(Offset(l.x(2000000), y)), isA<ClipHit>());
    final edge = l.hitAt(Offset(l.x(5000000) - 2, y)) as ClipHit;
    expect((edge.clip.id, edge.part), (4, SpanPart.end));
    final start = l.hitAt(Offset(l.x(5000000) + 2, y)) as ClipHit;
    expect((start.clip.id, start.part), (7, SpanPart.start));
    expect(l.hitAt(Offset(l.x(1000000), 5)), isA<RulerHit>());
    final marker = l.hitAt(Offset(l.x(6750000), 5));
    expect(marker, isA<MarkerHit>());
    expect((marker as MarkerHit).marker.label, 'Saved');
    final cam = l.row(RowKind.camera)!;
    final camHit = l.hitAt(
      Offset(l.x(2600000), TimelineLayout.ruler + cam.top + cam.height / 2),
    );
    expect((camHit as CameraKeyHit).key.tUs, 2600000);
    // The camera key at 9 s source shows at 6.5 s.
    expect(l.cameraKeyTimes.last.$2, 6500000);
    final bars = l.segments;
    expect(bars.map((s) => (s.annot.id, s.startUs, s.endUs)), [
      (10, 1000000, 4000000),
      (11, 5500000, d.durationUs),
    ]);
    final bar = l.segmentRect(bars.first);
    final key = l.hitAt(Offset(l.x(1300000), bar.center.dy)) as AnnotHit;
    expect(key.keyUs, 1300000);
    final out = l.hitAt(Offset(bar.right - 2, bar.center.dy)) as AnnotHit;
    expect(out.part, SpanPart.end);
    final header = l.hitAt(
      Offset(
        TimelineLayout.header - 18,
        TimelineLayout.ruler + l.rows[3].top + 12,
      ),
    );
    expect((header as HeaderHit).mute, isTrue);
    // The advanced view shows every track.
    final adv = TimelineLayout(
      doc: d,
      width: 1116,
      pxPerSecond: 100,
      scrollUs: 0,
      advanced: true,
    );
    expect(adv.rows.where((r) => r.kind == RowKind.audio).length, 3);
    expect(adv.voiceRow!.track, isNull);
  });

  test('timecodes', () {
    expect(formatTimecode(0), '0:00.00');
    expect(formatTimecode(61230000), '1:01.23');
    expect(formatTimecode(3723000000, hundredths: false), '1:02:03');
    expect(formatTimecode(-500000), '-0:00.50');
  });

  test('a show: program cuts, the nearest one, and roll limits', () {
    final d = showDocument();
    expect(d.isShow, isTrue);
    final cuts = d.programCuts;
    expect([for (final c in cuts) c.atUs], [3000000, 6000000, 9000000]);
    expect(
      [for (final c in cuts) (c.left.id, c.right.id)],
      [(10, 11), (11, 12), (12, 13)],
    );
    expect(d.nearestCut(4400000)!.atUs, 3000000);
    expect(d.nearestCut(4600000)!.atUs, 6000000);
    expect(d.nearestCut(20000000)!.atUs, 9000000);
    final c = cuts[1];
    // A roll stays inside both clips, a frame from their far ends.
    expect(c.clampRoll(6500000), 6500000);
    expect(c.clampRoll(1000000, minUs: 16667), 3016667);
    expect(c.clampRoll(99000000, minUs: 16667), 8983333);
    // Live media fitted into the output: the 1280×800 window is pillarboxed.
    final r = d.mediaRect('m2');
    expect(r.h, 1080);
    expect(r.w, closeTo(1728, 0.01));
    expect(d.sourceRect.w, 1920);
  });

  test('a show\'s cut lines are hit before the trim handles', () {
    final d = showDocument();
    final l = TimelineLayout(
      doc: d,
      width: 1316,
      pxPerSecond: 100,
      scrollUs: 0,
      cuts: true,
    );
    final row = l.programRow!;
    final y = TimelineLayout.ruler + row.top + row.height / 2;
    final hit = l.hitAt(Offset(l.x(6000000) + 2, y));
    expect(hit, isA<CutHit>());
    expect((hit as CutHit).cut.left.id, 11);
    // Inside a clip it is still the clip.
    expect(l.hitAt(Offset(l.x(4500000), y)), isA<ClipHit>());
    // The first clip's start is no cut: a trim handle.
    final start = l.hitAt(Offset(l.x(0) + 2, y));
    expect(start, isA<ClipHit>());
    expect((start as ClipHit).part, SpanPart.start);
    // Without cuts (not a show) the edge is a trim handle.
    final plain = TimelineLayout(
      doc: d,
      width: 1316,
      pxPerSecond: 100,
      scrollUs: 0,
    );
    expect(plain.hitAt(Offset(plain.x(6000000) + 2, y)), isA<ClipHit>());
  });
}
