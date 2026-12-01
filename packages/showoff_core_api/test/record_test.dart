// The recording contract's wire shapes (wave 20261130195709), decoded from
// JSON written the way the contract writes it.

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:test/test.dart';

const _state = {
  'id': 'cap-1',
  'state': 'paused',
  'target': {
    'kind': 'region',
    'display': 2,
    'rect': {'x': 10, 'y': 20, 'w': 300.5, 'h': 200},
  },
  'width_px': 601,
  'height_px': 400,
  'started_unix_ms': 1764500000000,
  'elapsed_ms': 4200,
  'mic': {'enabled': true, 'device': 'uid-1', 'device_name': 'USB'},
  'system_audio': true,
  'clicks': true,
  'keys': false,
  'markers': [1000, 3000],
  'bytes': 123456,
};

const _video = {
  'id': 'cap-1',
  'kind': 'video',
  'created_unix_ms': 1764500000000,
  'width_px': 601,
  'height_px': 400,
  'scale': 2.0,
  'title': 'Region recording',
  'source': {'kind': 'region', 'display': 2},
  'bundle_path': '/lib/cap-1.showoff',
  'media_path': '/lib/cap-1.showoff/recording.mp4',
  'source_path': '/lib/cap-1.showoff/recording.mp4',
  'thumb_path': '/lib/cap-1.showoff/thumb.png',
  'edited': false,
  'bytes': 99,
  'duration_ms': 4200,
  'recovered': true,
  'tracks': {'system_audio': true, 'mic': true, 'input': true},
  'markers': [1000, 3000],
};

void main() {
  test('the ABI is 6', () => expect(showoffAbiVersion, 6));

  test('the new error codes are known', () {
    expect(CoreErrorCode.fromWire('busy'), CoreErrorCode.busy);
    expect(CoreErrorCode.fromWire('disk_full'), CoreErrorCode.diskFull);
    expect(CoreErrorCode.fromWire('not_recording'), CoreErrorCode.notRecording);
  });

  test('RecordingState round-trips', () {
    final s = RecordingState.fromJson(_state);
    expect(s.phase, RecordingPhase.paused);
    expect(
      s.target,
      const CaptureTarget.region(2, CoreRect(x: 10, y: 20, w: 300.5, h: 200)),
    );
    expect(s.mic.deviceName, 'USB');
    expect(s.countdownMs, isNull);
    expect(s.markers, [1000, 3000]);
    expect(RecordingState.fromJson(s.toJson()).toJson(), s.toJson());
    expect(s.toJson().containsKey('countdown_ms'), isFalse);
  });

  test('targets decode from every kind', () {
    for (final t in const [
      CaptureTarget.display(1),
      CaptureTarget.window(9),
      CaptureTarget.lastRegion(),
    ]) {
      expect(CaptureTarget.fromJson(t.toJson()), t);
    }
  });

  test('a video item carries its video fields; a still defaults them', () {
    final v = CaptureItem.fromJson(_video);
    expect(v.durationMs, 4200);
    expect(v.recovered, isTrue);
    expect(v.tracks!.mic, isTrue);
    expect(v.markers, [1000, 3000]);
    expect(CaptureItem.fromJson(v.toJson()).toJson(), v.toJson());
    expect(v.copyWith(recovered: false).recovered, isFalse);
    expect(v.copyWith(recovered: false).durationMs, 4200);

    final still = Map<String, Object?>.of(_video)
      ..['kind'] = 'still'
      ..remove('duration_ms')
      ..remove('recovered')
      ..remove('tracks')
      ..remove('markers');
    final s = CaptureItem.fromJson(still);
    expect(s.recovered, isFalse);
    expect(s.durationMs, isNull);
    expect(s.tracks, isNull);
  });

  test('settings read the recording keys, and the defaults when absent', () {
    const base = {
      'primary_shortcut': 'cmd+shift+2',
      'copy_after_capture': true,
      'save_after_capture': false,
      'show_thumbnail': true,
      'still_format': 'png',
      'jpeg_quality': 90,
      'export_dir': '/e',
      'library_dir': '/l',
      'retention_days': null,
    };
    final d = Settings.fromJson(base);
    expect(d.recordCodec, RecordCodec.hevc);
    expect(d.recordFps, 60);
    expect(d.recordMic, isFalse);
    expect(d.recordSystemAudio, isTrue);
    expect(d.recordCountdownS, 0);
    expect(d.recordClicks, isTrue);
    expect(d.recordKeys, isFalse);
    expect(d.shortcutRecordStop, isNull);

    final s = Settings.fromJson({
      ...base,
      'record_codec': 'h264',
      'record_fps': 30,
      'record_mic': true,
      'record_mic_device': 'uid',
      'record_system_audio': false,
      'record_countdown_s': 5,
      'record_clicks': false,
      'record_keys': true,
      'shortcut_record_stop': 'cmd+shift+9',
      'shortcut_record_pause': null,
      'shortcut_record_marker': 'ctrl+m',
    });
    expect(s.recordCodec, RecordCodec.h264);
    expect(s.recordFps, 30);
    expect(s.recordMicDevice, 'uid');
    expect(s.recordCountdownS, 5);
    expect(s.recordKeys, isTrue);
    expect(s.shortcutRecordStop, 'cmd+shift+9');
    expect(s.shortcutRecordPause, isNull);
    expect(s.shortcutRecordMarker, 'ctrl+m');
  });

  test('a patch writes null for Change(null) and nothing for absent', () {
    expect(const SettingsPatch(recordFps: 30).toJson(), {'record_fps': 30});
    expect(
      const SettingsPatch(
        recordMicDevice: Change(null),
        shortcutRecordStop: Change(null),
        shortcutRecordMarker: Change('ctrl+m'),
        recordCodec: RecordCodec.h264,
      ).toJson(),
      {
        'record_codec': 'h264',
        'record_mic_device': null,
        'shortcut_record_stop': null,
        'shortcut_record_marker': 'ctrl+m',
      },
    );
  });

  test('permission status has three statuses', () {
    final p = PermissionStatus.fromJson({
      'screen_recording': 'granted',
      'microphone': 'denied',
      'input_monitoring': 'unknown',
    });
    expect(p.of(PermissionKind.microphone), Permission.denied);
    expect(p.inputMonitoring, Permission.unknown);
    expect(PermissionKind.inputMonitoring.wire, 'input_monitoring');
  });

  test('the recording events decode', () {
    final state =
        CoreEvent.fromWire('record.state', {'state': _state})
            as RecordStateChanged;
    expect(state.state!.elapsedMs, 4200);
    expect(
      (CoreEvent.fromWire('record.state', {'state': null})
              as RecordStateChanged)
          .state,
      isNull,
    );
    final levels =
        CoreEvent.fromWire('record.levels', {'mic_dbfs': -12}) as RecordLevels;
    expect(levels.micDbfs, -12.0);
    expect(levels.systemDbfs, isNull);
    final finished =
        CoreEvent.fromWire('record.finished', {
              'item': _video,
              'copied': true,
              'reason': 'display_removed',
            })
            as RecordFinished;
    expect(finished.reason, RecordEndReason.displayRemoved);
    expect(finished.savedPath, isNull);
    final failed =
        CoreEvent.fromWire('record.failed', {
              'code': 'disk_full',
              'message': 'low',
              'id': 'cap-1',
            })
            as RecordFailed;
    expect(failed.code, CoreErrorCode.diskFull);
    expect(failed.id, 'cap-1');
    final devices =
        CoreEvent.fromWire('audio.devices', {
              'inputs': [
                {'id': 'u', 'name': 'Mic', 'default': true, 'channels': 1},
              ],
            })
            as AudioDevicesChanged;
    expect(devices.inputs.single.isDefault, isTrue);
    expect(
      (CoreEvent.fromWire('library.changed', {
                'reason': 'recovered',
                'id': 'cap-1',
              })
              as LibraryChanged)
          .reason,
      LibraryChangeReason.recovered,
    );
  });
}
