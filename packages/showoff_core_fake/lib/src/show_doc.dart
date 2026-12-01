part of 'video_session.dart';

// M5 in the fake's document model: the timeline a show take builds, and the
// angle commands, following `-3`'s meanings
// (`docs/notes/20261201054417-3.md`): show time of a program clip is its
// source time plus its media's `show_offset_us` (0 when absent); a slide
// visit's source time is show time; a clip visit's media carries
// `show_offset_us = visit start - in point`; every visit of a slide or clip
// after the first is a new media instance; `scenes` lists the plan.

/// A show's document before its first take: the plan's output and
/// background, one empty program track.
VideoDocument freshShowDocument(ShowPlan plan) {
  final w = math.max(16, plan.output.width);
  final h = math.max(16, plan.output.height);
  return VideoDocument(
    version: 3,
    kind: VideoDocumentKind.show,
    media: const [],
    tracks: const [VideoTrack(id: 1, kind: MediaKind.video)],
    annotations: AnnotDocument(
      base: BaseImage(widthPx: w, heightPx: h, scale: 1),
      nextId: 2,
    ),
    camera: VideoCamera(base: PixelRect(0, 0, w.toDouble(), h.toDouble())),
    outputWidthPx: w,
    outputHeightPx: h,
    background: plan.background.withAlpha(255),
    backgroundGiven: true,
    nextId: 2,
  );
}

/// The media entry of a slide or clip scene (the plan's own).
VideoMedia showSceneMedia(Scene scene) => switch (scene.source) {
  SlideSceneSource(:final media) || ClipSceneSource(:final media) => media,
  _ => throw _refused('scene ${scene.id} is live'),
};

(VideoDocument, List<int>) _showTake(VideoDocument doc, ShowTake take) {
  if (!doc.isShow) throw _refused('show_take is for shows');
  if (take.durationUs < 1000) throw _refused('the show is empty');
  if (!take.pausesRemoved) throw _refused('pauses_removed must be true');
  if (take.switches.isEmpty) throw _refused('the show switched to nothing');
  final plan = take.plan;
  for (final (i, s) in take.switches.indexed) {
    if (plan.scene(s.scene) == null) throw _refused('no scene ${s.scene}');
    if (i > 0 && s.atUs < take.switches[i - 1].atUs) {
      throw _refused('switches out of order');
    }
  }
  // Visits: a repeat of the scene on is ignored; at or after the end
  // ignored; of several at one time the last wins; a visit under 1 ms is
  // dropped (the one before runs on). `visit` counts every switch to the
  // scene that was not ignored, as `at_visit` does.
  final raw = <(String scene, int from, int visit)>[];
  final counts = <String, int>{};
  for (final (i, sw) in take.switches.indexed) {
    if (i > 0 && sw.atUs >= take.durationUs) break;
    if (raw.isNotEmpty && raw.last.$1 == sw.scene) continue;
    final from = i == 0 ? 0 : sw.atUs;
    final visit = counts[sw.scene] ?? 0;
    counts[sw.scene] = visit + 1;
    raw.add((sw.scene, from, visit));
  }
  final visits = <(String scene, int from, int to, int visit)>[];
  for (final (i, (scene, from, visit)) in raw.indexed) {
    final to = i + 1 < raw.length ? raw[i + 1].$2 : take.durationUs;
    if (to - from < 1000 && i + 1 < raw.length) continue;
    if (visits.isNotEmpty) {
      final l = visits.removeLast();
      visits.add((l.$1, l.$2, from, l.$4));
      if (l.$1 == scene) {
        // The dropped visit between two of the same scene: one runs on.
        visits
          ..removeLast()
          ..add((l.$1, l.$2, to, l.$4));
        continue;
      }
    }
    visits.add((scene, from, to, visit));
  }

  var next = doc.nextId;
  final media = <VideoMedia>[];
  for (final s in plan.scenes.where((s) => !s.isLive)) {
    final m = showSceneMedia(s);
    if (!media.any((e) => e.id == m.id)) media.add(m);
  }
  for (final s in take.sources) {
    if (media.any((e) => e.id == s.media.id)) {
      throw _refused('media id ${s.media.id} clashes');
    }
    media.add(VideoMedia.fromJson({...s.media.toJson(), 'angle': s.angle}));
  }
  final angles = [
    for (final s in take.sources)
      VideoAngle(
        id: s.angle,
        media: s.media.id,
        label: plan.scene(s.scenes.firstOrNull ?? '')?.label ?? '',
        scenes: s.scenes,
      ),
  ];
  final program = <VideoClip>[];
  final sceneAudio = <VideoClip>[];
  final shown = <String, List<(String media, int from, int to, int visit)>>{};
  final touched = <int>[];
  final used = <String>{};
  for (final (sceneId, from, to, visit) in visits) {
    final scene = plan.scene(sceneId)!;
    final len = to - from;
    if (scene.isLive) {
      final src = take.sources
          .where((s) => s.scenes.contains(scene.id))
          .firstOrNull;
      if (src == null) throw _refused('no source for scene ${scene.id}');
      final m = media.firstWhere((e) => e.id == src.media.id);
      final (clips, n) = _liveClips(m, scene.id, from, from, len, next);
      next = n;
      for (final c in clips) {
        program.add(c.copyWith(fill: scene.fill, notes: Change(scene.notes)));
        touched.add(c.id);
      }
      continue;
    }
    final root = showSceneMedia(scene);
    final mediaId = used.add(root.id)
        ? root.id
        : instanceId(media.map((m) => m.id), root.id);
    final (clips, n, placed) = _sceneClips(
      root,
      mediaId,
      scene,
      from,
      from,
      len,
      next,
    );
    next = n;
    final at = media.indexWhere((m) => m.id == mediaId);
    if (at >= 0) {
      media[at] = placed;
    } else {
      media.add(placed);
    }
    (shown[scene.id] ??= []).add((mediaId, from, to, visit));
    for (final c in clips) {
      if (c.stream != null) {
        sceneAudio.add(c);
      } else {
        program.add(c);
        touched.add(c.id);
      }
    }
  }
  // Audio rides on one live source's file, or a mic file of its own, not
  // linked to the program.
  final audioTracks = <VideoTrack>[];
  void spanning(VideoMedia m, MediaStream st) {
    final offset = m.showOffsetUs ?? 0;
    final start = math.max(0, offset);
    final inUs = math.max(0, -offset);
    final outUs = math.min(m.durationUs, inUs + take.durationUs - start);
    final track = next++;
    audioTracks.add(
      VideoTrack(
        id: track,
        kind: MediaKind.audio,
        role: st.role ?? AudioRole.mic,
        clips: [
          if (outUs > inUs)
            VideoClip(
              id: next++,
              media: m.id,
              stream: st.index,
              startUs: start,
              sourceInUs: inUs,
              sourceOutUs: outUs,
            ),
        ],
      ),
    );
  }

  final audioMedia = take.audioFrom == null
      ? null
      : media.where((m) => m.id == take.audioFrom).firstOrNull;
  if (audioMedia != null) {
    for (final st in audioMedia.streams) {
      if (st.kind == MediaKind.audio && st.role != null) {
        spanning(audioMedia, st);
      }
    }
  } else if (take.voice case final voice?) {
    media.add(voice);
    spanning(
      voice,
      voice.streams.where((s) => s.kind == MediaKind.audio).firstOrNull ??
          const MediaStream(index: 0, kind: MediaKind.audio),
    );
  }
  if (sceneAudio.isNotEmpty) {
    audioTracks.add(
      VideoTrack(id: next++, kind: MediaKind.audio, clips: sceneAudio),
    );
  }
  final objects = <AnnotObject>[];
  for (final a in take.annotations) {
    // M6: drawn over the screen on a live source, already in its pixels;
    // show time becomes that source's own time.
    if (a.source case final angle?) {
      final src = take.sources.where((t) => t.angle == angle).firstOrNull;
      if (src == null) throw _refused('an annotation on source $angle');
      final m = media.firstWhere((e) => e.id == src.media.id);
      final offset = m.showOffsetUs ?? 0;
      final rawIn = a.inUs - offset, rawOut = a.outUs - offset;
      // Wholly outside the media's span: dropped.
      if (rawOut <= 0 || rawIn >= m.durationUs) continue;
      final inUs = rawIn.clamp(0, m.durationUs - 1);
      final outUs = rawOut.clamp(inUs + 1, m.durationUs);
      final json = a.object.toJson()
        ..['id'] = next++
        ..['media'] = m.id
        ..['in_us'] = inUs
        ..['out_us'] = outUs;
      // Keys are show time too.
      if (json['keys'] case final Map<String, Object?> keys) {
        json['keys'] = {
          for (final MapEntry(:key, :value) in keys.entries)
            key: [
              for (final k in value! as List)
                {...(k! as Map), 't_us': ((k as Map)['t_us']! as num) - offset},
            ],
        };
      }
      // Laser samples are own time (after in_us): a clamped in point moves
      // them so they stay where they were in source time.
      if (json['kind'] == 'laser' && inUs != rawIn) {
        json['points'] = [
          for (final p in (json['points'] as List?) ?? const [])
            {
              ...(p! as Map),
              't_us': ((p as Map)['t_us']! as num) - (inUs - rawIn),
            },
        ];
      }
      objects.add(AnnotObject.fromJson(json));
      continue;
    }
    final scene = plan.scene(a.scene ?? '');
    if (scene == null || scene.isLive) {
      throw _refused('an annotation on scene ${a.scene}');
    }
    final mine = shown[a.scene];
    if (mine == null || mine.isEmpty) throw _refused('scene ${a.scene} unseen');
    final v =
        mine.where((e) => e.$4 == a.atVisit).firstOrNull ??
        mine.where((e) => a.inUs >= e.$2 && a.inUs < e.$3).firstOrNull ??
        mine.where((e) => e.$2 <= a.inUs).lastOrNull ??
        mine.first;
    final (mediaId, from, to, _) = v;
    final m = media.firstWhere((e) => e.id == mediaId);
    final offset = m.showOffsetUs ?? 0;
    final inUs = a.inUs.clamp(from, to) - offset;
    final outUs = a.outUs.clamp(from, to) - offset;
    final json = a.object.toJson()
      ..['id'] = next++
      ..['media'] = mediaId
      ..['in_us'] = inUs
      ..['out_us'] = math.max(outUs, inUs + 1);
    objects.add(AnnotObject.fromJson(json));
  }
  final scenes = [
    for (final s in plan.scenes)
      () {
        final src = take.sources
            .where((t) => t.scenes.contains(s.id))
            .firstOrNull;
        final clip = s.source is ClipSceneSource
            ? s.source as ClipSceneSource
            : null;
        return VideoSceneInfo(
          id: s.id,
          label: s.label,
          key: s.key,
          kind: s.kind,
          media: s.isLive ? src?.media.id : showSceneMedia(s).id,
          angle: s.isLive ? src?.angle : null,
          fill: s.fill,
          notes: s.notes,
          inUs: clip?.inUs,
          outUs: clip?.outUs,
        );
      }(),
  ];
  final w = math.max(16, plan.output.width);
  final h = math.max(16, plan.output.height);
  final d = VideoDocument(
    version: 3,
    kind: VideoDocumentKind.show,
    media: media,
    tracks: [
      VideoTrack(id: 1, kind: MediaKind.video, clips: program),
      ...audioTracks,
    ],
    annotations: AnnotDocument(
      base: BaseImage(widthPx: w, heightPx: h, scale: 1),
      objects: objects,
      nextId: next,
    ),
    camera: VideoCamera(base: PixelRect(0, 0, w.toDouble(), h.toDouble())),
    outputWidthPx: w,
    outputHeightPx: h,
    cursor: doc.cursor,
    markers: [...take.markers]..sort((a, b) => a.tUs.compareTo(b.tUs)),
    background: plan.background.withAlpha(255),
    backgroundGiven: true,
    angles: angles,
    scenes: scenes,
    nextId: next,
  );
  final sorted = _sorted(d);
  _checkOverlaps(sorted);
  return (sorted, touched);
}

/// A live source [m] shown at timeline [start] for [len] from show time
/// [show]: in sync, head clamped to source 0, a hold past its end.
(List<VideoClip>, int) _liveClips(
  VideoMedia m,
  String? scene,
  int start,
  int show,
  int len,
  int next,
) {
  final offset = m.showOffsetUs ?? 0;
  final inUs = math.max(0, show - offset);
  final plays = math.max(0, math.min(len, m.durationUs - inUs));
  final clips = <VideoClip>[
    if (plays > 0)
      VideoClip(
        id: next++,
        media: m.id,
        startUs: start,
        sourceInUs: inUs,
        sourceOutUs: inUs + plays,
        scene: scene,
      ),
    if (plays < len)
      VideoClip(
        id: next++,
        media: m.id,
        startUs: start + plays,
        sourceInUs: inUs + plays,
        sourceOutUs: inUs + len,
        hold: true,
        scene: scene,
      ),
  ];
  return (clips, next);
}

/// The clips a slide or clip scene shows at timeline [start] for [len]
/// from show time [show], and its media entry as placed (named
/// [mediaId]): an image clip whose source time is show time; or the clip
/// from its in point (its sound as linked clips with `stream` set) and a
/// hold for the rest, the media's `show_offset_us` = show − in.
(List<VideoClip>, int, VideoMedia) _sceneClips(
  VideoMedia root,
  String mediaId,
  Scene scene,
  int start,
  int show,
  int len,
  int next,
) {
  final json = root.toJson()
    ..['id'] = mediaId
    ..remove('instance_of')
    ..remove('show_offset_us');
  if (mediaId != root.id) json['instance_of'] = root.root;
  if (root.isImage) {
    return (
      [
        VideoClip(
          id: next++,
          media: mediaId,
          startUs: start,
          sourceInUs: show,
          sourceOutUs: show + len,
          fill: scene.fill,
          notes: scene.notes,
          scene: scene.id,
        ),
      ],
      next,
      VideoMedia.fromJson(json),
    );
  }
  final source = scene.source;
  final inUs = (source is ClipSceneSource ? source.inUs : null) ?? 0;
  final outUs = math.max(
    inUs,
    (source is ClipSceneSource ? source.outUs : null) ?? root.durationUs,
  );
  json['show_offset_us'] = show - inUs;
  final clips = <VideoClip>[];
  final plays = math.max(0, math.min(len, outUs - inUs));
  if (plays > 0) {
    final id = next++;
    final audio = root.hasAudio;
    clips.add(
      VideoClip(
        id: id,
        media: mediaId,
        startUs: start,
        sourceInUs: inUs,
        sourceOutUs: inUs + plays,
        link: audio ? id : null,
        fill: scene.fill,
        notes: scene.notes,
        scene: scene.id,
      ),
    );
    if (audio) {
      for (final st in root.streams.where((x) => x.kind == MediaKind.audio)) {
        clips.add(
          VideoClip(
            id: next++,
            media: mediaId,
            stream: st.index,
            startUs: start,
            sourceInUs: inUs,
            sourceOutUs: inUs + plays,
            link: id,
          ),
        );
      }
    }
  }
  if (plays < len) {
    clips.add(
      VideoClip(
        id: next++,
        media: mediaId,
        startUs: start + plays,
        sourceInUs: inUs + plays,
        sourceOutUs: inUs + len,
        hold: true,
        fill: scene.fill,
        notes: plays > 0 ? null : scene.notes,
        scene: scene.id,
      ),
    );
  }
  return (clips, next, VideoMedia.fromJson(json));
}

VideoTrack _programTrack(VideoDocument doc) {
  if (!doc.isShow) throw _refused('angle edits are for shows');
  return doc.videoTracks.firstOrNull ?? (throw _refused('no program track'));
}

/// The show time at the start of program clip [c].
int _showTimeOf(VideoDocument doc, VideoClip c) =>
    c.sourceInUs + (doc.mediaOf(c.media)?.showOffsetUs ?? 0);

VideoSceneInfo? _sceneFromClips(VideoDocument doc, String scene) {
  final c = doc.clips.where((x) => x.scene == scene).firstOrNull;
  if (c == null) return null;
  final m = doc.mediaOf(c.media);
  final angle = m == null ? null : doc.angleOfMedia(m.id);
  return VideoSceneInfo(
    id: scene,
    label: angle?.label ?? '',
    kind: angle != null
        ? SceneKind.display
        : (m?.isImage ?? true)
        ? SceneKind.slide
        : SceneKind.clip,
    media: m?.root,
    angle: angle?.id,
  );
}

/// [clip] (on the program track) switched to [to], keeping its span.
/// Switching to what it already shows returns [doc] itself.
(VideoDocument, List<int>) _switchAngle(
  VideoDocument doc,
  int clip,
  AngleRef to,
) {
  final track = _programTrack(doc);
  final c =
      track.clips.where((x) => x.id == clip).firstOrNull ??
      (throw _refused('clip $clip is not on the program track'));
  final len = c.durationUs;
  final showAt = _showTimeOf(doc, c);
  var next = doc.nextId;
  var media = [...doc.media];
  final replacement = <VideoClip>[];
  final audio = <VideoClip>[];
  VideoAngle? angle;
  VideoSceneInfo? info;
  switch (to) {
    case AngleRefAngle(angle: final id):
      angle = doc.angle(id) ?? (throw _refused('no angle $id'));
    case AngleRefScene(:final scene):
      info =
          doc.sceneInfo(scene) ??
          _sceneFromClips(doc, scene) ??
          (throw _refused('no scene $scene'));
      if (info.isLive) {
        angle =
            (info.angle == null ? null : doc.angle(info.angle!)) ??
            doc.angles.where((a) => a.scenes.contains(scene)).firstOrNull ??
            (throw _refused('scene $scene was not recorded'));
      }
  }
  final shows = doc.mediaOf(c.media);
  if (angle != null) {
    if (c.media == angle.media || shows?.root == angle.media) {
      return (doc, const []);
    }
    final m =
        doc.mediaOf(angle.media) ?? (throw _refused('no media ${angle.media}'));
    final (clips, n) = _liveClips(
      m,
      info?.id ?? angle.scenes.firstOrNull,
      c.startUs,
      showAt,
      len,
      next,
    );
    next = n;
    for (final (i, x) in clips.indexed) {
      replacement.add(x.copyWith(id: i == 0 ? c.id : x.id, fill: c.fill));
    }
  } else {
    final scene = info!;
    if (c.scene == scene.id && (shows?.root == scene.media)) {
      return (doc, const []);
    }
    final root =
        doc.mediaOf(scene.media ?? '') ??
        (throw _refused('scene ${scene.id} has no media'));
    final inUse =
        doc.clips.any((x) => x.media == root.id) ||
        doc.annotations.objects.any((o) => o.media == root.id);
    final mediaId = inUse
        ? instanceId(media.map((m) => m.id), root.root)
        : root.id;
    final plan = Scene(
      id: scene.id,
      label: scene.label,
      fill: scene.fill,
      notes: scene.notes,
      source: root.isImage
          ? SceneSource.slide(root)
          : SceneSource.clip(root, inUs: scene.inUs, outUs: scene.outUs),
    );
    final (clips, n, placed) = _sceneClips(
      root,
      mediaId,
      plan,
      c.startUs,
      showAt,
      len,
      next,
    );
    next = n;
    media = [
      for (final m in media)
        if (m.id != mediaId) m,
      placed,
    ];
    // The first picture keeps the switched clip's id (and its link).
    final oldId = clips.firstWhere((x) => x.stream == null).id;
    for (final x in clips) {
      var y = x.id == oldId ? x.copyWith(id: c.id) : x;
      if (y.link == oldId) y = y.copyWith(link: Change(c.id));
      (y.stream != null ? audio : replacement).add(y);
    }
  }
  // The switched clip's own sound leaves with it.
  final dropped = {
    if (c.link != null)
      for (final o in doc.clips)
        if (o.link == c.link && o.id != c.id) o.id,
  };
  var d = _mapTracks(doc, (t) {
    if (t.id == track.id) {
      return t.copyWith(
        clips: [
          for (final x in t.clips)
            if (x.id == c.id) ...replacement else x,
        ],
      );
    }
    return t.copyWith(
      clips: [
        for (final x in t.clips)
          if (!dropped.contains(x.id)) x,
      ],
    );
  });
  if (audio.isNotEmpty) {
    final (withTrack, audioTrack) = _sceneAudioTrack(d, () => next++);
    d = _mapTracks(
      withTrack,
      (t) => t.id == audioTrack ? t.copyWith(clips: [...t.clips, ...audio]) : t,
    );
  }
  d = _sorted(d.copyWith(media: media, nextId: next));
  _checkOverlaps(d);
  return (d, [for (final x in replacement) x.id]);
}

/// The audio track a scene's own sound goes on (role-less), made if needed.
(VideoDocument, int) _sceneAudioTrack(VideoDocument doc, int Function() id) {
  final t = doc.audioTracks.where((t) => t.role == null).firstOrNull;
  if (t != null) return (doc, t.id);
  final n = id();
  return (
    doc.copyWith(
      tracks: [
        ...doc.tracks,
        VideoTrack(id: n, kind: MediaKind.audio),
      ],
    ),
    n,
  );
}

(VideoDocument, List<int>) _cutAt(VideoDocument doc, int atUs, AngleRef to) {
  final track = _programTrack(doc);
  final at = track.clips.where((c) => c.startUs == atUs).firstOrNull;
  if (at != null) return _switchAngle(doc, at.id, to);
  final c =
      track.clips
          .where((c) => atUs > c.startUs && atUs < c.endUs)
          .firstOrNull ??
      (throw _refused('no program clip at $atUs'));
  if (atUs - c.startUs < _minClipUs || c.endUs - atUs < _minClipUs) {
    throw _refused('the cut is too close to the clip edge');
  }
  // Cutting to what the clip already shows changes nothing.
  final (probe, _) = _switchAngle(doc, c.id, to);
  if (identical(probe, doc)) return (doc, const []);
  final (split, _) = _split(
    doc,
    SplitCommand(atUs: atUs, clips: [c.id], linked: true),
  );
  final right = _programTrack(
    split,
  ).clips.where((x) => x.startUs == atUs).firstOrNull;
  if (right == null) throw _refused('the split left nothing at $atUs');
  final (d, touched) = _switchAngle(split, right.id, to);
  return (d, [c.id, ...touched]);
}

(VideoDocument, List<int>) _roll(VideoDocument doc, int clip, int edgeUs) {
  final track = _programTrack(doc);
  final i = track.clips.indexWhere((c) => c.id == clip);
  if (i < 0) throw _refused('clip $clip is not on the program track');
  if (i + 1 >= track.clips.length) throw _refused('no cut after clip $clip');
  final a = track.clips[i], b = track.clips[i + 1];
  if (b.startUs != a.endUs) throw _refused('no cut after clip $clip');
  // Clamped: both keep 1 ms; the left does not play past its file's end;
  // the right does not start before its source 0 (pictures and holds are
  // free).
  bool free(VideoClip c) => c.hold || (doc.mediaOf(c.media)?.isImage ?? true);
  var lo = a.startUs + _minClipUs;
  var hi = b.endUs - _minClipUs;
  if (!free(a)) {
    final dur = doc.mediaOf(a.media)!.durationUs;
    hi = math.min(hi, a.startUs + ((dur - a.sourceInUs) / a.speed).floor());
  }
  if (!free(b)) {
    lo = math.max(lo, b.startUs - (b.sourceInUs / b.speed).floor());
  }
  final edge = edgeUs.clamp(lo, math.max(lo, hi)).toInt();
  if (edge == a.endUs) return (doc, const []);
  final aOut = a.sourceInUs + ((edge - a.startUs) * a.speed).round();
  final bIn = b.sourceOutUs - ((b.endUs - edge) * b.speed).round();
  final d = _mapClips(doc, (c) {
    if (c.id == a.id || (a.link != null && c.link == a.link)) {
      return c.copyWith(sourceOutUs: aOut);
    }
    if (c.id == b.id || (b.link != null && c.link == b.link)) {
      return c.copyWith(startUs: edge, sourceInUs: bIn);
    }
    return c;
  });
  final sorted = _sorted(d);
  _checkOverlaps(sorted);
  return (sorted, [a.id, b.id]);
}
