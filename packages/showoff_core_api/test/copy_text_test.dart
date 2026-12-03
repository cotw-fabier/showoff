// Wave 20261203081857's wire shapes: text from a capture (`capture.text`,
// `copy_text`, `text_lines`, `still_copy_text`, `shortcut_text_open`).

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
    expect(s.stillCopyText, isFalse);
    expect(s.shortcutTextOpen, isNull);
  });

  test('the new keys decode and patch', () {
    final s = Settings.fromJson({
      ..._settings,
      'still_copy_text': true,
      'shortcut_text_open': 'cmd+shift+6',
    });
    expect(s.stillCopyText, isTrue);
    expect(s.shortcutTextOpen, 'cmd+shift+6');
    expect(
      const SettingsPatch(
        stillCopyText: true,
        shortcutTextOpen: Change('cmd+shift+6'),
      ).toJson(),
      {'still_copy_text': true, 'shortcut_text_open': 'cmd+shift+6'},
    );
    expect(const SettingsPatch(shortcutTextOpen: Change(null)).toJson(), {
      'shortcut_text_open': null,
    });
  });

  test('capture.finished carries text_lines, null when absent', () {
    final read =
        CoreEvent.fromWire('capture.finished', {
              'item': _item,
              'copied': true,
              'opened_editor': false,
              'text_lines': 4,
            })
            as CaptureFinished;
    expect(read.textLines, 4);
    final none =
        CoreEvent.fromWire('capture.finished', {
              'item': _item,
              'copied': true,
              'text_lines': 0,
            })
            as CaptureFinished;
    expect(none.textLines, 0);
    final older =
        CoreEvent.fromWire('capture.finished', {'item': _item, 'copied': true})
            as CaptureFinished;
    expect(older.textLines, isNull);
  });

  test('the capture.text reply decodes', () {
    final reply = CaptureTextResult.fromJson({
      'text': 'Hello\nWorld',
      'lines': [
        {
          'text': 'Hello',
          'box': {'x': 0.125, 'y': 0.25, 'w': 0.5, 'h': 0.0625},
          'confidence': 1.0,
        },
        {
          'text': 'World',
          'box': {'x': 0.125, 'y': 0.5, 'w': 0.25, 'h': 0.0625},
          // An integral number decodes as a double too.
          'confidence': 1,
        },
      ],
      'copied': true,
    });
    expect(reply.text, 'Hello\nWorld');
    expect(reply.copied, isTrue);
    expect(reply.lines, hasLength(2));
    expect(
      reply.lines.first,
      const TextLine(
        text: 'Hello',
        box: CoreRect(x: 0.125, y: 0.25, w: 0.5, h: 0.0625),
        confidence: 1,
      ),
    );
    expect(reply.lines.last.toJson(), {
      'text': 'World',
      'box': {'x': 0.125, 'y': 0.5, 'w': 0.25, 'h': 0.0625},
      'confidence': 1.0,
    });
    final empty = CaptureTextResult.fromJson({
      'text': '',
      'lines': <Object?>[],
      'copied': false,
    });
    expect(empty.lines, isEmpty);
    expect(empty.copied, isFalse);
  });
}
