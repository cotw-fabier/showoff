import 'dart:math' as math;

import 'package:showoff_core_api/showoff_core_api.dart';

import 'edit_session.dart' show applyCommand;

/// One video op the fake received, for tests to read back.
typedef VideoCall = ({
  String op,
  int session,
  VideoCommand? command,
  int? gesture,
});

/// The frame rate the fake steps and plays at.
const fakeVideoFps = 60;

/// One frame at [fakeVideoFps], in microseconds.
const fakeFrameUs = 1000000 ~/ fakeVideoFps;

/// The shortest clip a trim leaves, in microseconds.
const _minClipUs = 1000;

class _Entry {
  _Entry(this.before, this.gesture);

  final VideoDocument before;
  int? gesture;
}

/// A video edit session in memory: the document, its undo history (gestures
/// join, as `History` does), the playhead and a revision counter. It cannot
/// render: bounds and hit tests are `showoff-annot`'s estimates and timing
/// is the fake's approximation of `showoff-timeline` (see
/// [applyVideoCommand]).
class FakeVideoSession {
  /// Opens a session on [document]; [fresh] is what revert goes back to.
  FakeVideoSession(
    this.session,
    this.id,
    this.document, {
    required this.fresh,
    this.cursorAvailable = true,
    this.cursorNote,
  });

  /// The session number.
  final int session;

  /// The capture.
  final String id;

  /// The document now.
  VideoDocument document;

  /// The document as the recording gives it, before any edit.
  final VideoDocument fresh;

  /// Whether the cursor can be drawn.
  final bool cursorAvailable;

  /// Why not, when it cannot.
  final String? cursorNote;

  /// Counts the changes, from 0.
  int revision = 0;

  /// The playhead, timeline time.
  int playheadUs = 0;

  /// Whether it is playing.
  bool playing = false;

  /// The playback rate.
  double rate = 1;

  /// The texture attached last, if any.
  int? texture;

  final _undo = <_Entry>[];
  final _redo = <VideoDocument>[];

  static const _limit = 200;

  /// Whether there is a step to undo.
  bool get canUndo => _undo.isNotEmpty;

  /// Whether there is a step to redo.
  bool get canRedo => _redo.isNotEmpty;

  /// The timeline's length.
  int get durationUs => document.durationUs;

  /// The source time at the playhead (the nearest content in a gap).
  int get sourceAtPlayhead =>
      document.timelineToSource(playheadUs) ??
      document.timelineToSource(math.max(0, playheadUs - 1)) ??
      0;

  /// The annotations visible at the playhead, back to front.
  Iterable<AnnotObject> get visibleAnnotations {
    final t = sourceAtPlayhead;
    return document.annotations.objects.where((o) => o.visibleAt(t));
  }

  /// The state as the core replies it; [full] adds the document.
  VideoState state({bool full = true, List<int>? touched}) => VideoState(
    session: session,
    id: id,
    revision: revision,
    document: full ? document : null,
    durationUs: durationUs,
    playheadUs: playheadUs,
    playing: playing,
    rate: rate,
    outputWidthPx: document.outputWidthPx,
    outputHeightPx: document.outputHeightPx,
    bounds: full
        ? {for (final o in visibleAnnotations) o.id: o.shape.estimatedBounds()}
        : null,
    touched: touched,
    cursorAvailable: cursorAvailable,
    cursorNote: cursorNote,
    canUndo: canUndo,
    canRedo: canRedo,
  );

  void _push(VideoDocument next, int? gesture) {
    final joins =
        gesture != null &&
        _redo.isEmpty &&
        _undo.lastOrNull?.gesture == gesture;
    if (!joins) {
      _undo.add(_Entry(document, gesture));
      if (_undo.length > _limit) _undo.removeAt(0);
    }
    _redo.clear();
    document = next;
    revision++;
    _clampPlayhead();
  }

  void _clampPlayhead() {
    playheadUs = playheadUs.clamp(0, math.max(0, durationUs));
  }

  /// Applies [command]; see `History::apply_in_gesture`.
  VideoState apply(VideoCommand command, int? gesture) {
    final (next, touched) = applyVideoCommand(document, command);
    if (next != document) _push(next, gesture);
    return state(full: gesture == null, touched: touched);
  }

  /// Ends the current gesture.
  VideoState endGesture() {
    _undo.lastOrNull?.gesture = null;
    return state();
  }

  VideoDocument _keepNextIds(VideoDocument d, VideoDocument other) =>
      d.copyWith(
        nextId: math.max(d.nextId, other.nextId),
        annotations: d.annotations.copyWith(
          nextId: math.max(d.annotations.nextId, other.annotations.nextId),
        ),
      );

  /// Undoes one step.
  VideoState undo() {
    final e = _undo.isEmpty ? null : _undo.removeLast();
    if (e != null) {
      final after = document;
      document = _keepNextIds(e.before, after);
      _redo.add(after);
      revision++;
      _clampPlayhead();
    }
    return state();
  }

  /// Redoes one step.
  VideoState redo() {
    final d = _redo.isEmpty ? null : _redo.removeLast();
    if (d != null) {
      final before = document;
      document = _keepNextIds(d, before);
      _undo.add(_Entry(before, null));
      revision++;
      _clampPlayhead();
    }
    return state();
  }

  /// Back to [fresh] as one step.
  VideoState revert() {
    _undo.lastOrNull?.gesture = null;
    final next = _keepNextIds(fresh, document);
    if (next != document) _push(next, null);
    return state();
  }

  /// The annotations visible at the playhead under [p], topmost first.
  List<int> hitTest(PixelPoint p, double tolerance) => [
    for (final o in visibleAnnotations.toList().reversed)
      if (o.shape.hit(p, tolerance)) o.id,
  ];

  /// Moves the playhead to [atUs] (clamped).
  void seek(int atUs) {
    playheadUs = atUs.clamp(0, math.max(0, durationUs));
  }

  /// Moves playback on by [elapsed] of wall time. Returns false when it
  /// reached an end and stopped.
  bool advance(Duration elapsed) {
    if (!playing) return false;
    final next = playheadUs + (elapsed.inMicroseconds * rate).round();
    if (next >= durationUs || next <= 0) {
      seek(next);
      playing = false;
      return false;
    }
    playheadUs = next;
    return true;
  }
}

CoreException _refused(String why) =>
    CoreException(CoreErrorCode.invalidArgument, 'video.apply: $why');

/// The document a recording opens as: one video track and one audio track
/// per recorded stream, all clips linked, the camera on the whole frame and
/// the cursor from [settings].
VideoDocument freshVideoDocument(CaptureItem item, Settings settings) {
  final durationUs = (item.durationMs ?? 0) * 1000;
  final tracks = item.tracks;
  final roles = [
    if (tracks?.systemAudio ?? false) AudioRole.system,
    if (tracks?.mic ?? false) AudioRole.mic,
  ];
  const media = 'recording';
  var next = 1;
  final videoTrack = next++;
  final audioTracks = [for (final _ in roles) next++];
  final videoClip = next++;
  final audioClips = [for (final _ in roles) next++];
  final w = item.widthPx, h = item.heightPx;
  VideoClip clip(int id, int? stream) => VideoClip(
    id: id,
    media: media,
    stream: stream,
    startUs: 0,
    sourceInUs: 0,
    sourceOutUs: durationUs,
    link: roles.isEmpty ? null : videoClip,
  );
  return VideoDocument(
    primary: media,
    media: [
      VideoMedia(
        id: media,
        path: 'recording.mp4',
        kind: MediaKind.video,
        durationUs: durationUs,
        widthPx: w,
        heightPx: h,
        streams: [
          const MediaStream(index: 0, kind: MediaKind.video),
          for (final (i, role) in roles.indexed)
            MediaStream(
              index: i + 1,
              kind: MediaKind.audio,
              role: role,
              channels: role == AudioRole.mic ? 1 : 2,
            ),
        ],
      ),
    ],
    tracks: [
      VideoTrack(
        id: videoTrack,
        kind: MediaKind.video,
        clips: [clip(videoClip, null)],
      ),
      for (final (i, role) in roles.indexed)
        VideoTrack(
          id: audioTracks[i],
          kind: MediaKind.audio,
          role: role,
          clips: [clip(audioClips[i], i + 1)],
        ),
    ],
    annotations: AnnotDocument(
      base: BaseImage(widthPx: w, heightPx: h, scale: item.scale),
      nextId: next,
    ),
    camera: VideoCamera(base: PixelRect(0, 0, w.toDouble(), h.toDouble())),
    outputWidthPx: w,
    outputHeightPx: h,
    cursor: CursorSettings(
      size: settings.editorCursorSize,
      smoothing: settings.editorCursorSmoothing,
      clickRings: settings.editorClickRings,
      hideIdleMs: settings.editorHideIdleCursor ? 2000 : null,
    ),
    markers: [
      for (final ms in item.markers ?? const <int>[])
        VideoMarker(tUs: ms * 1000),
    ],
    nextId: next,
  );
}

/// [command] applied to [doc], with the ids it touched. Throws
/// `invalid_argument` where the fake refuses.
///
/// An approximation of `showoff-timeline`: linked clips move together,
/// ripple closes or opens the gap on each affected track, speed changes a
/// clip's timeline length, keyframes and in and out points never move, and
/// no command leaves two clips of a track overlapping.
(VideoDocument, List<int>) applyVideoCommand(
  VideoDocument doc,
  VideoCommand command,
) {
  final (next, touched) = _apply(doc, command);
  // One id counter: `annotations.next_id` follows `next_id`.
  final n = math.max(next.nextId, next.annotations.nextId);
  if (n == next.nextId && n == next.annotations.nextId) return (next, touched);
  return (
    next.copyWith(
      nextId: n,
      annotations: next.annotations.copyWith(nextId: n),
    ),
    touched,
  );
}

void _checkGain(double gainDb) {
  if (!gainDb.isFinite || gainDb < -60 || gainDb > 24) {
    throw _refused('gain_db must be between -60 and 24');
  }
}

(VideoDocument, List<int>) _apply(VideoDocument doc, VideoCommand command) {
  switch (command) {
    case BatchCommand(:final commands):
      var d = doc;
      final touched = <int>{};
      for (final c in commands) {
        final (next, t) = _apply(d, c);
        d = next;
        touched.addAll(t);
      }
      return (d, touched.toList());
    case TrimCommand():
      return _trim(doc, command);
    case SplitCommand():
      return _split(doc, command);
    case DeleteClipsCommand():
      return _delete(doc, command);
    case MoveClipCommand():
      return _move(doc, command);
    case SpeedCommand():
      return _speed(doc, command);
    case TrackCommand(:final track, :final muted, :final gainDb):
      if (doc.track(track) == null) throw _refused('no track $track');
      if (gainDb != null) _checkGain(gainDb);
      return (
        _mapTracks(
          doc,
          (t) => t.id == track ? t.copyWith(muted: muted, gainDb: gainDb) : t,
        ),
        [track],
      );
    case ClipGainCommand(:final clips, :final gainDb):
      for (final c in clips) {
        if (doc.clip(c) == null) throw _refused('no clip $c');
      }
      _checkGain(gainDb);
      return (
        _mapClips(
          doc,
          (c) => clips.contains(c.id) ? c.copyWith(gainDb: gainDb) : c,
        ),
        clips,
      );
    case AnnotCommand(
      command: final edit,
      :final inUs,
      :final outUs,
      :final keys,
    ):
      if (edit is SetCropCommand) {
        throw _refused('set_crop: the camera is the crop');
      }
      final before = doc.annotations.copyWith(
        nextId: math.max(doc.nextId, doc.annotations.nextId),
      );
      var (annotations, touched) = applyCommand(before, edit);
      if (edit is AddCommand && touched != null) {
        if (inUs != null && outUs != null && outUs <= inUs) {
          throw _refused('out_us must be after in_us');
        }
        annotations = _withTiming(annotations, touched, (json) {
          if (inUs != null) json['in_us'] = inUs;
          if (outUs != null) json['out_us'] = outUs;
          final k = {
            for (final MapEntry(:key, :value) in (keys ?? const {}).entries)
              if (value.isNotEmpty)
                key: [
                  for (final v in [
                    ...value,
                  ]..sort((a, b) => a.tUs.compareTo(b.tUs)))
                    v.toJson(),
                ],
          };
          if (k.isNotEmpty) json['keys'] = k;
        });
      }
      // Timing lives beside the shape; a new shape from `update` keeps it.
      if (edit is UpdateCommand) {
        final old = before.object(edit.id)!;
        annotations = _withTiming(annotations, edit.id, (json) {
          for (final key in const ['in_us', 'out_us', 'keys']) {
            final value = old.shape.extra?[key];
            if (value != null && !json.containsKey(key)) json[key] = value;
          }
        });
      }
      return (
        doc.copyWith(annotations: annotations, nextId: annotations.nextId),
        [?touched],
      );
    case AnnotTimeCommand(:final id, :final inUs, :final outUs):
      final o = doc.annotations.object(id);
      if (o == null) throw _refused('no annotation $id');
      final newIn = inUs == null ? o.inUs : inUs.value;
      final newOut = outUs == null ? o.outUs : outUs.value;
      if (newIn != null && newOut != null && newOut <= newIn) {
        throw _refused('out_us must be after in_us');
      }
      return (
        doc.copyWith(
          annotations: _withTiming(doc.annotations, id, (json) {
            json.remove('in_us');
            json.remove('out_us');
            if (newIn != null) json['in_us'] = newIn;
            if (newOut != null) json['out_us'] = newOut;
          }),
        ),
        [id],
      );
    case AnnotKeysCommand(:final id, :final prop, :final keys):
      if (doc.annotations.object(id) == null) {
        throw _refused('no annotation $id');
      }
      if (!AnnotProp.all.contains(prop)) throw _refused('unknown prop $prop');
      final sorted = [...keys]..sort((a, b) => a.tUs.compareTo(b.tUs));
      return (
        doc.copyWith(
          annotations: _withTiming(doc.annotations, id, (json) {
            final all = {...?(json['keys'] as Map?)?.cast<String, Object?>()};
            if (sorted.isEmpty) {
              all.remove(prop);
            } else {
              all[prop] = [for (final k in sorted) k.toJson()];
            }
            if (all.isEmpty) {
              json.remove('keys');
            } else {
              json['keys'] = all;
            }
          }),
        ),
        [id],
      );
    case CameraKeysCommand(:final keys):
      final sorted = [...keys]..sort((a, b) => a.tUs.compareTo(b.tUs));
      return (doc.copyWith(camera: doc.camera.copyWith(keys: sorted)), []);
    case CameraBaseCommand(:final rect):
      final frame = _frame(doc);
      final fitted = rect.normalized().intersect(frame);
      if (fitted == null) throw _refused('the crop is off the frame');
      final whole = PixelRect(
        fitted.x.roundToDouble(),
        fitted.y.roundToDouble(),
        fitted.w.roundToDouble(),
        fitted.h.roundToDouble(),
      );
      if (whole.isEmpty) throw _refused('the crop is empty');
      final fit = math.min(1.0, 8192 / math.max(whole.w, whole.h));
      return (
        doc.copyWith(
          camera: doc.camera.copyWith(base: whole),
          outputWidthPx: _evenDown(whole.w * fit),
          outputHeightPx: _evenDown(whole.h * fit),
        ),
        [],
      );
    case CameraKeyCommand(
      :final tUs,
      :final rect,
      :final ease,
      :final moveToUs,
      :final remove,
    ):
      final keys = [...doc.camera.keys];
      final at = keys.indexWhere((k) => k.tUs == tUs);
      if (remove) {
        if (at < 0) throw _refused('no camera key at $tUs');
        keys.removeAt(at);
      } else {
        if (moveToUs != null && at < 0) throw _refused('no camera key at $tUs');
        final old = at < 0 ? null : keys[at];
        final key = CameraKey(
          tUs: moveToUs ?? tUs,
          rect: rect ?? old?.rect ?? doc.camera.base,
          ease: ease ?? old?.ease ?? Ease.easeInOut,
        );
        if (at < 0) {
          keys.add(key);
        } else {
          keys[at] = key;
        }
        if (moveToUs != null) {
          keys.removeWhere((k) => k.tUs == moveToUs && !identical(k, key));
        }
        keys.sort((a, b) => a.tUs.compareTo(b.tUs));
      }
      return (doc.copyWith(camera: doc.camera.copyWith(keys: keys)), []);
    case AutoZoomCommand(:final replace, :final options):
      final kept = [
        for (final k in doc.camera.keys)
          if (!replace || !k.auto) k,
      ];
      final generated = _fakeAutoZoom(doc, options);
      final keys = [...kept, ...generated]
        ..sort((a, b) => a.tUs.compareTo(b.tUs));
      return (doc.copyWith(camera: doc.camera.copyWith(keys: keys)), []);
    case ClearAutoZoomCommand():
      return (
        doc.copyWith(
          camera: doc.camera.copyWith(
            keys: [
              for (final k in doc.camera.keys)
                if (!k.auto) k,
            ],
          ),
        ),
        [],
      );
    case CursorCommand():
      final size = command.size?.clamp(0.5, 3.0);
      final smoothing = command.smoothing?.clamp(0.0, 1.0);
      return (
        doc.copyWith(
          cursor: doc.cursor.copyWith(
            show: command.show,
            size: size,
            smoothing: smoothing,
            hideIdleMs: command.hideIdleMs,
            clickRings: command.clickRings,
            clickSound: command.clickSound,
            keystrokes: command.keystrokes,
          ),
        ),
        [],
      );
    case SetOutputCommand(:final widthPx, :final heightPx):
      final base = doc.camera.base;
      final aspect = base.w / base.h;
      final (w, h) = switch ((widthPx, heightPx)) {
        (final w?, final h?) => (_evenDown(w), _evenDown(h)),
        (final w?, null) => (_evenDown(w), _evenDown(w / aspect)),
        (null, final h?) => (_evenDown(h * aspect), _evenDown(h)),
        (null, null) => (doc.outputWidthPx, doc.outputHeightPx),
      };
      if (w < 16 || h < 16 || w > 8192 || h > 8192) {
        throw _refused('output size $w x $h is outside 16..8192');
      }
      var camera = doc.camera;
      if (widthPx != null && heightPx != null) {
        // A new aspect crops the base, centred, to the largest rect of it.
        final want = w / h;
        final b = camera.base;
        final (cw, ch) = b.w / b.h > want
            ? (b.h * want, b.h)
            : (b.w, b.w / want);
        camera = camera.copyWith(
          base: PixelRect(
            (b.x + (b.w - cw) / 2).roundToDouble(),
            (b.y + (b.h - ch) / 2).roundToDouble(),
            cw.roundToDouble(),
            ch.roundToDouble(),
          ),
        );
      }
      return (
        doc.copyWith(camera: camera, outputWidthPx: w, outputHeightPx: h),
        [],
      );
    case MarkerCommand(:final tUs, :final label, :final remove):
      final markers = [...doc.markers];
      final at = markers.indexWhere((m) => m.tUs == tUs);
      if (remove) {
        if (at < 0) throw _refused('no marker at $tUs');
        markers.removeAt(at);
      } else if (at >= 0) {
        markers[at] = VideoMarker(tUs: tUs, label: label);
      } else {
        markers
          ..add(VideoMarker(tUs: tUs, label: label))
          ..sort((a, b) => a.tUs.compareTo(b.tUs));
      }
      return (doc.copyWith(markers: markers), []);
  }
}

int _evenDown(num v) => (v / 2).floor() * 2;

PixelRect _frame(VideoDocument doc) {
  final m = doc.primaryMedia;
  return PixelRect(
    0,
    0,
    (m?.widthPx ?? doc.annotations.base.widthPx).toDouble(),
    (m?.heightPx ?? doc.annotations.base.heightPx).toDouble(),
  );
}

/// Two made-up zooms (the fake has no clicks): at a quarter and at 60 % of
/// the recording, each easing in to the middle of the frame, holding and
/// easing out.
List<CameraKey> _fakeAutoZoom(VideoDocument doc, AutoZoomOptions? options) {
  final duration = doc.primaryMedia?.durationUs ?? 0;
  if (duration < 2000000) return const [];
  final scale = (options?.maxScale ?? 2).clamp(1.0, 8.0);
  final hold = (options?.holdMs ?? 1500) * 1000;
  final base = doc.camera.base;
  final zoomed = PixelRect(
    base.x + base.w * (1 - 1 / scale) / 2,
    base.y + base.h * (1 - 1 / scale) / 2,
    base.w / scale,
    base.h / scale,
  );
  return [
    for (final at in [duration ~/ 4, duration * 3 ~/ 5]) ...[
      CameraKey(tUs: at, rect: zoomed, auto: true),
      CameraKey(tUs: math.min(duration, at + hold), rect: zoomed, auto: true),
      CameraKey(
        tUs: math.min(duration, at + hold + 500000),
        rect: base,
        auto: true,
      ),
    ],
  ];
}

AnnotDocument _withTiming(
  AnnotDocument annotations,
  int id,
  void Function(Map<String, Object?> json) change,
) => annotations.copyWith(
  objects: [
    for (final o in annotations.objects)
      if (o.id == id) _rebuilt(o, change) else o,
  ],
);

AnnotObject _rebuilt(
  AnnotObject o,
  void Function(Map<String, Object?> json) change,
) {
  final json = o.toJson();
  change(json);
  return AnnotObject.fromJson(json);
}

VideoDocument _mapTracks(
  VideoDocument doc,
  VideoTrack Function(VideoTrack) f,
) => doc.copyWith(tracks: [for (final t in doc.tracks) f(t)]);

VideoDocument _mapClips(VideoDocument doc, VideoClip Function(VideoClip) f) =>
    _mapTracks(doc, (t) => t.copyWith(clips: [for (final c in t.clips) f(c)]));

VideoClip _clip(VideoDocument doc, int id) =>
    doc.clip(id) ?? (throw _refused('no clip $id'));

/// [id] and, when [linked], every clip sharing its link.
Set<int> _group(VideoDocument doc, int id, bool linked) {
  final c = _clip(doc, id);
  if (!linked || c.link == null) return {id};
  return {
    for (final o in doc.clips)
      if (o.link == c.link) o.id,
  };
}

void _checkOverlaps(VideoDocument doc) {
  for (final t in doc.tracks) {
    final clips = [...t.clips]..sort((a, b) => a.startUs.compareTo(b.startUs));
    for (var i = 0; i < clips.length; i++) {
      if (clips[i].startUs < 0) throw _refused('a clip would start before 0');
      if (i > 0 && clips[i].startUs < clips[i - 1].endUs) {
        throw _refused('clips would overlap on track ${t.id}');
      }
    }
  }
}

VideoDocument _sorted(VideoDocument doc) => _mapTracks(
  doc,
  (t) => t.copyWith(
    clips: [...t.clips]..sort((a, b) => a.startUs.compareTo(b.startUs)),
  ),
);

/// Shifts every clip of the tracks holding [ids] that starts at or after
/// [fromUs] (and is not in [ids]) by [deltaUs].
VideoDocument _ripple(
  VideoDocument doc,
  Set<int> ids,
  int fromUs,
  int deltaUs,
) {
  if (deltaUs == 0) return doc;
  final tracks = {
    for (final t in doc.tracks)
      if (t.clips.any((c) => ids.contains(c.id))) t.id,
  };
  return _mapTracks(
    doc,
    (t) => !tracks.contains(t.id)
        ? t
        : t.copyWith(
            clips: [
              for (final c in t.clips)
                if (!ids.contains(c.id) && c.startUs >= fromUs)
                  c.copyWith(startUs: c.startUs + deltaUs)
                else
                  c,
            ],
          ),
  );
}

/// Where the clip before [c] on its track ends (0 for none) and where the
/// one after starts (a large number for none).
(int, int) _neighbours(VideoDocument doc, VideoClip c) {
  var prevEnd = 0;
  var nextStart = 1 << 62;
  for (final o in doc.trackOf(c.id)!.clips) {
    if (o.id == c.id) continue;
    if (o.endUs <= c.startUs && o.endUs > prevEnd) prevEnd = o.endUs;
    if (o.startUs >= c.endUs && o.startUs < nextStart) nextStart = o.startUs;
  }
  return (prevEnd, nextStart);
}

int _mediaDuration(VideoDocument doc, String media) =>
    doc.media.where((m) => m.id == media).firstOrNull?.durationUs ?? 0;

(VideoDocument, List<int>) _trim(VideoDocument doc, TrimCommand cmd) {
  final c = _clip(doc, cmd.clip);
  final group = _group(doc, cmd.clip, cmd.linked);
  final clips = [for (final id in group) _clip(doc, id)];
  // Clamped, not refused; partners are clamped together so they stay
  // aligned: the allowed timeline delta is the tightest over the group.
  var lo = -(1 << 62), hi = 1 << 62;
  for (final o in clips) {
    final (prevEnd, nextStart) = _neighbours(doc, o);
    if (cmd.edge == ClipEdge.start) {
      final earliest = math.max(
        0,
        o.startUs - (o.sourceInUs / o.speed).floor(),
      );
      lo = math.max(
        lo,
        math.max(cmd.ripple ? 0 : prevEnd, earliest) - o.startUs,
      );
      hi = math.min(hi, o.durationUs - _minClipUs);
    } else {
      final latest =
          o.startUs +
          ((_mediaDuration(doc, o.media) - o.sourceInUs) / o.speed).floor();
      lo = math.max(lo, _minClipUs - o.durationUs);
      hi = math.min(
        hi,
        (cmd.ripple ? latest : math.min(latest, nextStart)) - o.endUs,
      );
    }
  }
  final edgeAt = cmd.edge == ClipEdge.start ? c.startUs : c.endUs;
  final int delta = (cmd.toUs - edgeAt).clamp(lo, math.max(lo, hi));
  final oldEnd = c.endUs;
  var d = _mapClips(doc, (o) {
    if (!group.contains(o.id)) return o;
    if (cmd.edge == ClipEdge.end) {
      return o.copyWith(sourceOutUs: o.sourceOutUs + (delta * o.speed).round());
    }
    // > 0 removes from the head.
    return o.copyWith(
      sourceInUs: o.sourceInUs + (delta * o.speed).round(),
      startUs: cmd.ripple ? o.startUs : o.startUs + delta,
    );
  });
  if (cmd.ripple) {
    d = _ripple(d, group, oldEnd, cmd.edge == ClipEdge.end ? delta : -delta);
  }
  d = _sorted(d);
  _checkOverlaps(d);
  return (d, group.toList());
}

(VideoDocument, List<int>) _split(VideoDocument doc, SplitCommand cmd) {
  final at = cmd.atUs;
  final targets = <int>{};
  for (final id in cmd.clips ?? [for (final c in doc.clips) c.id]) {
    final c = _clip(doc, id);
    if (at <= c.startUs || at >= c.endUs) continue;
    targets.addAll(_group(doc, id, cmd.linked));
  }
  if (targets.isEmpty) return (doc, const []);
  var next = doc.nextId;
  final newLinks = <int, int>{};
  final touched = <int>[];
  final tracks = [
    for (final t in doc.tracks)
      t.copyWith(
        clips: [
          for (final c in t.clips)
            if (targets.contains(c.id) && at > c.startUs && at < c.endUs) ...[
              c.copyWith(
                sourceOutUs:
                    c.sourceInUs + ((at - c.startUs) * c.speed).round(),
              ),
              () {
                final id = next++;
                touched.addAll([c.id, id]);
                final link = c.link == null
                    ? null
                    : newLinks.putIfAbsent(c.link!, () => id);
                return c.copyWith(
                  id: id,
                  startUs: at,
                  sourceInUs:
                      c.sourceInUs + ((at - c.startUs) * c.speed).round(),
                  link: Change(link),
                );
              }(),
            ] else
              c,
        ],
      ),
  ];
  return (doc.copyWith(tracks: tracks, nextId: next), touched);
}

(VideoDocument, List<int>) _delete(VideoDocument doc, DeleteClipsCommand cmd) {
  if (cmd.clips.isEmpty) throw _refused('no clips');
  final ids = <int>{for (final id in cmd.clips) ..._group(doc, id, cmd.linked)};
  var d = doc;
  if (cmd.ripple) {
    // Latest first, so earlier gaps do not move later ones twice.
    final removed = [for (final id in ids) _clip(doc, id)]
      ..sort((a, b) => b.startUs.compareTo(a.startUs));
    for (final c in removed) {
      d = _mapTracks(
        d,
        (t) => !t.clips.any((o) => o.id == c.id)
            ? t
            : t.copyWith(
                clips: [
                  for (final o in t.clips)
                    if (o.id != c.id && o.startUs >= c.endUs)
                      o.copyWith(startUs: o.startUs - c.durationUs)
                    else
                      o,
                ],
              ),
      );
    }
  }
  d = _mapTracks(
    d,
    (t) => t.copyWith(
      clips: [
        for (final c in t.clips)
          if (!ids.contains(c.id)) c,
      ],
    ),
  );
  return (d, ids.toList());
}

(VideoDocument, List<int>) _move(VideoDocument doc, MoveClipCommand cmd) {
  final c = _clip(doc, cmd.clip);
  final group = _group(doc, cmd.clip, cmd.linked);
  final delta = cmd.startUs - c.startUs;
  var d = _mapClips(
    doc,
    (o) => group.contains(o.id) ? o.copyWith(startUs: o.startUs + delta) : o,
  );
  d = _sorted(d);
  _checkOverlaps(d);
  return (d, group.toList());
}

(VideoDocument, List<int>) _speed(VideoDocument doc, SpeedCommand cmd) {
  if (!cmd.speed.isFinite || cmd.speed < 0.25 || cmd.speed > 4) {
    throw _refused('speed must be between 0.25 and 4');
  }
  final ids = <int>{for (final id in cmd.clips) ..._group(doc, id, cmd.linked)};
  if (ids.isEmpty) throw _refused('no clips');
  var d = doc;
  // Latest first, so a ripple does not move a clip still to be changed.
  final clips = [for (final id in ids) _clip(doc, id)]
    ..sort((a, b) => b.startUs.compareTo(a.startUs));
  for (final c in clips) {
    final changed = c.copyWith(speed: cmd.speed);
    d = _mapClips(d, (o) => o.id == c.id ? changed : o);
    if (cmd.ripple) d = _ripple(d, {c.id}, c.endUs, changed.endUs - c.endUs);
  }
  d = _sorted(d);
  _checkOverlaps(d);
  return (d, ids.toList());
}
