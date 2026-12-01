import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_controller.dart';

import 'support.dart';

// M6 in the video editor: objects drawn live over the screen say so in the
// inspector, and a laser's colour, width and trail are edited there.

AnnotObject _o(Map<String, Object?> json) => AnnotObject.fromJson({
  'id': 0,
  'in_us': 1000000,
  'out_us': 3000000,
  ...json,
});

final _laser = _o({
  'kind': 'laser',
  'points': [
    {'x': 100, 'y': 100, 't_us': 1000000},
    {'x': 160, 'y': 120, 't_us': 1016000},
    {'x': 220, 'y': 160, 't_us': 1033000},
  ],
  'color': '#ff3b30ff',
  'width': 12,
  'trail_ms': 400,
  'live': {
    'owner': {'window': 812},
  },
});

final _pen = _o({
  'kind': 'freehand',
  'points': [
    {'x': 40, 'y': 40},
    {'x': 90, 'y': 60},
  ],
  'live': {
    'owner': {'display': 1},
  },
});

final _arrow = _o({
  'kind': 'arrow',
  'from': {'x': 10, 'y': 10},
  'to': {'x': 60, 'y': 60},
});

void main() {
  testWidgets('drawn-live objects say so; a laser is restyled', (tester) async {
    final rig = await openEditor(tester);
    await rig.c.send(LiveTakeCommand([_laser, _pen, _arrow]));
    await rig.settle();
    final ids = [for (final o in rig.doc.annotations.objects) o.id];
    expect(ids, hasLength(3));
    final [laser, pen, arrow] = ids;
    await rig.seek(1500000);

    rig.c.annot!.select(laser);
    await rig.settle();
    expect(rig.c.page, InspectorPage.annotation);
    expect(find.text('Drawn'), findsOneWidget);
    expect(find.text('live, over a window'), findsOneWidget);
    expect(find.text('Trail'), findsOneWidget);
    expect(find.text('400 ms'), findsWidgets);

    await tester.tap(find.byKey(const ValueKey('swatch.#0a84ffff')));
    await rig.settle();
    final sent = rig.commands.last as AnnotCommand;
    expect(sent.command, isA<UpdateCommand>());
    var shape = rig.doc.annotations.object(laser)!.shape as LaserShape;
    expect(shape.color, AnnotColor.blue);

    await tester.tap(
      find.descendant(
        of: find.byKey(const ValueKey('inspector.laserWidth')),
        matching: find.text('18'),
      ),
    );
    await rig.settle();
    final trail = find.descendant(
      of: find.byKey(const ValueKey('inspector.laserTrail')),
      matching: find.text('1.5 s'),
    );
    await tester.ensureVisible(trail);
    await tester.pumpAndSettle();
    await tester.tap(trail);
    await rig.settle();
    final o = rig.doc.annotations.object(laser)!;
    shape = o.shape as LaserShape;
    expect(shape.width, 18);
    expect(shape.trailMs, 1500);
    expect(shape.color, AnnotColor.blue);
    // Restyling keeps its timing and its live origin, and is undoable.
    expect(o.drawnLive, isTrue);
    expect(o.inUs, 1000000);
    expect(o.outUs, 3000000);
    expect(shape.points, hasLength(3));
    expect(find.text('1.5 s'), findsWidgets);
    await rig.c.undo();
    await rig.settle();
    expect(
      (rig.doc.annotations.object(laser)!.shape as LaserShape).trailMs,
      400,
    );

    rig.c.annot!.select(pen);
    await rig.settle();
    expect(find.text('live, on display 1'), findsOneWidget);
    expect(find.byKey(const ValueKey('inspector.laserColor')), findsNothing);

    rig.c.annot!.select(arrow);
    await rig.settle();
    expect(find.text('Drawn'), findsNothing);
    expect(find.byKey(const ValueKey('inspector.laserTrail')), findsNothing);
  });
}
