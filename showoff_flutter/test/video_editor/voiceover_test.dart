import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/features/video_editor/voiceover_panel.dart';

import 'support.dart';

Future<void> optionR(Rig rig, {bool shift = false}) => rig.alt(
  LogicalKeyboardKey.keyR,
  physical: PhysicalKeyboardKey.keyR,
  shift: shift,
);

void main() {
  testWidgets('⌥R records from the playhead after the pre-roll; Space '
      'places the take', (tester) async {
    final rig = await openEditor(tester);
    await rig.seek(4000000);
    await optionR(rig);
    expect(find.byKey(VoiceoverPanel.areaKey), findsOneWidget);
    final v = rig.core.voice!;
    expect(v.atUs, 4000000);
    expect(v.outUs, isNull);
    expect(rig.c.voice!.state, VoicePhase.preroll);
    expect(find.textContaining('Pre-roll'), findsWidgets);
    expect(find.textContaining('headphones'), findsOneWidget);
    rig.core.advanceVoice(const Duration(milliseconds: 3000));
    await rig.settle();
    expect(rig.c.voice!.state, VoicePhase.recording);
    expect(find.byKey(VoiceoverPanel.meterKey), findsOneWidget);
    expect(rig.c.takeSpan, isNotNull);
    expect(rig.c.takeSpan!.$1, 4000000);
    // Editing keys do nothing during a take.
    await rig.command(LogicalKeyboardKey.keyB);
    expect(rig.commands, isEmpty);
    await rig.key(LogicalKeyboardKey.space);
    expect(rig.core.voice, isNull);
    expect(rig.c.recordingVoice, isFalse);
    final take = rig.doc.voiceTrack!.clips.single;
    expect(take.startUs, 4000000);
    expect(take.durationUs, 1000000);
    expect(rig.layout.voiceRow!.track, isNotNull);
    expect(rig.c.canUndo, isTrue);
    await rig.command(LogicalKeyboardKey.keyZ);
    expect(rig.doc.voiceTrack?.clips ?? const [], isEmpty);
  });

  testWidgets('Esc cancels a take; nothing is placed', (tester) async {
    final rig = await openEditor(tester);
    await optionR(rig);
    rig.core.advanceVoice(const Duration(seconds: 3));
    await rig.settle();
    await rig.key(LogicalKeyboardKey.escape);
    expect(rig.core.voice, isNull);
    expect(rig.doc.voiceTrack, isNull);
    expect(rig.closed, 0);
    expect(rig.c.notice, contains('cancelled'));
  });

  testWidgets('I and O with nothing selected make the range; the take '
      'stops at O by itself', (tester) async {
    final rig = await openEditor(tester);
    await rig.seek(5000000);
    await rig.key(LogicalKeyboardKey.keyI);
    await rig.seek(8000000);
    await rig.key(LogicalKeyboardKey.keyO);
    expect((rig.c.rangeInUs, rig.c.rangeOutUs), (5000000, 8000000));
    expect(rig.commands, isEmpty);
    await optionR(rig);
    final v = rig.core.voice!;
    expect((v.atUs, v.outUs), (5000000, 8000000));
    rig.core.advanceVoice(const Duration(seconds: 6));
    await rig.settle();
    expect(rig.c.recordingVoice, isFalse);
    final take = rig.doc.voiceTrack!.clips.single;
    expect((take.startUs, take.endUs), (5000000, 8000000));
    // ⌥I and ⌥O clear the range.
    await rig.option(PhysicalKeyboardKey.keyI);
    await rig.option(PhysicalKeyboardKey.keyO);
    expect((rig.c.rangeInUs, rig.c.rangeOutUs), (null, null));
  });

  testWidgets('⇧⌥R changes the pre-roll, kept as the setting', (tester) async {
    final rig = await openEditor(tester);
    expect(rig.c.prerollMs, 2000);
    await optionR(rig, shift: true);
    expect(rig.c.prerollMs, 3000);
    expect((await rig.core.getSettings()).voicePrerollMs, 3000);
    expect(find.byKey(VoiceoverPanel.areaKey), findsOneWidget);
    await optionR(rig);
    expect(rig.core.voice!.playheadUs, 0);
    await rig.key(LogicalKeyboardKey.escape);
  });

  testWidgets('without the microphone permission it says so', (tester) async {
    final core = FakeCore()..microphone = Permission.denied;
    final rig = await openEditor(tester, core: core);
    await optionR(rig);
    expect(rig.c.recordingVoice, isFalse);
    expect(rig.c.noticeIsError, isTrue);
    expect(rig.c.notice, contains('Microphone permission'));
  });

  testWidgets('⌥V opens and closes the panel; Esc closes it too', (
    tester,
  ) async {
    final rig = await openEditor(tester);
    await rig.alt(LogicalKeyboardKey.keyV, physical: PhysicalKeyboardKey.keyV);
    expect(find.byKey(VoiceoverPanel.areaKey), findsOneWidget);
    expect(find.text('⇧⌥R'), findsOneWidget);
    await rig.alt(LogicalKeyboardKey.keyV, physical: PhysicalKeyboardKey.keyV);
    expect(find.byKey(VoiceoverPanel.areaKey), findsNothing);
    await rig.alt(LogicalKeyboardKey.keyV, physical: PhysicalKeyboardKey.keyV);
    await rig.key(LogicalKeyboardKey.escape);
    expect(find.byKey(VoiceoverPanel.areaKey), findsNothing);
    expect(rig.closed, 0);
  });

  test('the level meter maps -60 to 0 dBFS', () {
    expect(LevelMeter.fraction(null), 0);
    expect(LevelMeter.fraction(-60), 0);
    expect(LevelMeter.fraction(-30), 0.5);
    expect(LevelMeter.fraction(3), 1);
  });
}
