import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/features/editor/editor_screen.dart';
import 'package:showoff_flutter/features/editor/editor_tools.dart';
import 'package:showoff_flutter/features/video_editor/timeline_layout.dart';
import 'package:showoff_flutter/features/video_editor/timeline_model.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_controller.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_screen.dart';
import 'package:showoff_flutter/ui/controls.dart';

import 'support.dart';

String timecode(WidgetTester tester) =>
    tester.widget<Text>(find.byKey(VideoEditorScreen.timecodeKey)).data!;

List<VideoClip> primaryClips(Rig rig) => rig.doc.primaryVideo!.clips;

void main() {
  testWidgets('opens the recording with its texture, timecode and lanes', (
    tester,
  ) async {
    final textures = FakeTextures(7);
    final rig = await openEditor(tester, textures: textures);
    expect(rig.ops.first, 'video.open');
    expect(rig.ops, contains('video.attach_texture'));
    expect(find.byType(Texture), findsOneWidget);
    expect(timecode(tester), '0:00.00 / 0:30.00');
    expect(rig.layout.rows.map((r) => r.kind), [
      RowKind.video,
      RowKind.annotations,
      RowKind.camera,
      RowKind.audio,
      RowKind.audio,
    ]);
    expect(rig.layout.rows[3].label, 'System audio');
    // The voice lane waits for a first take.
    expect(rig.layout.rows.last.label, 'Voice');
    expect(rig.layout.rows.last.track, isNull);
    expect(rig.c.canUndo, isFalse);
    // Waveforms and the filmstrip are asked for once the session is open.
    expect(rig.c.peaks, isNotEmpty);
    expect(rig.c.filmstrip, isNotEmpty);
  });

  testWidgets('without a texture the preview says so', (tester) async {
    final rig = await openEditor(tester, textures: FakeTextures());
    expect(find.byType(Texture), findsNothing);
    expect(find.textContaining('No video preview'), findsOneWidget);
    expect(rig.ops, isNot(contains('video.attach_texture')));
  });

  testWidgets('a still is refused', (tester) async {
    final core = FakeCore();
    final still = core.addItem();
    await pumpWindowFor(tester, core, still.id);
    expect(find.textContaining('Only recordings'), findsOneWidget);
  });

  group('transport', () {
    testWidgets('Space plays and pauses, the playhead follows the core', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.key(LogicalKeyboardKey.space);
      expect(rig.c.playing, isTrue);
      rig.core.advanceVideo(const Duration(seconds: 2));
      await rig.settle();
      expect(rig.c.playheadUs, greaterThan(1900000));
      expect(timecode(tester), startsWith('0:02'));
      await rig.key(LogicalKeyboardKey.space);
      expect(rig.c.playing, isFalse);
    });

    testWidgets('J K L shuttle, faster on each press', (tester) async {
      final rig = await openEditor(tester);
      await rig.seek(10000000);
      await rig.key(LogicalKeyboardKey.keyL);
      expect(rig.c.rate, 1);
      await rig.key(LogicalKeyboardKey.keyL);
      expect(rig.c.rate, 2);
      await rig.key(LogicalKeyboardKey.keyL);
      expect(rig.c.rate, 4);
      expect(find.text('▶ 4×'), findsOneWidget);
      await rig.key(LogicalKeyboardKey.keyK);
      expect(rig.c.playing, isFalse);
      await rig.key(LogicalKeyboardKey.keyJ);
      expect(rig.c.rate, -1);
      await rig.key(LogicalKeyboardKey.keyJ);
      expect(rig.c.rate, -2);
      await rig.key(LogicalKeyboardKey.keyK);
    });

    testWidgets('arrows step frames and seconds, Home and End, edit points', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.key(LogicalKeyboardKey.arrowRight);
      expect(rig.c.playheadUs, fakeFrameUs);
      await rig.key(LogicalKeyboardKey.arrowRight, shift: true);
      expect(rig.c.playheadUs, fakeFrameUs + 1000000);
      await rig.key(LogicalKeyboardKey.arrowLeft);
      expect(rig.c.playheadUs, 1000000);
      await rig.key(LogicalKeyboardKey.end);
      expect(rig.c.playheadUs, greaterThan(29900000));
      await rig.key(LogicalKeyboardKey.home);
      expect(rig.c.playheadUs, 0);
      // ↓ jumps to the next edit point: the end of the clip here.
      await rig.seek(5000000);
      await rig.command(LogicalKeyboardKey.keyB);
      await rig.seek(0);
      await rig.key(LogicalKeyboardKey.arrowDown);
      expect(rig.c.playheadUs, 5000000);
      await rig.key(LogicalKeyboardKey.arrowUp);
      expect(rig.c.playheadUs, 0);
    });

    testWidgets('a click on the ruler seeks, a drag scrubs', (tester) async {
      final rig = await openEditor(tester);
      await rig.click(rig.timeline(10000000));
      expect((rig.c.playheadUs - 10000000).abs(), lessThan(200000));
      await rig.drag(rig.timeline(10000000), rig.timeline(20000000));
      expect((rig.c.playheadUs - 20000000).abs(), lessThan(200000));
      final seeks = [
        for (final call in rig.core.videoCalls)
          if (call.op == 'video.seek') call,
      ];
      expect(seeks.length, greaterThan(2));
    });
  });

  group('timeline edits', () {
    testWidgets('⌘B splits at the playhead; ⌘Z and ⇧⌘Z', (tester) async {
      final rig = await openEditor(tester);
      await rig.seek(12000000);
      await rig.command(LogicalKeyboardKey.keyB);
      expect(rig.commands.last, isA<SplitCommand>());
      expect(primaryClips(rig).length, 2);
      expect(primaryClips(rig).first.endUs, 12000000);
      // Linked: the audio is split too.
      expect(rig.doc.audioTracks.first.clips.length, 2);
      expect(rig.c.canUndo, isTrue);
      await rig.command(LogicalKeyboardKey.keyZ);
      expect(primaryClips(rig).length, 1);
      await rig.command(LogicalKeyboardKey.keyZ, shift: true);
      expect(primaryClips(rig).length, 2);
    });

    testWidgets('click selects a clip; ⇧⌫ closes the gap, ⌫ leaves it', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.seek(10000000);
      await rig.command(LogicalKeyboardKey.keyB);
      await rig.seek(20000000);
      await rig.command(LogicalKeyboardKey.keyB);
      expect(primaryClips(rig).length, 3);
      await rig.click(rig.timeline(15000000, row: RowKind.video));
      expect(rig.c.focusClip, primaryClips(rig)[1].id);
      // The linked audio clip is selected with it.
      expect(rig.c.selectedClips.length, 2);
      await rig.key(LogicalKeyboardKey.backspace, shift: true);
      final ripple = rig.commands.last as DeleteClipsCommand;
      expect(ripple.ripple, isTrue);
      expect(rig.doc.durationUs, 20000000);
      await rig.click(rig.timeline(15000000, row: RowKind.video));
      await rig.key(LogicalKeyboardKey.backspace);
      expect((rig.commands.last as DeleteClipsCommand).ripple, isFalse);
      expect(primaryClips(rig).length, 1);
      expect(rig.doc.durationUs, 10000000);
    });

    testWidgets('Q and W trim the clip under the playhead (ripple)', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.seek(4000000);
      await rig.key(LogicalKeyboardKey.keyQ);
      final q = rig.commands.last as TrimCommand;
      expect((q.edge, q.toUs, q.ripple), (ClipEdge.start, 4000000, true));
      expect(rig.doc.durationUs, 26000000);
      expect(primaryClips(rig).first.sourceInUs, 4000000);
      expect(rig.c.playheadUs, 0);
      await rig.seek(20000000);
      await rig.key(LogicalKeyboardKey.keyW);
      final w = rig.commands.last as TrimCommand;
      expect(w.edge, ClipEdge.end);
      expect(rig.doc.durationUs, 20000000);
    });

    testWidgets('dragging a trim handle is one undo step', (tester) async {
      final rig = await openEditor(tester);
      final clip = primaryClips(rig).first;
      await rig.click(rig.timeline(15000000, row: RowKind.video));
      final edge = rig.timeline(clip.endUs, row: RowKind.video, dy: 0);
      await rig.drag(
        edge.translate(-2, 0),
        rig.timeline(24000000, row: RowKind.video),
      );
      final trims = rig.core.videoCalls.where(
        (c) => c.op == 'video.apply' && c.command is TrimCommand,
      );
      expect(trims, isNotEmpty);
      expect(trims.map((c) => c.gesture).toSet().length, 1);
      expect(trims.first.gesture, isNotNull);
      expect(rig.ops.last, 'video.end_gesture');
      expect((rig.doc.durationUs - 24000000).abs(), lessThan(300000));
      await rig.command(LogicalKeyboardKey.keyZ);
      expect(rig.doc.durationUs, 30000000);
    });

    testWidgets('dragging a clip moves it; refused overlaps say so', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.seek(10000000);
      await rig.command(LogicalKeyboardKey.keyB);
      await rig.seek(20000000);
      await rig.command(LogicalKeyboardKey.keyB);
      // Leave a gap after the first clip, then move the last one into it.
      await rig.click(rig.timeline(15000000, row: RowKind.video));
      await rig.key(LogicalKeyboardKey.backspace);
      await rig.drag(
        rig.timeline(25000000, row: RowKind.video),
        rig.timeline(15000000, row: RowKind.video),
      );
      final moves = rig.commands.whereType<MoveClipCommand>();
      expect(moves, isNotEmpty);
      expect(primaryClips(rig).last.startUs, lessThan(20000000));
      expect(primaryClips(rig).last.startUs, greaterThanOrEqualTo(10000000));
      // Linked audio followed.
      expect(
        rig.doc.audioTracks.first.clips.last.startUs,
        primaryClips(rig).last.startUs,
      );
    });

    testWidgets('⌘R sets the speed with a digit', (tester) async {
      final rig = await openEditor(tester);
      await rig.seek(1000000);
      await rig.command(LogicalKeyboardKey.keyR);
      expect(find.text('Speed'), findsOneWidget);
      await rig.key(LogicalKeyboardKey.digit6); // 2×
      final speed = rig.commands.last as SpeedCommand;
      expect(speed.speed, 2);
      expect(rig.doc.durationUs, 15000000);
    });

    testWidgets('M adds a marker at the playhead, ⇧M removes it', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.seek(3000000);
      await rig.key(LogicalKeyboardKey.keyM);
      expect(rig.doc.markers.map((m) => m.tUs), [3000000]);
      await rig.key(LogicalKeyboardKey.keyM, shift: true);
      expect(rig.doc.markers, isEmpty);
    });

    testWidgets('the advanced view shows link ids and ⌥ edits one clip', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.key(LogicalKeyboardKey.keyA, shift: true);
      expect(rig.c.advanced, isTrue);
      await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
      await rig.click(rig.timeline(15000000, row: RowKind.audio));
      await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
      expect(rig.c.selectedClips.length, 1);
      await rig.key(LogicalKeyboardKey.backspace);
      final del = rig.commands.last as DeleteClipsCommand;
      expect(del.linked, isFalse);
      expect(rig.doc.audioTracks.first.clips, isEmpty);
      expect(primaryClips(rig).length, 1);
    });

    testWidgets('a click on a mute button mutes the track', (tester) async {
      final rig = await openEditor(tester);
      final row = rig.layout.row(RowKind.audio)!;
      await rig.click(
        rig.timelineOrigin +
            Offset(
              TimelineLayout.header - 18,
              TimelineLayout.ruler + row.top + 12,
            ),
      );
      expect(rig.commands.last, isA<TrackCommand>());
      expect(rig.doc.audioTracks.first.muted, isTrue);
    });

    testWidgets('⌘+ ⌘- ⌘0 zoom the timeline', (tester) async {
      final rig = await openEditor(tester);
      final fit = rig.c.pxPerSecond;
      await rig.command(LogicalKeyboardKey.equal);
      expect(rig.c.pxPerSecond, closeTo(fit * 1.5, 0.01));
      await rig.command(LogicalKeyboardKey.minus);
      await rig.command(LogicalKeyboardKey.minus);
      expect(rig.c.pxPerSecond, lessThan(fit));
      await rig.command(LogicalKeyboardKey.digit0);
      expect(rig.c.pxPerSecond, closeTo(fit, 0.01));
    });
  });

  group('annotations', () {
    testWidgets('a drawn rectangle shows from the playhead; I and O retime', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.seek(5000000);
      await rig.key(LogicalKeyboardKey.keyR);
      expect(rig.c.annot!.tool, EditorTool.rectangle);
      await rig.drag(rig.preview(40, 40), rig.preview(160, 120));
      final add = rig.commands.firstWhere(
        (c) => c is AnnotCommand && c.command is AddCommand,
      ) as AnnotCommand;
      expect(add.inUs, 5000000);
      expect(add.outUs, 5000000 + VideoEditorController.newAnnotUs);
      final o = rig.doc.annotations.objects.single;
      expect(rig.c.selectedAnnot, o.id);
      expect(rig.layout.segments.single.startUs, 5000000);
      expect(rig.c.page, InspectorPage.annotation);
      // One undo step for the whole drag.
      await rig.seek(6000000);
      await rig.key(LogicalKeyboardKey.keyI);
      expect(rig.doc.annotation(o.id)!.inUs, 6000000);
      await rig.seek(7000000);
      await rig.key(LogicalKeyboardKey.keyO);
      expect(rig.doc.annotation(o.id)!.outUs, 7000000);
      await rig.option(PhysicalKeyboardKey.keyO);
      expect(rig.doc.annotation(o.id)!.outUs, isNull);
      await rig.option(PhysicalKeyboardKey.keyI);
      expect(rig.doc.annotation(o.id)!.inUs, isNull);
    });

    testWidgets('⇧K keys every property; ⌫ deletes the selected key', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.seek(2000000);
      await rig.key(LogicalKeyboardKey.keyR);
      await rig.drag(rig.preview(40, 40), rig.preview(160, 120));
      final id = rig.c.selectedAnnot!;
      await rig.key(LogicalKeyboardKey.keyK, shift: true);
      final keys = rig.doc.annotation(id)!.keys;
      expect(keys.keys.toSet(), AnnotProp.all.toSet());
      expect(keys[AnnotProp.opacity]!.single.tUs, 2000000);
      expect(rig.c.selectedAnnotKey, 2000000);
      await rig.key(LogicalKeyboardKey.backspace);
      expect(rig.doc.annotation(id)!.keys, isEmpty);
      // The object is still there; ⌫ again deletes it.
      await rig.key(LogicalKeyboardKey.backspace);
      expect(rig.doc.annotations.objects, isEmpty);
    });

    testWidgets('a value typed in the inspector becomes a key', (tester) async {
      final rig = await openEditor(tester);
      await rig.seek(2000000);
      await rig.key(LogicalKeyboardKey.keyR);
      await rig.drag(rig.preview(40, 40), rig.preview(160, 120));
      final id = rig.c.selectedAnnot!;
      final field = find.descendant(
        of: find.bySemanticsLabel('Opacity at the playhead'),
        matching: find.byType(EditableText),
      );
      await tester.enterText(field, '0.5');
      await tester.testTextInput.receiveAction(TextInputAction.done);
      await rig.settle();
      final k = rig.doc.annotation(id)!.keys[AnnotProp.opacity]!.single;
      expect((k.tUs, k.value), (2000000, 0.5));
    });

    testWidgets('dragging an annotation bar end retimes it', (tester) async {
      final rig = await openEditor(tester);
      await rig.seek(5000000);
      await rig.key(LogicalKeyboardKey.keyR);
      await rig.drag(rig.preview(40, 40), rig.preview(160, 120));
      final id = rig.c.selectedAnnot!;
      final seg = rig.layout.segments.single;
      final r = rig.layout.segmentRect(seg);
      final end = rig.timelineOrigin + Offset(r.right - 2, r.center.dy);
      await rig.drag(end, end + Offset(4e6 / rig.layout.usPerPx, 0));
      expect(rig.commands.last, isA<AnnotTimeCommand>());
      expect(
        (rig.doc.annotation(id)!.outUs! - 13000000).abs(),
        lessThan(300000),
      );
    });

    testWidgets('tool keys: ⇧L line, ⇧O ellipse, L shuttles', (tester) async {
      final rig = await openEditor(tester);
      await rig.key(LogicalKeyboardKey.keyL, shift: true);
      expect(rig.c.annot!.tool, EditorTool.line);
      await rig.key(LogicalKeyboardKey.keyO, shift: true);
      expect(rig.c.annot!.tool, EditorTool.ellipse);
      await rig.key(LogicalKeyboardKey.keyV);
      expect(rig.c.annot!.tool, EditorTool.select);
      await rig.key(LogicalKeyboardKey.keyL);
      expect(rig.c.playing, isTrue);
      await rig.key(LogicalKeyboardKey.keyK);
    });

    testWidgets('an object outside its in and out is not hit', (tester) async {
      final rig = await openEditor(tester);
      await rig.seek(5000000);
      await rig.key(LogicalKeyboardKey.keyR);
      await rig.drag(rig.preview(40, 40), rig.preview(160, 120));
      await rig.key(LogicalKeyboardKey.keyV);
      await rig.key(LogicalKeyboardKey.escape);
      expect(rig.c.selectedAnnot, isNull);
      await rig.click(rig.preview(100, 40));
      expect(rig.c.selectedAnnot, isNotNull);
      await rig.key(LogicalKeyboardKey.escape);
      await rig.seek(20000000);
      await rig.click(rig.preview(100, 40));
      expect(rig.c.selectedAnnot, isNull);
    });
  });

  group('reused still editor', () {
    testWidgets('T types a text over the picture', (tester) async {
      final rig = await openEditor(tester);
      await rig.seek(3000000);
      await rig.key(LogicalKeyboardKey.keyT);
      await rig.click(rig.preview(60, 60));
      final field = find.descendant(
        of: find.byKey(EditorScreen.textFieldKey),
        matching: find.byType(EditableText),
      );
      expect(field, findsOneWidget);
      await tester.enterText(field, 'Hello');
      await tester.sendKeyEvent(LogicalKeyboardKey.enter);
      await rig.settle();
      final o = rig.doc.annotations.objects.single;
      expect((o.shape as TextShape).text, 'Hello');
      expect(o.inUs, 3000000);
      expect(annotLabel(o), 'Hello');
    });

    testWidgets('a style change restyles the selection', (tester) async {
      final rig = await openEditor(tester);
      await rig.key(LogicalKeyboardKey.keyR);
      await rig.drag(rig.preview(40, 40), rig.preview(160, 120));
      expect(find.byType(EditorStyleBar), findsOneWidget);
      await tester.tap(find.bySemanticsLabel('Colour #0a84ff'));
      await rig.settle();
      final shape = rig.doc.annotations.objects.single.shape as RectangleShape;
      expect(shape.stroke.color, AnnotColor.blue);
      // Arrows nudge the selection instead of stepping frames.
      final before = rig.c.playheadUs;
      await rig.key(LogicalKeyboardKey.arrowRight);
      expect(rig.c.playheadUs, before);
      final moved = rig.doc.annotations.objects.single.shape as RectangleShape;
      expect(moved.rect.x, shape.rect.x + 1);
    });

    testWidgets('the selection frame hides while playing', (tester) async {
      final rig = await openEditor(tester);
      await rig.key(LogicalKeyboardKey.keyR);
      await rig.drag(rig.preview(40, 40), rig.preview(160, 120));
      expect(rig.c.annot!.selectedBounds, isNotNull);
      await rig.key(LogicalKeyboardKey.space);
      expect(rig.c.annot!.selectedBounds, isNull);
      await rig.key(LogicalKeyboardKey.space);
      expect(rig.c.annot!.selectedBounds, isNotNull);
    });
  });

  group('camera', () {
    testWidgets('⇧C crops the whole recording with a drag', (tester) async {
      final rig = await openEditor(tester);
      await rig.key(LogicalKeyboardKey.keyC, shift: true);
      expect(rig.c.cameraTool, isTrue);
      expect(rig.c.page, InspectorPage.camera);
      await rig.drag(rig.preview(20, 20), rig.preview(220, 170));
      final base = rig.commands.last as CameraBaseCommand;
      expect(base.rect.w, closeTo(200, 2));
      expect(rig.doc.camera.base.w, closeTo(200, 2));
      expect(rig.doc.outputWidthPx, closeTo(200, 2));
      await rig.key(LogicalKeyboardKey.enter);
      expect(rig.c.cameraTool, isFalse);
    });

    testWidgets('⌥K adds a key; the camera tool then edits the key', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.seek(4000000);
      await rig.option(PhysicalKeyboardKey.keyK);
      expect(rig.doc.camera.keys.single.tUs, 4000000);
      expect(rig.c.selectedCameraKey, 4000000);
      await rig.key(LogicalKeyboardKey.keyC, shift: true);
      await rig.drag(rig.preview(40, 40), rig.preview(200, 100));
      final key = rig.commands.last as CameraKeyCommand;
      expect(key.tUs, 4000000);
      // The key keeps the output's aspect (320 x 200).
      expect(key.rect!.w / key.rect!.h, closeTo(1.6, 0.02));
      await rig.key(LogicalKeyboardKey.escape);
      // ⌫ removes the selected key.
      rig.c.selectedCameraKey = 4000000;
      await rig.key(LogicalKeyboardKey.backspace);
      expect(rig.doc.camera.keys, isEmpty);
    });

    testWidgets('Z makes auto zoom keys, ⇧Z clears them', (tester) async {
      final rig = await openEditor(tester);
      await rig.key(LogicalKeyboardKey.keyZ);
      expect(rig.commands.last, isA<AutoZoomCommand>());
      expect(rig.doc.camera.keys.where((k) => k.auto), isNotEmpty);
      expect(find.textContaining('Auto zoom:'), findsOneWidget);
      await rig.key(LogicalKeyboardKey.keyZ, shift: true);
      expect(rig.doc.camera.keys.where((k) => k.auto), isEmpty);
    });

    testWidgets('a camera key dragged on the lane moves in time', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.seek(4000000);
      await rig.option(PhysicalKeyboardKey.keyK);
      await rig.drag(
        rig.timeline(4000000, row: RowKind.camera),
        rig.timeline(8000000, row: RowKind.camera),
      );
      final k = rig.doc.camera.keys.single;
      expect((k.tUs - 8000000).abs(), lessThan(300000));
      expect(k.auto, isFalse);
    });
  });

  group('cursor and inspector', () {
    testWidgets('⌥1 to ⌥4 show the pages; the cursor page sends settings', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.option(PhysicalKeyboardKey.digit4);
      expect(rig.c.page, InspectorPage.cursor);
      expect(find.text('Click rings'), findsOneWidget);
      final rings = find.ancestor(
        of: find.text('Click rings'),
        matching: find.byType(Row),
      );
      await tester.tap(
        find.descendant(of: rings.first, matching: find.byType(Switch)),
      );
      await rig.settle();
      final cmd = rig.commands.last as CursorCommand;
      expect(cmd.clickRings, isFalse);
      expect(rig.doc.cursor.clickRings, isFalse);
      await rig.option(PhysicalKeyboardKey.digit3);
      expect(rig.c.page, InspectorPage.camera);
      await rig.option(PhysicalKeyboardKey.digit1);
      expect(rig.c.page, InspectorPage.clip);
    });

    testWidgets('without capture geometry the cursor page says why', (
      tester,
    ) async {
      final core = FakeCore()..cursorGeometry = false;
      final rig = await openEditor(tester, core: core);
      await rig.option(PhysicalKeyboardKey.digit4);
      expect(find.textContaining('Cursor effects are off'), findsOneWidget);
    });
  });

  group('export and closing', () {
    testWidgets('⌘E opens the export panel, ⇧⌘E queues the last preset', (
      tester,
    ) async {
      final rig = await openEditor(tester);
      await rig.command(LogicalKeyboardKey.keyE);
      expect(rig.exports, 1);
      await rig.command(LogicalKeyboardKey.keyE, shift: true);
      expect(rig.core.jobs.single.presetId, 'mp4-source');
      expect(find.textContaining('Export queued'), findsOneWidget);
    });

    testWidgets('Esc steps back, then closes; closing ends the session', (
      tester,
    ) async {
      final textures = FakeTextures(9);
      final rig = await openEditor(tester, textures: textures);
      await rig.key(LogicalKeyboardKey.keyR);
      await rig.key(LogicalKeyboardKey.escape);
      expect(rig.c.annot!.tool, EditorTool.select);
      expect(rig.closed, 0);
      await rig.key(LogicalKeyboardKey.escape);
      expect(rig.closed, 1);
      await rig.command(LogicalKeyboardKey.keyW);
      expect(rig.closed, 2);
      await tester.pumpWidget(const SizedBox());
      await tester.pump(const Duration(milliseconds: 50));
      expect(rig.ops.last, 'video.close');
      expect(textures.disposed, [9]);
    });

    testWidgets('a deleted recording ends the editor', (tester) async {
      final rig = await openEditor(tester);
      await rig.core.libraryDelete(rig.item.id);
      await rig.settle();
      expect(find.textContaining('was deleted'), findsOneWidget);
    });

    testWidgets('revert is one undoable step', (tester) async {
      final rig = await openEditor(tester);
      await rig.seek(5000000);
      await rig.command(LogicalKeyboardKey.keyB);
      await rig.tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
      await rig.command(LogicalKeyboardKey.keyR);
      await rig.tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
      expect(primaryClips(rig).length, 1);
      await rig.command(LogicalKeyboardKey.keyZ);
      expect(primaryClips(rig).length, 2);
    });
  });

  testWidgets('every action shows its key', (tester) async {
    await openEditor(tester);
    for (final keys in [
      '⌘Z', '⇧⌘Z', 'Z', '⌘E', '⇧⌘E', '⇧C', '⌘B', 'Q', 'W', '⇧⌫', 'M', //
      '⇧A',
      '⌥⌘R',
      '⌥⌘E',
      '⌥V',
      '⇧⌘L',
      '⌘I',
      '⇧L',
      '⇧O',
      'V',
      'A',
      'R',
      'P',
      'T',
      'C',
      'N', //
      'H', 'S', 'B', 'X', '⌥1', '⌥2', '⌥3', '⌥4',
    ]) {
      final shown =
          find.text(keys).evaluate().isNotEmpty ||
          find
              .byWidgetPredicate(
                (w) =>
                    w is ShowOffTooltip && w.entries.any((e) => e.$2 == keys),
              )
              .evaluate()
              .isNotEmpty;
      expect(shown, isTrue, reason: '$keys is not shown');
    }
    for (final tip in [
      'Space',
      'J',
      'L',
      '←',
      '→',
      'Home',
      'End',
      '⌘0',
      '⌘+',
      '⌘-',
    ]) {
      expect(
        find.byWidgetPredicate(
          (w) => w is ShowOffTooltip && w.entries.any((e) => e.$2 == tip),
        ),
        findsWidgets,
        reason: tip,
      );
    }
  });
}

Future<void> pumpWindowFor(
  WidgetTester tester,
  FakeCore core,
  String id,
) async {
  await pumpVideoWindow(tester, core, VideoEditorScreen(id: id));
}
