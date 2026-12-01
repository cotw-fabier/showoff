import 'dart:io';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:test/test.dart';

void main() {
  late FakeCore core;
  late List<CoreEvent> events;

  setUp(() {
    core = FakeCore();
    events = [];
    core.events.listen(events.add);
  });
  tearDown(() => core.close());

  Future<(CaptureItem, VideoState)> open({bool mic = false}) async {
    final item = core.addItem(
      title: 'Demo',
      kind: CaptureKind.video,
      durationMs: 10000,
    );
    return (item, await core.videoOpen(item.id));
  }

  group('the fresh document', () {
    test('one video track, one audio track per stream, clips linked, the '
        'cursor from settings', () async {
      await core.setSettings(
        const SettingsPatch(editorCursorSize: 2, editorHideIdleCursor: true),
      );
      final (item, s) = await open();
      final doc = s.document!;
      expect(doc.tracks.map((t) => (t.kind, t.role)), [
        (MediaKind.video, null),
        (MediaKind.audio, AudioRole.system),
      ]);
      final clips = doc.clips.toList();
      expect(clips.map((c) => c.link).toSet(), {clips.first.id});
      expect(clips.last.stream, 1);
      expect(doc.primaryMedia!.durationUs, 10000000);
      expect(doc.cursor.size, 2);
      expect(doc.cursor.hideIdleMs, isNotNull);
      expect(doc.nextId, doc.annotations.nextId);
      expect(doc.outputWidthPx, item.widthPx);
      expect(s.cursorAvailable, isTrue);
    });
  });

  group('the document engine', () {
    test('a linked trim moves video and audio together; ripple closes the '
        'gap', () async {
      final (_, s) = await open();
      final video = s.document!.videoTracks.single.clips.single;
      final trimmed = await core.videoApply(
        s.session,
        TrimCommand(
          clip: video.id,
          edge: ClipEdge.start,
          toUs: 2000000,
          ripple: true,
        ),
      );
      for (final c in trimmed.document!.clips) {
        expect(c.startUs, 0);
        expect(c.sourceInUs, 2000000);
      }
      expect(trimmed.durationUs, 8000000);
      expect(trimmed.touched, hasLength(2));
    });

    test('an unlinked trim moves one clip; without ripple it leaves a gap '
        'and never overlaps', () async {
      final (_, s) = await open();
      final video = s.document!.videoTracks.single.clips.single;
      final t = await core.videoApply(
        s.session,
        TrimCommand(
          clip: video.id,
          edge: ClipEdge.start,
          toUs: 1000000,
          linked: false,
        ),
      );
      final v = t.document!.clip(video.id)!;
      expect(v.startUs, 1000000);
      expect(v.sourceInUs, 1000000);
      expect(t.document!.audioTracks.single.clips.single.startUs, 0);
      // Linked, the partner at the media's start holds it: clamped, not
      // refused, and the two stay where they were relative to each other.
      final held = await core.videoApply(
        s.session,
        TrimCommand(clip: video.id, edge: ClipEdge.start, toUs: -500),
      );
      expect(held.document!.clip(video.id)!.startUs, 1000000);
      final back = await core.videoApply(
        s.session,
        TrimCommand(
          clip: video.id,
          edge: ClipEdge.start,
          toUs: -500,
          linked: false,
        ),
      );
      expect(back.document!.clip(video.id)!.startUs, 0);
    });

    test('split gives the right parts new ids and a new shared link; a '
        'split on an edge does nothing', () async {
      final (_, s) = await open();
      final split = await core.videoApply(
        s.session,
        const SplitCommand(atUs: 4000000),
      );
      final doc = split.document!;
      final rights = [for (final t in doc.tracks) t.clips.last];
      expect(rights.map((c) => c.startUs).toSet(), {4000000});
      expect(rights.map((c) => c.link).toSet(), hasLength(1));
      expect(rights.first.link, isNot(doc.tracks.first.clips.first.link));
      expect(doc.nextId, doc.annotations.nextId);
      final again = await core.videoApply(
        s.session,
        const SplitCommand(atUs: 4000000),
      );
      expect(again.revision, split.revision);
    });

    test('speed changes the length and ripples; keys stay put', () async {
      final (_, s) = await open();
      await core.videoApply(
        s.session,
        const MarkerCommand(tUs: 5000000, label: 'here'),
      );
      final a = await core.videoApply(
        s.session,
        const SplitCommand(atUs: 5000000),
      );
      final first = a.document!.videoTracks.single.clips.first;
      final fast = await core.videoApply(
        s.session,
        SpeedCommand(clips: [first.id], speed: 2),
      );
      final clips = fast.document!.videoTracks.single.clips;
      expect(clips.first.durationUs, 2500000);
      expect(clips.last.startUs, 2500000);
      expect(fast.durationUs, 7500000);
      expect(fast.document!.markers.single.tUs, 5000000);
    });

    test('move refuses an overlap', () async {
      final (_, s) = await open();
      final a = await core.videoApply(
        s.session,
        const SplitCommand(atUs: 5000000),
      );
      final first = a.document!.videoTracks.single.clips.first;
      await expectLater(
        core.videoApply(
          s.session,
          MoveClipCommand(clip: first.id, startUs: 1000000),
        ),
        throwsA(
          isA<CoreException>().having(
            (e) => e.code,
            'code',
            CoreErrorCode.invalidArgument,
          ),
        ),
      );
    });

    test('annotations share the id counter; update keeps timing', () async {
      final (_, s) = await open();
      const rect = RectangleShape(rect: PixelRect(0, 0, 10, 10));
      final added = await core.videoApply(
        s.session,
        const AnnotCommand(EditCommand.add(rect), inUs: 1000, outUs: 2000),
      );
      final id = added.touched!.single;
      expect(id, s.document!.nextId);
      expect(added.document!.nextId, id + 1);
      final updated = await core.videoApply(
        s.session,
        AnnotCommand(
          EditCommand.update(
            id,
            rect.copyWith(rect: const PixelRect(1, 1, 5, 5)),
          ),
        ),
      );
      final o = updated.document!.annotations.object(id)!;
      expect(o.inUs, 1000);
      expect(o.outUs, 2000);
      await expectLater(
        core.videoApply(
          s.session,
          const AnnotCommand(EditCommand.setCrop(PixelRect(0, 0, 5, 5))),
        ),
        throwsA(isA<CoreException>()),
      );
    });

    test('camera: base sets the output; keys add, move and remove; auto '
        'zoom regenerates only its own keys', () async {
      final (_, s) = await open();
      final base = await core.videoApply(
        s.session,
        const CameraBaseCommand(PixelRect(0, 0, 161, 101)),
      );
      expect(base.outputWidthPx, 160);
      expect(base.outputHeightPx, 100);
      await core.videoApply(s.session, const CameraKeyCommand(tUs: 100));
      final moved = await core.videoApply(
        s.session,
        const CameraKeyCommand(tUs: 100, moveToUs: 300),
      );
      expect(moved.document!.camera.keys.single.tUs, 300);
      final zoomed = await core.videoApply(s.session, const AutoZoomCommand());
      final auto = zoomed.document!.camera.keys.where((k) => k.auto);
      expect(auto, isNotEmpty);
      final again = await core.videoApply(s.session, const AutoZoomCommand());
      expect(
        again.document!.camera.keys,
        hasLength(zoomed.document!.camera.keys.length),
      );
      final cleared = await core.videoApply(
        s.session,
        const ClearAutoZoomCommand(),
      );
      expect(cleared.document!.camera.keys.single.tUs, 300);
    });

    test('a refused batch changes nothing', () async {
      final (_, s) = await open();
      await expectLater(
        core.videoApply(
          s.session,
          const BatchCommand([
            SplitCommand(atUs: 3000000),
            TrackCommand(track: 999, muted: true),
          ]),
        ),
        throwsA(isA<CoreException>()),
      );
      final now = await core.videoEndGesture(s.session);
      expect(now.document!.clips, hasLength(2));
      expect(now.canUndo, isFalse);
    });
  });

  group('playback', () {
    test('the playhead ticks while playing and stops at the end', () async {
      final (_, s) = await open();
      await core.videoPlay(s.session);
      core.advanceVideo(const Duration(milliseconds: 500));
      await pumpEventQueue();
      final ticks = events.whereType<VideoPlayhead>().toList();
      expect(ticks.last.atUs, 500000);
      expect(ticks.last.playing, isTrue);
      core.advanceVideo(const Duration(seconds: 20));
      await pumpEventQueue();
      final last = events.whereType<VideoPlayhead>().last;
      expect(last.atUs, 10000000);
      expect(last.playing, isFalse);
      // Play at the end starts from the beginning.
      final again = await core.videoPlay(s.session, rate: 2);
      expect(again.playheadUs, 0);
      core.advanceVideo(const Duration(milliseconds: 100));
      expect(core.videoSessions[s.session]!.playheadUs, 200000);
    });

    test('with timers the playhead moves by itself', () async {
      await core.close();
      core = FakeCore(videoTimers: true);
      events = [];
      core.events.listen(events.add);
      final (_, s) = await open();
      await core.videoPlay(s.session);
      await Future<void>.delayed(const Duration(milliseconds: 150));
      await core.videoPause(s.session);
      expect(events.whereType<VideoPlayhead>().length, greaterThan(2));
    });
  });

  group('export queue', () {
    test('jobs run one at a time with progress, write the file and update '
        'the edited item', () async {
      final (item, s) = await open();
      await core.videoApply(s.session, const SplitCommand(atUs: 1000000));
      final closed = await core.videoClose(s.session);
      expect(closed.edited, isTrue);
      final a = await core.exportEnqueue(ExportEnqueue(id: item.id));
      final b = await core.exportEnqueue(
        ExportEnqueue(
          id: item.id,
          presetId: 'gif-480p',
          destination: JobDestination.both,
        ),
      );
      expect(a.state, ExportJobState.running);
      expect(a.presetId, 'mp4-source');
      expect(b.state, ExportJobState.queued);
      expect(b.path, endsWith('.gif'));
      core.advanceExports(const Duration(seconds: 1));
      expect(core.jobs.first.progress, closeTo(0.5, 1e-9));
      core.advanceExports(const Duration(seconds: 1));
      expect(core.jobs.first.state, ExportJobState.done);
      expect(core.jobs.last.state, ExportJobState.running);
      expect(File(a.path!).existsSync(), isTrue);
      core.advanceExports(const Duration(seconds: 2));
      expect(core.clipboard, contains(item.id));
      final updated = await core.libraryGet(item.id);
      expect(updated.exportedPath, b.path);
      expect(updated.exportIsCurrent, isTrue);
      await pumpEventQueue();
      expect(
        events.whereType<LibraryChanged>().map((e) => e.reason),
        contains(LibraryChangeReason.exported),
      );
      expect(
        events
            .whereType<ExportProgress>()
            .where((e) => e.job.id == a.id)
            .length,
        greaterThanOrEqualTo(3),
      );
    });

    test(
      'a failed job can be retried; a running one cannot be removed',
      () async {
        final (item, _) = await open();
        core.failNextExport = 'the engine fell over';
        final failed = await core.exportEnqueue(ExportEnqueue(id: item.id));
        expect(failed.state, ExportJobState.failed);
        expect(failed.error, 'the engine fell over');
        final retry = await core.exportRetry(failed.id);
        expect(retry.state, ExportJobState.running);
        await expectLater(
          core.exportRemove(retry.id),
          throwsA(isA<CoreException>()),
        );
        await core.exportCancel(retry.id);
        await core.exportRemove(retry.id);
        expect(core.jobs.map((j) => j.id), [failed.id]);
      },
    );

    test(
      'copying an edited video with no current export renders first',
      () async {
        final (item, s) = await open();
        await core.videoApply(s.session, const SplitCommand(atUs: 1000000));
        await core.videoClose(s.session);
        await core.export(ExportRequest.clipboard(item.id));
        expect(core.clipboard, isEmpty);
        expect(core.jobs.single.destination, JobDestination.clipboard);
        core.advanceExports(const Duration(seconds: 3));
        expect(core.clipboard, [item.id]);
        // Now current: a copy is immediate.
        await core.export(ExportRequest.clipboard(item.id));
        expect(core.clipboard, [item.id, item.id]);
        expect(core.jobs, hasLength(1));
      },
    );

    test('user presets are saved, replaced and deleted; deleting the '
        'default falls back to mp4-source', () async {
      final saved = await core.exportPresetSave(
        const ExportPreset(name: 'Small', format: ExportFormat.mp4),
      );
      await core.setSettings(SettingsPatch(exportPreset: saved.id));
      await core.exportPresetDelete(saved.id!);
      expect(core.settings.exportPreset, 'mp4-source');
      await expectLater(
        core.exportPresetSave(
          const ExportPreset(
            id: 'mp4-source',
            name: 'x',
            format: ExportFormat.mp4,
          ),
        ),
        throwsA(isA<CoreException>()),
      );
    });
  });
}
