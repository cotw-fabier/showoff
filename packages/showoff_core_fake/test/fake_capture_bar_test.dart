// Wave 20261202082141: the editor after a capture, the pointer, and the
// microphone meter, on the fake.

import 'dart:async';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:test/test.dart';

Matcher _fails(CoreErrorCode code) =>
    throwsA(isA<CoreException>().having((e) => e.code, 'code', code));

void main() {
  late FakeCore core;
  late List<CoreEvent> events;
  late StreamSubscription<CoreEvent> sub;

  setUp(() {
    core = FakeCore();
    events = [];
    sub = core.events.listen(events.add);
  });
  tearDown(() async {
    await sub.cancel();
    await core.close();
  });

  Future<void> settle() => Future<void>.delayed(Duration.zero);

  test('a capture asks for the editor when edit resolves true', () async {
    await core.take(const CaptureTarget.display(1));
    await settle();
    expect(events.whereType<UiRequested>(), isEmpty);
    expect(events.whereType<CaptureFinished>().single.openedEditor, isFalse);

    events.clear();
    final item = await core.take(const CaptureTarget.display(1), edit: true);
    await settle();
    final finished = events.whereType<CaptureFinished>().single;
    expect(finished.openedEditor, isTrue);
    final open = events.whereType<UiRequested>().single;
    expect(open.action, UiAction.editorOpen);
    expect(open.args, {'id': item.id});
    expect(events.indexOf(finished), lessThan(events.indexOf(open)));

    await core.setSettings(
      const SettingsPatch(openEditorAfterStill: true, stillCursor: true),
    );
    events.clear();
    await core.take(const CaptureTarget.display(1));
    await core.take(const CaptureTarget.display(1), edit: false, cursor: false);
    await settle();
    expect(events.whereType<UiRequested>(), hasLength(1));
    expect(core.stillCursors, [false, false, true, false]);
  });

  test(
    'a recording asks for the editor and keeps its pointer choice',
    () async {
      await core.recordStart(
        const CaptureTarget.display(1),
        countdownS: 0,
        cursor: false,
        edit: true,
      );
      core.advanceRecording(const Duration(seconds: 1));
      final item = await core.recordStop();
      await settle();
      expect(events.whereType<RecordFinished>().single.openedEditor, isTrue);
      expect(events.whereType<UiRequested>().single.args, {'id': item.id});
      expect(core.recordingCursors[item.id], isFalse);

      events.clear();
      await core.recordStart(const CaptureTarget.display(1), countdownS: 0);
      final plain = await core.recordStop();
      await settle();
      expect(events.whereType<RecordFinished>().single.openedEditor, isFalse);
      expect(events.whereType<UiRequested>(), isEmpty);
      expect(core.recordingCursors[plain.id], isTrue);
    },
  );

  test('the meter opens once, sends a level, and closes at start', () async {
    await core.recordMeter(on: true);
    await core.recordMeter(on: true);
    await settle();
    expect(core.meterOn, isTrue);
    expect(core.meterOpens, 1);
    expect(events.whereType<RecordLevels>().single.micDbfs, isNotNull);
    await core.recordMeter(on: false);
    expect(core.meterOn, isFalse);

    await core.recordMeter(on: true);
    await core.recordStart(const CaptureTarget.display(1), countdownS: 0);
    expect(core.meterOn, isFalse);
    await core.recordMeter(on: true);
    expect(core.meterOn, isFalse, reason: 'nothing opens while recording');
    await core.recordDiscard();

    core.microphone = Permission.denied;
    await expectLater(
      core.recordMeter(on: true),
      _fails(CoreErrorCode.permissionDenied),
    );
    expect(core.meterOn, isFalse);
    expect(core.meterOpens, 2);
  });
}
