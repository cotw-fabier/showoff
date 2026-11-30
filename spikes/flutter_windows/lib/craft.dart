// Spike 1 end to end: FilmCraft frames in the Flutter texture.
//
// The engine is `spikes/craft` built as a cdylib (plain `cargo build --release`
// there) and loaded at runtime from SPIKE_CRAFT_DYLIB. It is deliberately not
// a native asset: that would compile FilmCraft a second time under .dart_tool.
//
// ignore_for_file: invalid_use_of_internal_member, implementation_imports

import 'dart:convert';
import 'dart:ffi' hide Size;
import 'dart:io';
import 'dart:math';

import 'package:ffi/ffi.dart';
import 'package:flutter/widgets.dart';

import 'main.dart';
import 'window_host.dart';

typedef _PresentC = Int32 Function(Int64, Pointer<Void>);

class CraftPlayer {
  CraftPlayer(String dylib) : _lib = DynamicLibrary.open(dylib);
  final DynamicLibrary _lib;
  late Pointer<Void> _p;

  late final _open = _lib.lookupFunction<
    Pointer<Void> Function(Uint32, Uint32, Pointer<Utf8>, Pointer<Utf8>, Double),
    Pointer<Void> Function(int, int, Pointer<Utf8>, Pointer<Utf8>, double)
  >('so_craft_player_open_scaled');
  late final _setSink = _lib.lookupFunction<
    Void Function(Pointer<Void>, Pointer<NativeFunction<_PresentC>>, Int64),
    void Function(Pointer<Void>, Pointer<NativeFunction<_PresentC>>, int)
  >('so_craft_player_set_sink');
  late final _play = _lib.lookupFunction<
    Void Function(Pointer<Void>, Double, Double),
    void Function(Pointer<Void>, double, double)
  >('so_craft_player_play');
  late final _pause = _lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>(
    'so_craft_player_pause',
  );
  late final _seek = _lib.lookupFunction<
    Void Function(Pointer<Void>, Double),
    void Function(Pointer<Void>, double)
  >('so_craft_player_seek');
  late final _seeksDone = _lib.lookupFunction<
    Uint64 Function(Pointer<Void>),
    int Function(Pointer<Void>)
  >('so_craft_player_seeks_done');
  late final _setWait = _lib.lookupFunction<
    Void Function(Pointer<Void>, Int32),
    void Function(Pointer<Void>, int)
  >('so_craft_player_set_wait_gpu');
  late final _stats = _lib.lookupFunction<
    Pointer<Utf8> Function(Pointer<Void>, Int32),
    Pointer<Utf8> Function(Pointer<Void>, int)
  >('so_craft_player_stats');
  late final _probe = _lib.lookupFunction<
    Pointer<Utf8> Function(Pointer<Void>, Uint32),
    Pointer<Utf8> Function(Pointer<Void>, int)
  >('so_craft_player_sync_probe');
  late final _dump = _lib.lookupFunction<
    Int32 Function(Pointer<Void>, Pointer<Utf8>),
    int Function(Pointer<Void>, Pointer<Utf8>)
  >('so_craft_player_dump_png');
  late final _free = _lib.lookupFunction<Void Function(Pointer<Utf8>), void Function(Pointer<Utf8>)>(
    'so_craft_string_free',
  );
  late final _close = _lib.lookupFunction<Void Function(Pointer<Void>), void Function(Pointer<Void>)>(
    'so_craft_player_close',
  );

  bool open(int w, int h, String still, String video, double scale) {
    final Pointer<Utf8> s = still.toNativeUtf8(), v = video.toNativeUtf8();
    _p = _open(w, h, s, v, scale);
    malloc.free(s);
    malloc.free(v);
    return _p != nullptr;
  }

  void setSink(int presentFn, int textureId) =>
      _setSink(_p, Pointer<NativeFunction<_PresentC>>.fromAddress(presentFn), textureId);
  void play(double from, double fps) => _play(_p, from, fps);
  void pause() => _pause(_p);
  void seek(double t) => _seek(_p, t);
  int get seeksDone => _seeksDone(_p);
  void setWaitGpu(bool wait) => _setWait(_p, wait ? 1 : 0);
  void close() => _close(_p);

  Map<String, Object?> _json(Pointer<Utf8> s) {
    final Map<String, Object?> m = jsonDecode(s.toDartString()) as Map<String, Object?>;
    _free(s);
    return m;
  }

  Map<String, Object?> stats({bool reset = false}) => _json(_stats(_p, reset ? 1 : 0));
  Map<String, Object?> syncProbe(int frames) => _json(_probe(_p, frames));
  bool dumpPng(String path) {
    final Pointer<Utf8> s = path.toNativeUtf8();
    final int rc = _dump(_p, s);
    malloc.free(s);
    return rc == 0;
  }

  Future<void> seekAndWait(double t) async {
    final int before = seeksDone;
    seek(t);
    while (seeksDone == before) {
      await sleepMs(1);
    }
  }
}

// getrusage(RUSAGE_SELF): exact process CPU time, user + system, in seconds.
final int Function(int, Pointer<Uint8>) _getrusage = DynamicLibrary.process()
    .lookupFunction<Int32 Function(Int32, Pointer<Uint8>), int Function(int, Pointer<Uint8>)>('getrusage');

double cpuSeconds() {
  final Pointer<Uint8> ru = calloc<Uint8>(160);
  _getrusage(0, ru);
  final Pointer<Int64> q = ru.cast<Int64>();
  final Pointer<Int32> d = ru.cast<Int32>();
  final double t = q[0] + d[2] / 1e6 + q[2] + d[6] / 1e6;
  calloc.free(ru);
  return t;
}

Map<String, Object?> pick(Map<String, Object?> m, List<String> keys) => <String, Object?>{
  for (final String k in keys) k: m[k],
};

Future<Map<String, Object?>> craft() async {
  // SPIKE_RES: 1080 | 4k (ffmpeg test media, video at 60 % over a still) | real (a package -3
  // screen recording from SPIKE_CRAFT_VIDEO, full frame, 3440x1440 sequence).
  final String res = env['SPIKE_RES'] ?? '1080';
  final bool fourK = res == '4k', real = res == 'real';
  final int w = real ? 3440 : (fourK ? 3840 : 1920), h = real ? 1440 : (fourK ? 2160 : 1080);
  final int windows = envInt('SPIKE_WINDOWS', 1);
  final int seconds = envInt('SPIKE_SECONDS', 12);
  final String media = env['SPIKE_CRAFT_MEDIA']!;
  final Map<String, Object?> result = <String, Object?>{
    'config': <String, Object?>{'surface': '${w}x$h', 'windows': windows, 'seconds': seconds},
    'gpuFlutterSide': await native.invokeMethod<Object?>('app.gpu'),
  };

  final Map<String, Object?> created = Map<String, Object?>.from(
    (await native.invokeMethod<Map<Object?, Object?>>('texture.create', <String, Object?>{
      'source': 'none',
    }))!,
  );
  final int textureId = created['textureId']! as int;

  final CraftPlayer player = CraftPlayer(env['SPIKE_CRAFT_DYLIB']!);
  final Stopwatch openSw = Stopwatch()..start();
  if (!player.open(
    w,
    h,
    '$media/still_4k.png',
    real ? env['SPIKE_CRAFT_VIDEO']! : '$media/${fourK ? 'frag_hevc_4k60.mp4' : 'frag_hevc_1080p60.mp4'}',
    real ? 100 : 60,
  )) {
    return <String, Object?>{'error': 'so_craft_player_open failed'};
  }
  result['openBlockedCallerMs'] = openSw.elapsedMilliseconds;
  player.setSink(created['presentFn']! as int, textureId);

  final List<SpikeWindow> open = <SpikeWindow>[];
  for (int i = 0; i < windows; i++) {
    final SpikeWindow win = host.open(
      size: Size(1280, real ? 1280 * 1440 / 3440 : 720),
      title: i == 0 ? 'FilmCraft preview (primary)' : 'FilmCraft preview (secondary)',
      builder: (_) => Texture(textureId: textureId),
    );
    open.add(win);
    await whenVisible(win);
    await moveTo(win, 60.0 + i * 1320, 500);
  }

  Future<Map<String, Object?>> texStats({bool reset = true}) async => Map<String, Object?>.from(
    (await native.invokeMethod<Map<Object?, Object?>>('texture.stats', <String, Object?>{
      'textureId': textureId,
      'reset': reset,
    }))!,
  );

  // --- picture check: paused at t = 1.0 s, window capture against the engine's own still.
  await player.seekAndWait(1.0);
  await sleepMs(400);
  // Points as fractions of the content area; the capture includes a title bar.
  const List<List<double>> content = <List<double>>[
    <double>[0.05, 0.05], <double>[0.5, 0.5], <double>[0.3, 0.3], <double>[0.95, 0.95],
  ];
  final List<Object?> pictures = <Object?>[];
  for (int i = 0; i < open.length; i++) {
    final Map<String, Object?> info = await winInfo(open[i]);
    final double frameH = ((info['frame']! as List<Object?>)[3]! as num).toDouble();
    final double contentH = open[i].controller.contentSize.height;
    final double bar = frameH - contentH;
    final Map<String, Object?> c = await capture(open[i], <List<double>>[
      for (final List<double> p in content) <double>[p[0], (bar + p[1] * contentH) / frameH],
    ], save: env['SPIKE_PNG_$i']);
    pictures.add(<String, Object?>{'window': i, 'size': '${c['width']}x${c['height']}', 'rgba': c['samples']});
  }
  result['pictureAtT1'] = <String, Object?>{
    'windowCaptures': pictures,
    'engineStillDumped': env['SPIKE_ENGINE_PNG'] != null && player.dumpPng(env['SPIKE_ENGINE_PNG']!),
  };

  // --- playback at 60 fps.
  Future<Map<String, Object?>> playback(int secs, {required bool waitGpu}) async {
    player.setWaitGpu(waitGpu);
    player.play(0, 60);
    await sleepMs(1500);
    player.stats(reset: true);
    await texStats();
    final double cpu0 = cpuSeconds();
    final Stopwatch sw = Stopwatch()..start();
    await sleepMs(secs * 1000);
    final Map<String, Object?> e = player.stats();
    final Map<String, Object?> t = await texStats();
    final double elapsed = sw.elapsedMicroseconds / 1e6;
    final double cpu = cpuSeconds() - cpu0;
    player.pause();
    await sleepMs(200);
    return <String, Object?>{
      'waitGpu': waitGpu,
      'elapsedS': (elapsed * 100).round() / 100,
      'engine': pick(e, <String>[
        'renderedPerS', 'rendered', 'dropped', 'late', 'presentErrors', 'renderPanics', 'engineMs', 'presentIntervalMs',
      ]),
      'flutterPulledPerS':
          (((t['copyIntervalMs']! as Map<Object?, Object?>)['n']! as num) / elapsed * 10).round() / 10,
      'flutterPullIntervalMs': t['copyIntervalMs'],
      'presentToPullMs': t['presentToPullMs'],
      'pixelBufferWraps': t['wrapsCreated'],
      'cpuPercent': (cpu / elapsed * 1000).round() / 10,
      'rssMB': (ProcessInfo.currentRss / 1048576).round(),
    };
  }

  result['playback'] = await playback(seconds, waitGpu: true);
  final ProcessResult fp = Process.runSync('footprint', <String>['$pid']);
  result['footprintAfterPlayback'] = RegExp(r'phys_footprint(_peak)?: [^\n]+')
      .allMatches(fp.stdout as String)
      .map((RegExpMatch m) => m.group(0))
      .toList();
  // The biggest categories, to see where the memory is.
  final List<String> fpLines = (fp.stdout as String).split('\n');
  final int head = fpLines.indexWhere((String l) => l.contains('Dirty') && l.contains('Category'));
  result['footprintTopCategories'] = head < 0
      ? null
      : fpLines.skip(head + 2).take(7).map((String l) => l.trim().replaceAll(RegExp(r'\s+'), ' ')).toList();

  // --- scrub: paused, set time, render one frame, present.
  if (env['SPIKE_SCRUB'] != '0') {
    player.setWaitGpu(true);
    final Random rnd = Random(42);
    Future<Map<String, Object?>> scrub(String name, double Function(int) at, {int n = 50, int gapMs = 40}) async {
      player.stats(reset: true);
      await texStats();
      for (int i = 0; i < n; i++) {
        await player.seekAndWait(at(i));
        await sleepMs(gapMs);
      }
      final Map<String, Object?> e = player.stats();
      final Map<String, Object?> t = await texStats();
      return <String, Object?>{
        'pattern': name,
        'requestToPresentMs': e['seekRequestToPresentMs'],
        'engineMs': e['seekEngineMs'],
        'presentToFlutterPullMs': t['presentToPullMs'],
        'raw': e['seekRaw'],
      };
    }

    result['scrub'] = <Object?>[
      await scrub('random over 0..4.9 s', (_) => rnd.nextDouble() * 4.9),
      await scrub('drag forward, 2 frames a step from 1.0 s', (int i) => 1.0 + i * 2 / 60),
      await scrub('drag backward, 2 frames a step from 4.0 s', (int i) => 4.0 - i * 2 / 60),
      // Times not visited by the patterns above, so nothing is already decoded.
      await scrub('drag backward, no pause between requests, from 2.3 s', (int i) => 2.3 + 1 / 60 - i * 2 / 60, gapMs: 0),
    ];
  }

  // --- GPU sync: is the wait needed, and what does it cost?
  if (env['SPIKE_PROBE'] != '0') {
    result['syncProbe'] = player.syncProbe(120);
    result['playbackNoGpuWait'] = await playback(6, waitGpu: false);
    result['engineInfo'] = player.stats()['info'];
  }

  player.close();
  await native.invokeMethod<void>('texture.dispose', <String, Object?>{'textureId': textureId});
  for (final SpikeWindow win in open) {
    host.close(win);
  }
  await sleepMs(200);
  return result;
}
