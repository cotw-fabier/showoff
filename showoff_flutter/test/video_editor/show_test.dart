import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_flutter/features/video_editor/angle_viewer.dart';
import 'package:showoff_flutter/features/video_editor/timeline_layout.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_controller.dart';

import 'support.dart';

AngleRef? refOf(VideoCommand c) => switch (c) {
  SwitchAngleCommand(:final to) => to,
  CutCommand(:final to) => to,
  _ => null,
};

String? angleOf(AngleRef? r) => r is AngleRefAngle ? r.angle : null;
String? sceneOf(AngleRef? r) => r is AngleRefScene ? r.scene : null;

void main() {
  testWidgets('a show opens with the angle viewer, labels and keys', (
    tester,
  ) async {
    final rig = await openShow(tester);
    expect(rig.doc.isShow, isTrue);
    expect(find.byKey(AngleViewer.viewerKey), findsOneWidget);
    expect(rig.ops, contains('video.angles_attach'));
    final tiles = rig.c.angleTiles;
    expect(
      [for (final t in tiles) t.label],
      ['Screen', 'Editor', 'Title slide', 'Demo clip'],
    );
    expect([for (final t in tiles) t.key], [1, 2, 3, 4]);
    for (final t in tiles) {
      expect(find.byKey(AngleViewer.tileKey(t)), findsOneWidget);
    }
    // The angle on show at the playhead is lit; program clips are labelled
    // with their scene.
    expect(rig.c.currentAngle?.angle, rig.angleId('Screen'));
    expect(
      [for (final c in rig.program) rig.c.clipLabel(c)],
      ['Screen', 'Title slide', 'Editor', 'Screen'],
    );
    await rig.seek(7000000);
    expect(rig.c.currentAngle?.angle, rig.angleId('Editor'));
    await rig.seek(4000000);
    expect(rig.c.currentAngle?.scene, rig.sceneId('Title slide'));
    // Edit Plan in the toolbar, the show keys in the status line.
    expect(find.text('Edit Plan'), findsOneWidget);
    expect(find.text('cut (playing) or switch (paused)'), findsOneWidget);
    expect(find.text('1–9'), findsWidgets);
    expect(find.text('Cursor'), findsOneWidget);
  });

  testWidgets('paused, a digit switches the clip under the playhead', (
    tester,
  ) async {
    final rig = await openShow(tester);
    await rig.seek(1000000);
    final length = rig.doc.durationUs;
    final p = rig.program;
    await rig.key(LogicalKeyboardKey.digit2);
    final cmd = rig.commands.last as SwitchAngleCommand;
    expect(cmd.clip, p[0].id);
    expect(angleOf(cmd.to), rig.angleId('Editor'));
    expect(rig.c.currentAngle?.angle, rig.angleId('Editor'));
    expect(rig.doc.durationUs, length);
    // A slide by its key.
    await rig.seek(7000000);
    await rig.key(LogicalKeyboardKey.digit3);
    final slide = rig.commands.last as SwitchAngleCommand;
    expect(slide.clip, p[2].id);
    expect(sceneOf(slide.to), rig.sceneId('Title slide'));
    // The same angle again sends nothing.
    final n = rig.commands.length;
    await rig.seek(10000000);
    await rig.key(LogicalKeyboardKey.digit1);
    expect(rig.commands.length, n);
    // A key no scene has.
    await rig.key(LogicalKeyboardKey.digit9);
    expect(rig.c.notice, contains('key 9'));
  });

  testWidgets('playing, a digit cuts at the playhead', (tester) async {
    final rig = await openShow(tester);
    await rig.seek(1000000);
    await rig.c.play();
    await tester.pump(const Duration(milliseconds: 300));
    await rig.key(LogicalKeyboardKey.digit2);
    final cut = rig.commands.whereType<CutCommand>().last;
    expect(angleOf(cut.to), rig.angleId('Editor'));
    expect(cut.atUs, greaterThanOrEqualTo(1000000));
    expect(rig.program.length, 5);
    expect(cut.atUs, lessThan(3000000));
    await rig.c.pause();
    await rig.settle();
  });

  testWidgets('a click on an angle switches to it', (tester) async {
    final rig = await openShow(tester);
    await rig.seek(4000000);
    final editor = rig.c.angleTiles.firstWhere(
      (t) => t.angle == rig.angleId('Editor'),
    );
    await rig.click(tester.getCenter(find.byKey(AngleViewer.tileKey(editor))));
    final cmd = rig.commands.last as SwitchAngleCommand;
    expect(cmd.clip, rig.program[1].id);
    expect(angleOf(cmd.to), rig.angleId('Editor'));
    // A slide chip.
    final clip = rig.c.angleTiles.firstWhere(
      (t) => t.scene == rig.sceneId('Demo clip'),
    );
    await rig.seek(1000000);
    await rig.click(tester.getCenter(find.byKey(AngleViewer.tileKey(clip))));
    expect(sceneOf(refOf(rig.commands.last)), rig.sceneId('Demo clip'));
  });

  testWidgets('a cut line dragged rolls the edit in one undo step', (
    tester,
  ) async {
    final rig = await openShow(tester);
    final length = rig.doc.durationUs;
    final left = rig.program[1].id;
    final before = rig.commands.length;
    await rig.drag(
      rig.timeline(6000000, row: RowKind.video),
      rig.timeline(7000000, row: RowKind.video),
    );
    final rolls = rig.commands.skip(before).whereType<RollCommand>().toList();
    expect(rolls, isNotEmpty);
    expect(rolls.every((r) => r.clip == left), isTrue);
    expect(rig.program[1].endUs, rolls.last.edgeUs);
    expect(rolls.last.edgeUs, closeTo(7000000, 120000));
    expect(rig.ops.last, 'video.end_gesture');
    expect(rig.doc.durationUs, length);
    expect(rig.c.activeCutUs, isNull);
  });

  testWidgets('⌥[ and ⌥] roll the nearest cut by a frame', (tester) async {
    final rig = await openShow(tester);
    await rig.seek(5500000);
    final left = rig.program[1].id;
    await rig.alt(
      LogicalKeyboardKey.bracketRight,
      physical: PhysicalKeyboardKey.bracketRight,
    );
    final r = rig.commands.last as RollCommand;
    expect(r.clip, left);
    expect(r.edgeUs, 6000000 + rig.c.frameUs);
    await rig.alt(
      LogicalKeyboardKey.bracketLeft,
      physical: PhysicalKeyboardKey.bracketLeft,
    );
    final back = rig.commands.last as RollCommand;
    expect(back.clip, left);
    expect(back.edgeUs, 6000000);
    expect(rig.program[1].endUs, 6000000);
  });

  testWidgets('⇧⌘P (and ⇧⌘R) open the plan', (tester) async {
    final rig = await openShow(tester);
    await rig.command(LogicalKeyboardKey.keyP, shift: true);
    final r = rig.core.uiRequests.last;
    expect(r.action, UiAction.showOpen);
    expect(r.args['id'], rig.item.id);
    await rig.command(LogicalKeyboardKey.keyR, shift: true);
    expect(rig.core.uiRequests.last.action, UiAction.showOpen);
  });

  testWidgets('the cursor page applies to every live angle', (tester) async {
    final rig = await openShow(tester);
    rig.c.showPage(InspectorPage.cursor);
    await rig.settle();
    expect(find.textContaining('every live angle'), findsOneWidget);
    expect(find.textContaining('Screen, Editor'), findsOneWidget);
    expect(find.textContaining('On show now: Screen'), findsOneWidget);
  });

  testWidgets('a recording has no angle viewer and its digits do nothing', (
    tester,
  ) async {
    final rig = await openEditor(tester);
    expect(find.byKey(AngleViewer.viewerKey), findsNothing);
    final n = rig.commands.length;
    await rig.key(LogicalKeyboardKey.digit2);
    expect(rig.commands.length, n);
    expect(rig.ops, isNot(contains('video.angles_attach')));
    expect(rig.layout.programCuts, isEmpty);
  });
}
