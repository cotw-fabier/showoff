part of '../showoff_core_fake.dart';

// M4 in the fake: imports, storyboards, voiceover takes and narration passes
// (`docs/notes/WAVE_20261201002821.md`). Nothing is decoded or recorded:
// an image import keeps the file and reads a PNG's size from its header
// (other formats are taken as 1600 x 1000), a video import is taken as
// [FakeCore.importVideoMs] long with a sound track, and a take or a pass
// writes an empty `.m4a` and lasts as long as its fake clock ran.

const _imageExtensions = {
  'png',
  'jpg',
  'jpeg',
  'heic',
  'tif',
  'tiff',
  'webp',
  'gif',
};
const _videoExtensions = {'mp4', 'mov', 'm4v'};

String _extensionOf(String path) {
  final name = path.split('/').last;
  final dot = name.lastIndexOf('.');
  return dot < 0 ? '' : name.substring(dot + 1).toLowerCase();
}

/// The width and height a PNG's header gives, or null.
(int, int)? _pngSize(List<int> bytes) {
  if (bytes.length < 24) return null;
  const magic = [137, 80, 78, 71, 13, 10, 26, 10];
  for (var i = 0; i < 8; i++) {
    if (bytes[i] != magic[i]) return null;
  }
  int u32(int at) =>
      (bytes[at] << 24) |
      (bytes[at + 1] << 16) |
      (bytes[at + 2] << 8) |
      bytes[at + 3];
  return (u32(16), u32(20));
}

/// A voiceover take in progress.
class _FakeVoice {
  _FakeVoice({
    required this.session,
    required this.atUs,
    required this.outUs,
    required this.playheadUs,
  }) : phase = VoicePhase.preroll;

  final int session;
  final int atUs;
  final int? outUs;
  int playheadUs;
  VoicePhase phase;
  int elapsedUs = 0;
  int tick = 0;

  VoiceState state() => VoiceState(
    session: session,
    state: phase,
    atUs: atUs,
    outUs: outUs,
    playheadUs: playheadUs,
    elapsedMs: elapsedUs ~/ 1000,
    levelDbfs: phase == VoicePhase.recording ? -28.0 + (tick * 7 % 22) : null,
  );
}

/// One slide's showing in a pass.
class _Showing {
  _Showing(this.media, this.fromUs);

  final String media;
  final int fromUs;
}

/// A narration pass in progress.
class _FakeNarration {
  _FakeNarration({
    required this.session,
    required this.texture,
    required this.countdownUs,
    required this.slides,
    required BaseImage base,
  }) : phase = countdownUs > 0 ? NarratePhase.countdown : NarratePhase.live,
       live = AnnotDocument(base: base);

  final int session;
  final int texture;
  int countdownUs;
  final List<VideoClip> slides;
  NarratePhase phase;
  int slide = 0;
  int elapsedUs = 0;
  int slideStartUs = 0;
  int tick = 0;
  AnnotDocument live;
  final liveIn = <int, int>{};
  final shown = <NarrationShown>[];
  final drawn = <NarrationAnnotation>[];
  _Showing? current;

  NarrateState state() => NarrateState(
    session: session,
    state: phase,
    slide: slide,
    slides: slides.length,
    elapsedMs: elapsedUs ~/ 1000,
    slideElapsedMs: phase == NarratePhase.countdown
        ? 0
        : (elapsedUs - slideStartUs) ~/ 1000,
    notes: slides[slide].notes,
    nextNotes: slide + 1 < slides.length ? slides[slide + 1].notes : null,
    annotations: live.objects.length,
    levelDbfs: phase == NarratePhase.live ? -26.0 + (tick * 5 % 20) : null,
    countdownMs: phase == NarratePhase.countdown ? countdownUs ~/ 1000 : null,
  );

  /// Ends the showing on screen and the live annotations on it, now.
  void leave() {
    final c = current;
    if (c == null) return;
    for (final o in live.objects) {
      drawn.add(
        NarrationAnnotation(
          media: c.media,
          object: o,
          inUs: liveIn[o.id] ?? c.fromUs,
          outUs: elapsedUs,
        ),
      );
    }
    live = live.copyWith(objects: const []);
    liveIn.clear();
    if (elapsedUs > c.fromUs) {
      shown.add(
        NarrationShown(media: c.media, fromUs: c.fromUs, toUs: elapsedUs),
      );
    }
    current = null;
  }

  /// Puts slide [index] on screen now.
  void show(int index) {
    leave();
    slide = index;
    slideStartUs = elapsedUs;
    current = _Showing(slides[index].media, elapsedUs);
  }
}

extension on FakeCore {
  CoreException _busyError() =>
      const CoreException(CoreErrorCode.busy, 'a take or a pass is running');

  void _checkMic() {
    if (microphone != Permission.granted) {
      throw const CoreException(CoreErrorCode.permissionDenied, 'Microphone');
    }
    if (_audioInputs.isEmpty) {
      throw const CoreException(CoreErrorCode.noMicrophone, 'no audio input');
    }
  }

  /// A library item for the file at [path], or a failure.
  Object _importOne(String path) {
    final file = File(path);
    final ext = _extensionOf(path);
    final image = _imageExtensions.contains(ext);
    final video = _videoExtensions.contains(ext);
    if (!file.existsSync()) {
      return ImportFailure(
        path: path,
        code: CoreErrorCode.notFound,
        message: 'no such file',
      );
    }
    if (!image && !video) {
      return ImportFailure(
        path: path,
        code: CoreErrorCode.unsupportedFormat,
        message: ext.isEmpty ? 'no extension' : '.$ext',
      );
    }
    final name = path.split('/').last;
    final title = name.contains('.')
        ? name.substring(0, name.lastIndexOf('.'))
        : name;
    final bytes = file.readAsBytesSync();
    final source = CaptureSource(kind: 'import', originalName: name);
    if (image) {
      final size = _pngSize(bytes) ?? (1600, 1000);
      if (size.$1 > 16384 || size.$2 > 16384) {
        return ImportFailure(
          path: path,
          code: CoreErrorCode.tooLarge,
          message: '${size.$1} x ${size.$2}',
        );
      }
      return _insert(
        title: title,
        kind: CaptureKind.still,
        source: source,
        created: _newest(),
        widthPx: size.$1,
        heightPx: size.$2,
        scale: 1,
        mediaBytes: ext == 'png' ? bytes : null,
        original: (ext, bytes),
      );
    }
    return _insert(
      title: title,
      kind: CaptureKind.video,
      source: source,
      created: _newest(),
      widthPx: 1280,
      heightPx: 720,
      scale: 1,
      durationMs: importVideoMs,
      tracks: const RecordTracks(systemAudio: true, mic: false, input: false),
      mediaName: 'recording.$ext',
      mediaBytes: bytes,
    );
  }

  Future<ImportResult> _import(List<String> paths, int? openIn) async {
    if (openIn != null) _video(openIn);
    final items = <CaptureItem>[];
    final failed = <ImportFailure>[];
    for (final (i, path) in paths.indexed) {
      final size = File(path).existsSync() ? File(path).lengthSync() : 0;
      _emit(
        ImportProgress(
          done: i,
          total: paths.length,
          path: path,
          bytesDone: 0,
          bytesTotal: size,
        ),
      );
      if (importStepDelay > Duration.zero) {
        await Future<void>.delayed(importStepDelay);
      }
      switch (_importOne(path)) {
        case final CaptureItem item:
          items.add(item);
          _emit(
            LibraryChanged(reason: LibraryChangeReason.imported, id: item.id),
          );
        case final ImportFailure f:
          failed.add(f);
      }
      _emit(
        ImportProgress(
          done: i + 1,
          total: paths.length,
          path: path,
          bytesDone: size,
          bytesTotal: size,
        ),
      );
    }
    if (openIn != null && items.isNotEmpty) {
      _addMedia(openIn, [for (final i in items) i.id], null);
    }
    return ImportResult(items: items, failed: failed);
  }

  /// The media entry for library item [item] as a slide, its file copied
  /// into [bundle]'s `media/` (once per item) when [bundle] is given.
  VideoMedia _slideMedia(CaptureItem item, String id, String? bundle) {
    final still = item.kind == CaptureKind.still;
    final ext = _extensionOf(item.sourcePath);
    var path = item.sourcePath;
    if (bundle != null) {
      final rel = 'media/${item.id}.${ext.isEmpty ? 'bin' : ext}';
      final to = File('$bundle/$rel');
      if (!to.existsSync()) {
        to.parent.createSync(recursive: true);
        File(item.sourcePath).copySync(to.path);
      }
      path = rel;
    }
    final audio =
        !still &&
        ((item.tracks?.systemAudio ?? false) || (item.tracks?.mic ?? false));
    return VideoMedia(
      id: id,
      path: path,
      kind: still ? MediaKind.image : MediaKind.video,
      durationUs: still ? 0 : (item.durationMs ?? 0) * 1000,
      widthPx: item.widthPx,
      heightPx: item.heightPx,
      streams: [
        const MediaStream(index: 0, kind: MediaKind.video),
        if (audio)
          const MediaStream(
            index: 1,
            kind: MediaKind.audio,
            role: AudioRole.system,
            channels: 2,
          ),
      ],
      originalName: item.source.originalName,
    );
  }

  List<CaptureItem> _slideItems(List<String> ids) => [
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

  CaptureItem _createStoryboard(List<String> ids, String? title) {
    if (ids.isEmpty) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'no slides');
    }
    final items = _slideItems(ids);
    final id = _newId();
    final bundle = '${_settings.libraryDir}/$id.showoff';
    final media = [
      for (final (i, item) in items.indexed)
        _slideMedia(item, 'slide-${i + 1}', bundle),
    ];
    final doc = freshStoryboardDocument(
      media,
      imageUs: _settings.slideImageMs * 1000,
    );
    final item = _insert(
      id: id,
      title: title?.trim().isNotEmpty ?? false
          ? title!.trim()
          : 'Storyboard of ${items.length} '
                '${items.length == 1 ? 'slide' : 'slides'}',
      kind: CaptureKind.storyboard,
      source: const CaptureSource(kind: 'storyboard'),
      created: _newest(),
      widthPx: doc.outputWidthPx,
      heightPx: doc.outputHeightPx,
      scale: 1,
      durationMs: doc.durationUs ~/ 1000,
      slides: doc.slides.length,
      thumbFrom: items.first.thumbPath,
    );
    File('$bundle/project.json').writeAsStringSync(jsonEncode(doc.toJson()));
    _storyboards[id] = doc;
    savedProjects[id] = doc;
    _emit(LibraryChanged(reason: LibraryChangeReason.added, id: id));
    return item;
  }

  VideoState _addMedia(int session, List<String> ids, int? atIndex) {
    final s = _video(session);
    if (ids.isEmpty) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'no items');
    }
    final items = _slideItems(ids);
    final storyboard = s.document.isStoryboard;
    final bundle = storyboard ? _find(s.id).bundlePath : null;
    var n = s.document.media.length + 1;
    String freshId() {
      String id;
      do {
        id = 'slide-${n++}';
      } while (s.document.mediaOf(id) != null);
      return id;
    }

    final media = <VideoMedia>[];
    for (final item in items) {
      var m = _slideMedia(item, '', bundle);
      m = m.copyWith(id: freshId());
      // Ids handed out in this call are not in the document yet.
      while (media.any((e) => e.id == m.id)) {
        m = m.copyWith(id: freshId());
      }
      media.add(m);
    }
    return _videoOp(
      'video.add_media',
      session,
      (s) => s.apply(
        AddMediaCommand(
          media: media,
          atIndex: storyboard ? atIndex : null,
          imageUs: _settings.slideImageMs * 1000,
        ),
        null,
      ),
    );
  }

  // Voiceover.

  bool get _sessionBusy =>
      _voice != null || _narration != null || _show != null;

  VoiceState _startVoice(int session, int? atUs, int? outUs, int? prerollMs) {
    final s = _video(session);
    if (_sessionBusy) throw _busyError();
    _checkMic();
    final at = (atUs ?? s.playheadUs).clamp(0, 1 << 50);
    if (outUs != null && outUs <= at) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'out_us must be after at_us',
      );
    }
    final preroll = (prerollMs ?? _settings.voicePrerollMs) * 1000;
    if (preroll < 0) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'preroll_ms');
    }
    final v = _FakeVoice(
      session: session,
      atUs: at,
      outUs: outUs,
      playheadUs: math.max(0, at - preroll),
    );
    if (v.playheadUs >= at) v.phase = VoicePhase.recording;
    _voice = v;
    s
      ..playheadUs = v.playheadUs.clamp(0, math.max(0, s.durationUs))
      ..playing = true
      ..rate = 1;
    final state = v.state();
    _emit(VoiceStateChanged(state));
    _syncM4Timer();
    return state;
  }

  void _advanceVoice(Duration elapsed) {
    final v = _voice;
    if (v == null) return;
    var us = elapsed.inMicroseconds;
    var changed = false;
    if (v.phase == VoicePhase.preroll) {
      final left = v.atUs - v.playheadUs;
      if (us < left) {
        v.playheadUs += us;
        us = 0;
      } else {
        v
          ..playheadUs = v.atUs
          ..phase = VoicePhase.recording;
        us -= left;
        changed = true;
      }
    }
    if (v.phase == VoicePhase.recording && us > 0) {
      final before = v.elapsedUs ~/ 250000;
      v
        ..elapsedUs += us
        ..playheadUs += us
        ..tick += 1;
      changed = changed || v.elapsedUs ~/ 250000 != before;
    }
    final s = videoSessions[v.session];
    if (s != null) {
      s.playheadUs = v.playheadUs.clamp(0, math.max(0, s.durationUs));
      _announcePlayhead(s);
    }
    if (v.outUs case final out? when v.playheadUs >= out) {
      v
        ..elapsedUs -= v.playheadUs - out
        ..playheadUs = out;
      _stopVoice(v.session, place: true);
      return;
    }
    if (changed) _emit(VoiceStateChanged(v.state()));
  }

  VideoState _stopVoice(int session, {required bool place}) {
    final s = _video(session);
    final v = _voice;
    if (v == null || v.session != session) {
      throw CoreException(
        CoreErrorCode.invalidArgument,
        'no voiceover take on session $session',
      );
    }
    v.phase = VoicePhase.stopping;
    _emit(VoiceStateChanged(v.state()));
    _voice = null;
    s.playing = false;
    _syncM4Timer();
    VideoState? placed;
    if (place && v.elapsedUs > 0) {
      final bundle = _find(s.id).bundlePath;
      final n = ++_voiceTakes;
      final rel = 'media/voice-$n.m4a';
      File('$bundle/$rel')
        ..parent.createSync(recursive: true)
        ..writeAsBytesSync(const []);
      placed = _videoOp(
        'voice.stop',
        session,
        (s) => s.apply(
          PlaceVoiceCommand(
            media: VideoMedia(
              id: 'voice-$n',
              path: rel,
              kind: MediaKind.audio,
              durationUs: v.elapsedUs,
              streams: const [
                MediaStream(index: 0, kind: MediaKind.audio, channels: 1),
              ],
            ),
            atUs: v.atUs,
          ),
          null,
        ),
      );
    }
    _emit(const VoiceStateChanged(null));
    _announcePlayhead(s);
    return placed ?? s.state();
  }

  // Narration.

  _FakeNarration _pass(int session) {
    final n = _narration;
    if (n == null || n.session != session) {
      _video(session);
      throw CoreException(
        CoreErrorCode.notFound,
        'no narration pass on session $session',
      );
    }
    return n;
  }

  _FakeNarration _livePass(int session) {
    final n = _pass(session);
    if (n.phase == NarratePhase.countdown) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'the countdown is running',
      );
    }
    return n;
  }

  BaseImage _slideBase(FakeVideoSession s, int slide) {
    final clip = s.document.slides[slide];
    final m = s.document.mediaOf(clip.media);
    return BaseImage(
      widthPx: m?.widthPx ?? s.document.outputWidthPx,
      heightPx: m?.heightPx ?? s.document.outputHeightPx,
      scale: 1,
    );
  }

  NarrateState _announceNarration(_FakeNarration n) {
    final state = n.state();
    _emit(NarrateStateChanged(state));
    return state;
  }

  NarrateState _startNarration(int session, int texture, int? countdownS) {
    final s = _video(session);
    if (!s.document.isStoryboard) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'only a storyboard is narrated',
      );
    }
    if (s.document.slides.isEmpty) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'no slides');
    }
    if (_sessionBusy) throw _busyError();
    final cs = countdownS ?? 3;
    if (cs < 0 || cs > 60) {
      throw const CoreException(CoreErrorCode.invalidArgument, 'countdown_s');
    }
    _checkMic();
    s.playing = false;
    final n = _FakeNarration(
      session: session,
      texture: texture,
      countdownUs: cs * 1000000,
      slides: List.of(s.document.slides),
      base: _slideBase(s, 0),
    );
    if (n.phase == NarratePhase.live) n.show(0);
    _narration = n;
    _syncM4Timer();
    return _announceNarration(n);
  }

  void _advanceNarration(Duration elapsed) {
    final n = _narration;
    if (n == null) return;
    var us = elapsed.inMicroseconds;
    if (n.phase == NarratePhase.countdown) {
      final secondBefore = (n.countdownUs + 999999) ~/ 1000000;
      if (us < n.countdownUs) {
        n.countdownUs -= us;
        if ((n.countdownUs + 999999) ~/ 1000000 != secondBefore) {
          _announceNarration(n);
        }
        return;
      }
      us -= n.countdownUs;
      n
        ..countdownUs = 0
        ..phase = NarratePhase.live
        ..show(0);
      _announceNarration(n);
    }
    if (n.phase != NarratePhase.live || us <= 0) return;
    final before = n.elapsedUs ~/ 1000000;
    n
      ..elapsedUs += us
      ..tick += 1;
    if (n.elapsedUs ~/ 1000000 != before) _announceNarration(n);
  }

  NarrateState _moveSlide(int session, int by) {
    final n = _livePass(session);
    final s = _video(session);
    final to = n.slide + by;
    if (to >= n.slides.length) {
      _endNarration(session, keep: true);
      return n.state();
    }
    if (to < 0) return n.state();
    n
      ..show(to)
      ..live = AnnotDocument(base: _slideBase(s, to), nextId: n.live.nextId);
    return _announceNarration(n);
  }

  NarrateAnnotReply _narrateAnnot(int session, EditCommand command) {
    final n = _livePass(session);
    if (command is SetCropCommand) {
      throw const CoreException(
        CoreErrorCode.invalidArgument,
        'narrate.annot: no crop in a pass',
      );
    }
    if (command is ClearCommand) {
      return NarrateAnnotReply(state: _clearLive(n));
    }
    final before = n.live;
    final removed = command is RemoveCommand ? before.object(command.id) : null;
    final (doc, touched) = applyCommand(before, command);
    n.live = doc;
    if (command is AddCommand && touched != null) {
      n.liveIn[touched] = n.elapsedUs;
    }
    if (removed != null && n.current != null) {
      n.drawn.add(
        NarrationAnnotation(
          media: n.current!.media,
          object: removed,
          inUs: n.liveIn.remove(removed.id) ?? n.current!.fromUs,
          outUs: n.elapsedUs,
        ),
      );
    }
    return NarrateAnnotReply(state: _announceNarration(n), touched: [?touched]);
  }

  NarrateState _clearLive(_FakeNarration n) {
    final c = n.current;
    if (c != null) {
      for (final o in n.live.objects) {
        n.drawn.add(
          NarrationAnnotation(
            media: c.media,
            object: o,
            inUs: n.liveIn[o.id] ?? c.fromUs,
            outUs: n.elapsedUs,
          ),
        );
      }
    }
    n.live = n.live.copyWith(objects: const []);
    n.liveIn.clear();
    return _announceNarration(n);
  }

  NarrateState _pauseNarration(int session, {required bool pause}) {
    final n = _livePass(session);
    final want = pause ? NarratePhase.paused : NarratePhase.live;
    if (n.phase == want) return n.state();
    n.phase = want;
    return _announceNarration(n);
  }

  VideoState _endNarration(int session, {required bool keep}) {
    final n = _pass(session);
    final s = _video(session);
    n
      ..leave()
      ..phase = NarratePhase.stopping;
    _announceNarration(n);
    _narration = null;
    _syncM4Timer();
    VideoState? result;
    if (keep && n.elapsedUs >= 1000000 && n.shown.isNotEmpty) {
      final bundle = _find(s.id).bundlePath;
      final take = ++_voiceTakes;
      final rel = 'media/narration-$take.m4a';
      File('$bundle/$rel')
        ..parent.createSync(recursive: true)
        ..writeAsBytesSync(const []);
      final voice = VideoMedia(
        id: 'narration-$take',
        path: rel,
        kind: MediaKind.audio,
        durationUs: n.elapsedUs,
        streams: const [
          MediaStream(index: 0, kind: MediaKind.audio, channels: 1),
        ],
      );
      result = _videoOp(
        'narrate.stop',
        session,
        (s) => s.apply(
          NarrationCommand(
            NarrationTake(voice: voice, shown: n.shown, annotations: n.drawn),
          ),
          null,
        ),
      );
      lastNarration = NarrationTake(
        voice: voice,
        shown: n.shown,
        annotations: n.drawn,
      );
    }
    _emit(const NarrateStateChanged(null));
    return result ?? s.state();
  }

  List<int> _narrateHitTest(int session, PixelPoint p, double tolerance) {
    final n = _pass(session);
    return [
      for (final o in n.live.objects.reversed)
        if (o.shape.hit(p, tolerance)) o.id,
    ];
  }

  void _syncM4Timer() {
    final any = _voice != null || _narration != null;
    if (!videoTimers || !any) {
      _m4Timer?.cancel();
      _m4Timer = null;
      return;
    }
    _m4Timer ??= Timer.periodic(_m4Interval, (_) {
      _advanceVoice(_m4Interval);
      _advanceNarration(_m4Interval);
    });
  }
}

const _m4Interval = Duration(milliseconds: 50);
