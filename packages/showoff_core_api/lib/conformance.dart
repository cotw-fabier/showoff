/// The behaviour every [CoreApi] implementation must share. Run by the fake's
/// tests and by the real core's tests, so the two cannot drift apart.
///
/// The real core is one per process and keeps its state between tests, so
/// every test here leaves settings as it found them and assumes nothing about
/// what the library already holds.
library;

import 'dart:async';
import 'dart:io';

import 'package:test/test.dart';

import 'showoff_core_api.dart';

/// Declares the conformance tests against the implementation [create] builds.
///
/// The capture tests need a screen and the Screen Recording permission. Where
/// the core reports it cannot capture they are skipped, unless
/// [captureMustWork] is set (the fake sets it).
///
/// [skipRecording], when given, skips the tests that need a working
/// recorder (`record.prepare`, `record.start` and everything after it,
/// `audio.devices`), with that reason. The idle `record.*` answers,
/// `library.open` and `library.ack_recovered` are always tested. The recording tests record the main
/// display for about a second, with the mic, system audio, clicks and keys
/// off, into the core's data root, and delete what they made.
void coreApiConformance(
  String name,
  Future<CoreApi> Function() create, {
  bool captureMustWork = false,
  String? skipRecording,
}) {
  group('CoreApi conformance: $name', () {
    late CoreApi core;
    late _EventLog log;

    setUp(() async {
      core = await create();
      log = _EventLog(core.events);
    });
    tearDown(() async {
      await log.close();
      await core.close();
    });

    Matcher fails(CoreErrorCode code) =>
        throwsA(isA<CoreException>().having((e) => e.code, 'code', code));

    /// A fresh still of the main display, or null (and the test marked
    /// skipped) where this process cannot capture.
    Future<CaptureItem?> capture() async {
      try {
        final status = await core.permissionStatus();
        if (status.screenRecording != Permission.granted && !captureMustWork) {
          markTestSkipped('Screen Recording is ${status.screenRecording.name}');
          return null;
        }
        final content = await core.captureContent();
        final display = content.displays.firstWhere((d) => d.main);
        return await core.take(
          CaptureTarget.display(display.id),
          copy: false,
          save: false,
        );
      } on CoreException catch (e) {
        const cannot = {
          CoreErrorCode.permissionDenied,
          CoreErrorCode.unsupported,
          CoreErrorCode.unknownOp,
        };
        if (captureMustWork || !cannot.contains(e.code)) rethrow;
        markTestSkipped('this core cannot capture here: $e');
        return null;
      }
    }

    test('ping reports the ABI version this package speaks', () async {
      final reply = await core.ping();
      expect(reply.abi, showoffAbiVersion);
      expect(reply.version, isNotEmpty);
    });

    test('info names the directories in use', () async {
      final info = await core.info();
      expect(info.abi, showoffAbiVersion);
      expect(info.version, isNotEmpty);
      expect(info.dataDir, isNotEmpty);
      expect(info.libraryDir, isNotEmpty);
    });

    test('a malformed accelerator is invalid_argument', () async {
      await expectLater(
        core.registerHotkey(
          const HotkeyBinding(id: 'x', accelerator: 'not a key'),
        ),
        fails(CoreErrorCode.invalidArgument),
      );
    });

    test('events is a broadcast stream', () {
      expect(core.events.isBroadcast, isTrue);
    });

    group('settings', () {
      test('get returns usable values', () async {
        final s = await core.getSettings();
        expect(s.primaryShortcut, isNotEmpty);
        expect(s.jpegQuality, inInclusiveRange(1, 100));
        expect(s.exportDir, isNotEmpty);
        expect(s.libraryDir, isNotEmpty);
        expect(s.retentionDays, anyOf(isNull, greaterThan(0)));
      });

      test('set replaces the given keys only, and get agrees', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              showThumbnail: before.showThumbnail,
              jpegQuality: before.jpegQuality,
            ),
          ),
        );
        final quality = before.jpegQuality == 77 ? 78 : 77;
        final reply = await core.setSettings(
          SettingsPatch(
            showThumbnail: !before.showThumbnail,
            jpegQuality: quality,
          ),
        );
        expect(reply.showThumbnail, !before.showThumbnail);
        expect(reply.jpegQuality, quality);
        expect(reply.primaryShortcut, before.primaryShortcut);
        expect(reply.copyAfterCapture, before.copyAfterCapture);
        expect(reply.saveAfterCapture, before.saveAfterCapture);
        expect(reply.stillFormat, before.stillFormat);
        expect(reply.exportDir, before.exportDir);
        expect(reply.libraryDir, before.libraryDir);
        expect(reply.retentionDays, before.retentionDays);

        final after = await core.getSettings();
        expect(after.showThumbnail, !before.showThumbnail);
        expect(after.jpegQuality, quality);
      });

      test('an empty patch changes nothing', () async {
        final before = await core.getSettings();
        final reply = await core.setSettings(const SettingsPatch());
        expect(reply.showThumbnail, before.showThumbnail);
        expect(reply.stillFormat, before.stillFormat);
        expect(reply.retentionDays, before.retentionDays);
      });

      test(
        'a value out of range is invalid_argument and changes nothing',
        () async {
          final before = await core.getSettings();
          for (final patch in const [
            SettingsPatch(showThumbnail: false, jpegQuality: 0),
            SettingsPatch(showThumbnail: false, jpegQuality: 101),
            SettingsPatch(showThumbnail: false, exportDir: ''),
            SettingsPatch(showThumbnail: false, primaryShortcut: ''),
          ]) {
            await expectLater(
              core.setSettings(patch),
              fails(CoreErrorCode.invalidArgument),
            );
          }
          final after = await core.getSettings();
          expect(after.jpegQuality, before.jpegQuality);
          expect(after.exportDir, before.exportDir);
          expect(after.showThumbnail, before.showThumbnail);
        },
      );

      test('set announces settings.changed with the new settings', () async {
        final before = await core.getSettings();
        addTearDown(
          () =>
              core.setSettings(SettingsPatch(stillFormat: before.stillFormat)),
        );
        final format = before.stillFormat == StillFormat.webp
            ? StillFormat.png
            : StillFormat.webp;
        await core.setSettings(SettingsPatch(stillFormat: format));
        final event = await log.next<SettingsChanged>(
          (e) => e.settings.stillFormat == format,
        );
        expect(event.settings.primaryShortcut, before.primaryShortcut);
      });

      test('retention can be a number of days or forever', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            before.retentionDays == null
                ? const SettingsPatch(keepForever: true)
                : SettingsPatch(retentionDays: before.retentionDays),
          ),
        );
        final days = await core.setSettings(
          const SettingsPatch(retentionDays: 30),
        );
        expect(days.retentionDays, 30);
        final forever = await core.setSettings(
          const SettingsPatch(keepForever: true),
        );
        expect(forever.retentionDays, isNull);
        expect((await core.getSettings()).retentionDays, isNull);
      });
    });

    test('permission status is reported', () async {
      final status = await core.permissionStatus();
      expect(Permission.values, contains(status.screenRecording));
      expect(Permission.values, contains(status.microphone));
      expect(Permission.values, contains(status.inputMonitoring));
      for (final kind in PermissionKind.values) {
        expect(Permission.values, contains(status.of(kind)));
      }
    });

    group('recording settings', () {
      test('get returns the recording keys in range', () async {
        final s = await core.getSettings();
        expect(s.recordFps, anyOf(30, 60));
        expect(s.recordCountdownS, anyOf(0, 3, 5));
        expect(RecordCodec.values, contains(s.recordCodec));
        for (final shortcut in [
          s.shortcutRecordStop,
          s.shortcutRecordPause,
          s.shortcutRecordMarker,
        ]) {
          expect(shortcut, anyOf(isNull, isNotEmpty));
        }
      });

      test('every recording key round-trips, nullable ones to null', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              recordCodec: before.recordCodec,
              recordFps: before.recordFps,
              recordMic: before.recordMic,
              recordMicDevice: Change(before.recordMicDevice),
              recordSystemAudio: before.recordSystemAudio,
              recordCountdownS: before.recordCountdownS,
              recordClicks: before.recordClicks,
              recordKeys: before.recordKeys,
              shortcutRecordStop: Change(before.shortcutRecordStop),
              shortcutRecordPause: Change(before.shortcutRecordPause),
              shortcutRecordMarker: Change(before.shortcutRecordMarker),
            ),
          ),
        );
        final set = await core.setSettings(
          SettingsPatch(
            recordCodec: before.recordCodec == RecordCodec.hevc
                ? RecordCodec.h264
                : RecordCodec.hevc,
            recordFps: before.recordFps == 60 ? 30 : 60,
            recordMic: !before.recordMic,
            recordMicDevice: const Change('conformance-device'),
            recordSystemAudio: !before.recordSystemAudio,
            recordCountdownS: before.recordCountdownS == 5 ? 3 : 5,
            recordClicks: !before.recordClicks,
            recordKeys: !before.recordKeys,
            shortcutRecordStop: const Change('cmd+shift+9'),
            shortcutRecordPause: const Change('ctrl+alt+p'),
            shortcutRecordMarker: const Change('ctrl+alt+m'),
          ),
        );
        expect(set.recordCodec, isNot(before.recordCodec));
        expect(set.recordFps, isNot(before.recordFps));
        expect(set.recordMic, !before.recordMic);
        expect(set.recordMicDevice, 'conformance-device');
        expect(set.recordSystemAudio, !before.recordSystemAudio);
        expect(set.recordCountdownS, isNot(before.recordCountdownS));
        expect(set.recordClicks, !before.recordClicks);
        expect(set.recordKeys, !before.recordKeys);
        expect(set.shortcutRecordStop, 'cmd+shift+9');
        expect(set.shortcutRecordPause, 'ctrl+alt+p');
        expect(set.shortcutRecordMarker, 'ctrl+alt+m');
        expect(set.primaryShortcut, before.primaryShortcut);

        final cleared = await core.setSettings(
          const SettingsPatch(
            recordMicDevice: Change(null),
            shortcutRecordStop: Change(null),
            shortcutRecordPause: Change(null),
            shortcutRecordMarker: Change(null),
          ),
        );
        expect(cleared.recordMicDevice, isNull);
        expect(cleared.shortcutRecordStop, isNull);
        expect(cleared.shortcutRecordPause, isNull);
        expect(cleared.shortcutRecordMarker, isNull);
        expect(cleared.recordFps, set.recordFps, reason: 'others unchanged');
        final after = await core.getSettings();
        expect(after.shortcutRecordStop, isNull);
        expect(after.recordKeys, set.recordKeys);
      });

      test('an unknown fps or countdown is invalid_argument', () async {
        final before = await core.getSettings();
        for (final patch in const [
          SettingsPatch(recordFps: 24),
          SettingsPatch(recordCountdownS: 4),
        ]) {
          await expectLater(
            core.setSettings(patch),
            fails(CoreErrorCode.invalidArgument),
          );
        }
        final after = await core.getSettings();
        expect(after.recordFps, before.recordFps);
        expect(after.recordCountdownS, before.recordCountdownS);
      });
    });

    group('library', () {
      test('list honours limit and offset and reports the total', () async {
        final all = await core.libraryList(const LibraryQuery(limit: 1000));
        expect(all.total, greaterThanOrEqualTo(all.items.length));
        final times = [
          for (final i in all.items) i.created.millisecondsSinceEpoch,
        ];
        expect(times, [...times]..sort((a, b) => b.compareTo(a)));

        final one = await core.libraryList(const LibraryQuery(limit: 1));
        expect(one.items.length, all.items.isEmpty ? 0 : 1);
        expect(one.total, all.total);

        final past = await core.libraryList(
          LibraryQuery(limit: 10, offset: all.total + 5),
        );
        expect(past.items, isEmpty);
        expect(past.total, all.total);
      });

      test('a query nothing matches gives an empty page', () async {
        final page = await core.libraryList(
          const LibraryQuery(query: 'zz-no-capture-is-called-this', limit: 10),
        );
        expect(page.items, isEmpty);
        expect(page.total, 0);
      });

      test('an unknown id is not_found everywhere', () async {
        const id = 'no-such-item';
        await expectLater(core.libraryGet(id), fails(CoreErrorCode.notFound));
        await expectLater(
          core.libraryDelete(id),
          fails(CoreErrorCode.notFound),
        );
        await expectLater(
          core.libraryReveal(id),
          fails(CoreErrorCode.notFound),
        );
        await expectLater(
          core.export(
            const ExportRequest(id: id, destination: ExportDestination.file),
          ),
          fails(CoreErrorCode.notFound),
        );
      });
    });

    group('ui.request', () {
      test('is re-broadcast with its args', () async {
        await core.uiRequest(
          UiAction.editorOpen,
          args: {'id': 'conformance-probe'},
        );
        final event = await log.next<UiRequested>(
          (e) => e.args['id'] == 'conformance-probe',
        );
        expect(event.action, UiAction.editorOpen);
      });

      test('without args arrives with none', () async {
        await core.uiRequest('conformance.probe');
        final event = await log.next<UiRequested>(
          (e) => e.action == 'conformance.probe',
        );
        expect(event.args, isEmpty);
      });
    });

    group('capture', () {
      test('content lists displays, one of them main', () async {
        try {
          final content = await core.captureContent();
          expect(content.displays.where((d) => d.main), hasLength(1));
          for (final d in content.displays) {
            expect(d.scale, greaterThan(0));
            expect(d.frame.w, greaterThan(0));
          }
        } on CoreException catch (e) {
          if (captureMustWork || e.code != CoreErrorCode.permissionDenied) {
            rethrow;
          }
          markTestSkipped('$e');
        }
      });

      test('take adds to the library and announces it', () async {
        final item = await capture();
        if (item == null) return;
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));

        expect(item.kind, CaptureKind.still);
        expect(item.widthPx, greaterThan(0));
        expect(item.heightPx, greaterThan(0));
        expect(item.edited, isFalse);
        expect(File(item.mediaPath).existsSync(), isTrue);
        expect(File(item.thumbPath).existsSync(), isTrue);

        final finished = await log.next<CaptureFinished>(
          (e) => e.item.id == item.id,
        );
        expect(finished.copied, isFalse);
        expect(finished.savedPath, isNull);
        final added = await log.next<LibraryChanged>(
          (e) => e.reason == LibraryChangeReason.added && e.id == item.id,
        );
        expect(
          log.indexOf(added),
          lessThan(log.indexOf(finished)),
          reason: 'library.changed comes before capture.finished',
        );

        final first = await core.libraryList(const LibraryQuery(limit: 1));
        expect(first.items.single.id, item.id);
        expect((await core.libraryGet(item.id)).title, item.title);
      });

      test('list filters by text and by kind', () async {
        final item = await capture();
        if (item == null) return;
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));

        Future<List<String>> ids(LibraryQuery q) async => [
          for (final i in (await core.libraryList(q)).items) i.id,
        ];
        expect(
          await ids(LibraryQuery(query: item.title.toUpperCase(), limit: 50)),
          contains(item.id),
          reason: 'search is by title, case-insensitively',
        );
        expect(
          await ids(const LibraryQuery(kind: CaptureKind.still, limit: 50)),
          contains(item.id),
        );
        expect(
          await ids(const LibraryQuery(kind: CaptureKind.video, limit: 50)),
          isNot(contains(item.id)),
        );
      });

      test('export writes the file asked for', () async {
        final item = await capture();
        if (item == null) return;
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        final dir = Directory.systemTemp.createTempSync('showoff-export');
        addTearDown(() => dir.deleteSync(recursive: true));

        final path = '${dir.path}/out.png';
        final result = await core.export(
          ExportRequest(
            id: item.id,
            destination: ExportDestination.file,
            format: StillFormat.png,
            path: path,
          ),
        );
        expect(result.path, path);
        final bytes = File(path).readAsBytesSync();
        expect(bytes.sublist(0, 4), [0x89, 0x50, 0x4e, 0x47]);
      });

      test('delete removes the item and announces it', () async {
        final item = await capture();
        if (item == null) return;

        await core.libraryDelete(item.id);
        await log.next<LibraryChanged>(
          (e) => e.reason == LibraryChangeReason.removed && e.id == item.id,
        );
        await expectLater(
          core.libraryGet(item.id),
          fails(CoreErrorCode.notFound),
        );
        final page = await core.libraryList(const LibraryQuery(limit: 50));
        expect(page.items.map((i) => i.id), isNot(contains(item.id)));
        await expectLater(
          core.libraryDelete(item.id),
          fails(CoreErrorCode.notFound),
        );
      });
    });

    group('edit', () {
      /// A fresh still opened for editing, closed and deleted when the test
      /// ends; null (and the test skipped) where this process cannot
      /// capture.
      Future<(CaptureItem, EditState)?> openFresh() async {
        final item = await capture();
        if (item == null) return null;
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        final state = await core.editOpen(item.id);
        addTearDown(
          () => core
              .editClose(state.session)
              .then<void>((_) {})
              .catchError((_) {}),
        );
        return (item, state);
      }

      const rect = RectangleShape(
        rect: PixelRect(10, 10, 40, 30),
        fill: AnnotColor.blue,
      );

      test('open starts from the capture, and again returns the same '
          'session', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (item, state) = opened;
        expect(state.id, item.id);
        expect(state.isFull, isTrue);
        expect(state.document!.base.widthPx, item.widthPx);
        expect(state.document!.base.heightPx, item.heightPx);
        expect(state.document!.objects, isEmpty);
        expect(state.document!.crop, isNull);
        expect(state.bounds, isEmpty);
        expect(state.stepNumbers, isEmpty);
        expect(state.outputWidthPx, item.widthPx);
        expect(state.outputHeightPx, item.heightPx);
        expect(state.canUndo, isFalse);
        expect(state.canRedo, isFalse);
        final again = await core.editOpen(item.id);
        expect(again.session, state.session);
        expect(again.revision, state.revision);
      });

      test('an unknown capture or session is not_found', () async {
        await expectLater(
          core.editOpen('no-such-item'),
          fails(CoreErrorCode.notFound),
        );
        const session = 987654321;
        await expectLater(
          core.editApply(session, const EditCommand.clear()),
          fails(CoreErrorCode.notFound),
        );
        await expectLater(
          core.editUndo(session),
          fails(CoreErrorCode.notFound),
        );
        await expectLater(
          core.editClose(session),
          fails(CoreErrorCode.notFound),
        );
      });

      test('apply adds an object, names it, measures it and announces '
          'the change', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final added = await core.editApply(
          state.session,
          const EditCommand.add(rect),
        );
        expect(added.isFull, isTrue);
        final id = added.touched!;
        expect(added.document!.objects.single.id, id);
        expect(added.document!.objects.single.shape, rect);
        expect(added.revision, greaterThan(state.revision));
        expect(added.canUndo, isTrue);
        final bounds = added.bounds![id]!;
        expect(bounds.contains(const PixelPoint(10, 10)), isTrue);
        expect(bounds.contains(const PixelPoint(50, 40)), isTrue);
        expect(added.touchedBounds, bounds);
        await log.next<EditChanged>(
          (e) => e.session == state.session && e.revision == added.revision,
        );
      });

      test('a gesture is one undo step and its replies are slim', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        const gesture = 41;
        const arrow = ArrowShape(
          from: PixelPoint(5, 5),
          to: PixelPoint(20, 20),
        );
        final first = await core.editApply(
          state.session,
          const EditCommand.add(arrow),
          gesture: gesture,
        );
        expect(first.isFull, isFalse);
        expect(first.bounds, isNull);
        final id = first.touched!;
        expect(first.touchedBounds, isNotNull);
        for (var i = 1; i <= 3; i++) {
          final step = await core.editApply(
            state.session,
            EditCommand.update(
              id,
              arrow.copyWith(to: PixelPoint(20.0 + i, 30)),
            ),
            gesture: gesture,
          );
          expect(step.isFull, isFalse);
          expect(step.touched, id);
        }
        final ended = await core.editEndGesture(state.session);
        expect(ended.isFull, isTrue);
        expect(
          (ended.document!.object(id)!.shape as ArrowShape).to,
          const PixelPoint(23, 30),
        );
        final undone = await core.editUndo(state.session);
        expect(undone.document!.objects, isEmpty);
        expect(undone.canUndo, isFalse);
        expect(undone.canRedo, isTrue);
      });

      test(
        'undo and redo walk the history; a new edit drops the redo',
        () async {
          final opened = await openFresh();
          if (opened == null) return;
          final (_, state) = opened;
          final s = state.session;
          final a = (await core.editApply(
            s,
            const EditCommand.add(rect),
          )).touched!;
          final moved = await core.editApply(s, EditCommand.move(a, 5, -2));
          expect(
            (moved.document!.object(a)!.shape as RectangleShape).rect,
            const PixelRect(15, 8, 40, 30),
          );
          final undone = await core.editUndo(s);
          expect(
            (undone.document!.object(a)!.shape as RectangleShape).rect,
            rect.rect,
          );
          expect(undone.canRedo, isTrue);
          final redone = await core.editRedo(s);
          expect(
            (redone.document!.object(a)!.shape as RectangleShape).rect,
            const PixelRect(15, 8, 40, 30),
          );
          await core.editUndo(s);
          final fresh = await core.editApply(s, EditCommand.remove(a));
          expect(fresh.canRedo, isFalse);
          expect(fresh.document!.objects, isEmpty);
          final nothing = await core.editRedo(s);
          expect(nothing.revision, fresh.revision);
        },
      );

      test(
        'a refused command is invalid_argument and changes nothing',
        () async {
          final opened = await openFresh();
          if (opened == null) return;
          final (_, state) = opened;
          await expectLater(
            core.editApply(state.session, const EditCommand.remove(424242)),
            fails(CoreErrorCode.invalidArgument),
          );
          await expectLater(
            core.editApply(
              state.session,
              const EditCommand.setCrop(PixelRect(-500, -500, 10, 10)),
            ),
            fails(CoreErrorCode.invalidArgument),
          );
          final after = await core.editEndGesture(state.session);
          expect(after.revision, state.revision);
          expect(after.canUndo, isFalse);
        },
      );

      test('step numbers follow paint order', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final s = state.session;
        Future<int> add(AnnotShape shape) async =>
            (await core.editApply(s, EditCommand.add(shape))).touched!;
        final one = await add(const StepShape(center: PixelPoint(20, 20)));
        await add(rect);
        final two = await add(const StepShape(center: PixelPoint(60, 20)));
        var now = await core.editEndGesture(s);
        expect(now.stepNumbers, {one: 1, two: 2});
        now = await core.editApply(s, EditCommand.reorder(two, 0));
        expect(now.stepNumbers, {two: 1, one: 2});
        now = await core.editApply(s, EditCommand.remove(two));
        expect(now.stepNumbers, {one: 1});
      });

      test('crop is rounded, clipped, and sets the output size', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (item, state) = opened;
        final cropped = await core.editApply(
          state.session,
          const EditCommand.setCrop(PixelRect(10.4, 20.6, 50.2, 40)),
        );
        expect(cropped.document!.crop, const PixelRect(10, 21, 51, 40));
        expect(cropped.outputWidthPx, 51);
        expect(cropped.outputHeightPx, 40);
        final clipped = await core.editApply(
          state.session,
          EditCommand.setCrop(PixelRect(item.widthPx - 10.0, 0, 100, 10)),
        );
        expect(clipped.outputWidthPx, 10);
        final whole = await core.editApply(
          state.session,
          const EditCommand.setCrop(null),
        );
        expect(whole.document!.crop, isNull);
        expect(whole.outputWidthPx, item.widthPx);
      });

      test('hit test lists what is under a point, topmost first', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final s = state.session;
        final back = (await core.editApply(
          s,
          const EditCommand.add(rect),
        )).touched!;
        final front = (await core.editApply(
          s,
          EditCommand.add(rect.copyWith(rect: const PixelRect(30, 20, 40, 30))),
        )).touched!;
        expect(await core.editHitTest(s, const PixelPoint(40, 30)), [
          front,
          back,
        ]);
        expect(await core.editHitTest(s, const PixelPoint(15, 15)), [back]);
        expect(await core.editHitTest(s, const PixelPoint(200, 200)), isEmpty);
      });

      test('revert is one undoable step back to the capture', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (item, state) = opened;
        final s = state.session;
        await core.editApply(s, const EditCommand.add(rect));
        await core.editApply(
          s,
          const EditCommand.setCrop(PixelRect(0, 0, 20, 20)),
        );
        final reverted = await core.editRevert(s);
        expect(reverted.document!.objects, isEmpty);
        expect(reverted.document!.crop, isNull);
        expect(reverted.outputWidthPx, item.widthPx);
        final back = await core.editUndo(s);
        expect(back.document!.objects, hasLength(1));
        expect(back.document!.crop, isNotNull);
      });

      test('close renders the edit, announces it, and the edit is there '
          'next time', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (item, state) = opened;
        final s = state.session;
        final id = (await core.editApply(
          s,
          const EditCommand.add(rect),
        )).touched!;
        final closed = await core.editClose(s);
        expect(closed.id, item.id);
        expect(closed.edited, isTrue);
        expect(closed.sourcePath, item.sourcePath);
        expect(closed.mediaPath, isNot(closed.sourcePath));
        expect(File(closed.mediaPath).existsSync(), isTrue);
        await log.next<EditClosed>((e) => e.session == s && e.id == item.id);
        await log.next<LibraryChanged>(
          (e) => e.reason == LibraryChangeReason.updated && e.id == item.id,
        );
        expect((await core.libraryGet(item.id)).edited, isTrue);
        await expectLater(core.editUndo(s), fails(CoreErrorCode.notFound));

        final reopened = await core.editOpen(item.id);
        addTearDown(
          () => core
              .editClose(reopened.session)
              .then<void>((_) {})
              .catchError((_) {}),
        );
        expect(reopened.document!.objects.single.id, id);
        expect(reopened.document!.objects.single.shape, rect);
        expect(reopened.canUndo, isFalse, reason: 'history is per session');

        await core.editRevert(reopened.session);
        final plain = await core.editClose(reopened.session);
        expect(plain.edited, isFalse);
        expect(plain.mediaPath, plain.sourcePath);
      });

      test('export of a capture being edited includes the edit', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (item, state) = opened;
        await core.editApply(
          state.session,
          const EditCommand.setCrop(PixelRect(0, 0, 24, 16)),
        );
        final dir = Directory.systemTemp.createTempSync('showoff-export');
        addTearDown(() => dir.deleteSync(recursive: true));
        final path = '${dir.path}/edited.png';
        final result = await core.export(
          ExportRequest(
            id: item.id,
            destination: ExportDestination.file,
            format: StillFormat.png,
            path: path,
          ),
        );
        expect(result.path, path);
        final bytes = File(path).readAsBytesSync();
        expect(bytes.sublist(0, 4), [0x89, 0x50, 0x4e, 0x47]);
      });
    });

    group('recording, idle', () {
      test('open and ack_recovered of an unknown id are not_found', () async {
        await expectLater(
          core.libraryOpen('no-such-item'),
          fails(CoreErrorCode.notFound),
        );
        await expectLater(
          core.libraryAckRecovered('no-such-item'),
          fails(CoreErrorCode.notFound),
        );
      });

      test('with none running, status is null and the controls are '
          'not_recording', () async {
        expect(await core.recordStatus(), isNull);
        for (final op in <Future<Object?> Function()>[
          core.recordPause,
          core.recordResume,
          core.recordStop,
          core.recordDiscard,
          core.recordRestart,
          core.recordMarker,
          () => core.recordSetMic(enabled: false),
        ]) {
          await expectLater(op(), fails(CoreErrorCode.notRecording));
        }
      });
    });

    group('recording', skip: skipRecording, () {
      /// Recording settings that never raise a privacy prompt: no mic, no
      /// clicks, no keys. Restored when the test ends.
      Future<void> quietSettings() async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              recordMic: before.recordMic,
              recordClicks: before.recordClicks,
              recordKeys: before.recordKeys,
              recordCountdownS: before.recordCountdownS,
            ),
          ),
        );
        await core.setSettings(
          const SettingsPatch(
            recordMic: false,
            recordClicks: false,
            recordKeys: false,
            recordCountdownS: 0,
          ),
        );
      }

      /// Starts a quiet recording of the main display, or null (and the test
      /// skipped) where this process cannot capture. Whatever is still
      /// running when the test ends is discarded.
      Future<RecordingState?> start() async {
        final status = await core.permissionStatus();
        if (status.screenRecording != Permission.granted && !captureMustWork) {
          markTestSkipped('Screen Recording is ${status.screenRecording.name}');
          return null;
        }
        await quietSettings();
        final content = await core.captureContent();
        final display = content.displays.firstWhere((d) => d.main);
        addTearDown(() => core.recordDiscard().catchError((_) {}));
        return core.recordStart(
          CaptureTarget.display(display.id),
          mic: false,
          systemAudio: false,
          countdownS: 0,
        );
      }

      test('audio devices are listed, at most one the default', () async {
        final inputs = await core.audioDevices();
        expect(inputs.where((d) => d.isDefault).length, lessThanOrEqualTo(1));
        for (final d in inputs) {
          expect(d.id, isNotEmpty);
          expect(d.name, isNotEmpty);
        }
      });

      test('prepare is idempotent', () async {
        await core.recordPrepare();
        await core.recordPrepare();
        expect(await core.recordStatus(), isNull);
      });

      test('a recording pauses, resumes, takes a marker and stops into a '
          'video in the library', () async {
        final started = await start();
        if (started == null) return;
        expect(started.phase, RecordingPhase.recording);
        expect(started.mic.enabled, isFalse);
        expect(started.systemAudio, isFalse);
        expect(started.keys, isFalse);
        expect(started.widthPx, greaterThan(0));
        expect((await core.recordStatus())!.id, started.id);
        await log.next<RecordStateChanged>((e) => e.state?.id == started.id);

        await expectLater(
          core.recordStart(started.target, countdownS: 0),
          fails(CoreErrorCode.busy),
        );

        await Future<void>.delayed(const Duration(milliseconds: 600));
        final paused = await core.recordPause();
        expect(paused.phase, RecordingPhase.paused);
        final resumed = await core.recordResume();
        expect(resumed.phase, RecordingPhase.recording);
        final at = await core.recordMarker(label: 'conformance');
        expect(at, greaterThanOrEqualTo(0));
        expect((await core.recordStatus())!.markers, contains(at));
        await Future<void>.delayed(const Duration(milliseconds: 600));

        final item = await core.recordStop();
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        expect(item.id, started.id);
        expect(item.kind, CaptureKind.video);
        expect(item.recovered, isFalse);
        expect(item.durationMs, isNotNull);
        expect(item.markers, contains(at));
        expect(item.tracks!.mic, isFalse);
        expect(item.tracks!.systemAudio, isFalse);
        expect(item.mediaPath, endsWith('recording.mp4'));
        expect(File(item.mediaPath).existsSync(), isTrue);
        expect(File(item.thumbPath).existsSync(), isTrue);
        expect(await core.recordStatus(), isNull);

        final finished = await log.next<RecordFinished>(
          (e) => e.item.id == item.id,
        );
        expect(finished.reason, RecordEndReason.stopped);
        final added = await log.next<LibraryChanged>(
          (e) => e.reason == LibraryChangeReason.added && e.id == item.id,
        );
        final ended = await log.next<RecordStateChanged>(
          (e) => e.state == null,
        );
        expect(log.indexOf(added), lessThan(log.indexOf(finished)));
        expect(log.indexOf(finished), lessThan(log.indexOf(ended)));

        expect((await core.libraryGet(item.id)).kind, CaptureKind.video);
        final videos = await core.libraryList(
          const LibraryQuery(kind: CaptureKind.video, limit: 50),
        );
        expect(videos.items.map((i) => i.id), contains(item.id));
        await expectLater(
          core.editOpen(item.id),
          fails(CoreErrorCode.unsupported),
        );
        // Settled: not recovered, so acknowledging changes nothing.
        expect((await core.libraryAckRecovered(item.id)).recovered, isFalse);
      });

      test('discard leaves nothing behind', () async {
        final started = await start();
        if (started == null) return;
        await core.recordDiscard();
        expect(await core.recordStatus(), isNull);
        await log.next<RecordStateChanged>((e) => e.state == null);
        await expectLater(
          core.libraryGet(started.id),
          fails(CoreErrorCode.notFound),
        );
      });

      test('restart starts again on the same target', () async {
        final started = await start();
        if (started == null) return;
        final again = await core.recordRestart();
        expect(again.id, isNot(started.id));
        expect(again.target, started.target);
        expect(again.systemAudio, started.systemAudio);
        expect((await core.recordStatus())!.id, again.id);
        await core.recordDiscard();
        await expectLater(
          core.libraryGet(started.id),
          fails(CoreErrorCode.notFound),
        );
      });

      test('the mic can be turned off while recording', () async {
        final started = await start();
        if (started == null) return;
        final state = await core.recordSetMic(enabled: false);
        expect(state.mic.enabled, isFalse);
        expect(state.id, started.id);
        await core.recordDiscard();
      });
    });
  });
}

/// Records events from the moment a test starts, so an event that arrives
/// before the test begins to wait for it is not missed.
class _EventLog {
  _EventLog(Stream<CoreEvent> events) {
    _sub = events.listen((event) {
      _seen.add(event);
      _arrived.add(null);
    });
  }

  final _seen = <CoreEvent>[];
  final _arrived = StreamController<void>.broadcast();
  late final StreamSubscription<CoreEvent> _sub;

  /// The first event of type [T] matching [test], seen already or arriving
  /// within five seconds.
  Future<T> next<T extends CoreEvent>(bool Function(T) test) async {
    T? find() => _seen.whereType<T>().where(test).firstOrNull;
    final deadline = DateTime.now().add(const Duration(seconds: 5));
    while (true) {
      final found = find();
      if (found != null) return found;
      final left = deadline.difference(DateTime.now());
      if (left.isNegative) {
        fail(
          'no matching $T within 5 s; saw ${_seen.map((e) => e.runtimeType)}',
        );
      }
      await _arrived.stream.first
          .timeout(left, onTimeout: () {})
          .catchError((_) {});
    }
  }

  /// Where [event] came in the order of arrival.
  int indexOf(CoreEvent event) => _seen.indexOf(event);

  Future<void> close() async {
    await _sub.cancel();
    await _arrived.close();
  }
}
