import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_core_fake/showoff_core_fake.dart';
import 'package:showoff_flutter/app/texture_bridge.dart';
import 'package:showoff_flutter/features/video_editor/timeline_layout.dart';
import 'package:showoff_flutter/features/video_editor/timeline_model.dart';
import 'package:showoff_flutter/features/video_editor/timeline_view.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_controller.dart';
import 'package:showoff_flutter/features/video_editor/video_editor_screen.dart';

import '../support.dart';

/// A runner whose texture plugin answers with [id], or is missing.
class FakeTextures extends TextureBridge {
  FakeTextures([this.id]);

  final int? id;
  final disposed = <int>[];

  @override
  Future<TextureResult> create() async => id == null
      ? (id: null, problem: 'the texture plugin is missing')
      : (id: id, problem: null);

  @override
  Future<void> dispose(int texture) async => disposed.add(texture);
}

/// A video editor on a fake recording, and ways to drive it.
class Rig {
  Rig(this.tester, this.core, this.item);

  final WidgetTester tester;
  final FakeCore core;
  final CaptureItem item;
  var closed = 0;
  var exports = 0;

  VideoEditorController get c => (tester.state(
    find.byType(VideoEditorScreen),
  ) as VideoEditorAccess).controller;

  VideoDocument get doc => c.document!;

  /// Video ops sent, by name.
  List<String> get ops => [for (final call in core.videoCalls) call.op];

  /// The commands sent with `video.apply`.
  List<VideoCommand> get commands => core.appliedVideoCommands;

  TimelineLayout get layout => c.timelineLayout()!;

  Offset get timelineOrigin =>
      tester.getTopLeft(find.byKey(TimelineView.areaKey));

  /// The global position of timeline time [tUs] in [row]'s middle (or on
  /// the ruler).
  Offset timeline(int tUs, {RowKind? row, double dy = 0}) {
    final l = layout;
    final r = row == null ? null : l.row(row)!;
    final y = r == null
        ? TimelineLayout.ruler / 2
        : TimelineLayout.ruler + r.top + r.height / 2;
    return timelineOrigin + Offset(l.x(tUs), y + dy);
  }

  /// The global position of source pixel ([x], [y]) in the preview.
  Offset preview(double x, double y) {
    final origin = tester.getTopLeft(find.byKey(VideoEditorScreen.previewKey));
    return origin + c.annot!.placement.toView(PixelPoint(x, y));
  }

  Future<void> key(LogicalKeyboardKey key, {bool shift = false}) async {
    if (shift) await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
    await tester.sendKeyEvent(key);
    if (shift) await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
    await settle();
  }

  Future<void> command(LogicalKeyboardKey key, {bool shift = false}) async {
    if (shift) await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.metaLeft);
    await tester.sendKeyEvent(key);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.metaLeft);
    if (shift) await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
    await settle();
  }

  Future<void> option(PhysicalKeyboardKey key) async {
    await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyEvent(_logical(key), physicalKey: key);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
    await settle();
  }

  static LogicalKeyboardKey _logical(PhysicalKeyboardKey key) => switch (key) {
    PhysicalKeyboardKey.keyK => LogicalKeyboardKey.keyK,
    PhysicalKeyboardKey.keyI => LogicalKeyboardKey.keyI,
    PhysicalKeyboardKey.keyO => LogicalKeyboardKey.keyO,
    PhysicalKeyboardKey.digit1 => LogicalKeyboardKey.digit1,
    PhysicalKeyboardKey.digit2 => LogicalKeyboardKey.digit2,
    PhysicalKeyboardKey.digit3 => LogicalKeyboardKey.digit3,
    PhysicalKeyboardKey.digit4 => LogicalKeyboardKey.digit4,
    _ => LogicalKeyboardKey.keyA,
  };

  /// Lets queued calls, timers and frames run.
  Future<void> settle() async {
    for (var i = 0; i < 4; i++) {
      await tester.pump(const Duration(milliseconds: 20));
    }
    await tester.pump(const Duration(milliseconds: 400));
    await tester.pump();
  }

  Future<void> drag(Offset from, Offset to, {int steps = 6}) async {
    final g = await tester.startGesture(from);
    await tester.pump();
    for (var i = 1; i <= steps; i++) {
      await g.moveTo(Offset.lerp(from, to, i / steps)!);
      await tester.pump(const Duration(milliseconds: 16));
    }
    await g.up();
    await settle();
  }

  Future<void> click(Offset at) async {
    await tester.tapAt(at);
    await settle();
  }

  /// Seeks to [tUs] and waits.
  Future<void> seek(int tUs) async {
    await c.seek(tUs);
    await settle();
  }
}

/// Opens a video editor on a fresh 30 s fake recording.
Future<Rig> openEditor(
  WidgetTester tester, {
  FakeCore? core,
  TextureBridge? textures,
  int durationMs = 30000,
  bool export = true,
}) async {
  final fake = core ?? FakeCore();
  final item = fake.addItem(kind: CaptureKind.video, durationMs: durationMs);
  late final Rig rig;
  await pumpWindow(
    tester,
    fake,
    VideoEditorScreen(
      id: item.id,
      onClose: () => rig.closed++,
      onExport: export ? (_) async => rig.exports++ : null,
    ),
    size: const Size(1280, 840),
    textures: textures ?? FakeTextures(7),
  );
  rig = Rig(tester, fake, item);
  await rig.settle();
  return rig;
}

/// Shows [child] in a window over [core] with a fake texture plugin.
Future<void> pumpVideoWindow(
  WidgetTester tester,
  FakeCore core,
  Widget child,
) async {
  await pumpWindow(
    tester,
    core,
    child,
    size: const Size(1280, 840),
    textures: FakeTextures(7),
  );
}

/// Opens a video editor on a fake storyboard of [stills] stills followed
/// by [videos] recordings (made with `storyboard.create`).
Future<Rig> openStoryboard(
  WidgetTester tester, {
  FakeCore? core,
  int stills = 3,
  int videos = 0,
}) async {
  final fake = core ?? FakeCore();
  final ids = [
    for (var i = 0; i < stills; i++) fake.addItem(title: 'Still ${i + 1}').id,
    for (var i = 0; i < videos; i++)
      fake
          .addItem(
            title: 'Clip ${i + 1}',
            kind: CaptureKind.video,
            durationMs: 4000,
          )
          .id,
  ];
  final board = (await tester.runAsync(() => fake.storyboardCreate(ids)))!;
  late final Rig rig;
  await pumpWindow(
    tester,
    fake,
    VideoEditorScreen(
      id: board.id,
      onClose: () => rig.closed++,
      onExport: (_) async => rig.exports++,
    ),
    size: const Size(1280, 900),
    textures: FakeTextures(7),
  );
  rig = Rig(tester, fake, board);
  await rig.settle();
  return rig;
}

/// Extra keys for storyboard tests.
extension StoryboardKeys on Rig {
  /// Presses ⌥ and [key] (logical and physical).
  Future<void> alt(
    LogicalKeyboardKey key, {
    PhysicalKeyboardKey? physical,
    bool shift = false,
  }) async {
    if (shift) await tester.sendKeyDownEvent(LogicalKeyboardKey.shiftLeft);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.altLeft);
    await tester.sendKeyEvent(key, physicalKey: physical);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.altLeft);
    if (shift) await tester.sendKeyUpEvent(LogicalKeyboardKey.shiftLeft);
    await settle();
  }

  /// The slides in order.
  List<VideoClip> get slides => c.slides;
}

/// A recorded show's document, 12 s at 1920×1080: two live angles (`a1`
/// "Screen" on media `m1`, `a2` "Editor" on `m2`), a slide `m3` and a clip
/// `m4`; the program cuts Screen 0–3 s, slide 3–6 s, Editor 6–9 s, Screen
/// 9–12 s. Scene ids: `s1` Screen, `s2` Editor, `s3` the slide, `s4` the
/// clip.
VideoDocument showDocument() {
  const s = 1000000;
  VideoClip clip(int id, String media, int start, int end, String scene) =>
      VideoClip(
        id: id,
        media: media,
        startUs: start * s,
        sourceInUs: media == 'm3' ? 0 : start * s,
        sourceOutUs: media == 'm3' ? (end - start) * s : end * s,
        scene: scene,
      );
  return VideoDocument(
    kind: VideoDocumentKind.show,
    media: const [
      VideoMedia(
        id: 'm1',
        path: 'sources/1/recording.mp4',
        kind: MediaKind.video,
        durationUs: 12 * s,
        widthPx: 1920,
        heightPx: 1080,
        showOffsetUs: 0,
        angle: 'a1',
      ),
      VideoMedia(
        id: 'm2',
        path: 'sources/2/recording.mp4',
        kind: MediaKind.video,
        durationUs: 12 * s,
        widthPx: 1280,
        heightPx: 800,
        showOffsetUs: 0,
        angle: 'a2',
      ),
      VideoMedia(
        id: 'm3',
        path: 'media/slide.png',
        kind: MediaKind.image,
        durationUs: 0,
        widthPx: 1600,
        heightPx: 900,
        originalName: 'slide.png',
      ),
      VideoMedia(
        id: 'm4',
        path: 'media/clip.mp4',
        kind: MediaKind.video,
        durationUs: 4 * s,
        widthPx: 1920,
        heightPx: 1080,
        originalName: 'clip.mp4',
      ),
    ],
    tracks: [
      VideoTrack(
        id: 1,
        kind: MediaKind.video,
        clips: [
          clip(10, 'm1', 0, 3, 's1'),
          clip(11, 'm3', 3, 6, 's3'),
          clip(12, 'm2', 6, 9, 's2'),
          clip(13, 'm1', 9, 12, 's1'),
        ],
      ),
    ],
    annotations: AnnotDocument.empty(1920, 1080, 1),
    camera: const VideoCamera(base: PixelRect(0, 0, 1920, 1080)),
    outputWidthPx: 1920,
    outputHeightPx: 1080,
    angles: const [
      VideoAngle(id: 'a1', media: 'm1', label: 'Screen', scenes: ['s1']),
      VideoAngle(id: 'a2', media: 'm2', label: 'Editor', scenes: ['s2']),
    ],
    nextId: 20,
  );
}

/// Opens a video editor on a show recorded through the fake: scenes
/// "Screen" (display 1, key 1), "Editor" (a window, key 2), "Title slide"
/// (key 3) and "Demo clip" (key 4); the program is Screen 0–3 s, the slide
/// 3–6 s, Editor 6–9 s, Screen 9–12 s.
Future<Rig> openShow(WidgetTester tester, {FakeCore? core}) async {
  final fake = core ?? FakeCore();
  final slide = fake.addItem(title: 'Title slide');
  final clip = fake.addItem(
    title: 'Demo clip',
    kind: CaptureKind.video,
    durationMs: 4000,
  );
  final item = (await tester.runAsync(() async {
    final show = await fake.showCreate([slide.id, clip.id], title: 'Demo');
    var info = await fake.showEdit(
      show.id,
      const AddScenesCommand(
        live: [
          DisplaySceneSource(1),
          WindowSceneSource(
            100,
            appBundleId: 'com.apple.Safari',
            appName: 'Safari',
            title: 'Flutter documentation',
          ),
        ],
      ),
    );
    final scenes = info.plan.scenes;
    final ids = {
      'Title slide': scenes.firstWhere((s) => s.kind == SceneKind.slide).id,
      'Demo clip': scenes.firstWhere((s) => s.kind == SceneKind.clip).id,
      'Screen': scenes.firstWhere((s) => s.kind == SceneKind.display).id,
      'Editor': scenes.firstWhere((s) => s.kind == SceneKind.window).id,
    };
    for (final id in ids.values) {
      info = await fake.showEdit(
        show.id,
        SetSceneCommand(scene: id, key: const Change(null)),
      );
    }
    for (final (i, MapEntry(:key, :value)) in [
      MapEntry('Screen', ids['Screen']!),
      MapEntry('Editor', ids['Editor']!),
      MapEntry('Title slide', ids['Title slide']!),
      MapEntry('Demo clip', ids['Demo clip']!),
    ].indexed) {
      info = await fake.showEdit(
        show.id,
        SetSceneCommand(scene: value, label: key, key: Change(i + 1)),
      );
    }
    final s = await fake.showStart(
      show.id,
      99,
      countdownS: 0,
      scene: ids['Screen'],
    );
    const step = Duration(seconds: 3);
    fake.advanceShow(step);
    await fake.showSwitch(s.show, ids['Title slide']!);
    fake.advanceShow(step);
    await fake.showSwitch(s.show, ids['Editor']!);
    fake.advanceShow(step);
    await fake.showSwitch(s.show, ids['Screen']!);
    fake.advanceShow(step);
    return (await fake.showStop(s.show)).item;
  }))!;
  late final Rig rig;
  await pumpWindow(
    tester,
    fake,
    VideoEditorScreen(
      id: item.id,
      onClose: () => rig.closed++,
      onExport: (_) async => rig.exports++,
    ),
    size: const Size(1280, 960),
    textures: FakeTextures(7),
  );
  rig = Rig(tester, fake, item);
  await rig.settle();
  return rig;
}

/// Show helpers.
extension ShowRig on Rig {
  /// The plan scene labelled [label].
  String sceneId(String label) =>
      c.show!.plan.scenes.firstWhere((s) => s.label == label).id;

  /// The live angle showing scene [label].
  String angleId(String label) =>
      doc.angles.firstWhere((a) => a.scenes.contains(sceneId(label))).id;

  /// The program's clips in order.
  List<VideoClip> get program =>
      [...doc.primaryVideo!.clips]
        ..sort((a, b) => a.startUs.compareTo(b.startUs));
}
