import 'dart:convert';
import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:test/test.dart';

// M4's shapes: `-3`'s checked-in samples (storyboard, voice, the new
// commands) and `-1`'s wire shapes for import, voiceover and narration
// (`docs/notes/WAVE_20261201002821.md`).

final _samples = Directory(
  '../../rust/crates/showoff-timeline/tests/samples',
).absolute.path;

Object? _read(String name) =>
    jsonDecode(File('$_samples/$name').readAsStringSync());

Map<String, Object?> _doc(String name) =>
    (_read(name)! as Map).cast<String, Object?>();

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

/// [json] with the shape keys a decoder fills in with defaults removed, so
/// a command written back can be compared to the sample.
Object? _withoutDefaults(Object? json) => switch (json) {
  final Map<Object?, Object?> m => {
    for (final MapEntry(:key, :value) in m.entries)
      if (!(key == 'overwrite' && value == true))
        key: value is String && RegExp(r'^#[0-9a-f]{6}$').hasMatch(value)
            ? '${value}ff'
            : _withoutDefaults(value),
  },
  final List<Object?> l => [for (final v in l) _withoutDefaults(v)],
  _ => json,
};

/// Whether [doc] writes [json] back: exactly, except that annotation
/// shapes may fill in their style defaults (the sample leaves them out).
bool _sameDocument(VideoDocument doc, Map<String, Object?> json) {
  final back = jsonDecode(jsonEncode(doc.toJson())) as Map<String, Object?>;
  final a = {...back}..remove('annotations');
  final b = {...json}..remove('annotations');
  return _same(a, b) &&
      doc.annotations ==
          AnnotDocument.fromJson(
            (json['annotations']! as Map).cast<String, Object?>(),
          );
}

void main() {
  group('the -3 M4 samples', () {
    test('a storyboard reads and writes back unchanged', () {
      final json = _doc('storyboard.json');
      final doc = VideoDocument.fromJson(json);
      expect(_sameDocument(doc, json), isTrue);
      expect(doc.isStoryboard, isTrue);
      expect(doc.kind, VideoDocumentKind.storyboard);
      expect(doc.primary, isNull);
      expect(doc.primaryMedia, isNull);
      expect(doc.version, 2);
      expect(doc.background, const AnnotColor(0x10, 0x10, 0x14));
      expect(doc.slides.map((c) => c.id), [4, 5, 7, 8]);
      expect(doc.slides.first.notes, 'What we are building today.');
      expect(doc.clip(7)!.hold, isTrue);
      expect(doc.clip(8)!.fill, isTrue);
      final revisit = doc.mediaOf('s1#2')!;
      expect(revisit.instanceOf, 's1');
      expect(revisit.root, 's1');
      expect(revisit.isImage, isTrue);
      expect(revisit.originalName, 'diagram.png');
      expect(doc.mediaOf('s2')!.hasAudio, isTrue);
      expect(doc.voiceTrack!.id, 3);
      expect(doc.voiceTrack!.role, AudioRole.voice);
      expect(doc.mediaOf('voice-1')!.streams.single.role, AudioRole.voice);
      expect(doc.annotations.object(10)!.media, 's1');
      expect(doc.annotationsOn('s1#2').map((o) => o.id), [12]);
      expect(doc.mediaAt(8500000), 's1#2');
      expect(doc.sourceToTimeline(1000000, media: 's2'), [4000000]);
    });

    test('a recording with a voice take reads and writes back unchanged', () {
      final json = _doc('recording_voice.json');
      final doc = VideoDocument.fromJson(json);
      expect(_sameDocument(doc, json), isTrue);
      expect(doc.isStoryboard, isFalse);
      expect(doc.primary, 'recording');
      expect(doc.background, AnnotColor.black);
      expect(doc.voiceTrack!.clips.single.startUs, 2000000);
      final rect = doc.annotations.object(7)!;
      expect(rect.media, isNull);
      expect(rect.isOn('recording', doc.primary), isTrue);
      expect(doc.annotationsOn('recording').single.id, 7);
    });

    test('an M3 document still reads, with the defaults', () {
      final doc = VideoDocument.fromJson(_doc('document.json'));
      expect(doc.kind, VideoDocumentKind.video);
      expect(doc.background, AnnotColor.black);
      expect(doc.toJson().containsKey('background'), isFalse);
      expect(doc.slides.map((c) => c.id), [4, 7]);
      expect(doc.voiceTrack, isNull);
    });

    test('every M4 command reads and writes back to the same meaning', () {
      final list = _read('commands_m4.json')! as List;
      final kinds = <Type>{};
      for (final raw in list) {
        final json = (raw as Map).cast<String, Object?>();
        final command = VideoCommand.fromJson(json);
        kinds.add(command.runtimeType);
        final back = jsonDecode(jsonEncode(command.toJson()));
        expect(
          _same(_withoutDefaults(back), _withoutDefaults(json)) ||
              // Shapes fill in their style defaults: same meaning if the
              // command decodes the same from either.
              (command is AnnotCommand || command is NarrationCommand) &&
                  _same(
                    VideoCommand.fromJson(
                      (back as Map).cast<String, Object?>(),
                    ).toJson(),
                    command.toJson(),
                  ),
          isTrue,
          reason: '$json\n$back',
        );
      }
      expect(kinds, {
        ReorderSlideCommand,
        AddMediaCommand,
        RemoveSlideCommand,
        SlideDurationCommand,
        ClipNotesCommand,
        ClipFillCommand,
        BackgroundCommand,
        PlaceVoiceCommand,
        AnnotCommand,
        NarrationCommand,
      });
      final narration =
          VideoCommand.fromJson((list.last as Map).cast<String, Object?>())
              as NarrationCommand;
      expect(narration.take.voiceOffsetUs, -40000);
      expect(narration.take.shown.map((s) => s.media), ['s1', 's2', 's1']);
      expect(
        narration.take.annotations.first.object.shape,
        isA<FreehandShape>(),
      );
      final annot =
          VideoCommand.fromJson(
                (list[list.length - 2] as Map).cast<String, Object?>(),
              )
              as AnnotCommand;
      expect(annot.media, 's2');
    });
  });

  group('-1 wire shapes', () {
    test('items, sources and settings', () {
      final item = CaptureItem.fromJson({
        'id': 'a',
        'kind': 'storyboard',
        'created_unix_ms': 1000,
        'width_px': 1920,
        'height_px': 1080,
        'scale': 1.0,
        'title': 'Deck',
        'source': {'kind': 'import', 'original_name': 'photo.heic'},
        'bundle_path': '/b',
        'media_path': '/b/poster.png',
        'thumb_path': '/b/thumb.png',
        'edited': false,
        'bytes': 10,
        'duration_ms': 15000,
        'slides': 3,
      });
      expect(item.kind, CaptureKind.storyboard);
      expect(item.kind.isTimeline, isTrue);
      expect(item.slides, 3);
      expect(item.source.isImport, isTrue);
      expect(item.source.originalName, 'photo.heic');
      expect(item.toJson()['slides'], 3);
      expect((item.toJson()['source']! as Map)['original_name'], 'photo.heic');
      expect(CaptureKind.fromWire('still'), CaptureKind.still);
      expect(CaptureKind.still.isTimeline, isFalse);

      final base = {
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
      final old = Settings.fromJson(base);
      expect(old.slideImageMs, 5000);
      expect(old.voicePrerollMs, 2000);
      expect(old.voiceMuteTrack, isTrue);
      expect(old.narrateDisplay, isNull);
      final s = Settings.fromJson({
        ...base,
        'slide_image_ms': 3000,
        'voice_preroll_ms': 0,
        'voice_mute_track': false,
        'narrate_display': 2,
      });
      expect(s.slideImageMs, 3000);
      expect(s.voicePrerollMs, 0);
      expect(s.voiceMuteTrack, isFalse);
      expect(s.narrateDisplay, 2);
      expect(
        const SettingsPatch(
          slideImageMs: 4000,
          voicePrerollMs: 1000,
          voiceMuteTrack: true,
          narrateDisplay: Change(null),
        ).toJson(),
        {
          'slide_image_ms': 4000,
          'voice_preroll_ms': 1000,
          'voice_mute_track': true,
          'narrate_display': null,
        },
      );
      expect(const SettingsPatch().toJson(), isEmpty);
    });

    test('import result and progress', () {
      final r = ImportResult.fromJson({
        'items': <Object?>[],
        'failed': [
          {'path': '/x.pdf', 'code': 'unsupported_format', 'message': '.pdf'},
          {'path': '/y.png', 'code': 'too_large', 'message': 'big'},
        ],
      });
      expect(r.items, isEmpty);
      expect(r.failed.map((f) => f.code), [
        CoreErrorCode.unsupportedFormat,
        CoreErrorCode.tooLarge,
      ]);
      expect(
        CoreErrorCode.fromWire('no_microphone'),
        CoreErrorCode.noMicrophone,
      );
      final p =
          CoreEvent.fromWire('library.import_progress', {
                'done': 1,
                'total': 4,
                'path': '/a.mov',
                'bytes_done': 50,
                'bytes_total': 100,
              })!
              as ImportProgress;
      expect(p.done, 1);
      expect(p.fraction, closeTo(1.5 / 4, 1e-9));
      final changed =
          CoreEvent.fromWire('library.changed', {
                'reason': 'imported',
                'id': 'a',
              })!
              as LibraryChanged;
      expect(changed.reason, LibraryChangeReason.imported);
    });

    test('voice and narration states and events', () {
      final v = VoiceState.fromJson({
        'session': 3,
        'state': 'recording',
        'at_us': 2000000,
        'out_us': 5000000,
        'playhead_us': 2500000,
        'elapsed_ms': 500,
        'level_dbfs': -20.5,
      });
      expect(v.state, VoicePhase.recording);
      expect(v.outUs, 5000000);
      expect(v.levelDbfs, -20.5);
      expect(VoiceState.fromJson(v.toJson()).toJson(), v.toJson());
      final n = NarrateState.fromJson({
        'session': 3,
        'state': 'live',
        'slide': 1,
        'slides': 4,
        'elapsed_ms': 12000,
        'slide_elapsed_ms': 3000,
        'notes': 'Say hi',
        'annotations': 2,
      });
      expect(n.state, NarratePhase.live);
      expect(n.slide, 1);
      expect(n.notes, 'Say hi');
      expect(n.nextNotes, isNull);
      expect(n.levelDbfs, isNull);
      expect(n.atLast, isFalse);
      expect(NarrateState.fromJson(n.toJson()).toJson(), n.toJson());
      final reply = NarrateAnnotReply.fromJson({
        'state': n.toJson(),
        'touched': [7],
      });
      expect(reply.touched, [7]);

      final vs =
          CoreEvent.fromWire('voice.state', {'state': v.toJson()})!
              as VoiceStateChanged;
      expect(vs.state!.atUs, 2000000);
      expect(
        (CoreEvent.fromWire('voice.state', {'state': null})!
                as VoiceStateChanged)
            .state,
        isNull,
      );
      final ns =
          CoreEvent.fromWire('narrate.state', {'state': n.toJson()})!
              as NarrateStateChanged;
      expect(ns.state!.slides, 4);
      expect(
        (CoreEvent.fromWire('narrate.state', {'state': null})!
                as NarrateStateChanged)
            .state,
        isNull,
      );
    });

    test('ui actions and the ABI', () {
      expect(UiAction.narrateOpen, 'narrate.open');
      expect(UiAction.importPick, 'import.pick');
      expect(showoffAbiVersion, greaterThanOrEqualTo(6));
    });
  });
}
