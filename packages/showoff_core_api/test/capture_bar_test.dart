// Wave 20261202082141's wire shapes: the capture bar's settings, the editor
// after a capture, the pointer and the microphone meter.

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:test/test.dart';

const _item = {
  'id': 'cap-1',
  'kind': 'still',
  'created_unix_ms': 1764500000000,
  'width_px': 600,
  'height_px': 400,
  'scale': 2.0,
  'title': 'Region',
  'source': {'kind': 'region', 'display': 1},
  'bundle_path': '/lib/cap-1.showoff',
  'media_path': '/lib/cap-1.showoff/capture.png',
  'source_path': '/lib/cap-1.showoff/capture.png',
  'thumb_path': '/lib/cap-1.showoff/thumb.png',
  'edited': false,
  'bytes': 99,
};

const _settings = {
  'primary_shortcut': 'cmd+shift+2',
  'copy_after_capture': true,
  'save_after_capture': false,
  'show_thumbnail': true,
  'still_format': 'png',
  'jpeg_quality': 90,
  'export_dir': '/d',
  'library_dir': '/d/Library',
  'retention_days': null,
};

void main() {
  test('an older settings file reads the new keys as their defaults', () {
    final s = Settings.fromJson(_settings);
    expect(s.openEditorAfterStill, isFalse);
    expect(s.openEditorAfterRecording, isFalse);
    expect(s.stillDelayS, 0);
    expect(s.stillCursor, isFalse);
    expect(s.recordCursor, isTrue);
    expect(s.shortcutScreenshotOpen, isNull);
    expect(s.shortcutRecordOpen, isNull);
  });

  test('the new keys decode', () {
    final s = Settings.fromJson({
      ..._settings,
      'open_editor_after_still': true,
      'open_editor_after_recording': true,
      'still_delay_s': 10,
      'still_cursor': true,
      'record_cursor': false,
      'record_countdown_s': 10,
      'shortcut_screenshot_open': 'cmd+shift+3',
      'shortcut_record_open': 'cmd+shift+5',
    });
    expect(s.openEditorAfterStill, isTrue);
    expect(s.openEditorAfterRecording, isTrue);
    expect(s.stillDelayS, 10);
    expect(s.stillCursor, isTrue);
    expect(s.recordCursor, isFalse);
    expect(s.recordCountdownS, 10);
    expect(s.shortcutScreenshotOpen, 'cmd+shift+3');
    expect(s.shortcutRecordOpen, 'cmd+shift+5');
  });

  test('a patch writes only the new keys it is given', () {
    expect(
      const SettingsPatch(
        openEditorAfterStill: true,
        openEditorAfterRecording: false,
        stillDelayS: 5,
        stillCursor: true,
        recordCursor: false,
        shortcutScreenshotOpen: Change('cmd+shift+3'),
        shortcutRecordOpen: Change(null),
      ).toJson(),
      {
        'open_editor_after_still': true,
        'open_editor_after_recording': false,
        'still_delay_s': 5,
        'still_cursor': true,
        'record_cursor': false,
        'shortcut_screenshot_open': 'cmd+shift+3',
        'shortcut_record_open': null,
      },
    );
    expect(const SettingsPatch().toJson(), isEmpty);
  });

  test('finished events carry opened_editor, false when absent', () {
    final still =
        CoreEvent.fromWire('capture.finished', {
              'item': _item,
              'copied': true,
              'opened_editor': true,
            })
            as CaptureFinished;
    expect(still.openedEditor, isTrue);
    final older =
        CoreEvent.fromWire('capture.finished', {'item': _item, 'copied': true})
            as CaptureFinished;
    expect(older.openedEditor, isFalse);
    final video =
        CoreEvent.fromWire('record.finished', {
              'item': {..._item, 'kind': 'video', 'duration_ms': 1000},
              'copied': false,
              'opened_editor': true,
              'reason': 'stopped',
            })
            as RecordFinished;
    expect(video.openedEditor, isTrue);
  });
}
