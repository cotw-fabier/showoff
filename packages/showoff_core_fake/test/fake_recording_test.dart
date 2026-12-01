import 'dart:async';
import 'dart:io';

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

  test(
    'a recording ticks, announcing levels and its state each second',
    () async {
      final started = await core.recordStart(const CaptureTarget.display(1));
      expect(started.phase, RecordingPhase.recording);
      expect(started.widthPx, 3024);
      expect(started.systemAudio, isTrue, reason: 'the setting is on');
      expect(started.mic.enabled, isFalse, reason: 'the setting is off');
      expect(started.clicks, isTrue);
      expect(started.keys, isFalse);
      expect(
        File(
          '${core.settings.libraryDir}/${started.id}.showoff/recording.mp4',
        ).existsSync(),
        isTrue,
        reason: 'the bundle is made at record.start',
      );
      await settle();
      events.clear();

      for (var i = 0; i < 20; i++) {
        core.advanceRecording(const Duration(milliseconds: 100));
      }
      await settle();
      final levels = events.whereType<RecordLevels>().toList();
      expect(levels, hasLength(20));
      expect(levels.first.systemDbfs, isNotNull);
      expect(levels.first.micDbfs, isNull);
      final states = events.whereType<RecordStateChanged>().toList();
      expect(states.map((e) => e.state!.elapsedMs), [1000, 2000]);
      expect(core.recording!.bytes, greaterThan(0));

      await core.recordPause();
      core.advanceRecording(const Duration(seconds: 5));
      expect(core.recording!.elapsedMs, 2000, reason: 'pauses are left out');
      await core.recordResume();
      core.advanceRecording(const Duration(milliseconds: 500));
      expect(core.recording!.elapsedMs, 2500);

      final item = await core.recordStop();
      expect(item.durationMs, 2500);
      expect(item.widthPx, 3024);
      expect(core.items.first.id, item.id);
    },
  );

  test('a countdown runs down before anything is recorded', () async {
    await core.setSettings(const SettingsPatch(recordCountdownS: 3));
    final started = await core.recordStart(const CaptureTarget.display(1));
    expect(started.phase, RecordingPhase.countdown);
    expect(started.countdownMs, 3000);
    await expectLater(
      core.recordMarker(),
      _fails(CoreErrorCode.invalidArgument),
    );

    core.advanceRecording(const Duration(milliseconds: 1500));
    expect(core.recording!.countdownMs, 1500);
    expect(core.recording!.elapsedMs, 0);
    core.advanceRecording(const Duration(milliseconds: 2000));
    expect(core.recording!.phase, RecordingPhase.recording);
    expect(core.recording!.countdownMs, isNull);
    expect(core.recording!.elapsedMs, 500);

    // The option overrides the setting.
    await core.recordDiscard();
    final now = await core.recordStart(
      const CaptureTarget.display(1),
      countdownS: 0,
    );
    expect(now.phase, RecordingPhase.recording);
  });

  test(
    'stop saves, copies, announces, and follows save_after_capture',
    () async {
      await core.setSettings(const SettingsPatch(saveAfterCapture: true));
      final started = await core.recordStart(
        const CaptureTarget.region(1, CoreRect(x: 0, y: 0, w: 400, h: 300)),
      );
      core.advanceRecording(const Duration(seconds: 3));
      final marker = await core.recordMarker();
      expect(marker, 3000);
      await settle();
      events.clear();

      final item = await core.recordStop();
      await settle();
      expect(item.id, started.id);
      expect(item.title, 'Region recording 400 × 300');
      expect(item.markers, [3000]);
      expect(item.tracks!.input, isTrue);
      expect(core.clipboard, [item.id]);
      expect(events.map((e) => e.runtimeType), [
        RecordStateChanged,
        LibraryChanged,
        RecordFinished,
        RecordStateChanged,
      ]);
      expect(
        (events.first as RecordStateChanged).state!.phase,
        RecordingPhase.stopping,
      );
      final finished = events.whereType<RecordFinished>().single;
      expect(finished.copied, isTrue);
      expect(finished.savedPath, endsWith('.mp4'));
      expect(File(finished.savedPath!).existsSync(), isTrue);
      expect((events.last as RecordStateChanged).state, isNull);
    },
  );

  test('a recording that ends on its own is saved with the reason', () async {
    await core.recordStart(const CaptureTarget.window(100));
    core.advanceRecording(const Duration(seconds: 1));
    final item = core.endRecording(RecordEndReason.windowClosed);
    await settle();
    expect(item.title, 'Safari: Flutter documentation');
    expect(
      events.whereType<RecordFinished>().single.reason,
      RecordEndReason.windowClosed,
    );
    expect(await core.recordStatus(), isNull);
    expect(() => core.endRecording(RecordEndReason.diskLow), throwsA(anything));
  });

  test(
    'a start that cannot happen says why, as a reply and an event',
    () async {
      core.diskFull = true;
      await expectLater(
        core.recordStart(const CaptureTarget.display(1)),
        _fails(CoreErrorCode.diskFull),
      );
      core.diskFull = false;
      core.screenRecording = Permission.denied;
      await expectLater(
        core.recordStart(const CaptureTarget.display(1)),
        _fails(CoreErrorCode.permissionDenied),
      );
      core.screenRecording = Permission.granted;
      await expectLater(
        core.recordStart(const CaptureTarget.window(7)),
        _fails(CoreErrorCode.notFound),
      );
      await settle();
      expect(events.whereType<RecordFailed>().map((e) => e.code), [
        CoreErrorCode.diskFull,
        CoreErrorCode.permissionDenied,
        CoreErrorCode.notFound,
      ]);
      expect(core.items, isEmpty);
    },
  );

  test('without Input Monitoring only the cursor is recorded; without the '
      'Microphone permission no mic', () async {
    core
      ..inputMonitoring = Permission.denied
      ..microphone = Permission.denied;
    await core.setSettings(
      const SettingsPatch(recordKeys: true, recordMic: true),
    );
    final state = await core.recordStart(const CaptureTarget.display(1));
    expect(state.clicks, isFalse);
    expect(state.keys, isFalse);
    expect(state.mic.enabled, isFalse);
    await expectLater(
      core.recordSetMic(enabled: true),
      _fails(CoreErrorCode.permissionDenied),
    );
  });

  test('the mic follows the default, or a chosen device, mid-take', () async {
    await core.setSettings(const SettingsPatch(recordMic: true));
    final state = await core.recordStart(const CaptureTarget.display(1));
    expect(state.mic.enabled, isTrue);
    expect(state.mic.deviceName, 'MacBook Pro Microphone');

    final usb = core.audioInputs.last;
    final switched = await core.recordSetMic(device: Change(usb.id));
    expect(switched.mic.device, usb.id);
    expect(switched.mic.deviceName, 'USB Microphone');
    final back = await core.recordSetMic(device: const Change(null));
    expect(back.mic.deviceName, 'MacBook Pro Microphone');
    await expectLater(
      core.recordSetMic(device: const Change('gone')),
      _fails(CoreErrorCode.notFound),
    );
    final off = await core.recordSetMic(enabled: false);
    expect(off.mic.enabled, isFalse);
    final item = await core.recordStop();
    expect(item.tracks!.mic, isTrue, reason: 'it was on for part of it');
  });

  test('restart discards and starts again with the same options', () async {
    final first = await core.recordStart(
      const CaptureTarget.display(1),
      systemAudio: false,
    );
    core.advanceRecording(const Duration(seconds: 2));
    final again = await core.recordRestart();
    expect(again.id, isNot(first.id));
    expect(again.systemAudio, isFalse);
    expect(again.elapsedMs, 0);
    expect(
      Directory('${core.settings.libraryDir}/${first.id}.showoff').existsSync(),
      isFalse,
    );
    await expectLater(
      core.recordStart(const CaptureTarget.display(1)),
      _fails(CoreErrorCode.busy),
    );
  });

  test('recovered recordings are announced and acknowledged', () async {
    final item = core.addRecovered(durationMs: 0);
    await settle();
    expect(item.recovered, isTrue);
    expect(item.kind, CaptureKind.video);
    expect(item.durationMs, 0);
    expect(
      events.whereType<LibraryChanged>().single.reason,
      LibraryChangeReason.recovered,
    );
    events.clear();

    final acked = await core.libraryAckRecovered(item.id);
    expect(acked.recovered, isFalse);
    expect((await core.libraryGet(item.id)).recovered, isFalse);
    await core.libraryAckRecovered(item.id);
    await settle();
    expect(events.whereType<LibraryChanged>().map((e) => e.reason), [
      LibraryChangeReason.updated,
    ], reason: 'the second ack changes nothing');
  });

  test('audio devices change and are announced', () async {
    final before = await core.audioDevices();
    expect(before.where((d) => d.isDefault), hasLength(1));
    core.setAudioInputs([
      const AudioDevice(id: 'usb', name: 'USB', isDefault: true, channels: 2),
    ]);
    await settle();
    expect(
      events.whereType<AudioDevicesChanged>().single.inputs.single.id,
      'usb',
    );
    expect((await core.audioDevices()).single.name, 'USB');
  });

  test('a video exports as an MP4 and opens in the default app', () async {
    final video = core.addItem(title: 'Clip', kind: CaptureKind.video);
    final result = await core.export(
      ExportRequest(id: video.id, destination: ExportDestination.file),
    );
    expect(result.path, endsWith('.mp4'));
    await core.libraryOpen(video.id);
    expect(core.opened, [video.id]);
  });

  test('with timers a recording keeps time by itself', () async {
    final timed = FakeCore(recordTimers: true);
    addTearDown(timed.close);
    final levels = timed.events
        .where((e) => e is RecordLevels)
        .take(3)
        .toList();
    await timed.recordStart(const CaptureTarget.display(1));
    expect(await levels.timeout(const Duration(seconds: 2)), hasLength(3));
    expect(timed.recording!.elapsedMs, greaterThan(0));
    await timed.recordDiscard();
  });
}
