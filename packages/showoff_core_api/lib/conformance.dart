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
///
/// [skipVideo], when given, skips the tests that need a video edit session
/// or a working render queue (`video.*` on a real recording,
/// `export.preset_save`, `export.enqueue` and after), with that reason. The
/// answers that need neither (presets listed, built-ins not deletable,
/// unknown sessions and jobs) are always tested. [makeVideo] supplies the
/// recording the video tests edit; by default one is recorded as the
/// recording tests do (about 1.5 s of the main display).
///
/// [skipM4], when given, skips the import and storyboard tests (which
/// import generated PNGs from a temp folder and delete what they made);
/// the M4 settings are always tested. [skipNarration] skips the voiceover
/// and narration tests, which record the microphone for a few seconds into
/// the core's data root and delete it. [elapse] moves a core's clock on
/// (a fake's); without it those tests wait in real time.
///
/// [skipShows], when given, skips the show plan tests (show items made of
/// imported generated PNGs, plan edits, availability); the M5 settings are
/// always tested. [skipLiveShow] skips the show sessions of slides only
/// (they record the mic, a tone in the real core's tests, for a few
/// seconds). [skipLiveSources] skips the show sessions with a live display
/// source, which record the main display for about two seconds, and the
/// angle edits on their result.
///
/// [skipLive], when given, skips the live annotation session tests (M6:
/// `live.*` with gestures in global points; nothing is recorded and no
/// overlay is drawn by the core); the M6 settings are always tested.
void coreApiConformance(
  String name,
  Future<CoreApi> Function() create, {
  bool captureMustWork = false,
  String? skipRecording,
  String? skipVideo,
  Future<CaptureItem?> Function(CoreApi core)? makeVideo,
  String? skipM4,
  String? skipNarration,
  Future<void> Function(CoreApi core, Duration time)? elapse,
  String? skipShows,
  String? skipLiveShow,
  String? skipLiveSources,
  String? skipLive,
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
    Future<CaptureItem?> capture({bool? edit}) async {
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
          edit: edit,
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
        expect(s.recordCountdownS, anyOf(0, 3, 5, 10));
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

      test('the capture bar keys round-trip and are checked', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              openEditorAfterStill: before.openEditorAfterStill,
              openEditorAfterRecording: before.openEditorAfterRecording,
              stillDelayS: before.stillDelayS,
              stillCursor: before.stillCursor,
              recordCursor: before.recordCursor,
              recordCountdownS: before.recordCountdownS,
              shortcutScreenshotOpen: Change(before.shortcutScreenshotOpen),
              shortcutRecordOpen: Change(before.shortcutRecordOpen),
            ),
          ),
        );
        expect(before.stillDelayS, anyOf(0, 3, 5, 10));
        final set = await core.setSettings(
          SettingsPatch(
            openEditorAfterStill: !before.openEditorAfterStill,
            openEditorAfterRecording: !before.openEditorAfterRecording,
            stillDelayS: before.stillDelayS == 10 ? 3 : 10,
            stillCursor: !before.stillCursor,
            recordCursor: !before.recordCursor,
            recordCountdownS: before.recordCountdownS == 10 ? 3 : 10,
            shortcutScreenshotOpen: const Change('ctrl+alt+3'),
            shortcutRecordOpen: const Change('ctrl+alt+5'),
          ),
        );
        expect(set.openEditorAfterStill, !before.openEditorAfterStill);
        expect(set.openEditorAfterRecording, !before.openEditorAfterRecording);
        expect(set.stillDelayS, before.stillDelayS == 10 ? 3 : 10);
        expect(set.stillCursor, !before.stillCursor);
        expect(set.recordCursor, !before.recordCursor);
        expect(set.recordCountdownS, before.recordCountdownS == 10 ? 3 : 10);
        expect(set.shortcutScreenshotOpen, 'ctrl+alt+3');
        expect(set.shortcutRecordOpen, 'ctrl+alt+5');
        final cleared = await core.setSettings(
          const SettingsPatch(
            shortcutScreenshotOpen: Change(null),
            shortcutRecordOpen: Change(null),
          ),
        );
        expect(cleared.shortcutScreenshotOpen, isNull);
        expect(cleared.shortcutRecordOpen, isNull);
        expect(
          cleared.stillCursor,
          set.stillCursor,
          reason: 'others unchanged',
        );
        for (final patch in const [
          SettingsPatch(stillDelayS: 2),
          SettingsPatch(recordCountdownS: 7),
          SettingsPatch(shortcutRecordOpen: Change('not a key')),
        ]) {
          await expectLater(
            core.setSettings(patch),
            fails(CoreErrorCode.invalidArgument),
          );
        }
      });

      test('the copy text keys round-trip and are checked', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              stillCopyText: before.stillCopyText,
              shortcutTextOpen: Change(before.shortcutTextOpen),
            ),
          ),
        );
        final set = await core.setSettings(
          SettingsPatch(
            stillCopyText: !before.stillCopyText,
            shortcutTextOpen: const Change('ctrl+alt+6'),
          ),
        );
        expect(set.stillCopyText, !before.stillCopyText);
        expect(set.shortcutTextOpen, 'ctrl+alt+6');
        final cleared = await core.setSettings(
          const SettingsPatch(shortcutTextOpen: Change(null)),
        );
        expect(cleared.shortcutTextOpen, isNull);
        expect(cleared.stillCopyText, set.stillCopyText);
        await expectLater(
          core.setSettings(
            const SettingsPatch(shortcutTextOpen: Change('not a key')),
          ),
          fails(CoreErrorCode.invalidArgument),
        );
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

      test('capture.text needs one source and a known still', () async {
        await expectLater(
          core.captureText(),
          fails(CoreErrorCode.invalidArgument),
        );
        await expectLater(
          core.captureText(
            target: const CaptureTarget.display(1),
            id: 'no-such-capture',
          ),
          fails(CoreErrorCode.invalidArgument),
        );
        await expectLater(
          core.captureText(id: 'no-such-capture'),
          fails(CoreErrorCode.notFound),
        );
      });

      test('capture.text of a library still keeps nothing new', () async {
        final item = await capture();
        if (item == null) return;
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        final total = (await core.libraryList(
          const LibraryQuery(limit: 1),
        )).total;
        final CaptureTextResult reply;
        try {
          reply = await core.captureText(id: item.id, copy: false);
        } on CoreException catch (e) {
          if (captureMustWork || e.code != CoreErrorCode.unsupported) rethrow;
          markTestSkipped('$e');
          return;
        }
        // Whatever the screen held: the shape, never the words.
        expect(reply.copied, isFalse);
        expect(reply.text, reply.lines.map((l) => l.text).join('\n'));
        for (final line in reply.lines) {
          expect(line.box.x, inInclusiveRange(-0.01, 1.01));
          expect(line.box.y, inInclusiveRange(-0.01, 1.01));
          expect(line.confidence, inInclusiveRange(0, 1));
        }
        expect(
          (await core.libraryList(const LibraryQuery(limit: 1))).total,
          total,
        );
      });

      test('take with edit asks for the editor after finished', () async {
        final item = await capture(edit: true);
        if (item == null) return;
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        final finished = await log.next<CaptureFinished>(
          (e) => e.item.id == item.id,
        );
        expect(finished.openedEditor, isTrue);
        final open = await log.next<UiRequested>(
          (e) => e.action == UiAction.editorOpen && e.args['id'] == item.id,
        );
        expect(log.indexOf(finished), lessThan(log.indexOf(open)));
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
        expect(finished.openedEditor, isFalse);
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

    group('video and export, idle', () {
      test('presets list the built-ins, mp4-source first', () async {
        final presets = await core.exportPresets();
        final builtin = presets.where((p) => p.builtin).toList();
        expect(builtin.map((p) => p.id), [
          'mp4-source',
          'mp4-1080p',
          'mp4-720p',
          'gif-720p',
          'gif-480p',
          'webp-720p',
          'audio-m4a',
        ]);
        expect(builtin.first.format, ExportFormat.mp4);
        expect(builtin.first.codec, ExportCodec.hevc);
        expect(builtin.last.format, ExportFormat.m4a);
        for (final p in presets) {
          expect(p.id, isNotEmpty);
          expect(p.name, isNotEmpty);
        }
        expect((await core.getSettings()).exportPreset, isNotEmpty);
      });

      test('a built-in preset cannot be deleted; an unknown one is '
          'not_found', () async {
        await expectLater(
          core.exportPresetDelete('mp4-source'),
          fails(CoreErrorCode.invalidArgument),
        );
        await expectLater(
          core.exportPresetDelete('no-such-preset'),
          fails(CoreErrorCode.notFound),
        );
      });

      test('unknown jobs are job_not_found', () async {
        final jobs = await core.exportJobs();
        const job = 987654321;
        expect(jobs.map((j) => j.id), isNot(contains(job)));
        for (final op in <Future<Object?> Function()>[
          () => core.exportCancel(job),
          () => core.exportRetry(job),
          () => core.exportRemove(job),
        ]) {
          await expectLater(op(), fails(CoreErrorCode.jobNotFound));
        }
      });

      test('an unknown session or capture is not_found', () async {
        await expectLater(
          core.videoOpen('no-such-item'),
          fails(CoreErrorCode.notFound),
        );
        const session = 987654321;
        for (final op in <Future<Object?> Function()>[
          () => core.videoApply(session, const MarkerCommand(tUs: 0)),
          () => core.videoUndo(session),
          () => core.videoPlay(session),
          () => core.videoSeek(session, 0),
          () => core.videoClose(session),
        ]) {
          await expectLater(op(), fails(CoreErrorCode.notFound));
        }
      });

      test('video.open on a still is invalid_argument', () async {
        final item = await capture();
        if (item == null) return;
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        await expectLater(
          core.videoOpen(item.id),
          fails(CoreErrorCode.invalidArgument),
        );
      });

      test('editor and export settings round-trip', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              editorCursorSize: before.editorCursorSize,
              editorCursorSmoothing: before.editorCursorSmoothing,
              editorClickRings: before.editorClickRings,
              editorHideIdleCursor: before.editorHideIdleCursor,
              exportPreset: before.exportPreset,
            ),
          ),
        );
        final after = await core.setSettings(
          SettingsPatch(
            editorCursorSize: 2,
            editorCursorSmoothing: 0.25,
            editorClickRings: !before.editorClickRings,
            editorHideIdleCursor: !before.editorHideIdleCursor,
            exportPreset: 'gif-480p',
          ),
        );
        expect(after.editorCursorSize, 2);
        expect(after.editorCursorSmoothing, 0.25);
        expect(after.editorClickRings, !before.editorClickRings);
        expect(after.editorHideIdleCursor, !before.editorHideIdleCursor);
        expect(after.exportPreset, 'gif-480p');
        expect((await core.getSettings()).exportPreset, 'gif-480p');
        await expectLater(
          core.setSettings(const SettingsPatch(editorCursorSize: 9)),
          fails(CoreErrorCode.invalidArgument),
        );
      });
    });

    group('video', skip: skipVideo, () {
      /// A recording to edit, deleted when the test ends; null (and the
      /// test skipped) where this process cannot record.
      Future<CaptureItem?> video() async {
        CaptureItem? item;
        if (makeVideo != null) {
          item = await makeVideo(core);
        } else {
          final status = await core.permissionStatus();
          if (status.screenRecording != Permission.granted) {
            markTestSkipped(
              'Screen Recording is ${status.screenRecording.name}',
            );
            return null;
          }
          final before = await core.getSettings();
          await core.setSettings(
            const SettingsPatch(
              recordMic: false,
              recordClicks: false,
              recordKeys: false,
              recordCountdownS: 0,
            ),
          );
          try {
            final content = await core.captureContent();
            final display = content.displays.firstWhere((d) => d.main);
            await core.recordStart(
              CaptureTarget.display(display.id),
              mic: false,
              systemAudio: false,
              countdownS: 0,
            );
            await Future<void>.delayed(const Duration(milliseconds: 1500));
            item = await core.recordStop();
          } finally {
            await core.setSettings(
              SettingsPatch(
                recordMic: before.recordMic,
                recordClicks: before.recordClicks,
                recordKeys: before.recordKeys,
                recordCountdownS: before.recordCountdownS,
              ),
            );
          }
        }
        if (item == null) return null;
        final id = item.id;
        addTearDown(() => core.libraryDelete(id).catchError((_) {}));
        return item;
      }

      /// A fresh recording open for editing; closed when the test ends.
      Future<(CaptureItem, VideoState)?> openFresh() async {
        final item = await video();
        if (item == null) return null;
        final state = await core.videoOpen(item.id);
        addTearDown(
          () => core
              .videoClose(state.session)
              .then<void>((_) {})
              .catchError((_) {}),
        );
        return (item, state);
      }

      test('open builds the document from the recording, and again returns '
          'the same session', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (item, state) = opened;
        expect(state.id, item.id);
        expect(state.isFull, isTrue);
        final doc = state.document!;
        expect(doc.primaryMedia, isNotNull);
        expect(doc.primaryMedia!.kind, MediaKind.video);
        expect(doc.primaryMedia!.durationUs, greaterThan(0));
        expect(doc.tracks.first.kind, MediaKind.video);
        final clip = doc.tracks.first.clips.single;
        expect(clip.startUs, 0);
        expect(clip.media, doc.primary);
        expect(state.durationUs, doc.durationUs);
        expect(state.durationUs, greaterThan(0));
        expect(state.playheadUs, 0);
        expect(state.playing, isFalse);
        expect(state.outputWidthPx, doc.outputWidthPx);
        expect(state.outputHeightPx, doc.outputHeightPx);
        expect(doc.camera.keys, isEmpty);
        expect(doc.annotations.objects, isEmpty);
        expect(state.canUndo, isFalse);
        expect(state.canRedo, isFalse);
        final again = await core.videoOpen(item.id);
        expect(again.session, state.session);
      });

      test('split, undo and redo; the change is announced', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final mid = state.durationUs ~/ 2;
        final split = await core.videoApply(
          state.session,
          SplitCommand(atUs: mid),
        );
        expect(split.isFull, isTrue);
        final clips = split.document!.tracks.first.clips;
        expect(clips, hasLength(2));
        expect(clips[0].endUs, lessThanOrEqualTo(clips[1].startUs));
        expect(clips[1].startUs, mid);
        expect(split.touched, contains(clips[1].id));
        expect(split.canUndo, isTrue);
        expect(split.durationUs, state.durationUs);
        await log.next<VideoChanged>(
          (e) => e.session == state.session && e.revision == split.revision,
        );
        final undone = await core.videoUndo(state.session);
        expect(undone.document!.tracks.first.clips, hasLength(1));
        expect(undone.canRedo, isTrue);
        final redone = await core.videoRedo(state.session);
        expect(redone.document!.tracks.first.clips, hasLength(2));
      });

      test('a ripple delete shortens the timeline; keyframes stay on the '
          'content', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final quarter = state.durationUs ~/ 4;
        await core.videoApply(
          state.session,
          BatchCommand([
            SplitCommand(atUs: quarter),
            SplitCommand(atUs: quarter * 2),
          ]),
        );
        final key = CameraKey(
          tUs: quarter * 3,
          rect: state.document!.camera.base,
        );
        await core.videoApply(state.session, CameraKeysCommand([key]));
        final withKey = await core.videoEndGesture(state.session);
        final middle = withKey.document!.tracks.first.clips[1];
        final deleted = await core.videoApply(
          state.session,
          DeleteClipsCommand(clips: [middle.id], ripple: true),
        );
        expect(
          deleted.durationUs,
          closeTo(state.durationUs - middle.durationUs, 2),
        );
        expect(deleted.document!.tracks.first.clips, hasLength(2));
        expect(deleted.document!.camera.keys.single.tUs, key.tUs);
      });

      test('a gesture is one undo step and its replies are slim', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        const gesture = 7;
        for (final size in [1.25, 1.5, 2.0]) {
          final step = await core.videoApply(
            state.session,
            CursorCommand(size: size),
            gesture: gesture,
          );
          expect(step.isFull, isFalse);
        }
        final ended = await core.videoEndGesture(state.session);
        expect(ended.isFull, isTrue);
        expect(ended.document!.cursor.size, 2.0);
        final undone = await core.videoUndo(state.session);
        expect(undone.document!.cursor.size, state.document!.cursor.size);
        expect(undone.canUndo, isFalse);
      });

      test('annotations take in and out points in source time', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final out = state.durationUs ~/ 2;
        final added = await core.videoApply(
          state.session,
          AnnotCommand(
            const EditCommand.add(
              RectangleShape(
                rect: PixelRect(10, 10, 40, 30),
                fill: AnnotColor.blue,
              ),
            ),
            inUs: 0,
            outUs: out,
          ),
        );
        final id = added.touched!.single;
        final object = added.document!.annotations.object(id)!;
        expect(object.inUs, 0);
        expect(object.outUs, out);
        expect(added.bounds!.keys, contains(id));
        expect(
          await core.videoHitTest(state.session, const PixelPoint(20, 20)),
          [id],
        );
        final cleared = await core.videoApply(
          state.session,
          AnnotTimeCommand(id: id, outUs: const Change(null)),
        );
        expect(cleared.document!.annotations.object(id)!.outUs, isNull);
        await core.videoSeek(state.session, out + 1000);
        final keyed = await core.videoApply(
          state.session,
          AnnotKeysCommand(
            id: id,
            prop: AnnotProp.opacity,
            keys: const [
              VideoKey(tUs: 0, value: 0),
              VideoKey(tUs: 100000, value: 1),
            ],
          ),
        );
        expect(
          keyed.document!.annotations.object(id)!.keys[AnnotProp.opacity],
          hasLength(2),
        );
      });

      test('commands the document refuses are invalid_argument', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final clip = state.document!.tracks.first.clips.single;
        await expectLater(
          core.videoApply(
            state.session,
            SpeedCommand(clips: [clip.id], speed: 10),
          ),
          fails(CoreErrorCode.invalidArgument),
        );
        await expectLater(
          core.videoApply(
            state.session,
            const DeleteClipsCommand(clips: [987654321]),
          ),
          fails(CoreErrorCode.invalidArgument),
        );
        expect((await core.videoEndGesture(state.session)).canUndo, isFalse);
      });

      test('seek, step, play and pause move the playhead', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final half = state.durationUs ~/ 2;
        final sought = await core.videoSeek(state.session, half);
        expect(sought.playheadUs, closeTo(half, 1000));
        await log.next<VideoPlayhead>((e) => e.session == state.session);
        final stepped = await core.videoStep(state.session, 1);
        expect(stepped.playheadUs, greaterThan(sought.playheadUs));
        final back = await core.videoStep(state.session, -1);
        expect(back.playheadUs, lessThan(stepped.playheadUs));
        final playing = await core.videoPlay(state.session);
        expect(playing.playing, isTrue);
        expect(playing.rate, 1);
        final paused = await core.videoPause(state.session);
        expect(paused.playing, isFalse);
        final start = await core.videoSeek(state.session, -5);
        expect(start.playheadUs, 0);
      });

      test('filmstrip frames are files; waveform peaks are 0 to 1', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (_, state) = opened;
        final frames = await core.videoFilmstrip(state.session, 3, 40);
        expect(frames, hasLength(3));
        for (final f in frames) {
          expect(File(f.path).existsSync(), isTrue);
          expect(f.tUs, inInclusiveRange(0, state.durationUs));
        }
        final audio = state.document!.audioTracks.firstOrNull;
        if (audio != null) {
          final peaks = await core.videoWaveform(state.session, audio.id, 50);
          expect(peaks, hasLength(50));
          expect(peaks, everyElement(inInclusiveRange(0, 1)));
        }
      });

      test('close keeps the edit, marks the item edited and announces it; '
          'revert goes back', () async {
        final opened = await openFresh();
        if (opened == null) return;
        final (item, state) = opened;
        await core.videoApply(
          state.session,
          SplitCommand(atUs: state.durationUs ~/ 2),
        );
        final closed = await core.videoClose(state.session);
        expect(closed.id, item.id);
        expect(closed.edited, isTrue);
        expect(closed.editedAt, isNotNull);
        await log.next<VideoClosed>((e) => e.session == state.session);
        await log.next<LibraryChanged>(
          (e) => e.id == item.id && e.reason == LibraryChangeReason.updated,
        );
        expect((await core.libraryGet(item.id)).edited, isTrue);
        await expectLater(
          core.videoUndo(state.session),
          fails(CoreErrorCode.notFound),
        );

        final reopened = await core.videoOpen(item.id);
        addTearDown(
          () => core
              .videoClose(reopened.session)
              .then<void>((_) {})
              .catchError((_) {}),
        );
        expect(reopened.document!.tracks.first.clips, hasLength(2));
        final reverted = await core.videoRevert(reopened.session);
        expect(reverted.document!.tracks.first.clips, hasLength(1));
        expect(reverted.canUndo, isTrue);
        final closedAgain = await core.videoClose(reopened.session);
        expect(closedAgain.edited, isFalse);
      });

      test('a preset can be saved, changed and deleted', () async {
        final saved = await core.exportPresetSave(
          const ExportPreset(
            name: 'Conformance GIF',
            format: ExportFormat.gif,
            maxWidthPx: 640,
            maxHeightPx: 360,
            fps: 12,
            audio: false,
          ),
        );
        addTearDown(
          () => core.exportPresetDelete(saved.id!).catchError((_) {}),
        );
        expect(saved.id, isNotEmpty);
        expect(saved.builtin, isFalse);
        expect(saved.fps, 12);
        final changed = await core.exportPresetSave(
          saved.copyWith(name: 'Conformance GIF 2'),
        );
        expect(changed.id, saved.id);
        final presets = await core.exportPresets();
        expect(
          presets.where((p) => p.id == saved.id).single.name,
          'Conformance GIF 2',
        );
        await core.exportPresetDelete(saved.id!);
        expect(
          (await core.exportPresets()).map((p) => p.id),
          isNot(contains(saved.id)),
        );
      });

      test('an export is queued, announced, cancelled, retried and '
          'removed', () async {
        final item = await video();
        if (item == null) return;
        final job = await core.exportEnqueue(
          ExportEnqueue(id: item.id, presetId: 'mp4-720p'),
        );
        expect(job.itemId, item.id);
        expect(job.presetId, 'mp4-720p');
        expect(job.state, isNot(ExportJobState.failed));
        await log.next<ExportProgress>((e) => e.job.id == job.id);
        expect((await core.exportJobs()).map((j) => j.id), contains(job.id));
        final cancelled = await core.exportCancel(job.id);
        expect(
          cancelled.state,
          anyOf(ExportJobState.cancelled, ExportJobState.done),
        );
        final retried = await core.exportRetry(job.id);
        expect(retried.id, isNot(job.id));
        expect(retried.itemId, item.id);
        await core.exportCancel(retried.id);
        await core.exportRemove(job.id);
        await core.exportRemove(retried.id);
        final ids = (await core.exportJobs()).map((j) => j.id);
        expect(ids, isNot(contains(job.id)));
        expect(ids, isNot(contains(retried.id)));
        await expectLater(
          core.exportEnqueue(
            ExportEnqueue(id: item.id, presetId: 'no-such-preset'),
          ),
          fails(CoreErrorCode.notFound),
        );
      });
    });

    group('M4 settings', () {
      test('the slide, voiceover and presenter settings round-trip', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              slideImageMs: before.slideImageMs,
              voicePrerollMs: before.voicePrerollMs,
              voiceMuteTrack: before.voiceMuteTrack,
              narrateDisplay: Change(before.narrateDisplay),
            ),
          ),
        );
        expect(before.slideImageMs, greaterThanOrEqualTo(100));
        expect(before.voicePrerollMs, inInclusiveRange(0, 10000));
        final after = await core.setSettings(
          SettingsPatch(
            slideImageMs: 3000,
            voicePrerollMs: 0,
            voiceMuteTrack: !before.voiceMuteTrack,
            narrateDisplay: const Change(7),
          ),
        );
        expect(after.slideImageMs, 3000);
        expect(after.voicePrerollMs, 0);
        expect(after.voiceMuteTrack, !before.voiceMuteTrack);
        expect(after.narrateDisplay, 7);
        final cleared = await core.setSettings(
          const SettingsPatch(narrateDisplay: Change(null)),
        );
        expect(cleared.narrateDisplay, isNull);
        for (final bad in const [
          SettingsPatch(slideImageMs: 0),
          SettingsPatch(voicePrerollMs: 10001),
        ]) {
          await expectLater(
            core.setSettings(bad),
            fails(CoreErrorCode.invalidArgument),
          );
        }
      });
    });

    group('import and storyboards', skip: skipM4, () {
      late Directory files;
      setUp(() {
        files = Directory.systemTemp.createTempSync('showoff-conf-import-');
      });
      tearDown(() {
        if (files.existsSync()) files.deleteSync(recursive: true);
      });

      /// A generated PNG of [w] x [h] in the temp folder.
      String png(String name, int w, int h, int rgb) {
        final path = '${files.path}/$name';
        File(path).writeAsBytesSync(_png(w, h, rgb));
        return path;
      }

      /// Imports generated PNGs and deletes their items when the test ends.
      Future<List<CaptureItem>> imported(int count) async {
        final result = await core.libraryImport([
          for (var i = 0; i < count; i++)
            png('slide $i.png', 64 + 16 * i, 40, 0x336699 + i * 0x101010),
        ]);
        for (final item in result.items) {
          addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        }
        expect(result.failed, isEmpty);
        return result.items;
      }

      test('files that cannot be imported are listed, not thrown', () async {
        final text = '${files.path}/notes.txt';
        File(text).writeAsStringSync('not a picture');
        final result = await core.libraryImport([
          text,
          '${files.path}/missing.png',
        ]);
        expect(result.items, isEmpty);
        expect(result.failed.map((f) => f.path), [
          text,
          '${files.path}/missing.png',
        ]);
        expect(result.failed.first.code, CoreErrorCode.unsupportedFormat);
        expect(result.failed.last.code, isNot(CoreErrorCode.unsupportedFormat));
      });

      test('an image becomes a still of the library, announced', () async {
        final items = await imported(1);
        final item = items.single;
        expect(item.kind, CaptureKind.still);
        expect(item.source.kind, 'import');
        expect(item.source.originalName, 'slide 0.png');
        expect(item.widthPx, 64);
        expect(item.heightPx, 40);
        expect(File(item.mediaPath).existsSync(), isTrue);
        expect((await core.libraryGet(item.id)).id, item.id);
        await log.next<LibraryChanged>(
          (e) => e.id == item.id && e.reason == LibraryChangeReason.imported,
        );
        await log.next<ImportProgress>((e) => e.done == 1 && e.total == 1);
      });

      test(
        'a storyboard holds the items as slides and edits like a video',
        () async {
          final items = await imported(2);
          await expectLater(
            core.storyboardCreate(const []),
            fails(CoreErrorCode.invalidArgument),
          );
          await expectLater(
            core.storyboardCreate(const ['no-such-item']),
            fails(CoreErrorCode.notFound),
          );
          final board = await core.storyboardCreate([
            for (final i in items) i.id,
          ], title: 'Conformance deck');
          addTearDown(() => core.libraryDelete(board.id).catchError((_) {}));
          expect(board.kind, CaptureKind.storyboard);
          expect(board.title, 'Conformance deck');
          expect(board.slides, 2);
          await expectLater(
            core.storyboardCreate([board.id]),
            fails(CoreErrorCode.invalidArgument),
          );
          final listed = await core.libraryList(
            const LibraryQuery(kind: CaptureKind.storyboard, limit: 100),
          );
          expect(listed.items.map((i) => i.id), contains(board.id));

          final state = await core.videoOpen(board.id);
          addTearDown(
            () => core
                .videoClose(state.session)
                .then<void>((_) {})
                .catchError((_) {}),
          );
          final doc = state.document!;
          expect(doc.isStoryboard, isTrue);
          expect(doc.primary, isNull);
          expect(doc.slides, hasLength(2));
          expect(
            doc.slides.map((c) => doc.mediaOf(c.media)!.kind),
            everyElement(MediaKind.image),
          );
          expect(doc.outputWidthPx, isPositive);
          expect(state.durationUs, doc.slides.last.endUs);
          final first = doc.slides.first;
          final second = doc.slides.last;

          final noted = await core.videoApply(
            state.session,
            ClipNotesCommand(clip: first.id, notes: 'Hello'),
          );
          expect(noted.document!.clip(first.id)!.notes, 'Hello');
          final longer = await core.videoApply(
            state.session,
            SlideDurationCommand(clip: first.id, durationUs: 2000000),
          );
          expect(longer.document!.clip(first.id)!.durationUs, 2000000);
          expect(longer.document!.clip(second.id)!.startUs, 2000000);
          final moved = await core.videoApply(
            state.session,
            ReorderSlideCommand(clip: second.id, index: 0),
          );
          expect(moved.document!.slides.map((c) => c.id), [
            second.id,
            first.id,
          ]);
          expect(moved.document!.slides.first.startUs, 0);
          final drawn = await core.videoApply(
            state.session,
            AnnotCommand(
              const EditCommand.add(
                RectangleShape(rect: PixelRect(4, 4, 20, 10)),
              ),
              media: first.media,
              inUs: 0,
              outUs: 1000000,
            ),
          );
          final id = drawn.touched!.single;
          expect(drawn.document!.annotations.object(id)!.media, first.media);
          final undone = await core.videoUndo(state.session);
          expect(undone.document!.annotations.object(id), isNull);
          expect(undone.document!.slides.first.id, second.id);

          final added = await core.videoAddMedia(state.session, [
            items.first.id,
          ]);
          expect(added.document!.slides, hasLength(3));
          expect(
            added.document!.slides.last.media,
            isNot(added.document!.slides.first.media),
          );
          final closed = await core.videoClose(state.session);
          expect(closed.kind, CaptureKind.storyboard);
          expect(closed.slides, 3);
          expect(closed.edited, isTrue);
          await log.next<VideoClosed>((e) => e.session == state.session);
        },
      );

      test('an import can go straight onto an open timeline', () async {
        final items = await imported(1);
        final board = await core.storyboardCreate([items.single.id]);
        addTearDown(() => core.libraryDelete(board.id).catchError((_) {}));
        final state = await core.videoOpen(board.id);
        addTearDown(
          () => core
              .videoClose(state.session)
              .then<void>((_) {})
              .catchError((_) {}),
        );
        final result = await core.libraryImport([
          png('late.png', 32, 32, 0x884422),
        ], openIn: state.session);
        for (final item in result.items) {
          addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        }
        expect(result.items, hasLength(1));
        await log.next<VideoChanged>((e) => e.session == state.session);
        final now = await core.videoEndGesture(state.session);
        expect(now.document!.slides, hasLength(2));
      });

      test('voice and narration need a session', () async {
        const session = 987654321;
        for (final op in <Future<Object?> Function()>[
          () => core.videoAddMedia(session, const ['x']),
          () => core.voiceStart(session),
          () => core.narrateStart(session, 1),
        ]) {
          await expectLater(op(), fails(CoreErrorCode.notFound));
        }
      });
    });

    group('voiceover and narration', skip: skipNarration, () {
      Future<void> wait(Duration d) =>
          elapse == null ? Future<void>.delayed(d) : elapse(core, d);

      /// A two-slide storyboard open for editing.
      Future<VideoState> board() async {
        final dir = Directory.systemTemp.createTempSync('showoff-conf-narr-');
        addTearDown(() => dir.deleteSync(recursive: true));
        final paths = [
          for (var i = 0; i < 2; i++)
            (File(
              '${dir.path}/n$i.png',
            )..writeAsBytesSync(_png(48, 32, 0x225588 + i * 0x203010))).path,
        ];
        final result = await core.libraryImport(paths);
        for (final item in result.items) {
          addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        }
        final item = await core.storyboardCreate([
          for (final i in result.items) i.id,
        ]);
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        final state = await core.videoOpen(item.id);
        addTearDown(
          () => core
              .videoClose(state.session)
              .then<void>((_) {})
              .catchError((_) {}),
        );
        return state;
      }

      test('a voiceover take lands on the voice track as one step', () async {
        final state = await board();
        final started = await core.voiceStart(
          state.session,
          atUs: 1000000,
          prerollMs: 0,
        );
        expect(started.session, state.session);
        expect(started.atUs, 1000000);
        await expectLater(
          core.voiceStart(state.session),
          fails(CoreErrorCode.busy),
        );
        await wait(const Duration(milliseconds: 1200));
        await log.next<VoiceStateChanged>((e) => e.state != null);
        final stopped = await core.voiceStop(state.session);
        final voice = stopped.document!.voiceTrack;
        expect(voice, isNotNull);
        expect(voice!.clips.single.startUs, closeTo(1000000, 20000));
        expect(voice.clips.single.durationUs, greaterThan(500000));
        await log.next<VoiceStateChanged>((e) => e.state == null);
        final undone = await core.videoUndo(state.session);
        expect(undone.document!.voiceTrack?.clips ?? const [], isEmpty);
      });

      test(
        'a narration pass replaces the timeline with what was shown',
        () async {
          final state = await board();
          final slides = state.document!.slides;
          final started = await core.narrateStart(
            state.session,
            1,
            countdownS: 0,
          );
          expect(started.state, NarratePhase.live);
          expect(started.slide, 0);
          expect(started.slides, 2);
          await wait(const Duration(milliseconds: 700));
          final drawn = await core.narrateAnnot(
            state.session,
            const EditCommand.add(
              RectangleShape(rect: PixelRect(2, 2, 10, 10)),
            ),
          );
          expect(drawn.touched, hasLength(1));
          expect(drawn.state.annotations, 1);
          expect(
            await core.narrateHitTest(state.session, const PixelPoint(5, 5)),
            drawn.touched,
          );
          await wait(const Duration(milliseconds: 500));
          final second = await core.narrateNext(state.session);
          expect(second.slide, 1);
          expect(second.annotations, 0);
          await wait(const Duration(milliseconds: 500));
          final back = await core.narratePrev(state.session);
          expect(back.slide, 0);
          await wait(const Duration(milliseconds: 400));
          final done = await core.narrateStop(state.session);
          final doc = done.document!;
          expect(doc.slides, hasLength(3));
          expect(doc.slides[0].media, slides[0].media);
          expect(doc.slides[1].media, slides[1].media);
          expect(doc.mediaOf(doc.slides[2].media)!.root, slides[0].media);
          expect(doc.voiceTrack!.clips, hasLength(1));
          final live = doc.annotations.objects.where(
            (o) => o.media == slides[0].media && o.shape is RectangleShape,
          );
          expect(live, hasLength(1));
          expect(live.single.inUs, closeTo(700000, 150000));
          expect(live.single.outUs, closeTo(1200000, 150000));
          await log.next<NarrateStateChanged>((e) => e.state == null);
          final undone = await core.videoUndo(state.session);
          expect(undone.document!.slides, hasLength(2));
        },
      );

      test('a cancelled or too short pass changes nothing', () async {
        final state = await board();
        await core.narrateStart(state.session, 1, countdownS: 0);
        final cancelled = await core.narrateCancel(state.session);
        expect(cancelled.canUndo, isFalse);
        await core.narrateStart(state.session, 1, countdownS: 0);
        final short = await core.narrateStop(state.session);
        expect(short.canUndo, isFalse);
        // No pass runs any more: not_found, as for a closed session.
        await expectLater(
          core.narrateNext(state.session),
          fails(CoreErrorCode.notFound),
        );
      });
    });

    group('M5 settings', () {
      test('the show settings round-trip', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              showStageDisplay: Change(before.showStageDisplay),
              showSourceFps: before.showSourceFps,
              showCountdownS: before.showCountdownS,
              showHotkeyMods: before.showHotkeyMods,
            ),
          ),
        );
        expect(before.showSourceFps, greaterThan(0));
        expect(before.showCountdownS, greaterThanOrEqualTo(0));
        expect(before.showHotkeyMods, isNotEmpty);
        final after = await core.setSettings(
          const SettingsPatch(
            showStageDisplay: Change(7),
            showSourceFps: 30,
            showCountdownS: 0,
            showHotkeyMods: 'ctrl+shift',
          ),
        );
        expect(after.showStageDisplay, 7);
        expect(after.showSourceFps, 30);
        expect(after.showCountdownS, 0);
        expect(after.showHotkeyMods, 'ctrl+shift');
        final cleared = await core.setSettings(
          const SettingsPatch(showStageDisplay: Change(null)),
        );
        expect(cleared.showStageDisplay, isNull);
        for (final bad in const [
          SettingsPatch(showSourceFps: 0),
          SettingsPatch(showHotkeyMods: 'banana'),
        ]) {
          await expectLater(
            core.setSettings(bad),
            fails(CoreErrorCode.invalidArgument),
          );
        }
      });
    });

    group('shows', skip: skipShows, () {
      late Directory files;
      setUp(() {
        files = Directory.systemTemp.createTempSync('showoff-conf-show-');
      });
      tearDown(() {
        if (files.existsSync()) files.deleteSync(recursive: true);
      });

      /// Imports [count] generated PNGs; their items go when the test ends.
      Future<List<CaptureItem>> imported(int count) async {
        final result = await core.libraryImport([
          for (var i = 0; i < count; i++)
            (File(
              '${files.path}/scene $i.png',
            )..writeAsBytesSync(_png(64, 40, 0x553311 + i * 0x102030))).path,
        ]);
        for (final item in result.items) {
          addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        }
        expect(result.failed, isEmpty);
        return result.items;
      }

      Future<CaptureItem> show(List<String> ids, {String? title}) async {
        final item = await core.showCreate(ids, title: title);
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        return item;
      }

      test('a show is made of library items, as slide scenes', () async {
        final items = await imported(2);
        await expectLater(
          core.showCreate(const ['no-such-item']),
          fails(CoreErrorCode.notFound),
        );
        final item = await show([
          for (final i in items) i.id,
        ], title: 'Conformance show');
        expect(item.kind, CaptureKind.show);
        expect(item.title, 'Conformance show');
        expect(item.scenes, 2);
        expect(item.isRecordedShow, isFalse);
        await log.next<LibraryChanged>(
          (e) => e.id == item.id && e.reason == LibraryChangeReason.added,
        );
        final listed = await core.libraryList(
          const LibraryQuery(kind: CaptureKind.show, limit: 100),
        );
        expect(listed.items.map((i) => i.id), contains(item.id));
        await expectLater(
          core.showCreate([item.id]),
          fails(CoreErrorCode.invalidArgument),
        );

        final info = await core.showGet(item.id);
        expect(info.id, item.id);
        expect(info.recorded, isFalse);
        expect(info.plan.title, 'Conformance show');
        expect(info.plan.output.width, isPositive);
        expect(info.plan.scenes, hasLength(2));
        expect(
          info.plan.scenes.map((s) => s.kind),
          everyElement(SceneKind.slide),
        );
        final ids = info.plan.scenes.map((s) => s.id).toSet();
        expect(ids, hasLength(2));
        final keys = [for (final s in info.plan.scenes) ?s.key];
        expect(keys.toSet(), hasLength(keys.length));
        expect(info.scenes.map((a) => a.available), everyElement(isTrue));
        final slide = info.plan.scenes.first.source as SlideSceneSource;
        expect(slide.media.widthPx, 64);

        await expectLater(
          core.showGet(items.first.id),
          fails(CoreErrorCode.invalidArgument),
        );
        await expectLater(
          core.showGet('no-such-item'),
          fails(CoreErrorCode.notFound),
        );
      });

      test('an empty show can be made and filled', () async {
        final item = await show(const []);
        expect(item.kind, CaptureKind.show);
        expect(item.scenes ?? 0, 0);
        final items = await imported(1);
        final source = items.single;
        final added = await core.showEdit(
          item.id,
          AddScenesCommand(ids: [source.id]),
        );
        expect(added.plan.scenes, hasLength(1));
        expect(added.plan.scenes.single.kind, SceneKind.slide);
        expect(added.scenes.single.available, isTrue);
        expect((await core.libraryGet(item.id)).scenes, 1);
      });

      test('the plan edits, and refuses what it cannot be', () async {
        final items = await imported(2);
        final item = await show([for (final i in items) i.id]);
        final content = await core.captureContent();
        final display = content.displays.firstWhere((d) => d.main);
        var info = await core.showEdit(
          item.id,
          AddScenesCommand(live: [SceneSource.display(display.id)]),
        );
        expect(info.plan.scenes, hasLength(3));
        final live = info.plan.scenes.last;
        expect(live.kind, SceneKind.display);
        expect(live.isLive, isTrue);
        expect(live.label, isNotEmpty);
        expect(info.isAvailable(live.id), isTrue);
        final [a, b, _] = info.plan.scenes;

        info = await core.showEdit(
          item.id,
          SetSceneCommand(
            scene: a.id,
            label: 'Intro',
            key: const Change(9),
            notes: const Change('Say hello'),
            fill: true,
          ),
        );
        final edited = info.plan.scene(a.id)!;
        expect(edited.label, 'Intro');
        expect(edited.key, 9);
        expect(edited.notes, 'Say hello');
        expect(edited.fill, isTrue);
        expect(info.plan.sceneForKey(9)!.id, a.id);
        // A key held by another scene moves.
        info = await core.showEdit(
          item.id,
          SetSceneCommand(scene: b.id, key: const Change(9)),
        );
        expect(info.plan.scene(b.id)!.key, 9);
        expect(info.plan.scene(a.id)!.key, isNull);
        await expectLater(
          core.showEdit(
            item.id,
            SetSceneCommand(scene: b.id, key: const Change(10)),
          ),
          throwsA(isA<CoreException>()),
        );
        await expectLater(
          core.showEdit(item.id, const RemoveSceneCommand('no-such-scene')),
          throwsA(isA<CoreException>()),
        );
        info = await core.showEdit(
          item.id,
          SetSceneCommand(scene: a.id, key: const Change(9)),
        );
        expect(info.plan.scene(a.id)!.key, 9);
        info = await core.showEdit(
          item.id,
          const PlanTitleCommand('Renamed show'),
        );
        expect(info.plan.title, 'Renamed show');
        info = await core.showEdit(
          item.id,
          SetSceneCommand(scene: a.id, key: const Change(null)),
        );
        expect(info.plan.scene(a.id)!.key, isNull);

        info = await core.showEdit(
          item.id,
          ReorderSceneCommand(scene: live.id, index: 0),
        );
        expect(info.plan.scenes.first.id, live.id);
        info = await core.showEdit(item.id, RemoveSceneCommand(b.id));
        expect(info.plan.scenes.map((s) => s.id), [live.id, a.id]);
        info = await core.showEdit(
          item.id,
          const PlanOutputCommand(width: 1280, height: 720),
        );
        expect(info.plan.output, const ShowOutput(width: 1280, height: 720));
        info = await core.showEdit(
          item.id,
          const PlanBackgroundCommand(AnnotColor(0x10, 0x20, 0x30)),
        );
        expect(info.plan.background, const AnnotColor(0x10, 0x20, 0x30));
        info = await core.showEdit(
          item.id,
          PlanStageDisplayCommand(display.id),
        );
        expect(info.plan.stageDisplay, display.id);

        final again = await core.showGet(item.id);
        expect(again.plan, info.plan);
        expect((await core.libraryGet(item.id)).scenes, 2);
      });

      test('a closed window is unavailable and refuses to start', () async {
        final items = await imported(1);
        final item = await show([items.single.id]);
        final info = await core.showEdit(
          item.id,
          const AddScenesCommand(
            live: [
              SceneSource.window(
                0x7ffffff0,
                appBundleId: 'app.fabier.showoff.no-such-app',
                appName: 'No Such App',
                title: 'Gone',
              ),
            ],
          ),
        );
        final window = info.plan.scenes.last;
        expect(window.kind, SceneKind.window);
        expect(info.isAvailable(window.id), isFalse);
        expect(info.availability(window.id)!.reason, isNotEmpty);
        await expectLater(
          core.showStart(item.id, 1, countdownS: 0),
          fails(CoreErrorCode.sourceUnavailable),
        );
      });

      test('the show ops need a show', () async {
        const show = 987654321;
        for (final op in <Future<Object?> Function()>[
          () => core.showSwitch(show, 'x'),
          () => core.showNext(show),
          () => core.showPrev(show),
          () => core.showClear(show),
          () => core.showPause(show),
          () => core.showResume(show),
          () => core.showStop(show),
          () => core.showCancel(show),
          () => core.showHitTest(show, const PixelPoint(1, 1)),
          () => core.showEdit('no-such-item', const RemoveSceneCommand('x')),
          () => core.videoAnglesAttach(show, 1),
        ]) {
          await expectLater(op(), fails(CoreErrorCode.notFound));
        }
      });
    });

    group('show sessions', skip: skipLiveShow, () {
      Future<void> wait(Duration d) =>
          elapse == null ? Future<void>.delayed(d) : elapse(core, d);

      /// A show of three generated slides; everything goes when the test
      /// ends.
      Future<CaptureItem> slides() async {
        final dir = Directory.systemTemp.createTempSync('showoff-conf-live-');
        addTearDown(() => dir.deleteSync(recursive: true));
        final result = await core.libraryImport([
          for (var i = 0; i < 3; i++)
            (File(
              '${dir.path}/s$i.png',
            )..writeAsBytesSync(_png(48, 32, 0x335577 + i * 0x203010))).path,
        ]);
        for (final item in result.items) {
          addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        }
        final item = await core.showCreate([
          for (final i in result.items) i.id,
        ]);
        addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
        return item;
      }

      test('slides switched live become the program cut', () async {
        final item = await slides();
        final plan = (await core.showGet(item.id)).plan;
        final [s1, s2, s3] = plan.scenes;
        final started = await core.showStart(item.id, 1, countdownS: 0);
        addTearDown(() => core.showCancel(started.show).catchError((_) {}));
        expect(started.state, ShowPhase.live);
        expect(started.id, item.id);
        expect(started.scene, s1.id);
        expect(started.sceneIndex, 0);
        expect(started.scenes, 3);
        expect(started.sceneKind, SceneKind.slide);
        expect(started.stage, StageVisibility.shown);
        expect(started.sources, isEmpty);
        await expectLater(
          core.showStart(item.id, 1, countdownS: 0),
          fails(CoreErrorCode.busy),
        );
        await wait(const Duration(milliseconds: 600));
        final drawn = await core.showAnnot(
          started.show,
          const EditCommand.add(RectangleShape(rect: PixelRect(2, 2, 10, 10))),
        );
        expect(drawn.touched, hasLength(1));
        expect(drawn.state.annotations, 1);
        expect(
          await core.showHitTest(started.show, const PixelPoint(5, 5)),
          drawn.touched,
        );
        await wait(const Duration(milliseconds: 500));
        final third = await core.showSwitch(started.show, s3.id);
        expect(third.scene, s3.id);
        expect(third.annotations, 0);
        await wait(const Duration(milliseconds: 500));
        final second = await core.showPrev(started.show);
        expect(second.scene, s2.id);
        await wait(const Duration(milliseconds: 400));
        final back = await core.showSwitch(started.show, s1.id);
        expect(back.scene, s1.id);
        final paused = await core.showPause(started.show);
        expect(paused.state, ShowPhase.paused);
        final resumed = await core.showResume(started.show);
        expect(resumed.state, ShowPhase.live);
        await wait(const Duration(milliseconds: 400));
        await log.next<ShowStateChanged>((e) => e.state != null);
        final result = await core.showStop(started.show);
        expect(result.item.id, item.id);
        expect(result.sources, 0);
        expect(result.durationUs, greaterThan(1500000));
        expect(result.item.isRecordedShow, isTrue);
        await log.next<ShowStateChanged>((e) => e.state == null);
        await log.next<LibraryChanged>(
          (e) =>
              e.id == item.id && e.reason == LibraryChangeReason.showRecorded,
        );
        expect((await core.showGet(item.id)).recorded, isTrue);

        final state = await core.videoOpen(item.id);
        addTearDown(
          () => core
              .videoClose(state.session)
              .then<void>((_) {})
              .catchError((_) {}),
        );
        final doc = state.document!;
        expect(doc.isShow, isTrue);
        expect(doc.angles, isEmpty);
        final program = doc.program;
        expect(program.map((c) => c.scene), [s1.id, s3.id, s2.id, s1.id]);
        expect(program.first.startUs, 0);
        for (var i = 1; i < program.length; i++) {
          expect(program[i].startUs, program[i - 1].endUs);
        }
        expect(program.last.endUs, closeTo(result.durationUs, 20000));
        expect(program[3].media, isNot(program[0].media));
        expect(
          doc.mediaOf(program[3].media)!.root,
          doc.mediaOf(program[0].media)!.root,
        );
        final live = doc.annotations.objects.where(
          (o) => o.media == program[0].media && o.shape is RectangleShape,
        );
        expect(live, hasLength(1));
        // No live source: an empty grid.
        final grid = await core.videoAnglesAttach(state.session, 1);
        expect(grid.angles, isEmpty);
        await core.videoAnglesDetach(state.session);
      });

      test('a cancelled show keeps the plan and records nothing', () async {
        final item = await slides();
        final started = await core.showStart(item.id, 1, countdownS: 2);
        expect(started.state, ShowPhase.countdown);
        await core.showCancel(started.show);
        await log.next<ShowStateChanged>((e) => e.state == null);
        final info = await core.showGet(item.id);
        expect(info.recorded, isFalse);
        expect(info.plan.scenes, hasLength(3));
        await expectLater(
          core.showNext(started.show),
          fails(CoreErrorCode.notFound),
        );
      });
    });

    group('show sessions with a live display', skip: skipLiveSources, () {
      Future<void> wait(Duration d) =>
          elapse == null ? Future<void>.delayed(d) : elapse(core, d);

      test(
        'a live display becomes an angle the cut can be changed to',
        () async {
          final status = await core.permissionStatus();
          if (status.screenRecording != Permission.granted &&
              !captureMustWork) {
            markTestSkipped(
              'Screen Recording is ${status.screenRecording.name}',
            );
            return;
          }
          final dir = Directory.systemTemp.createTempSync('showoff-conf-ang-');
          addTearDown(() => dir.deleteSync(recursive: true));
          final result = await core.libraryImport([
            (File(
              '${dir.path}/a.png',
            )..writeAsBytesSync(_png(48, 32, 0x446688))).path,
          ]);
          for (final item in result.items) {
            addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
          }
          final item = await core.showCreate([result.items.single.id]);
          addTearDown(() => core.libraryDelete(item.id).catchError((_) {}));
          final content = await core.captureContent();
          final display = content.displays.firstWhere((d) => d.main);
          final plan = (await core.showEdit(
            item.id,
            AddScenesCommand(
              live: [
                SceneSource.display(display.id),
                SceneSource.display(display.id),
              ],
            ),
          )).plan;
          final [slide, d1, d2] = plan.scenes;

          final started = await core.showStart(item.id, 1, countdownS: 0);
          addTearDown(() => core.showCancel(started.show).catchError((_) {}));
          // Two scenes of one display share one recording.
          expect(started.sources, hasLength(1));
          await wait(const Duration(milliseconds: 600));
          final onLive = await core.showSwitch(started.show, d1.id);
          expect(onLive.stage, StageVisibility.hidden);
          expect(onLive.sceneKind, SceneKind.display);
          await expectLater(
            core.showAnnot(
              started.show,
              const EditCommand.add(
                RectangleShape(rect: PixelRect(2, 2, 4, 4)),
              ),
            ),
            throwsA(isA<CoreException>()),
          );
          await wait(const Duration(milliseconds: 600));
          final onSlide = await core.showSwitch(started.show, slide.id);
          expect(onSlide.stage, StageVisibility.shown);
          await wait(const Duration(milliseconds: 600));
          final stopped = await core.showStop(started.show);
          expect(stopped.sources, 1);

          final state = await core.videoOpen(item.id);
          addTearDown(
            () => core
                .videoClose(state.session)
                .then<void>((_) {})
                .catchError((_) {}),
          );
          final doc = state.document!;
          expect(doc.angles, hasLength(1));
          final angle = doc.angles.single;
          expect(angle.scenes, unorderedEquals([d1.id, d2.id]));
          final source = doc.mediaOf(angle.media)!;
          expect(source.showOffsetUs, isNotNull);
          expect(source.angle, angle.id);
          final program = doc.program;
          expect(program.map((c) => c.scene), [slide.id, d1.id, slide.id]);
          expect(program[1].media, angle.media);
          expect(
            program[1].sourceInUs + source.showOffsetUs!,
            closeTo(program[1].startUs, 20000),
          );

          final grid = await core.videoAnglesAttach(state.session, 1);
          expect(grid.angles.single.angle, angle.id);
          expect(grid.width, 960);
          expect(grid.height, isPositive);
          await core.videoAnglesDetach(state.session);

          // The first slide visit switched to the angle keeps its span and
          // takes the display at the same show time.
          final first = program.first;
          final switched = await core.videoApply(
            state.session,
            SwitchAngleCommand(clip: first.id, to: AngleRef.angle(angle.id)),
          );
          final now = switched.document!.program.first;
          expect(now.media, angle.media);
          expect(now.startUs, first.startUs);
          expect(now.endUs, first.endUs);
          expect(switched.durationUs, state.durationUs);

          // A cut in the middle of the live visit back to the slide scene.
          final mid = program[1].startUs + program[1].durationUs ~/ 2;
          final cut = await core.videoApply(
            state.session,
            CutCommand(atUs: mid, to: AngleRef.scene(slide.id)),
          );
          final afterCut = cut.document!.program;
          expect(afterCut, hasLength(program.length + 1));
          expect(
            afterCut.where((c) => c.startUs == mid).single.scene,
            slide.id,
          );
          expect(cut.durationUs, state.durationUs);

          // Rolling that cut moves it and keeps the length.
          final left = afterCut.lastWhere((c) => c.endUs == mid);
          final rolled = await core.videoApply(
            state.session,
            RollCommand(clip: left.id, edgeUs: mid - 100000),
          );
          expect(rolled.document!.clip(left.id)!.endUs, mid - 100000);
          expect(rolled.durationUs, state.durationUs);

          final undone = await core.videoUndo(state.session);
          expect(undone.document!.clip(left.id)!.endUs, mid);
        },
      );
    });

    group('M6 settings', () {
      test('the live annotation settings round-trip', () async {
        final before = await core.getSettings();
        addTearDown(
          () => core.setSettings(
            SettingsPatch(
              liveDrawShortcut: before.liveDrawShortcut,
              liveFade: before.liveFade,
              liveFadeHoldMs: before.liveFadeHoldMs,
              liveFadeOutMs: before.liveFadeOutMs,
              liveColor: before.liveColor,
              liveWidth: before.liveWidth,
              liveLensZoom: before.liveLensZoom,
              liveLensSize: before.liveLensSize,
              liveSpotlightSize: before.liveSpotlightSize,
              liveKeepInRecording: before.liveKeepInRecording,
            ),
          ),
        );
        expect(before.liveDrawShortcut, isNotEmpty);
        expect(before.liveLensZoom, inInclusiveRange(1.5, 4));
        expect(before.liveWidth, greaterThan(0));
        final after = await core.setSettings(
          const SettingsPatch(
            liveDrawShortcut: 'ctrl+alt+shift+a',
            liveFade: true,
            liveFadeHoldMs: 4000,
            liveFadeOutMs: 800,
            liveColor: AnnotColor(0x0a, 0x84, 0xff),
            liveWidth: 10,
            liveLensZoom: 3,
            liveLensSize: 320,
            liveSpotlightSize: 300,
            liveKeepInRecording: false,
          ),
        );
        expect(after.liveDrawShortcut, 'ctrl+alt+shift+a');
        expect(after.liveFade, isTrue);
        expect(after.liveFadeHoldMs, 4000);
        expect(after.liveFadeOutMs, 800);
        expect(after.liveColor, const AnnotColor(0x0a, 0x84, 0xff));
        expect(after.liveWidth, 10);
        expect(after.liveLensZoom, 3);
        expect(after.liveLensSize, 320);
        expect(after.liveSpotlightSize, 300);
        expect(after.liveKeepInRecording, isFalse);
        expect((await core.getSettings()).liveFadeHoldMs, 4000);
        for (final bad in const [
          SettingsPatch(liveLensZoom: 1),
          SettingsPatch(liveLensZoom: 9),
          SettingsPatch(liveDrawShortcut: 'not a key'),
        ]) {
          await expectLater(
            core.setSettings(bad),
            fails(CoreErrorCode.invalidArgument),
          );
        }
      });
    });

    group('live annotation', skip: skipLive, () {
      var hostNs = 1000000000;
      setUp(() async {
        // One core per process: start from no session.
        await core.liveStop();
      });
      tearDown(() async {
        await core.liveStop();
      });

      Future<LiveState> draw(List<PixelPoint> points) async {
        LiveGestureReply? r;
        for (final (i, p) in points.indexed) {
          hostNs += 16000000;
          r = await core.liveGesture(
            LiveGesture(
              phase: i == 0
                  ? GesturePhase.begin
                  : i == points.length - 1
                  ? GesturePhase.end
                  : GesturePhase.move,
              point: p,
              hostNs: hostNs,
            ),
          );
        }
        return r!.state;
      }

      const stroke = [
        PixelPoint(200, 200),
        PixelPoint(240, 220),
        PixelPoint(280, 240),
        PixelPoint(320, 260),
        PixelPoint(320, 260),
      ];

      test('start, draw, undo, redo, clear and stop', () async {
        final started = await core.liveStart();
        expect(started.state, LiveMode.drawing);
        expect(started.objects, 0);
        expect(started.canUndo, isFalse);
        expect(started.pointer, LivePointer.none);
        await log.next<LiveStateChanged>((e) => e.state != null);
        final again = await core.liveStart();
        expect(again.state, LiveMode.drawing, reason: 'idempotent');

        final pen = await core.liveTool(
          tool: LiveTool.pen,
          color: AnnotColor.blue,
          width: 8,
        );
        expect(pen.tool, LiveTool.pen);
        expect(pen.color, AnnotColor.blue);
        expect(pen.width, 8);

        final drawn = await draw(stroke);
        expect(drawn.objects, 1);
        expect(drawn.canUndo, isTrue);
        final scene = await core.liveScene();
        expect(scene.objects, hasLength(1));
        expect(scene.objects.single.prims, isNotEmpty);
        expect(scene.objects.single.fade, isNull);
        await log.next<LiveSceneChanged>((e) => e.scene.objects.length == 1);
        final id = scene.objects.single.id;
        expect(
          await core.liveHitTest(const PixelPoint(260, 230), tolerance: 6),
          contains(id),
        );
        expect(await core.liveHitTest(const PixelPoint(900, 900)), isEmpty);

        final undone = await core.liveUndo();
        expect(undone.objects, 0);
        expect(undone.canRedo, isTrue);
        expect((await core.liveScene()).objects, isEmpty);
        final redone = await core.liveRedo();
        expect(redone.objects, 1);

        final rect = await core.liveTool(tool: LiveTool.rectangle);
        expect(rect.tool, LiveTool.rectangle);
        expect(
          (await draw(const [
            PixelPoint(400, 300),
            PixelPoint(450, 340),
            PixelPoint(500, 380),
          ])).objects,
          2,
        );

        final cleared = await core.liveClear();
        expect(cleared.objects, 0);
        expect((await core.liveScene()).objects, isEmpty);

        await core.liveStop();
        await log.next<LiveStateChanged>((e) => e.state == null);
      });

      test('a fading stroke says when it fades', () async {
        await core.liveStart();
        final on = await core.liveTool(tool: LiveTool.pen, fade: true);
        expect(on.fade, isTrue);
        await draw(stroke);
        final fade = (await core.liveScene()).objects.single.fade;
        expect(fade, isNotNull);
        expect(fade!.holdMs, greaterThan(0));
        expect(fade.outMs, greaterThan(0));
        final off = await core.liveTool(fade: false);
        expect(off.fade, isFalse);
      });

      test('live.annot removes and moves objects', () async {
        await core.liveStart();
        await core.liveTool(tool: LiveTool.pen);
        await draw(stroke);
        final id = (await core.liveScene()).objects.single.id;
        final moved = await core.liveAnnot(EditCommand.move(id, 10, 0));
        expect(moved.touched, [id]);
        final removed = await core.liveAnnot(EditCommand.remove(id));
        expect(removed.state.objects, 0);
        expect(removed.touched, [id]);
      });

      test('click-through with nothing on screen ends the session', () async {
        await core.liveStart();
        final laser = await core.liveTool(pointer: LivePointer.laser);
        expect(laser.pointer, LivePointer.laser);
        final pointing = await core.liveMode(LiveMode.pointing);
        expect(pointing.state, LiveMode.pointing);
        expect(pointing.pointer, LivePointer.laser);
        await core.liveTool(pointer: LivePointer.none);
        await log.next<LiveStateChanged>((e) => e.state == null);
      });

      test('with no session the screen is empty', () async {
        expect((await core.liveScene()).objects, isEmpty);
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

      test('turning the meter off when it is off is fine', () async {
        // `on: true` opens the microphone, so it is tested on the fake only.
        await core.recordMeter(on: false);
        await core.recordMeter(on: false);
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

/// A small opaque PNG of [w] x [h] filled with [rgb] (0xRRGGBB).
List<int> _png(int w, int h, int rgb) {
  List<int> u32(int v) => [v >> 24 & 255, v >> 16 & 255, v >> 8 & 255, v & 255];
  final crcTable = List<int>.generate(256, (n) {
    var c = n;
    for (var k = 0; k < 8; k++) {
      c = c & 1 != 0 ? 0xedb88320 ^ (c >> 1) : c >> 1;
    }
    return c;
  });
  int crc(List<int> bytes) {
    var c = 0xffffffff;
    for (final b in bytes) {
      c = crcTable[(c ^ b) & 255] ^ (c >> 8);
    }
    return c ^ 0xffffffff;
  }

  List<int> chunk(String type, List<int> data) {
    final body = [...type.codeUnits, ...data];
    return [...u32(data.length), ...body, ...u32(crc(body))];
  }

  final raw = <int>[
    for (var y = 0; y < h; y++) ...[
      0,
      for (var x = 0; x < w; x++) ...[
        rgb >> 16 & 255,
        rgb >> 8 & 255,
        rgb & 255,
      ],
    ],
  ];
  return [
    137, 80, 78, 71, 13, 10, 26, 10, //
    ...chunk('IHDR', [...u32(w), ...u32(h), 8, 2, 0, 0, 0]),
    ...chunk('IDAT', ZLibCodec().encode(raw)),
    ...chunk('IEND', const []),
  ];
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
