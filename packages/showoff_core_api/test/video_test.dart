import 'dart:convert';
import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:test/test.dart';

// The samples `-3` checks in beside `showoff-timeline`'s tests; its own test
// parses and applies every one, so they stay true to the Rust model.
final _samples = Directory(
  '../../rust/crates/showoff-timeline/tests/samples',
).absolute.path;

Object? _read(String name) =>
    jsonDecode(File('$_samples/$name').readAsStringSync());

/// Structural equality where 400 and 400.0 are the same number.
bool _same(Object? a, Object? b) {
  if (a is Map && b is Map) {
    if (a.length != b.length) return false;
    return a.keys.every((k) => b.containsKey(k) && _same(a[k], b[k]));
  }
  if (a is List && b is List) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (!_same(a[i], b[i])) return false;
    }
    return true;
  }
  if (a is num && b is num) return a == b;
  return a == b;
}

void main() {
  group('the -3 samples', () {
    test('the full document reads and writes back unchanged', () {
      final json = (_read('document.json')! as Map).cast<String, Object?>();
      final doc = VideoDocument.fromJson(json);
      expect(_same(doc.toJson(), json), isTrue);
      expect(doc.primary, 'recording');
      expect(doc.primaryMedia!.widthPx, 3440);
      expect(doc.primaryMedia!.streams[2].role, AudioRole.mic);
      expect(doc.tracks.map((t) => t.id), [1, 2, 3]);
      expect(doc.videoTracks.single.clips.map((c) => c.link), [4, 7]);
      expect(doc.audioTracks.last.gainDb, -3);
      final fast = doc.clip(7)!;
      expect(fast.speed, 2);
      expect(fast.durationUs, 3250000);
      expect(doc.durationUs, 8250000);
      expect(doc.clipAt(6000000)!.id, 7);
      expect(doc.timelineToSource(6000000), 8000000);
      expect(doc.sourceToTimeline(5500000), isEmpty);
      expect(doc.sourceToTimeline(8000000), [6000000]);
      final arrow = doc.annotations.object(10)!;
      expect(arrow.shape, isA<ArrowShape>());
      expect(arrow.inUs, 1000000);
      expect(arrow.outUs, 4000000);
      expect(arrow.keys['opacity']!.map((k) => k.ease), [
        Ease.easeOut,
        Ease.hold,
        Ease.easeIn,
        Ease.linear,
      ]);
      expect(arrow.visibleAt(3999999), isTrue);
      expect(arrow.visibleAt(4000000), isFalse);
      final text = doc.annotations.object(11)!;
      expect(text.outUs, isNull);
      expect(text.keys.keys, unorderedEquals(['x', 'scale']));
      expect(doc.camera.keys.where((k) => k.auto), hasLength(4));
      expect(doc.camera.keys.last.rect.w, 2408);
      expect(doc.cursor.size, 1.5);
      expect(doc.cursor.hideIdleMs, 2000);
      expect(doc.markers.last.label, 'Saved');
      expect(doc.nextId, 12);
      expect(doc.outputWidthPx, 3440);
    });

    test('every command reads and writes back to the same meaning', () {
      final list = _read('commands.json')! as List;
      for (final raw in list) {
        final json = (raw as Map).cast<String, Object?>();
        final once = VideoCommand.fromJson(json).toJson();
        // Defaults the sample leaves out are written; read back, the
        // command is the same.
        final twice = VideoCommand.fromJson(
          jsonDecode(jsonEncode(once)) as Map<String, Object?>,
        ).toJson();
        expect(_same(once, twice), isTrue, reason: '$json');
        expect(once['op'], json['op']);
        for (final MapEntry(:key, :value) in json.entries) {
          if (const {'keys', 'command', 'commands'}.contains(key)) continue;
          expect(_same(once[key], value), isTrue, reason: '$key in $json');
        }
      }
      final annot =
          VideoCommand.fromJson((list[12] as Map).cast<String, Object?>())
              as AnnotCommand;
      expect(annot.inUs, 2000000);
      expect(annot.outUs, 5000000);
      expect(annot.command, isA<AddCommand>());
      final clear =
          VideoCommand.fromJson((list[16] as Map).cast<String, Object?>())
              as AnnotTimeCommand;
      expect(clear.outUs!.value, isNull);
      expect(clear.inUs, isNull);
      expect(
        VideoCommand.fromJson((list[19] as Map).cast<String, Object?>()),
        isA<CameraKeysCommand>(),
      );
      final moved =
          VideoCommand.fromJson((list[23] as Map).cast<String, Object?>())
              as CameraKeyCommand;
      expect(moved.moveToUs, 5500000);
      final cursor =
          VideoCommand.fromJson((list[29] as Map).cast<String, Object?>())
              as CursorCommand;
      expect(cursor.hideIdleMs!.value, isNull);
      expect(cursor.toJson().containsKey('hide_idle_ms'), isTrue);
    });
  });

  group('-1 wire shapes', () {
    test('VideoState, full and slim', () {
      final full = VideoState.fromJson(
        jsonDecode(
              '{"session":2,"id":"01J","revision":3,"duration_us":12345000,'
              '"playhead_us":1000000,"playing":false,"rate":1.0,'
              '"output_width_px":1920,"output_height_px":1080,'
              '"bounds":{"4":{"x":1.0,"y":2.0,"w":30.0,"h":40.0}},'
              '"cursor_available":true,"can_undo":true,"can_redo":false}',
            )
            as Map<String, Object?>,
      );
      expect(full.bounds![4], const PixelRect(1, 2, 30, 40));
      expect(full.cursorAvailable, isTrue);
      expect(full.playheadUs, 1000000);
      final slim = VideoState.fromJson(
        jsonDecode(
              '{"session":2,"id":"01J","revision":4,"duration_us":1,'
              '"playhead_us":0,"playing":true,"rate":-2.0,'
              '"output_width_px":1920,"output_height_px":1080,'
              '"touched":[7,8],"cursor_available":false,'
              '"cursor_note":"no capture geometry","can_undo":true,'
              '"can_redo":false}',
            )
            as Map<String, Object?>,
      );
      expect(slim.isFull, isFalse);
      expect(slim.touched, [7, 8]);
      expect(slim.rate, -2);
      expect(slim.cursorNote, 'no capture geometry');
      expect(VideoState.fromJson(slim.toJson()).touched, [7, 8]);
    });

    test('presets and jobs', () {
      final preset = ExportPreset.fromJson(
        jsonDecode(
              '{"id":"mp4-1080p","name":"MP4 – 1080p","builtin":true,'
              '"format":"mp4","codec":"h264","max_width_px":1920,'
              '"max_height_px":1080,"audio":true}',
            )
            as Map<String, Object?>,
      );
      expect(preset.codec, ExportCodec.h264);
      expect(preset.maxHeightPx, 1080);
      expect(preset.fps, isNull);
      expect(
        ExportPreset.fromJson(const {
          'id': '',
          'name': 'x',
          'format': 'gif',
        }).id,
        isNull,
      );
      // A new preset goes out without an id.
      expect(
        const ExportPreset(
          name: 'Mine',
          format: ExportFormat.webp,
        ).toJson().containsKey('id'),
        isFalse,
      );
      final job = ExportJob.fromJson(
        jsonDecode(
              '{"id":1,"item_id":"01J","preset_id":"mp4-source","label":"…",'
              '"path":"/d/Pictures/a.mp4","destination":"both",'
              '"state":"running","progress":0.25,"eta_s":3.5,'
              '"created_unix_ms":1796053507000}',
            )
            as Map<String, Object?>,
      );
      expect(job.destination, JobDestination.both);
      expect(job.state, ExportJobState.running);
      expect(job.progress, 0.25);
      expect(job.etaS, 3.5);
      expect(job.finished, isNull);
      expect(job.toJson().containsKey('error'), isFalse);
    });

    test('events', () {
      final playhead = CoreEvent.fromWire('video.playhead', const {
        'session': 2,
        'at_us': 33333,
        'playing': true,
      });
      expect(playhead, isA<VideoPlayhead>());
      expect((playhead! as VideoPlayhead).atUs, 33333);
      expect(
        CoreEvent.fromWire('video.changed', const {
          'session': 2,
          'revision': 5,
          'can_undo': true,
          'can_redo': false,
        }),
        isA<VideoChanged>(),
      );
      expect(
        CoreEvent.fromWire('video.closed', const {'session': 2, 'id': 'a'}),
        isA<VideoClosed>(),
      );
      final progress = CoreEvent.fromWire('export.progress', {
        'job': {
          'id': 3,
          'item_id': 'a',
          'preset_id': 'gif-480p',
          'label': 'l',
          'destination': 'file',
          'state': 'done',
          'progress': 1.0,
          'created_unix_ms': 1,
          'finished_unix_ms': 2,
        },
      });
      expect((progress! as ExportProgress).job.state, ExportJobState.done);
      final exported =
          CoreEvent.fromWire('library.changed', const {
                'reason': 'exported',
                'id': 'a',
              })!
              as LibraryChanged;
      expect(exported.reason, LibraryChangeReason.exported);
      expect(
        CoreErrorCode.fromWire('job_not_found'),
        CoreErrorCode.jobNotFound,
      );
      expect(UiAction.exportQueue, 'export.queue');
    });

    test('settings and items: new keys, and their defaults when absent', () {
      final base = {
        'primary_shortcut': 'cmd+shift+2',
        'copy_after_capture': true,
        'save_after_capture': false,
        'show_thumbnail': true,
        'still_format': 'png',
        'jpeg_quality': 90,
        'export_dir': '/e',
        'library_dir': '/l',
      };
      final old = Settings.fromJson(base);
      expect(old.editorCursorSize, 1);
      expect(old.editorCursorSmoothing, 0.5);
      expect(old.editorClickRings, isTrue);
      expect(old.editorHideIdleCursor, isFalse);
      expect(old.exportPreset, 'mp4-source');
      final s = Settings.fromJson({
        ...base,
        'editor_cursor_size': 2,
        'editor_cursor_smoothing': 0.1,
        'editor_click_rings': false,
        'editor_hide_idle_cursor': true,
        'export_preset': 'gif-480p',
      });
      expect(s.editorCursorSize, 2);
      expect(s.exportPreset, 'gif-480p');
      expect(
        const SettingsPatch(editorCursorSize: 1.5, exportPreset: 'x').toJson(),
        {'editor_cursor_size': 1.5, 'export_preset': 'x'},
      );

      final item = CaptureItem.fromJson({
        'id': 'a',
        'kind': 'video',
        'created_unix_ms': 1,
        'width_px': 10,
        'height_px': 10,
        'scale': 2.0,
        'title': 't',
        'source': {'kind': 'display'},
        'bundle_path': '/b',
        'media_path': '/b/recording.mp4',
        'thumb_path': '/b/thumb.png',
        'edited': true,
        'bytes': 1,
        'exported_path': '/e/t.mp4',
        'exported_unix_ms': 3000,
        'edited_unix_ms': 2000,
      });
      expect(item.exportedPath, '/e/t.mp4');
      expect(item.exportIsCurrent, isTrue);
      expect(
        item
            .copyWith(editedAt: DateTime.fromMillisecondsSinceEpoch(4000))
            .exportIsCurrent,
        isFalse,
      );
      expect(item.toJson()['edited_unix_ms'], 2000);
    });
  });
}
