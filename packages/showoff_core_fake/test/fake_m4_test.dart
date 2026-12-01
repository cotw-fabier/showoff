import 'dart:convert';
import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:test/test.dart';

final _samples = Directory(
  '../../rust/crates/showoff-timeline/tests/samples',
).absolute.path;

Object? _read(String name) =>
    jsonDecode(File('$_samples/$name').readAsStringSync());

VideoDocument _storyboard() => VideoDocument.fromJson(
  (_read('storyboard.json')! as Map).cast<String, Object?>(),
);

List<VideoCommand> _commands() => [
  for (final c in _read('commands_m4.json')! as List)
    VideoCommand.fromJson((c as Map).cast<String, Object?>()),
];

void main() {
  group('applyVideoCommand on the -3 samples', () {
    test('every M4 command applies to a fresh storyboard', () {
      for (final command in _commands()) {
        final (doc, _) = applyVideoCommand(_storyboard(), command);
        expect(doc, isNot(_storyboard()), reason: '${command.toJson()}');
      }
    });

    test('the narration lays out what -3 says it produces', () {
      final narration = _commands().whereType<NarrationCommand>().single;
      final (doc, _) = applyVideoCommand(_storyboard(), narration);
      final v = doc.videoTracks.first.clips;
      expect(
        [for (final c in v) (c.media, c.startUs, c.endUs, c.hold)],
        [
          ('s1', 0, 4000000, false),
          ('s2', 4000000, 8000000, false),
          ('s2', 8000000, 9500000, true),
          ('s1#3', 9500000, 11800000, false),
        ],
      );
      expect(v[2].sourceInUs, 4000000);
      expect(v[2].sourceOutUs, 5500000);
      expect(v[3].sourceOutUs, 2300000);
      expect(doc.mediaOf('s1#3')!.instanceOf, 's1');
      final audio = doc.track(2)!.clips.single;
      expect((audio.startUs, audio.link), (4000000, v[1].id));
      final voice = doc.voiceTrack!.clips.single;
      expect((voice.startUs, voice.sourceInUs), (0, 40000));
      final freehand = doc.annotations.objects
          .where((o) => o.shape is FreehandShape)
          .single;
      expect(
        (freehand.media, freehand.inUs, freehand.outUs),
        ('s1', 1200000, 4000000),
      );
      final arrow = doc.annotations.objects
          .where((o) => o.media == 's2' && o.shape is ArrowShape)
          .single;
      expect((arrow.inUs, arrow.outUs), (4000000, 5500000));
      final rect = doc.annotations.objects
          .where((o) => o.media == 's1#3' && o.shape is RectangleShape)
          .single;
      expect((rect.inUs, rect.outUs), (500000, 2300000));
      // Annotation 10, drawn on s1 before the pass, comes along to s1#3.
      expect(
        doc.annotations.objects.where(
          (o) => o.media == 's1#3' && o.shape is ArrowShape,
        ),
        hasLength(1),
      );
    });

    test('place_voice overwrites without rippling', () {
      final d = _storyboard();
      final (doc, _) = applyVideoCommand(
        d,
        const PlaceVoiceCommand(
          media: VideoMedia(
            id: 'voice-9',
            path: 'media/voice-9.m4a',
            kind: MediaKind.audio,
            durationUs: 2000000,
            streams: [
              MediaStream(
                index: 0,
                kind: MediaKind.audio,
                role: AudioRole.voice,
              ),
            ],
          ),
          atUs: 4000000,
        ),
      );
      final clips = doc.voiceTrack!.clips;
      expect(
        [for (final c in clips) (c.media, c.startUs, c.endUs)],
        [
          ('voice-1', 0, 4000000),
          ('voice-9', 4000000, 6000000),
          ('voice-1', 6000000, 10000000),
        ],
      );
      expect(doc.durationUs, d.durationUs);
      expect(
        () => applyVideoCommand(
          d,
          PlaceVoiceCommand(
            media: d.mediaOf('voice-1')!.copyWith(id: 'voice-8'),
            atUs: 0,
            overwrite: false,
          ),
        ),
        throwsA(isA<CoreException>()),
      );
    });

    test('add_media of a taken id makes a new showing', () {
      final (doc, _) = applyVideoCommand(
        _storyboard(),
        AddMediaCommand(media: [_storyboard().mediaOf('s1')!]),
      );
      expect(doc.slides.last.media, 's1#3');
      expect(doc.mediaOf('s1#3')!.instanceOf, 's1');
    });
  });

  group('FakeCore M4', () {
    late FakeCore core;
    late Directory dir;
    setUp(() {
      core = FakeCore();
      dir = Directory.systemTemp.createTempSync('showoff-fake-m4-');
    });
    tearDown(() async {
      await core.close();
      dir.deleteSync(recursive: true);
    });

    String file(String name, [List<int> bytes = const [1, 2, 3]]) {
      final path = '${dir.path}/$name';
      File(path).writeAsBytesSync(bytes);
      return path;
    }

    test('imports every listed format and refuses the rest', () async {
      final images = ['a.png', 'b.JPG', 'c.heic', 'd.tiff', 'e.webp', 'f.gif'];
      final videos = ['g.mp4', 'h.mov', 'i.m4v'];
      final result = await core.libraryImport([
        for (final n in [...images, ...videos, 'j.pdf']) file(n),
      ]);
      expect(result.items.map((i) => i.kind), [
        for (final _ in images) CaptureKind.still,
        for (final _ in videos) CaptureKind.video,
      ]);
      expect(result.failed.single.code, CoreErrorCode.unsupportedFormat);
      final video = result.items.last;
      expect(video.source.originalName, 'i.m4v');
      expect(video.mediaPath, endsWith('recording.m4v'));
      expect(
        File('${result.items.first.bundlePath}/original.png').existsSync(),
        isTrue,
      );
      final open = await core.videoOpen(video.id);
      expect(open.cursorAvailable, isFalse);
      expect(open.cursorNote, contains('ShowOff recording'));
    });

    test('a voiceover take stops by itself at its out point', () async {
      final item = core.addItem(kind: CaptureKind.video, durationMs: 10000);
      final s = (await core.videoOpen(item.id)).session;
      final events = <VoiceState?>[];
      core.events.listen((e) {
        if (e is VoiceStateChanged) events.add(e.state);
      });
      final v = await core.voiceStart(s, atUs: 3000000, outUs: 4000000);
      expect(v.state, VoicePhase.preroll);
      expect(v.playheadUs, 1000000);
      core.advanceVoice(const Duration(seconds: 2));
      expect(core.voice!.state, VoicePhase.recording);
      core.advanceVoice(const Duration(milliseconds: 1500));
      await Future<void>.delayed(Duration.zero);
      expect(core.voice, isNull);
      expect(events.last, isNull);
      final doc = core.videoSessions[s]!.document;
      final take = doc.voiceTrack!.clips.single;
      expect((take.startUs, take.endUs), (3000000, 4000000));
    });

    test('a pass counts down, then records slides as shown', () async {
      final a = core.addItem();
      final b = core.addItem();
      final board = await core.storyboardCreate([a.id, b.id]);
      final s = (await core.videoOpen(board.id)).session;
      await core.videoApply(
        s,
        ClipNotesCommand(
          clip: core.videoSessions[s]!.document.slides[1].id,
          notes: 'Second',
        ),
      );
      final started = await core.narrateStart(s, 42);
      expect(started.state, NarratePhase.countdown);
      expect(started.countdownMs, 3000);
      expect(started.nextNotes, 'Second');
      expect(core.narrationTexture, 42);
      await expectLater(core.narrateNext(s), throwsA(isA<CoreException>()));
      core.advanceNarration(const Duration(milliseconds: 3500));
      expect(core.narration!.state, NarratePhase.live);
      expect(core.narration!.elapsedMs, 500);
      await core.narratePause(s);
      core.advanceNarration(const Duration(seconds: 5));
      expect(core.narration!.elapsedMs, 500);
      await core.narrateResume(s);
      core.advanceNarration(const Duration(milliseconds: 1500));
      final last = await core.narrateNext(s);
      expect(last.notes, 'Second');
      core.advanceNarration(const Duration(seconds: 1));
      final ended = await core.narrateNext(s);
      expect(ended.state, NarratePhase.stopping);
      expect(core.narration, isNull);
      final doc = core.videoSessions[s]!.document;
      expect([for (final c in doc.slides) c.durationUs], [2000000, 1000000]);
      expect(core.lastNarration!.shown, hasLength(2));
    });
  });
}
