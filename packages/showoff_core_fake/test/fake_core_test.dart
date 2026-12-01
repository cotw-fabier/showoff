import 'dart:io';

import 'package:showoff_core_api/conformance.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:test/test.dart';

void main() {
  Future<CaptureItem> video(CoreApi core) async => (core as FakeCore).addItem(
    title: 'Conformance recording',
    kind: CaptureKind.video,
    durationMs: 10000,
  );
  Future<void> elapse(CoreApi core, Duration time) async {
    (core as FakeCore)
      ..advanceVoice(time)
      ..advanceNarration(time)
      ..advanceShow(time);
  }

  coreApiConformance(
    'fake',
    () async => FakeCore(),
    captureMustWork: true,
    makeVideo: video,
    elapse: elapse,
  );
  coreApiConformance(
    'fake, seeded',
    () async => FakeCore.seeded(),
    captureMustWork: true,
    makeVideo: video,
    elapse: elapse,
  );

  group('FakeCore', _fakeOnly);
}

void _fakeOnly() {
  late FakeCore core;
  tearDown(() => core.close());

  test('a pressed shortcut arrives as an event', () async {
    core = FakeCore();
    await core.registerHotkey(
      const HotkeyBinding(id: 'capture.overlay', accelerator: 'cmd+shift+2'),
    );
    final next = core.events.first;
    core.press('capture.overlay');
    expect(((await next) as HotkeyPressed).id, 'capture.overlay');
    await core.unregisterHotkey('capture.overlay');
    expect(core.hotkeys, isEmpty);
  });

  test('the seeded library has real thumbnail files, newest first', () async {
    core = FakeCore.seeded(count: 12);
    final page = await core.libraryList(const LibraryQuery(limit: 5));
    expect(page.total, 12);
    expect(page.items, hasLength(5));
    for (final item in page.items) {
      final bytes = File(item.thumbPath).readAsBytesSync();
      expect(bytes.sublist(0, 8), [137, 80, 78, 71, 13, 10, 26, 10]);
    }
    final videos = await core.libraryList(
      const LibraryQuery(kind: CaptureKind.video, limit: 50),
    );
    expect(videos.total, 2);
    final safari = await core.libraryList(
      const LibraryQuery(query: 'safari', limit: 50),
    );
    expect(safari.items, isNotEmpty);
    expect(safari.items.every((i) => i.source.app == 'Safari'), isTrue);
  });

  test('take follows the after-capture settings', () async {
    core = FakeCore();
    await core.setSettings(const SettingsPatch(saveAfterCapture: true));
    final finished = core.events.firstWhere((e) => e is CaptureFinished);
    final item = await core.take(const CaptureTarget.display(1));
    final event = (await finished) as CaptureFinished;
    expect(event.copied, isTrue);
    expect(core.clipboard, [item.id]);
    expect(File(event.savedPath!).existsSync(), isTrue);
  });

  test('take without the permission fails and says so', () async {
    core = FakeCore()..screenRecording = Permission.denied;
    final failed = core.events.firstWhere((e) => e is CaptureFailed);
    await expectLater(
      core.take(const CaptureTarget.display(1)),
      throwsA(
        isA<CoreException>().having(
          (e) => e.code,
          'code',
          CoreErrorCode.permissionDenied,
        ),
      ),
    );
    expect(((await failed) as CaptureFailed).code.wire, 'permission_denied');

    final status = await core.requestPermission(PermissionKind.screenRecording);
    expect(status.screenRecording, Permission.granted);
    await core.take(const CaptureTarget.display(1));
  });

  test('clipboard export and reveal are recorded', () async {
    core = FakeCore.seeded(count: 2);
    final id = core.items.first.id;
    await core.export(ExportRequest.clipboard(id));
    await core.libraryReveal(id);
    expect(core.clipboard, [id]);
    expect(core.revealed, [id]);
  });

  test('settings.set rejects out-of-range values', () async {
    core = FakeCore();
    for (final patch in const [
      SettingsPatch(jpegQuality: 0),
      SettingsPatch(retentionDays: 0),
      SettingsPatch(primaryShortcut: 'not a key'),
    ]) {
      await expectLater(
        core.setSettings(patch),
        throwsA(
          isA<CoreException>().having(
            (e) => e.code,
            'code',
            CoreErrorCode.invalidArgument,
          ),
        ),
      );
    }
  });

  test('events decode from the wire shapes of the contract', () {
    final item = FakeCore.seeded(count: 1);
    core = item;
    final json = item.items.single.toJson();
    final finished =
        CoreEvent.fromWire('capture.finished', {
              'item': json,
              'copied': true,
              'saved_path': '/tmp/a.png',
            })
            as CaptureFinished;
    expect(finished.item.id, item.items.single.id);
    expect(finished.item.created, item.items.single.created);
    expect(finished.savedPath, '/tmp/a.png');
    final changed =
        CoreEvent.fromWire('library.changed', {'reason': 'rebuilt'})
            as LibraryChanged;
    expect(changed.reason, LibraryChangeReason.rebuilt);
    expect(changed.id, isNull);
    final ui =
        CoreEvent.fromWire('ui.requested', {'action': 'library.open'})
            as UiRequested;
    expect(ui.args, isEmpty);
    expect(CoreEvent.fromWire('from.the.future', const {}), isNull);
  });
}
