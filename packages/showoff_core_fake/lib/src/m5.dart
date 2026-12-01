part of '../showoff_core_fake.dart';

// M5 in the fake: show items and plans, a show session on a fake clock, and
// the angle grid (`docs/notes/WAVE_20261201054417.md`). Nothing is
// recorded: each live source "records" an empty `sources/<n>/recording.mp4`
// as long as the show ran, and stopping builds the timeline from the switch
// log with `show_take`, as the real core does.

/// The pid the fake gives every window's app (window 100 is Safari's).
const fakeWindowPid = 500;

/// A show session in progress.
class _FakeShow {
  _FakeShow({
    required this.show,
    required this.id,
    required this.texture,
    required this.plan,
    required this.countdownUs,
    required this.sources,
    required this.sceneIndex,
  }) : phase = countdownUs > 0 ? ShowPhase.countdown : ShowPhase.live;

  final int show;
  final String id;
  final int texture;
  final ShowPlan plan;
  int countdownUs;
  ShowPhase phase;

  /// The deduplicated live sources: angle id, the scenes showing it.
  final List<({String angle, String target, List<String> scenes})> sources;
  int sceneIndex;
  int elapsedUs = 0;
  int sceneStartUs = 0;
  int tick = 0;
  final switches = <ShowSwitch>[];
  final markers = <int>[];
  final visits = <String, int>{};
  final drawn = <ShowTakeAnnotation>[];
  AnnotDocument live = const AnnotDocument(
    base: BaseImage(widthPx: 1, heightPx: 1, scale: 1),
  );
  final liveIn = <int, int>{};
  List<String> hotkeysFailed = const [];

  Scene get scene => plan.scenes[sceneIndex];

  /// The visit of the scene on now, from 0.
  int get visit => (visits[scene.id] ?? 1) - 1;
}

String _targetKey(SceneSource s) => switch (s) {
  DisplaySceneSource(:final display) => 'display:$display',
  WindowSceneSource(:final window) => 'window:$window',
  RegionSceneSource(:final display, :final rect) =>
    'region:$display:${rect.x},${rect.y},${rect.w},${rect.h}',
  _ => '',
};

extension on FakeCore {
  // Plans.

  ShowPlan _plan(String id) {
    final item = _find(id);
    if (item.kind != CaptureKind.show) {
      throw CoreException(CoreErrorCode.invalidArgument, '$id is not a show');
    }
    return _shows[id] ??
        ShowPlan(title: item.title, output: _defaultShowOutput());
  }

  ShowOutput _defaultShowOutput() {
    // The stage display's pixels, capped at 3840 x 2160, even.
    const d = (w: 1512.0, h: 982.0, scale: 2.0);
    final w = d.w * d.scale, h = d.h * d.scale;
    final fit = math.min(1.0, math.min(3840 / w, 2160 / h));
    return ShowOutput(width: _evenDown(w * fit), height: _evenDown(h * fit));
  }

  static int _evenDown(num v) => (v / 2).floor() * 2;

  /// The number the plan's next scene id takes.
  int _nextSceneOf(ShowPlan plan) {
    var n = plan.nextScene ?? 1;
    for (final s in plan.scenes) {
      final k = int.tryParse(s.id.replaceFirst('scene-', '')) ?? 0;
      if (k >= n) n = k + 1;
    }
    return n;
  }

  int? _freeKey(List<Scene> scenes) {
    final used = {for (final s in scenes) ?s.key};
    for (var k = 1; k <= 9; k++) {
      if (!used.contains(k)) return k;
    }
    return null;
  }

  /// [m] (a library file, absolute) copied into the show's `media/` as
  /// [sceneId]'s file; the entry renamed and pointing at the copy.
  VideoMedia _copyIntoShow(String bundle, VideoMedia m, String sceneId) {
    final from = m.path.startsWith('/') ? m.path : '$bundle/${m.path}';
    final ext = _extensionOf(from);
    final rel = 'media/$sceneId.${ext.isEmpty ? 'bin' : ext}';
    final to = File('$bundle/$rel');
    if (File(from).existsSync() && from != to.path) {
      to.parent.createSync(recursive: true);
      File(from).copySync(to.path);
    }
    return m.copyWith(id: sceneId, path: rel);
  }

  String _liveLabel(SceneSource s) => switch (s) {
    DisplaySceneSource(:final display) => 'Display $display',
    WindowSceneSource(:final window, :final appName, :final title) => switch ([
      if (appName != null && appName.isNotEmpty) appName,
      if (title != null && title.isNotEmpty) title,
    ]) {
      final parts when parts.isNotEmpty => parts.join(': '),
      _ => 'Window $window',
    },
    RegionSceneSource(:final display) => 'Region on display $display',
    _ => 'Scene',
  };

  CaptureItem _createShow(List<String> ids, String? title) {
    final items = [
      for (final id in ids)
        switch (_find(id)) {
          final i
              when i.kind == CaptureKind.storyboard ||
                  i.kind == CaptureKind.show =>
            throw CoreException(
              CoreErrorCode.invalidArgument,
              '$id is a ${i.kind.name}',
            ),
          final i => i,
        },
    ];
    final id = _newId();
    final bundle = '${_settings.libraryDir}/$id.showoff';
    Directory(bundle).createSync(recursive: true);
    final scenes = <Scene>[];
    for (final (i, item) in items.indexed) {
      final sceneId = 'scene-${i + 1}';
      final m = _copyIntoShow(
        bundle,
        _slideMedia(item, sceneId, null),
        sceneId,
      );
      scenes.add(
        Scene(
          id: sceneId,
          label: item.title,
          key: i < 9 ? i + 1 : null,
          source: item.kind == CaptureKind.still
              ? SceneSource.slide(m)
              : SceneSource.clip(m),
        ),
      );
    }
    final name = title?.trim().isNotEmpty ?? false
        ? title!.trim()
        : scenes.isEmpty
        ? 'New show'
        : 'Show of ${scenes.length} '
              '${scenes.length == 1 ? 'scene' : 'scenes'}';
    final plan = ShowPlan(
      title: name,
      output: _defaultShowOutput(),
      scenes: scenes,
      nextScene: scenes.length + 1,
    );
    final item = _insert(
      id: id,
      title: name,
      kind: CaptureKind.show,
      source: const CaptureSource(kind: 'show'),
      created: _newest(),
      widthPx: plan.output.width,
      heightPx: plan.output.height,
      scale: 1,
      scenes: scenes.length,
      thumbFrom: items.firstOrNull?.thumbPath,
    );
    _saveShow(id, plan);
    _emit(LibraryChanged(reason: LibraryChangeReason.added, id: id));
    return item;
  }

  void _saveShow(String id, ShowPlan plan) {
    _shows[id] = plan;
    File(
      '${_find(id).bundlePath}/show.json',
    ).writeAsStringSync(jsonEncode(plan.toJson()));
  }

  SceneAvailability _availability(String bundle, Scene scene) {
    String? why;
    switch (scene.source) {
      case SlideSceneSource(:final media) || ClipSceneSource(:final media):
        final path = media.path.startsWith('/')
            ? media.path
            : '$bundle/${media.path}';
        if (!File(path).existsSync()) why = 'The file is missing.';
      case DisplaySceneSource(:final display) ||
          RegionSceneSource(:final display):
        if (display != 1 || removedDisplays.contains(display)) {
          why = 'The display is not connected.';
        }
      case WindowSceneSource(:final window, :final appBundleId):
        final open =
            !closedWindows.contains(100) &&
            (window == 100 || appBundleId == 'com.apple.Safari');
        if (!open) why = 'The window is closed.';
    }
    return SceneAvailability(
      scene: scene.id,
      available: why == null,
      reason: why,
    );
  }

  ShowInfo _showInfo(String id) {
    final plan = _plan(id);
    final item = _find(id);
    final recorded = savedProjects[id]?.isShow ?? false;
    return ShowInfo(
      id: id,
      plan: plan,
      scenes: [for (final s in plan.scenes) _availability(item.bundlePath, s)],
      recorded: recorded,
      durationUs: recorded ? savedProjects[id]!.durationUs : null,
    );
  }

  Scene _sceneOf(ShowPlan plan, String id) =>
      plan.scene(id) ??
      (throw CoreException(CoreErrorCode.invalidArgument, 'no scene $id'));

  ShowPlan _applyPlan(String id, ShowPlan plan, PlanCommand command) {
    final bundle = _find(id).bundlePath;
    List<Scene> withScene(String sceneId, Scene Function(Scene) f) {
      _sceneOf(plan, sceneId);
      return [
        for (final s in plan.scenes)
          if (s.id == sceneId) f(s) else s,
      ];
    }

    var nextScene = _nextSceneOf(plan);
    String freshId() => 'scene-${nextScene++}';

    ShowPlan copy({
      List<Scene>? scenes,
      ShowOutput? output,
      AnnotColor? background,
      Change<int?>? stageDisplay,
      String? title,
    }) => ShowPlan(
      version: plan.version,
      title: title ?? plan.title,
      nextScene: nextScene,
      output: output ?? plan.output,
      background: background ?? plan.background,
      stageDisplay: stageDisplay == null
          ? plan.stageDisplay
          : stageDisplay.value,
      scenes: scenes ?? plan.scenes,
      extra: plan.extra,
    );

    switch (command) {
      case AddScenesCommand(
        :final ids,
        :final media,
        :final live,
        :final atIndex,
      ):
        final given = [
          for (final id in ids ?? const <String>[])
            switch (_find(id)) {
              final i
                  when i.kind == CaptureKind.still ||
                      i.kind == CaptureKind.video =>
                VideoMedia.fromJson({
                  ..._slideMedia(i, i.id, null).toJson(),
                  'original_name':
                      i.source.originalName ??
                      '${i.title}.${_extensionOf(i.sourcePath)}',
                }),
              final i => throw CoreException(
                CoreErrorCode.invalidArgument,
                '${i.id} is a ${i.kind.name}',
              ),
            },
          ...?media,
        ];
        final sources = [...?live];
        if (given.isEmpty && sources.isEmpty) {
          throw const CoreException(
            CoreErrorCode.invalidArgument,
            'add_scenes: nothing to add',
          );
        }
        final at = (atIndex ?? plan.scenes.length).clamp(0, plan.scenes.length);
        final scenes = [...plan.scenes];
        final added = <Scene>[];
        for (final m in given) {
          if (m.kind == MediaKind.audio) {
            throw const CoreException(
              CoreErrorCode.invalidArgument,
              'an audio scene',
            );
          }
          final sceneId = freshId();
          final copied = _copyIntoShow(bundle, m, sceneId);
          final name = m.originalName ?? m.path.split('/').last;
          added.add(
            Scene(
              id: sceneId,
              label: name.contains('.')
                  ? name.substring(0, name.lastIndexOf('.'))
                  : name,
              key: _freeKey([...scenes, ...added]),
              source: m.isImage
                  ? SceneSource.slide(copied)
                  : SceneSource.clip(copied),
            ),
          );
        }
        for (final s in sources) {
          if (!s.isLive) {
            throw const CoreException(
              CoreErrorCode.invalidArgument,
              'add_scenes: live takes display, window and region sources',
            );
          }
          if (s case RegionSceneSource(
            :final rect,
          ) when rect.w <= 0 || rect.h <= 0) {
            throw const CoreException(
              CoreErrorCode.invalidArgument,
              'empty region',
            );
          }
          added.add(
            Scene(
              id: freshId(),
              label: _liveLabel(s),
              key: _freeKey([...scenes, ...added]),
              source: s,
            ),
          );
        }
        scenes.insertAll(at, added);
        return copy(scenes: scenes);
      case RemoveSceneCommand(:final scene):
        _sceneOf(plan, scene);
        return copy(scenes: [...plan.scenes.where((s) => s.id != scene)]);
      case ReorderSceneCommand(:final scene, :final index):
        final s = _sceneOf(plan, scene);
        final scenes = [...plan.scenes]..remove(s);
        scenes.insert(index.clamp(0, scenes.length), s);
        return copy(scenes: scenes);
      case SceneSourceCommand(:final scene, :final source):
        return copy(
          scenes: withScene(
            scene,
            (s) => Scene(
              id: s.id,
              label: s.label,
              key: s.key,
              notes: s.notes,
              fill: s.fill,
              source: switch (source) {
                SlideSceneSource(:final media) ||
                ClipSceneSource(:final media) =>
                  source is SlideSceneSource
                      ? SceneSource.slide(_copyIntoShow(bundle, media, s.id))
                      : SceneSource.clip(_copyIntoShow(bundle, media, s.id)),
                _ => source,
              },
              extra: s.extra,
            ),
          ),
        );
      case SetSceneCommand(
        :final scene,
        :final label,
        :final key,
        :final notes,
        :final fill,
      ):
        if (key?.value case final k? when k < 1 || k > 9) {
          throw CoreException(CoreErrorCode.invalidArgument, 'key $k');
        }
        final newKey = key?.value;
        // A key held by another scene moves to this one.
        final unkeyed = [
          for (final s in plan.scenes)
            if (newKey != null && s.key == newKey && s.id != scene)
              Scene(
                id: s.id,
                label: s.label,
                notes: s.notes,
                fill: s.fill,
                source: s.source,
                extra: s.extra,
              )
            else
              s,
        ];
        plan = copy(scenes: unkeyed);
        return copy(
          scenes: withScene(
            scene,
            (s) => Scene(
              id: s.id,
              label: label ?? s.label,
              key: key == null ? s.key : key.value,
              notes: notes == null
                  ? s.notes
                  : (notes.value?.trim().isEmpty ?? true)
                  ? null
                  : notes.value,
              fill: fill ?? s.fill,
              source: s.source,
              extra: s.extra,
            ),
          ),
        );
      case PlanOutputCommand(:final width, :final height):
        return copy(
          output: ShowOutput(
            width: _evenDown(width.clamp(16, 8192)),
            height: _evenDown(height.clamp(16, 8192)),
          ),
        );
      case PlanTitleCommand(:final title):
        return copy(title: title);
      case PlanBackgroundCommand(:final color):
        return copy(background: color.withAlpha(255));
      case PlanStageDisplayCommand(:final display):
        return copy(stageDisplay: Change(display));
    }
  }

  ShowInfo _editShow(String id, PlanCommand command) {
    if (_show?.id == id) {
      throw const CoreException(CoreErrorCode.busy, 'the show is running');
    }
    final plan = _applyPlan(id, _plan(id), command);
    _saveShow(id, plan);
    final before = _find(id);
    final item = before.copyWith(
      scenes: plan.scenes.length,
      title: plan.title.trim().isEmpty ? null : plan.title,
    );
    _items[_items.indexOf(before)] = item;
    _emit(LibraryChanged(reason: LibraryChangeReason.updated, id: id));
    return _showInfo(id);
  }

  // The session.

  _FakeShow _showSession(int show) {
    final s = _show;
    if (s == null || s.show != show) {
      throw CoreException(CoreErrorCode.notFound, 'no show $show');
    }
    return s;
  }

  _FakeShow _liveSession(int show) {
    final s = _showSession(show);
    if (s.phase == ShowPhase.countdown) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'the countdown is running',
      );
    }
    return s;
  }

  ShowState _showState(_FakeShow s) {
    final scene = s.scene;
    final counting = s.phase == ShowPhase.countdown;
    final live = scene.isLive && !counting;
    final next = s.sceneIndex + 1 < s.plan.scenes.length
        ? s.plan.scenes[s.sceneIndex + 1].id
        : null;
    return ShowState(
      show: s.show,
      id: s.id,
      state: s.phase,
      scene: scene.id,
      sceneIndex: s.sceneIndex,
      scenes: s.plan.scenes.length,
      sceneKind: scene.kind,
      stage: live ? StageVisibility.hidden : StageVisibility.shown,
      activatePid: live && scene.kind == SceneKind.window
          ? fakeWindowPid
          : null,
      elapsedMs: s.elapsedUs ~/ 1000,
      sceneElapsedMs: counting ? 0 : (s.elapsedUs - s.sceneStartUs) ~/ 1000,
      countdownMs: counting ? s.countdownUs ~/ 1000 : null,
      sources: [
        for (final src in s.sources)
          ShowSourceStatus(
            angle: src.angle,
            label: [
              for (final id in src.scenes) s.plan.scene(id)!.label,
            ].join(' / '),
            fps: counting
                ? 0
                : _settings.showSourceFps.toDouble() - (s.tick % 3) * 0.1,
            ok: true,
          ),
      ],
      annotations: s.live.objects.length,
      levelDbfs: s.phase == ShowPhase.live ? -24.0 + (s.tick * 5 % 18) : null,
      notes: scene.notes,
      nextScene: next,
      hotkeysFailed: s.hotkeysFailed,
    );
  }

  ShowState _announceShow(_FakeShow s) {
    final state = _showState(s);
    _emit(ShowStateChanged(state));
    return state;
  }

  BaseImage _sceneBase(_FakeShow s) {
    final scene = s.scene;
    final m = switch (scene.source) {
      SlideSceneSource(:final media) || ClipSceneSource(:final media) => media,
      _ => null,
    };
    return BaseImage(
      widthPx: m?.widthPx ?? s.plan.output.width,
      heightPx: m?.heightPx ?? s.plan.output.height,
      scale: 1,
    );
  }

  bool get _anySession => _show != null || _recording != null || _sessionBusy;

  ShowState _startShow(
    String id,
    int texture,
    int? countdownS,
    String? sceneId,
  ) {
    final plan = _plan(id);
    if (_anySession) {
      throw const CoreException(
        CoreErrorCode.busy,
        'a recording, show or narration is running',
      );
    }
    if (plan.scenes.isEmpty) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'no scenes');
    }
    final cs = countdownS ?? _settings.showCountdownS;
    if (cs < 0 || cs > 60) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'countdown_s');
    }
    final start = sceneId == null
        ? 0
        : plan.scenes.indexWhere((s) => s.id == sceneId);
    if (start < 0) {
      throw CoreException(CoreErrorCode.invalidArgument, 'no scene $sceneId');
    }
    final bundle = _find(id).bundlePath;
    for (final scene in plan.scenes) {
      final a = _availability(bundle, scene);
      if (!a.available) {
        throw CoreException(
          CoreErrorCode.sourceUnavailable,
          '${scene.id} "${scene.label}": ${a.reason}',
        );
      }
    }
    final byTarget = <String, List<String>>{};
    for (final scene in plan.scenes.where((s) => s.isLive)) {
      (byTarget[_targetKey(scene.source)] ??= []).add(scene.id);
    }
    if (byTarget.length > 3) {
      throw CoreException(
        CoreErrorCode.tooManySources,
        '${byTarget.length} live sources; at most 3',
      );
    }
    if (byTarget.isNotEmpty && screenRecording != Permission.granted) {
      throw const CoreException(
        CoreErrorCode.permissionDenied,
        'Screen Recording',
      );
    }
    final s = _FakeShow(
      show: _nextShow++,
      id: id,
      texture: texture,
      plan: plan,
      countdownUs: cs * 1000000,
      sources: [
        for (final (i, MapEntry(:key, :value)) in byTarget.entries.indexed)
          (angle: 'angle-${i + 1}', target: key, scenes: value),
      ],
      sceneIndex: start,
    )..hotkeysFailed = List.of(showHotkeysFailed);
    _show = s;
    if (s.phase == ShowPhase.live) _putOn(s, start);
    _syncM5Timer();
    return _announceShow(s);
  }

  /// Ends the live annotations of the scene on, now.
  void _leaveScene(_FakeShow s) {
    for (final o in s.live.objects) {
      s.drawn.add(
        ShowTakeAnnotation(
          scene: s.scene.id,
          atVisit: s.visit,
          object: o,
          inUs: s.liveIn[o.id] ?? s.sceneStartUs,
          outUs: s.elapsedUs,
        ),
      );
    }
    s
      ..live = s.live.copyWith(objects: const [])
      ..liveIn.clear();
  }

  /// Puts scene [index] on now, logging the switch.
  void _putOn(_FakeShow s, int index) {
    if (s.switches.isNotEmpty) _leaveScene(s);
    s
      ..sceneIndex = index
      ..sceneStartUs = s.elapsedUs;
    final scene = s.scene;
    s.visits[scene.id] = (s.visits[scene.id] ?? 0) + 1;
    if (s.switches.isNotEmpty && s.switches.last.atUs == s.elapsedUs) {
      s.switches.removeLast();
    }
    s.switches.add(ShowSwitch(atUs: s.elapsedUs, scene: scene.id));
    s.live = AnnotDocument(base: _sceneBase(s), nextId: s.live.nextId);
  }

  void _advanceShow(Duration elapsed) {
    final s = _show;
    if (s == null) return;
    var us = elapsed.inMicroseconds;
    if (s.phase == ShowPhase.countdown) {
      final secondBefore = (s.countdownUs + 999999) ~/ 1000000;
      if (us < s.countdownUs) {
        s.countdownUs -= us;
        if ((s.countdownUs + 999999) ~/ 1000000 != secondBefore) {
          _announceShow(s);
        }
        return;
      }
      us -= s.countdownUs;
      s
        ..countdownUs = 0
        ..phase = ShowPhase.live;
      _putOn(s, s.sceneIndex);
      _announceShow(s);
    }
    if (s.phase != ShowPhase.live || us <= 0) return;
    final before = s.elapsedUs ~/ 1000000;
    s
      ..elapsedUs += us
      ..tick += 1;
    if (s.elapsedUs ~/ 1000000 != before) _announceShow(s);
  }

  ShowState _switchTo(int show, int index) {
    final s = _showSession(show);
    if (s.phase == ShowPhase.stopping) return _showState(s);
    final to = index.clamp(0, s.plan.scenes.length - 1);
    if (s.phase == ShowPhase.countdown) {
      // During the countdown a switch picks the scene that starts.
      if (to == s.sceneIndex) return _showState(s);
      s.sceneIndex = to;
      return _announceShow(s);
    }
    if (to == s.sceneIndex) return _showState(s);
    _putOn(s, to);
    return _announceShow(s);
  }

  ShowAnnotReply _showAnnot(int show, EditCommand command) {
    final s = _liveSession(show);
    if (s.scene.isLive) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'show.annot: a live scene is on (annotate it in the editor)',
      );
    }
    if (command is SetCropCommand) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'show.annot: no crop in a show',
      );
    }
    if (command is ClearCommand) {
      return ShowAnnotReply(state: _clearShow(s));
    }
    final removed = command is RemoveCommand ? s.live.object(command.id) : null;
    final (doc, touched) = applyCommand(s.live, command);
    s.live = doc;
    if (command is AddCommand && touched != null) {
      s.liveIn[touched] = s.elapsedUs;
    }
    if (removed != null) {
      s.drawn.add(
        ShowTakeAnnotation(
          scene: s.scene.id,
          atVisit: s.visit,
          object: removed,
          inUs: s.liveIn.remove(removed.id) ?? s.sceneStartUs,
          outUs: s.elapsedUs,
        ),
      );
    }
    return ShowAnnotReply(state: _announceShow(s), touched: [?touched]);
  }

  ShowState _clearShow(_FakeShow s) {
    _leaveScene(s);
    return _announceShow(s);
  }

  ShowState _pauseShow(int show, {required bool pause}) {
    final s = _liveSession(show);
    final want = pause ? ShowPhase.paused : ShowPhase.live;
    if (s.phase == want) return _showState(s);
    s.phase = want;
    return _announceShow(s);
  }

  ShowResult _stopShow(int show) {
    final s = _liveSession(show);
    final item = _find(s.id);
    _leaveScene(s);
    s.phase = ShowPhase.stopping;
    _announceShow(s);
    _show = null;
    _syncM5Timer();
    final duration = math.max(1, s.elapsedUs);
    final bundle = item.bundlePath;
    File('$bundle/show.log').writeAsStringSync(
      [for (final sw in s.switches) jsonEncode(sw.toJson())].join('\n'),
    );
    final mic = microphone == Permission.granted && _audioInputs.isNotEmpty;
    final sources = <ShowTakeSource>[];
    for (final (i, src) in s.sources.indexed) {
      final rel = 'sources/${i + 1}/recording.mp4';
      File('$bundle/$rel')
        ..parent.createSync(recursive: true)
        ..writeAsBytesSync(const []);
      File('$bundle/sources/${i + 1}/input.soit').writeAsBytesSync(const []);
      final scene = s.plan.scene(src.scenes.first)!;
      final (w, h) = switch (scene.source) {
        RegionSceneSource(:final rect) => (
          _evenDown(rect.w * 2),
          _evenDown(rect.h * 2),
        ),
        WindowSceneSource() => (2200, 1520),
        _ => (3024, 1964),
      };
      sources.add(
        ShowTakeSource(
          angle: src.angle,
          scenes: src.scenes,
          media: VideoMedia(
            id: 'source-${i + 1}',
            path: rel,
            kind: MediaKind.video,
            durationUs: duration,
            widthPx: w,
            heightPx: h,
            streams: [
              const MediaStream(index: 0, kind: MediaKind.video),
              if (i == 0) ...[
                const MediaStream(
                  index: 1,
                  kind: MediaKind.audio,
                  role: AudioRole.system,
                  channels: 2,
                ),
                if (mic)
                  const MediaStream(
                    index: 2,
                    kind: MediaKind.audio,
                    role: AudioRole.mic,
                    channels: 1,
                  ),
              ],
            ],
            showOffsetUs: 0,
            angle: src.angle,
          ),
        ),
      );
    }
    VideoMedia? voice;
    if (sources.isEmpty && mic) {
      const rel = 'sources/mic.m4a';
      File('$bundle/$rel')
        ..parent.createSync(recursive: true)
        ..writeAsBytesSync(const []);
      voice = VideoMedia(
        id: 'show-mic',
        path: rel,
        kind: MediaKind.audio,
        durationUs: duration,
        streams: const [
          MediaStream(
            index: 0,
            kind: MediaKind.audio,
            role: AudioRole.mic,
            channels: 1,
          ),
        ],
      );
    }
    final take = ShowTake(
      durationUs: duration,
      plan: s.plan,
      sources: sources,
      audioFrom: sources.firstOrNull?.media.id,
      voice: voice,
      switches: s.switches,
      annotations: s.drawn,
      markers: [for (final us in s.markers) VideoMarker(tUs: us)],
    );
    lastShowTake = take;
    final command = ShowTakeCommand(take);
    final open = videoSessions.values.where((v) => v.id == s.id).firstOrNull;
    if (open != null) {
      _videoOp('show.stop', open.session, (v) => v.apply(command, null));
      savedProjects[s.id] = open.document;
    } else {
      final before = savedProjects[s.id] ?? freshShowDocument(s.plan);
      final (doc, _) = applyVideoCommand(before, command);
      savedProjects[s.id] = doc;
    }
    _showFresh[s.id] = savedProjects[s.id]!;
    File(
      '$bundle/project.json',
    ).writeAsStringSync(jsonEncode(savedProjects[s.id]!.toJson()));
    final recorded = item.copyWith(
      durationMs: duration ~/ 1000,
      scenes: s.plan.scenes.length,
    );
    _items[_items.indexOf(item)] = recorded;
    _emit(const ShowStateChanged(null));
    _emit(
      LibraryChanged(reason: LibraryChangeReason.showRecorded, id: recorded.id),
    );
    return ShowResult(
      item: recorded,
      durationUs: duration,
      sources: sources.length,
    );
  }

  void _cancelShow(int show) {
    final s = _showSession(show);
    s.phase = ShowPhase.stopping;
    _announceShow(s);
    _show = null;
    _syncM5Timer();
    final sources = Directory('${_find(s.id).bundlePath}/sources');
    if (sources.existsSync() && !(savedProjects[s.id]?.isShow ?? false)) {
      sources.deleteSync(recursive: true);
    }
    _emit(const ShowStateChanged(null));
  }

  List<int> _showHitTest(int show, PixelPoint p, double tolerance) {
    final s = _showSession(show);
    return [
      for (final o in s.live.objects.reversed)
        if (o.shape.hit(p, tolerance)) o.id,
    ];
  }

  // The angle grid.

  AnglesInfo _anglesAttach(int session, int texture, int? width) {
    final v = _video(session);
    final angles = v.document.angles;
    if (!v.document.isShow) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'video.angles_attach: not a show',
      );
    }
    final w = width ?? 960;
    if (w < 64 || w > 7680) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'width');
    }
    anglesTextures[session] = texture;
    final n = angles.length;
    if (n == 0) return AnglesInfo(width: w, height: 0);
    final cols = n <= 1
        ? 1
        : n <= 4
        ? 2
        : 3;
    final rows = (n + cols - 1) ~/ cols;
    final cellW = w / cols;
    final cellH = (cellW * 9 / 16).floorToDouble();
    return AnglesInfo(
      width: w,
      height: (cellH * rows).round(),
      angles: [
        for (final (i, a) in angles.indexed)
          AngleCell(
            angle: a.id,
            label: a.label,
            x: (i % cols) * cellW,
            y: (i ~/ cols) * cellH,
            width: cellW,
            height: cellH,
          ),
      ],
    );
  }

  void _syncM5Timer() {
    if (!videoTimers || _show == null) {
      _m5Timer?.cancel();
      _m5Timer = null;
      return;
    }
    _m5Timer ??= Timer.periodic(_m4Interval, (_) => _advanceShow(_m4Interval));
  }
}
