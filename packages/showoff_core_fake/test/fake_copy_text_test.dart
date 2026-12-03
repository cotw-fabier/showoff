// Wave 20261203081857: text from a capture, on the fake.

import 'dart:async';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:test/test.dart';

Matcher _fails(CoreErrorCode code) =>
    throwsA(isA<CoreException>().having((e) => e.code, 'code', code));

const _lines = [
  TextLine(
    text: 'Hello',
    box: CoreRect(x: 0.1, y: 0.1, w: 0.5, h: 0.1),
    confidence: 0.9,
  ),
  TextLine(
    text: 'World',
    box: CoreRect(x: 0.1, y: 0.5, w: 0.5, h: 0.1),
    confidence: 0.8,
  ),
];

void main() {
  late FakeCore core;
  late List<CoreEvent> events;
  late StreamSubscription<CoreEvent> sub;

  setUp(() {
    core = FakeCore();
    events = [];
    sub = core.events.listen(events.add);
  });
  tearDown(() async {
    await sub.cancel();
    await core.close();
  });

  Future<CaptureFinished> finished() async {
    await Future<void>.delayed(Duration.zero);
    final event = events.whereType<CaptureFinished>().last;
    events.clear();
    return event;
  }

  test(
    'copyText puts the text on the clipboard in place of the picture',
    () async {
      core.textFound = _lines;
      await core.take(const CaptureTarget.display(1), copyText: true);
      var event = await finished();
      expect((event.copied, event.textLines), (true, 2));
      expect(core.copiedTexts, ['Hello\nWorld']);
      expect(core.clipboard, isEmpty);

      // The setting decides when the request does not.
      await core.take(const CaptureTarget.display(1));
      event = await finished();
      expect(event.textLines, isNull);
      expect(core.clipboard, hasLength(1));
      await core.setSettings(const SettingsPatch(stillCopyText: true));
      await core.take(const CaptureTarget.display(1), copy: false);
      event = await finished();
      expect((event.copied, event.textLines), (true, 2));
      expect(core.copiedTexts, hasLength(2));
    },
  );

  test('with no text found the clipboard setting applies', () async {
    await core.take(const CaptureTarget.display(1), copyText: true);
    var event = await finished();
    expect((event.copied, event.textLines), (true, 0));
    expect(core.clipboard, hasLength(1));
    await core.take(
      const CaptureTarget.display(1),
      copyText: true,
      copy: false,
    );
    event = await finished();
    expect((event.copied, event.textLines), (false, 0));
    // A platform without text reading: the usual capture, no count.
    core.textSupported = false;
    await core.take(const CaptureTarget.display(1), copyText: true);
    event = await finished();
    expect((event.copied, event.textLines), (true, null));
    expect(core.copiedTexts, isEmpty);
  });

  test('capture.text keeps nothing and copies by default', () async {
    core.textFound = _lines;
    final before = (await core.libraryList(
      const LibraryQuery(limit: 100),
    )).total;
    final reply = await core.captureText(
      target: const CaptureTarget.display(1),
    );
    expect(reply.text, 'Hello\nWorld');
    expect(reply.lines, _lines);
    expect(reply.copied, isTrue);
    expect(core.copiedTexts, ['Hello\nWorld']);
    await Future<void>.delayed(Duration.zero);
    expect(events.whereType<CaptureFinished>(), isEmpty);
    expect(events.whereType<LibraryChanged>(), isEmpty);
    expect(
      (await core.libraryList(const LibraryQuery(limit: 100))).total,
      before,
    );

    final quiet = await core.captureText(
      target: const CaptureTarget.display(1),
      copy: false,
    );
    expect(quiet.copied, isFalse);
    expect(core.copiedTexts, hasLength(1));

    core.textFound = const [];
    final none = await core.captureText(target: const CaptureTarget.display(1));
    expect((none.text, none.copied), ('', false));
  });

  test('capture.text reads a library still and refuses the rest', () async {
    core.textFound = _lines;
    final item = await core.take(const CaptureTarget.display(1), copy: false);
    final reply = await core.captureText(id: item.id);
    expect(reply.text, 'Hello\nWorld');
    expect(core.captureText(), _fails(CoreErrorCode.invalidArgument));
    expect(
      core.captureText(target: const CaptureTarget.display(1), id: item.id),
      _fails(CoreErrorCode.invalidArgument),
    );
    expect(core.captureText(id: 'nope'), _fails(CoreErrorCode.notFound));
    expect(
      core.captureText(target: const CaptureTarget.lastRegion()),
      _fails(CoreErrorCode.notFound),
    );
    core.textSupported = false;
    expect(
      core.captureText(target: const CaptureTarget.display(1)),
      _fails(CoreErrorCode.unsupported),
    );
  });

  test('the text shortcut is checked like the other shortcuts', () async {
    final set = await core.setSettings(
      const SettingsPatch(shortcutTextOpen: Change('cmd+shift+6')),
    );
    expect(set.shortcutTextOpen, 'cmd+shift+6');
    expect(
      core.setSettings(const SettingsPatch(shortcutTextOpen: Change('nope'))),
      _fails(CoreErrorCode.invalidArgument),
    );
    final cleared = await core.setSettings(
      const SettingsPatch(shortcutTextOpen: Change(null)),
    );
    expect(cleared.shortcutTextOpen, isNull);
  });
}
