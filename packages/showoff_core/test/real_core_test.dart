// Runs against the Rust core built by hook/build.dart.
//
// The core is one per process, so every test in this file shares one data
// root: a temp directory, named to the core both ways it can be told
// (`so_core_init`'s config and `SHOWOFF_DATA_DIR`). Nothing here may touch
// the real `~/Pictures/ShowOff`.

import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';
import 'package:showoff_core/showoff_core.dart';
import 'package:showoff_core_api/conformance.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:test/test.dart';

final _setenv = DynamicLibrary.process()
    .lookupFunction<
      Int32 Function(Pointer<Utf8>, Pointer<Utf8>, Int32),
      int Function(Pointer<Utf8>, Pointer<Utf8>, int)
    >('setenv');

final String _dataDir = () {
  final dir = Directory.systemTemp.createTempSync('showoff-test-').path;
  final name = 'SHOWOFF_DATA_DIR'.toNativeUtf8();
  final value = dir.toNativeUtf8();
  _setenv(name, value, 1);
  malloc
    ..free(name)
    ..free(value);
  return dir;
}();

// A generated tone stands in for the microphone, and the preview is silent:
// nothing is recorded or heard.
Future<RealCore> _open() => RealCore.open(dataDir: _dataDir, testAudio: true);

void main() {
  tearDownAll(() {
    // The core may still hold files open; a leftover temp directory is fine.
    try {
      Directory(_dataDir).deleteSync(recursive: true);
    } on FileSystemException {
      // Ignored.
    }
  });

  coreApiConformance(
    'real',
    _open,
    // Records the main display for about two seconds: run by hand.
    skipLiveSources: 'records the screen; run by hand with the screen awake',
  );

  test('the core keeps everything under the test data root', () async {
    final core = await _open();
    final info = await core.info();
    final settings = await core.getSettings();
    // macOS temp paths reach the core through /private; compare resolved.
    final root = Directory(_dataDir).resolveSymbolicLinksSync();
    String resolved(String path) {
      final dir = Directory(path);
      return dir.existsSync() ? dir.resolveSymbolicLinksSync() : path;
    }

    expect(resolved(info.dataDir), root);
    for (final path in [
      info.libraryDir,
      settings.libraryDir,
      settings.exportDir,
    ]) {
      expect(
        resolved(path).startsWith(root) || path.startsWith(_dataDir),
        isTrue,
        reason: '$path is outside $_dataDir',
      );
    }
    await core.close();
  });

  test('two attached front-ends each get their own replies', () async {
    final a = await _open();
    final b = await _open();
    final replies = await Future.wait([a.ping(), b.ping(), a.ping()]);
    expect(replies.map((r) => r.abi), everyElement(showoffAbiVersion));
    await a.close();
    await b.close();
  });

  test('an event reaches every attached front-end', () async {
    final a = await _open();
    final b = await _open();
    final seen = b.events.firstWhere(
      (e) => e is UiRequested && e.action == 'real.fanout',
    );
    await a.uiRequest('real.fanout');
    await seen.timeout(const Duration(seconds: 5));
    await a.close();
    await b.close();
  });

  test('a call after close fails cleanly', () async {
    final core = await _open();
    await core.close();
    expect(core.ping, throwsA(isA<CoreException>()));
  });
}
