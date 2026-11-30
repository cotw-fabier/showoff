// Spike 2 driver. SPIKE_SCENARIO picks a scenario; the result is one JSON
// object written to SPIKE_OUT (and stdout), then the process exits.
//
// ignore_for_file: invalid_use_of_internal_member, implementation_imports

import 'dart:async';
import 'dart:convert';
import 'dart:developer' show Timeline;
import 'dart:io';
import 'dart:ui' show FramePhase, FrameTiming, PlatformDispatcher;

import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'craft.dart';
import 'src/hello_ffi.dart';
import 'window_host.dart';

final Map<String, String> env = Platform.environment;
final WindowHost host = WindowHost();
const MethodChannel native = MethodChannel('spike/native');
final FrameLog frames = FrameLog();

int envInt(String k, int d) => int.tryParse(env[k] ?? '') ?? d;

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  frames.install();
  runWidget(WindowHostRoot(host: host));
  final String scenario = env['SPIKE_SCENARIO'] ?? 'two_windows';
  Timer(Duration(seconds: envInt('SPIKE_DART_TIMEOUT_S', 80)), () {
    finish(<String, Object?>{'scenario': scenario, 'error': 'dart timeout'}, code: 2);
  });
  Future<void>(() async {
    try {
      final Map<String, Object?> r = await switch (scenario) {
        'two_windows' => twoWindows(),
        'texture' => texture(),
        'latency' => latency(),
        'agent' => agent(),
        'idle' => idle(),
        'overlay' => overlay(),
        'ffi' => ffiOnly(),
        'craft' => craft(),
        _ => throw ArgumentError('unknown scenario $scenario'),
      };
      finish(<String, Object?>{'scenario': scenario, ...r});
    } catch (e, st) {
      finish(<String, Object?>{'scenario': scenario, 'error': '$e', 'stack': '$st'}, code: 1);
    }
  });
}

Never finish(Map<String, Object?> result, {int code = 0}) {
  final String json = const JsonEncoder.withIndent(' ').convert(result);
  final String? out = env['SPIKE_OUT'];
  if (out != null) {
    File(out).writeAsStringSync('$json\n');
  }
  stdout.writeln(json);
  exit(code);
}

// ---------------------------------------------------------------- helpers

/// Records, per frame number, the Dart monotonic time right after the frame
/// was built, plus every FrameTiming. That lets a FrameTiming (engine clock)
/// be placed on the Dart clock without assuming the two clocks share an epoch.
class FrameLog {
  final Map<int, int> builtAt = <int, int>{};
  final List<FrameTiming> timings = <FrameTiming>[];

  void install() {
    SchedulerBinding.instance.addPersistentFrameCallback((_) {
      builtAt[PlatformDispatcher.instance.frameData.frameNumber] = Timeline.now;
    });
    SchedulerBinding.instance.addTimingsCallback(timings.addAll);
  }

  /// Dart-clock time at which the first frame built after [t0] finished
  /// rasterising. Waits for the (batched) FrameTiming report to arrive.
  Future<int?> rasterFinishAfter(int t0, {int timeoutMs = 4000}) async {
    final Stopwatch sw = Stopwatch()..start();
    while (sw.elapsedMilliseconds < timeoutMs) {
      final List<int> candidates = builtAt.entries
          .where((MapEntry<int, int> e) => e.value >= t0)
          .map((MapEntry<int, int> e) => e.key)
          .toList()
        ..sort();
      if (candidates.isNotEmpty) {
        final int n = candidates.first;
        for (final FrameTiming ft in timings) {
          if (ft.frameNumber == n) {
            final int rasterAfterBuild =
                ft.timestampInMicroseconds(FramePhase.rasterFinish) -
                ft.timestampInMicroseconds(FramePhase.buildFinish);
            return builtAt[n]! + rasterAfterBuild;
          }
        }
      }
      await Future<void>.delayed(const Duration(milliseconds: 25));
    }
    return null;
  }
}

String sz(Size s) => '${s.width}x${s.height}';

Future<void> sleepMs(int ms) => Future<void>.delayed(Duration(milliseconds: ms));

/// Polls `-[NSWindow isVisible]` every millisecond; returns the Dart clock time.
Future<int?> whenVisible(SpikeWindow w, {int timeoutMs = 4000}) {
  final Completer<int?> c = Completer<int?>();
  final Stopwatch sw = Stopwatch()..start();
  Timer.periodic(const Duration(milliseconds: 1), (Timer t) {
    if (w.controller.isDestroyed) {
      t.cancel();
      c.complete(null);
    } else if (w.isVisible) {
      t.cancel();
      c.complete(Timeline.now);
    } else if (sw.elapsedMilliseconds > timeoutMs) {
      t.cancel();
      c.complete(null);
    }
  });
  return c.future;
}

Map<String, Object?> stats(List<num> xs) {
  if (xs.isEmpty) {
    return <String, Object?>{'n': 0};
  }
  final List<num> s = List<num>.of(xs)..sort();
  num q(double p) => s[((s.length - 1) * p).round()];
  double r(num v) => (v * 100).round() / 100;
  return <String, Object?>{
    'n': s.length,
    'min': r(s.first),
    'median': r(q(0.5)),
    'p95': r(q(0.95)),
    'max': r(s.last),
  };
}

Map<String, Object?> rust() {
  try {
    return <String, Object?>{'add_2_3': spikeAdd(2, 3), 'hello': spikeHello()};
  } catch (e) {
    return <String, Object?>{'error': '$e'};
  }
}

Future<Map<String, Object?>> winInfo(SpikeWindow w) async =>
    Map<String, Object?>.from(
      (await native.invokeMethod<Map<Object?, Object?>>('window.info', <String, Object?>{
        'handle': w.nsWindow.address,
      }))!,
    );

Future<Map<String, Object?>> capture(SpikeWindow w, List<List<double>> points, {String? save}) async =>
    Map<String, Object?>.from(
      (await native.invokeMethod<Map<Object?, Object?>>('window.capture', <String, Object?>{
        'handle': w.nsWindow.address,
        'points': points,
        'savePath': save,
      }))!,
    );

Future<void> moveTo(SpikeWindow w, double x, double y) => native.invokeMethod<void>(
  'window.setOrigin',
  <String, Object?>{'handle': w.nsWindow.address, 'x': x, 'y': y},
);

Future<Map<String, Object?>> appInfo() async =>
    Map<String, Object?>.from((await native.invokeMethod<Map<Object?, Object?>>('app.info'))!);

/// What Launch Services thinks we are: "Foreground" has a Dock icon,
/// "UIElement" does not.
String lsType() {
  final ProcessResult r = Process.runSync('lsappinfo', <String>[
    'info',
    '-only',
    'ApplicationType',
    '$pid',
  ]);
  return (r.stdout as String).trim();
}

Widget panel(Color color, Widget child) => Directionality(
  textDirection: TextDirection.ltr,
  child: DefaultTextStyle(
    style: const TextStyle(color: Color(0xFFFFFFFF), fontSize: 16),
    child: ColoredBox(color: color, child: Center(child: child)),
  ),
);

// ---------------------------------------------------------------- Q1

final ValueNotifier<int> sharedCounter = ValueNotifier<int>(0);

Future<Map<String, Object?>> twoWindows() async {
  final int viewsAtStart = PlatformDispatcher.instance.views.length;
  Widget content(String name, Color c) => panel(
    c,
    ValueListenableBuilder<int>(
      valueListenable: sharedCounter,
      builder: (BuildContext context, int v, _) => Text('$name  shared counter = $v'),
    ),
  );
  final SpikeWindow a = host.open(
    size: const Size(480, 300),
    title: 'Spike A',
    builder: (_) => content('A', const Color(0xFFB02020)),
  );
  final SpikeWindow b = host.open(
    size: const Size(480, 300),
    title: 'Spike B',
    constraints: const BoxConstraints(minWidth: 200, minHeight: 100),
    builder: (_) => content('B', const Color(0xFF2020B0)),
  );
  final int? va = await whenVisible(a);
  final int? vb = await whenVisible(b);
  await moveTo(a, 120, 500);
  await moveTo(b, 640, 500);
  sharedCounter.value = 41;
  sharedCounter.value++;
  await sleepMs(400);
  b.controller.setTitle('Spike B renamed');
  b.controller.setSize(const Size(520, 260));
  await sleepMs(400);
  final Map<String, Object?> capA = await capture(a, <List<double>>[
    <double>[0.1, 0.5],
  ], save: env['SPIKE_PNG_A']);
  final Map<String, Object?> capB = await capture(b, <List<double>>[
    <double>[0.1, 0.5],
  ], save: env['SPIKE_PNG_B']);
  final Map<String, Object?> result = <String, Object?>{
    'rust': rust(),
    'viewsAtStart': viewsAtStart,
    'viewIds': PlatformDispatcher.instance.views.map((v) => v.viewId).toList(),
    'implicitView': PlatformDispatcher.instance.implicitView?.viewId,
    'engineId': PlatformDispatcher.instance.engineId,
    'aVisible': va != null,
    'bVisible': vb != null,
    'handles': <String>[
      '0x${a.nsWindow.address.toRadixString(16)}',
      '0x${b.nsWindow.address.toRadixString(16)}',
    ],
    'aTitle': a.controller.title,
    'bTitle': b.controller.title,
    'bContentSize': sz(b.controller.contentSize),
    'aActivated': a.controller.isActivated,
    'bActivated': b.controller.isActivated,
    'aInfo': await winInfo(a),
    'captureA_rgba': capA,
    'captureB_rgba': capB,
    'frameTimingsSeen': frames.timings.length,
  };
  // Destroy one, check the other survives and the view list shrinks.
  host.close(a);
  await sleepMs(300);
  result['afterCloseA'] = <String, Object?>{
    'aDestroyed': a.controller.isDestroyed,
    'hostWindows': host.windows.length,
    'viewIds': PlatformDispatcher.instance.views.map((v) => v.viewId).toList(),
    'bStillVisible': b.isVisible,
  };
  host.close(b);
  await sleepMs(200);
  result['afterCloseB'] = <String, Object?>{
    'viewIds': PlatformDispatcher.instance.views.map((v) => v.viewId).toList(),
    'app': await appInfo(),
  };
  return result;
}

// ---------------------------------------------------------------- Q2

Future<Map<String, Object?>> texture() async {
  final int windows = envInt('SPIKE_WINDOWS', 1);
  final int textured = envInt('SPIKE_TEXTURED', windows);
  final int seconds = envInt('SPIKE_SECONDS', 10);
  final String source = env['SPIKE_SOURCE'] ?? 'internal';
  final int width = envInt('SPIKE_TEX_W', 3840);
  final int height = envInt('SPIKE_TEX_H', 2160);
  // With no Dart animation a texture frame is a raster-only repaint and
  // Flutter reports no FrameTiming for it; the spinner forces full frames so
  // build/raster durations get reported with the texture composited.
  final bool dartAnim = env['SPIKE_DART_ANIM'] == '1';

  final Map<String, Object?> created = Map<String, Object?>.from(
    (await native.invokeMethod<Map<Object?, Object?>>('texture.create', <String, Object?>{
      'width': width,
      'height': height,
      'source': source,
      'fps': 60,
    }))!,
  );
  final int textureId = created['textureId']! as int;

  final List<SpikeWindow> open = <SpikeWindow>[];
  for (int i = 0; i < windows; i++) {
    final bool hasTexture = i < textured;
    final SpikeWindow w = host.open(
      size: const Size(960, 540),
      title: 'Texture $i',
      builder: (_) => hasTexture
          ? (dartAnim && i == 0
                ? Stack(
                    textDirection: TextDirection.ltr,
                    children: <Widget>[
                      Positioned.fill(child: Texture(textureId: textureId)),
                      const Positioned(left: 20, top: 20, child: Spinner()),
                    ],
                  )
                : Texture(textureId: textureId))
          : panel(const Color(0xFF303030), const Text('no texture here')),
    );
    open.add(w);
    await whenVisible(w);
    await moveTo(w, 80.0 + i * 1000, 400);
  }
  await sleepMs(1500); // settle

  Future<Map<String, Object?>> nativeStats() async => Map<String, Object?>.from(
    (await native.invokeMethod<Map<Object?, Object?>>('texture.stats', <String, Object?>{
      'textureId': textureId,
      'reset': true,
    }))!,
  );

  final Map<String, Object?> s0 = await nativeStats();
  final int t0 = Timeline.now;
  final int firstTiming = frames.timings.length;
  final Stopwatch sw = Stopwatch()..start();

  // Mid-run: grab each window twice, 150 ms apart; the bar must have moved.
  await sleepMs(seconds * 500);
  final List<Object?> captures = <Object?>[];
  for (int i = 0; i < open.length; i++) {
    final Map<String, Object?> c1 = await capture(open[i], <List<double>>[
      <double>[0.5, 0.1],
    ], save: env['SPIKE_PNG_$i']);
    await sleepMs(150);
    final Map<String, Object?> c2 = await capture(open[i], <List<double>>[]);
    captures.add(<String, Object?>{
      'window': i,
      'size': '${c1['width']}x${c1['height']}',
      'rgbaTopMiddle': c1['samples'],
      'barX1': c1['barX'],
      'barX2': c2['barX'],
    });
  }
  await sleepMs(seconds * 1000 - sw.elapsedMilliseconds);

  final Map<String, Object?> s1 = await nativeStats();
  final double elapsed = (Timeline.now - t0) / 1e6;
  await sleepMs(1300); // let the last FrameTiming batch arrive
  final List<FrameTiming> ts = frames.timings.sublist(firstTiming);
  final int endRaster = ts.isEmpty ? 0 : ts.last.timestampInMicroseconds(FramePhase.rasterFinish);
  final int startRaster = ts.isEmpty ? 0 : ts.first.timestampInMicroseconds(FramePhase.rasterFinish);
  final List<num> intervals = <num>[
    for (int i = 1; i < ts.length; i++)
      (ts[i].timestampInMicroseconds(FramePhase.rasterFinish) -
              ts[i - 1].timestampInMicroseconds(FramePhase.rasterFinish)) /
          1000.0,
  ];
  num d(String k) => (s1[k]! as num) - (s0[k]! as num);
  final Map<String, Object?> result = <String, Object?>{
    'rust': rust(),
    'config': <String, Object?>{
      'windows': windows,
      'texturedWindows': textured,
      'source': source,
      'dartAnimation': dartAnim,
      'surface': '${width}x$height BGRA',
      'seconds': seconds,
      'refreshRates': PlatformDispatcher.instance.displays.map((d) => d.refreshRate).toList(),
      'dpr': open.map((w) => w.controller.rootView.devicePixelRatio).toList(),
    },
    'created': created,
    'elapsedS': (elapsed * 1000).round() / 1000,
    'source': <String, Object?>{
      'presentedPerS': (d('presented') / elapsed * 10).round() / 10,
      'copyPixelBufferPerS': (d('copied') / elapsed * 10).round() / 10,
      'copyPixelBufferIntervalMs': s1['copyIntervalMs'],
      'pixelBufferWrapsCreatedTotal': s1['wrapsCreated'],
      'presentErrors': s1['presentErrors'],
      'avgPaintMicros': s1['avgPaintMicros'],
      'surfaces': s1['surfaces'],
    },
    'flutter': <String, Object?>{
      'frames': ts.length,
      'fps': ts.length < 2
          ? 0
          : ((ts.length - 1) / ((endRaster - startRaster) / 1e6) * 10).round() / 10,
      'buildMs': stats(ts.map((t) => t.buildDuration.inMicroseconds / 1000.0).toList()),
      'rasterMs': stats(ts.map((t) => t.rasterDuration.inMicroseconds / 1000.0).toList()),
      'totalSpanMs': stats(ts.map((t) => t.totalSpan.inMicroseconds / 1000.0).toList()),
      'frameIntervalMs': stats(intervals),
      'intervalsOver25ms': intervals.where((num v) => v > 25).length,
    },
    'captures': captures,
  };
  await native.invokeMethod<void>('texture.dispose', <String, Object?>{'textureId': textureId});
  for (final SpikeWindow w in open) {
    host.close(w);
  }
  await sleepMs(200);
  return result;
}

// ---------------------------------------------------------------- Q3

final ValueNotifier<int> tick = ValueNotifier<int>(0);

Future<Map<String, Object?>> latency() async {
  final int runs = envInt('SPIKE_RUNS', 25);
  Widget content(String label) => panel(
    const Color(0xFF204060),
    ValueListenableBuilder<int>(
      valueListenable: tick,
      builder: (_, int v, _) => Text('$label $v'),
    ),
  );

  // An anchor window stays open so the engine is warm, as in the real app
  // when (say) the library is open and the editor is requested.
  final bool anchor = env['SPIKE_ANCHOR'] != '0';
  SpikeWindow? anchorWindow;
  if (anchor) {
    anchorWindow = host.open(size: const Size(300, 200), title: 'anchor', builder: (_) => content('anchor'));
    await whenVisible(anchorWindow);
    await moveTo(anchorWindow, 60, 700);
    await sleepMs(500);
  }

  // Cold: construct controller -> first frame rasterised / NSWindow visible.
  final List<num> coldCtor = <num>[], coldRaster = <num>[], coldVisible = <num>[];
  for (int i = 0; i < runs; i++) {
    final int t0 = Timeline.now;
    final SpikeWindow w = host.open(
      size: const Size(900, 600),
      title: 'cold $i',
      builder: (_) => content('cold'),
    );
    final int t1 = Timeline.now;
    final Future<int?> vis = whenVisible(w);
    final int? raster = await frames.rasterFinishAfter(t0);
    final int? visible = await vis;
    coldCtor.add((t1 - t0) / 1000.0);
    if (raster != null) {
      coldRaster.add((raster - t0) / 1000.0);
    }
    if (visible != null) {
      coldVisible.add((visible - t0) / 1000.0);
    }
    await sleepMs(120);
    host.close(w);
    await sleepMs(180);
  }

  // Warm: one window created up front, hidden with -orderOut:, shown with
  // -orderFront:. New content is requested in the same turn as the show.
  final SpikeWindow pre = host.open(
    size: const Size(900, 600),
    title: 'precreated',
    builder: (_) => content('pre'),
  );
  await whenVisible(pre);
  await moveTo(pre, 420, 300);
  await sleepMs(300);
  final List<num> showCall = <num>[], showRaster = <num>[], hiddenFrames = <num>[];
  bool everInvisibleAfterShow = false;
  for (int i = 0; i < runs; i++) {
    pre.orderOut();
    final bool hidden = !pre.isVisible;
    // Does Flutter still produce frames for a hidden window?
    final int before = frames.builtAt.length;
    tick.value++;
    await sleepMs(250);
    hiddenFrames.add(frames.builtAt.length - before);
    final int t0 = Timeline.now;
    tick.value++;
    pre.orderFront();
    final int t1 = Timeline.now;
    if (!hidden || !pre.isVisible) {
      everInvisibleAfterShow = true;
    }
    final int? raster = await frames.rasterFinishAfter(t0);
    showCall.add((t1 - t0) / 1000.0);
    if (raster != null) {
      showRaster.add((raster - t0) / 1000.0);
    }
    await sleepMs(150);
  }
  host.close(pre);
  if (anchorWindow != null) {
    host.close(anchorWindow);
  }
  await sleepMs(500);
  final Map<String, Object?> appAfter = await appInfo();
  return <String, Object?>{
    'rust': rust(),
    'runs': runs,
    'anchorWindowOpen': anchor,
    'appAfterAllDestroyed': appAfter,
    'dartViewsAfter': PlatformDispatcher.instance.views.map((v) => v.viewId).toList(),
    'rssMBAfter': (ProcessInfo.currentRss / 1048576).round(),
    'cold': <String, Object?>{
      'controllerCtorMs': stats(coldCtor),
      'toFirstFrameRasterisedMs': stats(coldRaster),
      'toNSWindowVisibleMs': stats(coldVisible),
    },
    'precreatedHidden': <String, Object?>{
      'orderFrontCallMs': stats(showCall),
      'toNextFrameRasterisedMs': stats(showRaster),
      'framesBuiltWhileHidden_per250ms': stats(hiddenFrames),
      'hideShowStateMismatch': everInvisibleAfterShow,
    },
  };
}

// ---------------------------------------------------------------- Q4

Future<Map<String, Object?>> agent() async {
  final Map<String, Object?> result = <String, Object?>{'rust': rust()};
  int heartbeats = 0;
  Timer.periodic(const Duration(milliseconds: 100), (_) => heartbeats++);

  result['atLaunch'] = <String, Object?>{
    'dartViews': PlatformDispatcher.instance.views.length,
    'app': await appInfo(),
    'launchServices': lsType(),
  };
  await sleepMs(1500);
  result['afterIdle1500ms'] = <String, Object?>{'heartbeats': heartbeats, 'app': await appInfo()};

  Completer<int> clicked = Completer<int>();
  native.setMethodCallHandler((MethodCall call) async {
    if (call.method == 'statusItemClicked' && !clicked.isCompleted) {
      clicked.complete(Timeline.now);
    }
  });

  Future<Map<String, Object?>> openOnClick(String label) async {
    await native.invokeMethod<void>('agent.statusItem', <String, Object?>{'clickAfterMs': 400});
    final int t0 = await clicked.future;
    final SpikeWindow w = host.open(
      size: const Size(520, 320),
      title: label,
      builder: (_) => panel(const Color(0xFF206040), Text(label)),
    );
    final Object? policy = await native.invokeMethod<Object?>('app.setActivationPolicy', <String, Object?>{
      'policy': 'regular',
      'activate': env['SPIKE_ACTIVATE'] == '1',
    });
    final int? vis = await whenVisible(w);
    await sleepMs(700);
    final Map<String, Object?> opened = <String, Object?>{
      'clickToVisibleMs': vis == null ? null : (vis - t0) / 1000.0,
      'setPolicy': policy,
      'app': await appInfo(),
      'launchServices': lsType(),
      'dartViews': PlatformDispatcher.instance.views.length,
    };
    // Close the way a user does: the red button -> windowShouldClose ->
    // delegate.onWindowCloseRequested -> destroy.
    w.performClose();
    await sleepMs(300);
    final int hb = heartbeats;
    final Object? back = await native.invokeMethod<Object?>('app.setActivationPolicy', <String, Object?>{
      'policy': 'accessory',
    });
    await sleepMs(1000);
    return <String, Object?>{
      'opened': opened,
      'afterClose': <String, Object?>{
        'destroyed': w.controller.isDestroyed,
        'setPolicy': back,
        'app': await appInfo(),
        'launchServices': lsType(),
        'dartViews': PlatformDispatcher.instance.views.length,
        'heartbeatsIn1sAfterClose': heartbeats - hb,
      },
    };
  }

  result['firstOpen'] = await openOnClick('opened from status item (1)');
  clicked = Completer<int>();
  result['secondOpen'] = await openOnClick('opened from status item (2)');
  return result;
}

// ---------------------------------------------------------------- Q5

Future<Map<String, Object?>> idle() async {
  final int windows = envInt('SPIKE_WINDOWS', 0);
  final int hold = envInt('SPIKE_SECONDS', 20);
  for (int i = 0; i < windows; i++) {
    final SpikeWindow w = host.open(
      size: const Size(900, 600),
      title: 'idle $i',
      builder: (_) => panel(const Color(0xFF303840), Text('idle window $i')),
    );
    await whenVisible(w);
    await moveTo(w, 100.0 + i * 940, 300);
  }
  final int framesBefore = frames.builtAt.length;
  await sleepMs(hold * 1000);
  return <String, Object?>{
    'windows': windows,
    'holdS': hold,
    'framesBuiltDuringHold': frames.builtAt.length - framesBefore,
    'dartRssMB': (ProcessInfo.currentRss / 1048576).round(),
    'app': await appInfo(),
  };
}

// ---------------------------------------------------------------- Q6

final ValueNotifier<Color> overlayColor = ValueNotifier<Color>(const Color(0xFFE02020));

Future<Map<String, Object?>> overlay() async {
  final SpikeWindow main = host.open(
    size: const Size(400, 240),
    title: 'main',
    builder: (_) => panel(const Color(0xFF303030), const Text('main window')),
  );
  await whenVisible(main);
  await moveTo(main, 100, 600);
  int taps = 0;
  final SpikeWindow hud = host.open(
    size: const Size(360, 200),
    title: 'hud',
    // No background at all: only a 120x120 box in the middle.
    builder: (_) => Center(
      child: GestureDetector(
        onTap: () => taps++,
        child: ValueListenableBuilder<Color>(
          valueListenable: overlayColor,
          builder: (_, Color c, _) => SizedBox(width: 120, height: 120, child: ColoredBox(color: c)),
        ),
      ),
    ),
  );
  final bool early = env['SPIKE_OVERLAY_EARLY'] == '1';
  final Map<String, Object?> result = <String, Object?>{'restyledBeforeFirstFrame': early};
  Future<void> restyle() async {
    result['makeOverlay'] = await native.invokeMethod<Map<Object?, Object?>>(
      'window.makeOverlay',
      <String, Object?>{'handle': hud.nsWindow.address, 'keyable': env['SPIKE_OVERLAY_KEYABLE'] == '1'},
    );
  }

  if (early) {
    // The NSWindow exists as soon as the controller is constructed but is not
    // on screen until its first frame: restyle it in that gap.
    await restyle();
  }
  result['becameVisible'] = await whenVisible(hud) != null;
  await moveTo(hud, 560, 600);
  await sleepMs(300);
  const List<List<double>> pts = <List<double>>[
    <double>[0.04, 0.5], // left edge: nothing drawn here
    <double>[0.5, 0.5], // centre of the box
  ];
  result['captureBefore_edge_centre'] = (await capture(hud, pts))['samples'];
  if (!early) {
    await restyle();
  }
  await sleepMs(400);
  result['captureAfterOverlay_edge_centre'] = (await capture(hud, pts, save: env['SPIKE_PNG_0']))['samples'];

  // Still rendering after the style change?
  overlayColor.value = const Color(0xFF20E020);
  await sleepMs(300);
  result['captureAfterColorChange_edge_centre'] = (await capture(hud, pts))['samples'];

  // Sizing through the upstream API after going borderless.
  hud.controller.setSize(const Size(300, 300));
  await sleepMs(300);
  result['contentSizeAfterSetSize'] = sz(hud.controller.contentSize);
  result['captureAfterResize'] = await capture(hud, pts);
  result['upstreamGetters'] = <String, Object?>{
    'title': hud.controller.title,
    'isActivated': hud.controller.isActivated,
    'isMinimized': hud.controller.isMinimized,
    'isFullscreen': hud.controller.isFullscreen,
  };

  // Hide / show still fine?
  hud.orderOut();
  final bool hidden = !hud.isVisible;
  hud.orderFront();
  result['hideShow'] = <String, Object?>{'hidden': hidden, 'shownAgain': hud.isVisible};

  // Excluded from capture.
  result['sharingNone'] = await native.invokeMethod<Object?>('window.setSharingNone', <String, Object?>{
    'handle': hud.nsWindow.address,
  });
  await sleepMs(200);
  result['captureWithSharingNone'] = await capture(hud, pts);

  result['infoFinal'] = await winInfo(hud);
  result['tapsReceived'] = taps;
  host.close(hud);
  await sleepMs(200);
  result['destroyedCleanly'] = hud.controller.isDestroyed;
  result['mainStillVisible'] = main.isVisible;
  host.close(main);
  await sleepMs(200);
  return result;
}

// ---------------------------------------------------------------- Q7

Future<Map<String, Object?>> ffiOnly() async => <String, Object?>{
  'rust': rust(),
  'dart': Platform.version,
  'mode': const bool.fromEnvironment('dart.vm.product') ? 'release' : 'debug-or-profile',
};

class Spinner extends StatefulWidget {
  const Spinner({super.key});
  @override
  State<Spinner> createState() => _SpinnerState();
}

class _SpinnerState extends State<Spinner> with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(
    vsync: this,
    duration: const Duration(seconds: 2),
  )..repeat();

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => RotationTransition(
    turns: _c,
    child: const SizedBox(width: 60, height: 60, child: ColoredBox(color: Color(0xFFFFC000))),
  );
}
