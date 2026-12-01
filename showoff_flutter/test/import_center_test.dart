import 'dart:io';

import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/core_provider.dart';
import 'package:showoff_flutter/app/import_center.dart';

void main() {
  late Directory dir;
  setUp(() => dir = Directory.systemTemp.createTempSync('showoff-drop-'));
  tearDown(() => dir.deleteSync(recursive: true));

  String file(String name) =>
      (File('${dir.path}/$name')..writeAsBytesSync([1, 2, 3])).path;

  testWidgets('ping is answered; a drop on a region goes to it, elsewhere to '
      'the library', (tester) async {
    final core = FakeCore();
    addTearDown(core.close);
    final center = ImportCenter(core);
    addTearDown(center.dispose);
    final dropped = <List<String>>[];
    final hovers = <bool>[];
    tester.view.physicalSize = const Size(800, 600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          coreProvider.overrideWithValue(core),
          importCenterProvider.overrideWithValue(center),
        ],
        child: Directionality(
          textDirection: TextDirection.ltr,
          child: Align(
            alignment: Alignment.topLeft,
            child: SizedBox(
              width: 200,
              height: 100,
              child: FileDropRegion(
                onDrop: dropped.add,
                onHover: hovers.add,
                child: const SizedBox.expand(),
              ),
            ),
          ),
        ),
      ),
    );
    final view = tester.view.viewId;

    expect(await center.handleCall('ping', const {}), isTrue);
    final paths = [file('a.png')];
    await center.handleCall('dropEnter', {
      'view': view,
      'window': 1,
      'x': 50.0,
      'y': 50.0,
      'paths': paths,
    });
    await center.handleCall('dropMove', {
      'view': view,
      'window': 1,
      'x': 300.0,
      'y': 50.0,
    });
    expect(hovers, [true, false]);
    await center.handleCall('drop', {
      'view': view,
      'window': 1,
      'x': 20.0,
      'y': 20.0,
      'paths': paths,
    });
    expect(dropped, [paths]);
    expect(core.items, isEmpty, reason: 'the region decides');

    // Outside every region: into the library.
    final outcome = center.results.first;
    await tester.runAsync(
      () => center.handleCall('drop', {
        'view': view,
        'window': 1,
        'x': 500.0,
        'y': 500.0,
        'paths': [file('b.mov'), file('c.pdf')],
      }),
    );
    final done = await tester.runAsync(() => outcome);
    expect(done!.result.items.single.kind, CaptureKind.video);
    expect(done.summary, contains('Imported 1 file'));
    expect(done.summary, contains('c.pdf'));
    expect(core.items.single.source.originalName, 'b.mov');
  });

  test('picked files are imported into the session named', () async {
    final core = FakeCore();
    addTearDown(core.close);
    final center = ImportCenter(core);
    addTearDown(center.dispose);
    final a = core.addItem();
    final board = await core.storyboardCreate([a.id]);
    final session = (await core.videoOpen(board.id)).session;
    final outcome = center.results.first;
    await center.handleCall('importFiles', {
      'paths': [file('d.png')],
      'open_in': session,
    });
    final done = await outcome;
    expect(done.openIn, session);
    expect(core.videoSessions[session]!.document.slides, hasLength(2));
    expect(() => center.handleCall('nope', null), throwsA(isA<Exception>()));
  });

  test('progress follows the core and clears when done', () async {
    final core = FakeCore();
    addTearDown(core.close);
    final center = ImportCenter(core);
    addTearDown(center.dispose);
    final seen = <ImportProgress?>[];
    center.addListener(() => seen.add(center.progress));
    await center.importPaths([file('e.png'), file('f.png')]);
    expect(seen.whereType<ImportProgress>(), isNotEmpty);
    expect(center.progress, isNull);
    expect(center.busy, isFalse);
  });
}
