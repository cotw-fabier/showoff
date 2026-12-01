import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/import_center.dart';
import 'package:showoff_flutter/features/video_editor/library_picker.dart';
import 'package:showoff_flutter/features/video_editor/slide_panel.dart';
import 'package:showoff_flutter/features/video_editor/slide_strip.dart';
import 'package:showoff_flutter/features/video_editor/timeline_layout.dart';
import 'package:showoff_flutter/features/video_editor/timeline_model.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_controller.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_screen.dart';
import 'package:showoff_flutter/ui/controls.dart';

import 'support.dart';

/// The start of a PNG: enough for its size to be read.
List<int> pngHeader(int w, int h) => [
  0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, //
  0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52, //
  w >> 24, (w >> 16) & 255, (w >> 8) & 255, w & 255, //
  h >> 24, (h >> 16) & 255, (h >> 8) & 255, h & 255, //
  8, 6, 0, 0, 0, 0, 0, 0, 0,
];

List<String> order(Rig rig) => [for (final s in rig.slides) s.media];

void main() {
  testWidgets('a storyboard opens with its slide strip and Slide page', (
    tester,
  ) async {
    final rig = await openStoryboard(tester);
    expect(rig.doc.isStoryboard, isTrue);
    expect(find.byKey(SlideStrip.areaKey), findsOneWidget);
    for (final s in rig.slides) {
      expect(find.byKey(SlideStrip.tileKey(s.id)), findsOneWidget);
    }
    expect(rig.c.page, InspectorPage.slide);
    expect(find.text('Slide'), findsOneWidget);
    expect(find.text('Cursor'), findsNothing);
    expect(find.text('Narrate'), findsOneWidget);
    expect(rig.layout.voiceRow, isNotNull);
    // The camera works in the output's pixels.
    expect(rig.doc.sourceRect.w, rig.doc.outputWidthPx);
  });

  testWidgets('⌥← and ⌥→ move the selected slide', (tester) async {
    final rig = await openStoryboard(tester);
    final before = order(rig);
    await rig.click(
      tester.getCenter(find.byKey(SlideStrip.tileKey(rig.slides.first.id))),
    );
    expect(rig.c.selectedSlide?.media, before.first);
    await rig.alt(LogicalKeyboardKey.arrowRight);
    final reorder = rig.commands.last as ReorderSlideCommand;
    expect(reorder.index, 1);
    expect(order(rig), [before[1], before[0], before[2]]);
    // The selection and the playhead follow the slide.
    expect(rig.c.selectedSlide?.media, before.first);
    expect(rig.c.playheadUs, rig.slides[1].startUs);
    await rig.alt(LogicalKeyboardKey.arrowLeft);
    expect(order(rig), before);
    await rig.command(LogicalKeyboardKey.keyZ);
    expect(order(rig), [before[1], before[0], before[2]]);
  });

  testWidgets('a slide dragged in the strip is reordered', (tester) async {
    final rig = await openStoryboard(tester);
    final before = order(rig);
    final first = find.byKey(SlideStrip.tileKey(rig.slides.first.id));
    final third = find.byKey(SlideStrip.tileKey(rig.slides.last.id));
    final g = await tester.startGesture(tester.getCenter(first));
    await tester.pump(kLongPressTimeout);
    final to = tester.getCenter(third) + const Offset(60, 0);
    for (var i = 1; i <= 10; i++) {
      await g.moveTo(Offset.lerp(tester.getCenter(first), to, i / 10)!);
      await tester.pump(const Duration(milliseconds: 16));
    }
    await g.up();
    await tester.pumpAndSettle();
    await rig.settle();
    expect(rig.commands.last, isA<ReorderSlideCommand>());
    expect(order(rig).last, before.first);
  });

  testWidgets('D types a length, F fills, ⌫ removes the slide', (tester) async {
    final rig = await openStoryboard(tester);
    final second = rig.slides[1];
    await rig.click(
      tester.getCenter(find.byKey(SlideStrip.tileKey(second.id))),
    );
    expect(rig.c.playheadUs, second.startUs);
    await rig.key(LogicalKeyboardKey.keyD);
    expect(rig.c.durationFocus.hasFocus, isTrue);
    await tester.enterText(find.byKey(const ValueKey('slide length')), '2.5');
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await rig.settle();
    final dur = rig.commands.last as SlideDurationCommand;
    expect((dur.clip, dur.durationUs), (second.id, 2500000));
    expect(rig.doc.clip(second.id)!.durationUs, 2500000);
    // The keys are the editor's again.
    await rig.key(LogicalKeyboardKey.keyF);
    expect(rig.commands.last, isA<ClipFillCommand>());
    expect(rig.doc.clip(second.id)!.fill, isTrue);
    expect(find.text('Fill: On'), findsOneWidget);
    await rig.key(LogicalKeyboardKey.backspace);
    expect(rig.commands.last, isA<RemoveSlideCommand>());
    expect(rig.slides, hasLength(2));
    expect(rig.slides.any((s) => s.id == second.id), isFalse);
  });

  testWidgets('⌥N edits the notes; ⌘Return saves them', (tester) async {
    final rig = await openStoryboard(tester);
    final first = rig.slides.first;
    await rig.click(tester.getCenter(find.byKey(SlideStrip.tileKey(first.id))));
    await rig.alt(LogicalKeyboardKey.keyN, physical: PhysicalKeyboardKey.keyN);
    expect(rig.c.notesFocus.hasFocus, isTrue);
    await tester.enterText(
      find.byKey(const ValueKey('slide notes')),
      'Say hello first.',
    );
    await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
    await rig.settle();
    final notes = rig.commands.last as ClipNotesCommand;
    expect((notes.clip, notes.notes), (first.id, 'Say hello first.'));
    expect(rig.doc.clip(first.id)!.notes, 'Say hello first.');
    expect(rig.c.notesFocus.hasFocus, isFalse);
  });

  testWidgets('the background: a swatch, or ⌥B and a colour', (tester) async {
    final rig = await openStoryboard(tester);
    final white = find.bySemanticsLabel('Background #ffffff');
    await tester.ensureVisible(white);
    await rig.settle();
    await rig.click(tester.getCenter(white));
    expect((rig.commands.last as BackgroundCommand).color, AnnotColor.white);
    expect(rig.doc.background, AnnotColor.white);
    await rig.alt(LogicalKeyboardKey.keyB, physical: PhysicalKeyboardKey.keyB);
    expect(rig.c.backgroundFocus.hasFocus, isTrue);
    await tester.enterText(
      find.byKey(const ValueKey('background colour')),
      '#336699',
    );
    await tester.testTextInput.receiveAction(TextInputAction.done);
    await rig.settle();
    expect(rig.doc.background, const AnnotColor(0x33, 0x66, 0x99));
  });

  testWidgets('⇧⌘L adds library items after the selected slide', (
    tester,
  ) async {
    final core = FakeCore();
    final extra = core.addItem(title: 'Diagram');
    final rig = await openStoryboard(tester, core: core);
    await rig.click(
      tester.getCenter(find.byKey(SlideStrip.tileKey(rig.slides.first.id))),
    );
    await rig.command(LogicalKeyboardKey.keyL, shift: true);
    expect(find.byType(LibraryPicker), findsOneWidget);
    // The storyboard itself is not offered.
    expect(find.byKey(LibraryPicker.tileKey(rig.item.id)), findsNothing);
    await tester.tap(find.byKey(LibraryPicker.tileKey(extra.id)));
    await tester.pump();
    expect(find.text('Add 1'), findsOneWidget);
    await tester.sendKeyEvent(LogicalKeyboardKey.enter);
    await rig.settle();
    await tester.pumpAndSettle();
    expect(find.byType(LibraryPicker), findsNothing);
    expect(rig.ops, contains('video.add_media'));
    expect(rig.slides, hasLength(4));
    expect(rig.doc.mediaLabel(rig.slides[1].media), isNot(''));
    expect(rig.slides[1].media, isNot(order(rig).first));
  });

  testWidgets('dropped files are imported into the storyboard', (tester) async {
    final rig = await openStoryboard(tester);
    final dir = Directory.systemTemp.createTempSync('showoff-drop-');
    addTearDown(() => dir.deleteSync(recursive: true));
    final png = File('${dir.path}/chart.png')
      ..writeAsBytesSync(pngHeader(64, 48));
    final bad = File('${dir.path}/notes.txt')..writeAsStringSync('x');
    rig.c.setDropHover(true);
    await rig.settle();
    expect(find.text('Drop to import and add as slides'), findsOneWidget);
    final done = rig.c.importFiles([png.path, bad.path]);
    await rig.settle();
    await done;
    await rig.settle();
    expect(rig.c.dropHover, isFalse);
    expect(rig.slides, hasLength(4));
    expect(rig.c.notice, contains('could not be'));
    expect(rig.c.notice, contains('notes.txt'));
  });

  testWidgets('a Finder drop on the window imports into this session', (
    tester,
  ) async {
    final rig = await openStoryboard(tester);
    final dir = Directory.systemTemp.createTempSync('showoff-drop-');
    addTearDown(() => dir.deleteSync(recursive: true));
    final png = File('${dir.path}/chart.png')
      ..writeAsBytesSync(pngHeader(64, 48));
    final center = ProviderScope.containerOf(
      tester.element(find.byType(SlideStrip)),
    ).read(importCenterProvider);
    final at = tester.getCenter(find.byKey(VideoEditorScreen.previewKey));
    final args = {
      'view': tester.view.viewId,
      'x': at.dx,
      'y': at.dy,
      'paths': [png.path],
    };
    await center.handleCall('dropEnter', args);
    await rig.settle();
    expect(rig.c.dropHover, isTrue);
    await center.handleCall('drop', args);
    await rig.settle();
    expect(rig.c.dropHover, isFalse);
    expect(rig.slides, hasLength(4));
  });

  testWidgets('⌘I asks for the open panel for this session', (tester) async {
    final rig = await openStoryboard(tester);
    await rig.command(LogicalKeyboardKey.keyI);
    final r = rig.core.uiRequests.last;
    expect(r.action, UiAction.importPick);
    expect(r.args['open_in'], rig.c.state!.session);
  });

  testWidgets('⇧⌘R opens the presenter for the storyboard', (tester) async {
    final rig = await openStoryboard(tester);
    await rig.command(LogicalKeyboardKey.keyR, shift: true);
    final r = rig.core.uiRequests.last;
    expect(r.action, UiAction.narrateOpen);
    expect(r.args['id'], rig.item.id);
  });

  testWidgets('a recording says Narrate needs a storyboard', (tester) async {
    final rig = await openEditor(tester);
    await rig.command(LogicalKeyboardKey.keyR, shift: true);
    expect(rig.core.uiRequests, isEmpty);
    expect(rig.c.notice, contains('storyboard'));
  });

  testWidgets('an annotation is drawn on the slide on show, in its pixels', (
    tester,
  ) async {
    final rig = await openStoryboard(tester);
    final second = rig.slides[1];
    await rig.seek(second.startUs + 1000000);
    expect(rig.c.currentMedia, second.media);
    final px = rig.doc.mediaPixels(second.media);
    await rig.key(LogicalKeyboardKey.keyR);
    await rig.drag(
      rig.preview(px.w * 0.2, px.h * 0.2),
      rig.preview(px.w * 0.5, px.h * 0.5),
    );
    final add = rig.commands.whereType<AnnotCommand>().first;
    expect(add.media, second.media);
    expect(add.inUs, 1000000);
    final o = rig.doc.annotations.objects.single;
    expect(o.media, second.media);
    final b = o.shape.estimatedBounds();
    expect(b.x, closeTo(px.w * 0.2, 8));
    expect(b.w, closeTo(px.w * 0.3, 8));
    expect(rig.c.visibleAnnotations.map((a) => a.id), [o.id]);
    // On the timeline it shows only over its own slide.
    final seg = rig.layout.segments.single;
    expect(seg.startUs, greaterThanOrEqualTo(second.startUs));
    expect(seg.endUs, lessThanOrEqualTo(second.endUs));
    // It is not drawn on another slide.
    await rig.seek(rig.slides.first.startUs + 1000000);
    expect(rig.c.visibleAnnotations, isEmpty);
  });

  testWidgets('a slide of another shape is fitted in the frame', (
    tester,
  ) async {
    final rig = await openStoryboard(tester);
    final d = rig.doc;
    final m = d.media.first;
    final r = d.mediaRect(m.id);
    final frame = d.sourceRect;
    expect(r.w, lessThanOrEqualTo(frame.w + 0.01));
    expect(r.h, lessThanOrEqualTo(frame.h + 0.01));
    expect(r.x + r.w / 2, closeTo(frame.w / 2, 0.01));
    final fill = d.mediaRect(m.id, fill: true);
    expect(fill.w, greaterThanOrEqualTo(frame.w - 0.01));
    expect(fill.h, greaterThanOrEqualTo(frame.h - 0.01));
  });

  test('slide lengths parse as seconds or m:ss', () {
    expect(parseSlideLength('5'), 5000000);
    expect(parseSlideLength('2.5 s'), 2500000);
    expect(parseSlideLength('1:05'), 65000000);
    expect(parseSlideLength('0'), isNull);
    expect(parseSlideLength('abc'), isNull);
  });

  testWidgets('a storyboard shows every one of its keys', (tester) async {
    await openStoryboard(tester);
    for (final keys in [
      '⇧⌘R', '⌥V', '⇧⌘L', '⌘I', 'F', 'D', '⌥←', '⌥→', '⌫', '⌥5', //
      '⌥⌘R',
    ]) {
      final shown =
          find.text(keys).evaluate().isNotEmpty ||
          find.textContaining(keys).evaluate().isNotEmpty ||
          find
              .byWidgetPredicate(
                (w) =>
                    w is ShowOffTooltip && w.entries.any((e) => e.$2 == keys),
              )
              .evaluate()
              .isNotEmpty;
      expect(shown, isTrue, reason: '$keys is not shown');
    }
  });

  test('time maps: identity for a storyboard camera, per media for slides', () {
    const map = TimeMap.identity();
    expect(map.toSource(1234), 1234);
    expect(map.toTimeline(99), [99]);
    expect(formatTimecode(2500000), '0:02.50');
  });
}
