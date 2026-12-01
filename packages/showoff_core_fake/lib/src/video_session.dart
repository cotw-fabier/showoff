import 'dart:convert';
import 'dart:math' as math;

import 'package:showoff_core_api/showoff_core_api.dart';

import 'edit_session.dart' show applyCommand;

part 'show_doc.dart';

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

  /// The annotations visible at the playhead, back to front: those on the
  /// media of the clip there, at its source time.
  Iterable<AnnotObject> get visibleAnnotations {
    final t = sourceAtPlayhead;
    final at = playheadUs < durationUs
        ? playheadUs
        : math.max(0, playheadUs - 1);
    final media = document.mediaAt(at) ?? document.primary;
    if (media == null) return const [];
    return document.annotations.objects.where(
      (o) => o.isOn(media, document.primary) && o.visibleAt(t),
    );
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
      :final media,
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
        if (media != null && doc.mediaOf(media) == null) {
          throw _refused('no media $media');
        }
        if (media == null && doc.primary == null) {
          throw _refused('a storyboard annotation names its media');
        }
        annotations = _withTiming(annotations, touched, (json) {
          if (media != null) json['media'] = media;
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
          for (final key in const [
            'media',
            'in_us',
            'out_us',
            'keys',
            'live',
          ]) {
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
            // A laser's samples are own time: they stay put in source time.
            final shift = (newIn ?? 0) - (o.inUs ?? 0);
            if (json['kind'] == 'laser' && shift != 0) {
              json['points'] = [
                for (final p in (json['points'] as List?) ?? const [])
                  {
                    ...(p! as Map),
                    't_us': ((p as Map)['t_us'] as num? ?? 0) - shift,
                  },
              ];
            }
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
    case ReorderSlideCommand():
      return _reorder(doc, command);
    case AddMediaCommand():
      return _addMedia(doc, command);
    case RemoveSlideCommand(:final clip):
      if (!doc.slides.any((c) => c.id == clip)) {
        throw _refused('clip $clip is not a slide');
      }
      return _delete(doc, DeleteClipsCommand(clips: [clip], ripple: true));
    case SlideDurationCommand():
      return _slideDuration(doc, command);
    case ClipNotesCommand(:final clip, :final notes):
      _clip(doc, clip);
      final text = (notes?.trim().isEmpty ?? true) ? null : notes;
      return (
        _mapClips(
          doc,
          (c) => c.id == clip ? c.copyWith(notes: Change(text)) : c,
        ),
        [clip],
      );
    case ClipFillCommand(:final clip, :final fill):
      _clip(doc, clip);
      return (
        _mapClips(doc, (c) => c.id == clip ? c.copyWith(fill: fill) : c),
        [clip],
      );
    case BackgroundCommand(:final color):
      return (doc.copyWith(background: color.withAlpha(255)), []);
    case PlaceVoiceCommand():
      return _placeVoice(doc, command);
    case NarrationCommand(:final take):
      return _narration(doc, take);
    case ShowTakeCommand(:final take):
      return _showTake(doc, take);
    case LiveTakeCommand(:final objects):
      var n = math.max(doc.nextId, doc.annotations.nextId);
      final added = <AnnotObject>[];
      for (final o in objects) {
        if (o.media case final m? when doc.mediaOf(m) == null) {
          throw _refused('no media $m');
        }
        if (o.inUs case final i? when o.outUs != null && o.outUs! <= i) {
          throw _refused('out_us must be after in_us');
        }
        added.add(AnnotObject.fromJson(o.toJson()..['id'] = n++));
      }
      return (
        doc.copyWith(
          nextId: n,
          annotations: doc.annotations.copyWith(
            objects: [...doc.annotations.objects, ...added],
            nextId: n,
          ),
        ),
        [for (final o in added) o.id],
      );
    case SwitchAngleCommand(:final clip, :final to):
      return _switchAngle(doc, clip, to);
    case CutCommand(:final atUs, :final to):
      return _cutAt(doc, atUs, to);
    case RollCommand(:final clip, :final edgeUs):
      return _roll(doc, clip, edgeUs);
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

/// A media file's length; an image's source time has no end.
int _mediaDuration(VideoDocument doc, String media) {
  final m = doc.mediaOf(media);
  if (m == null) return 0;
  return m.isImage ? 1 << 50 : m.durationUs;
}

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

/// The default length of an image slide.
const defaultImageUs = 5000000;

/// The largest output a storyboard is created at.
const _maxOutput = (3840, 2160);

/// A storyboard's document: [slides] as clips back to back on one video
/// track (images [imageUs] long, videos at their length with their sound on
/// a linked audio clip), the output the largest slide's size (capped at
/// 3840 x 2160, even), a black background.
VideoDocument freshStoryboardDocument(
  List<VideoMedia> slides, {
  int imageUs = defaultImageUs,
}) {
  var w = 0, h = 0;
  for (final m in slides) {
    final mw = m.widthPx ?? 0, mh = m.heightPx ?? 0;
    if (mw * mh > w * h) (w, h) = (mw, mh);
  }
  if (w <= 0 || h <= 0) (w, h) = (1920, 1080);
  final fit = math.min(1.0, math.min(_maxOutput.$1 / w, _maxOutput.$2 / h));
  final ow = math.max(16, _evenDown(w * fit));
  final oh = math.max(16, _evenDown(h * fit));
  final empty = VideoDocument(
    version: 2,
    kind: VideoDocumentKind.storyboard,
    media: const [],
    tracks: const [VideoTrack(id: 1, kind: MediaKind.video)],
    annotations: AnnotDocument(
      base: BaseImage(widthPx: ow, heightPx: oh, scale: 1),
      nextId: 2,
    ),
    camera: VideoCamera(base: PixelRect(0, 0, ow.toDouble(), oh.toDouble())),
    outputWidthPx: ow,
    outputHeightPx: oh,
    cursor: const CursorSettings(show: false),
    nextId: 2,
  );
  if (slides.isEmpty) return empty;
  final (doc, _) = applyVideoCommand(
    empty,
    AddMediaCommand(media: slides, imageUs: imageUs),
  );
  return doc;
}

int _slideLength(VideoMedia m, int imageUs) =>
    m.isImage ? imageUs : math.max(_minClipUs, m.durationUs);

/// The audio track a slide's own sound goes on: the first that is not the
/// voice track, made when there is none.
(VideoDocument, int) _slideAudioTrack(VideoDocument doc) {
  final t = doc.audioTracks.where((t) => t.role != AudioRole.voice).firstOrNull;
  if (t != null) return (doc, t.id);
  final id = doc.nextId;
  return (
    doc.copyWith(
      tracks: [
        ...doc.tracks,
        VideoTrack(id: id, kind: MediaKind.audio, role: AudioRole.system),
      ],
      nextId: id + 1,
    ),
    id,
  );
}

(VideoDocument, List<int>) _addMedia(VideoDocument doc, AddMediaCommand cmd) {
  if (cmd.media.isEmpty) throw _refused('no media');
  final imageUs = cmd.imageUs ?? defaultImageUs;
  if (imageUs < _minClipUs) throw _refused('image_us must be at least 1000');
  var d = doc;
  if (d.videoTracks.isEmpty) {
    final id = d.nextId;
    d = d.copyWith(
      tracks: [
        VideoTrack(id: id, kind: MediaKind.video),
        ...d.tracks,
      ],
      nextId: id + 1,
    );
  }
  final touched = <int>[];
  var index = cmd.atIndex ?? d.slides.length;
  if (index < 0 || index > d.slides.length) {
    throw _refused('at_index $index is out of range');
  }
  for (final given in cmd.media) {
    if (given.kind == MediaKind.audio) throw _refused('an audio slide');
    // A taken id becomes a new showing of that media.
    final m = d.mediaOf(given.id) == null
        ? given
        : given.copyWith(
            id: instanceId(d.media.map((e) => e.id), d.mediaOf(given.id)!.root),
            instanceOf: Change(d.mediaOf(given.id)!.root),
          );
    final slides = d.slides;
    final start = index < slides.length
        ? slides[index].startUs
        : d.videoTracks.first.endUs;
    final len = _slideLength(m, imageUs);
    final videoTrack = d.videoTracks.first.id;
    var audioTrack = -1;
    if (m.hasAudio) (d, audioTrack) = _slideAudioTrack(d);
    final clipId = d.nextId;
    final audioId = clipId + 1;
    final link = m.hasAudio ? clipId : null;
    // Make room: everything on the slide tracks from `start` moves on.
    d = _mapTracks(
      d,
      (t) => t.id != videoTrack && t.id != audioTrack
          ? t
          : t.copyWith(
              clips: [
                for (final c in t.clips)
                  c.startUs >= start ? c.copyWith(startUs: c.startUs + len) : c,
              ],
            ),
    );
    final audioStream = m.streams
        .where((s) => s.kind == MediaKind.audio)
        .firstOrNull;
    d = _mapTracks(d, (t) {
      if (t.id == videoTrack) {
        return t.copyWith(
          clips: [
            ...t.clips,
            VideoClip(
              id: clipId,
              media: m.id,
              startUs: start,
              sourceInUs: 0,
              sourceOutUs: len,
              link: link,
            ),
          ],
        );
      }
      if (t.id == audioTrack) {
        return t.copyWith(
          clips: [
            ...t.clips,
            VideoClip(
              id: audioId,
              media: m.id,
              stream: audioStream?.index,
              startUs: start,
              sourceInUs: 0,
              sourceOutUs: len,
              link: link,
            ),
          ],
        );
      }
      return t;
    });
    d = d.copyWith(
      media: [...d.media, m],
      nextId: clipId + (m.hasAudio ? 2 : 1),
    );
    touched.add(clipId);
    if (m.hasAudio) touched.add(audioId);
    index++;
  }
  d = _sorted(d);
  _checkOverlaps(d);
  return (d, touched);
}

(VideoDocument, List<int>) _reorder(
  VideoDocument doc,
  ReorderSlideCommand cmd,
) {
  final slides = [...doc.slides];
  final from = slides.indexWhere((c) => c.id == cmd.clip);
  if (from < 0) throw _refused('clip ${cmd.clip} is not a slide');
  final to = cmd.index.clamp(0, slides.length - 1);
  if (from == to) return (doc, const []);
  final moved = slides.removeAt(from);
  slides.insert(to, moved);
  // Back to back from where the first slide starts; linked clips follow.
  var at = doc.slides.first.startUs;
  final delta = <int, int>{};
  for (final c in slides) {
    delta[c.id] = at - c.startUs;
    at += c.durationUs;
  }
  final byLink = <int, int>{
    for (final c in slides)
      if (c.link != null) c.link!: delta[c.id]!,
  };
  final d = _mapClips(doc, (c) {
    final dv = delta[c.id] ?? (c.link == null ? null : byLink[c.link]);
    return dv == null ? c : c.copyWith(startUs: c.startUs + dv);
  });
  final sorted = _sorted(d);
  _checkOverlaps(sorted);
  return (sorted, [for (final c in slides) c.id]);
}

(VideoDocument, List<int>) _slideDuration(
  VideoDocument doc,
  SlideDurationCommand cmd,
) {
  final c = _clip(doc, cmd.clip);
  if (doc.mediaOf(c.media)?.isImage != true && !c.hold) {
    throw _refused('clip ${cmd.clip} is not an image or hold slide');
  }
  if (cmd.durationUs < _minClipUs) {
    throw _refused('duration_us must be at least 1000');
  }
  return _trim(
    doc,
    TrimCommand(
      clip: c.id,
      edge: ClipEdge.end,
      toUs: c.startUs + cmd.durationUs,
      ripple: true,
    ),
  );
}

/// Removes the range [fromUs, toUs) from the clips of [track], splitting
/// and trimming, never rippling.
VideoTrack _cut(VideoTrack track, int fromUs, int toUs, int Function() nextId) {
  final out = <VideoClip>[];
  for (final c in track.clips) {
    if (c.endUs <= fromUs || c.startUs >= toUs) {
      out.add(c);
      continue;
    }
    if (c.startUs < fromUs) {
      out.add(
        c.copyWith(
          sourceOutUs: c.sourceInUs + ((fromUs - c.startUs) * c.speed).round(),
        ),
      );
    }
    if (c.endUs > toUs) {
      out.add(
        c.copyWith(
          id: c.startUs < fromUs ? nextId() : c.id,
          startUs: toUs,
          sourceInUs: c.sourceInUs + ((toUs - c.startUs) * c.speed).round(),
          link: const Change(null),
        ),
      );
    }
  }
  return track.copyWith(
    clips: [
      for (final c in out)
        if (c.durationUs >= _minClipUs) c,
    ],
  );
}

(VideoDocument, List<int>) _placeVoice(
  VideoDocument doc,
  PlaceVoiceCommand cmd,
) {
  final m = cmd.media;
  if (m.durationUs <= 0) throw _refused('the take is empty');
  if (cmd.atUs < 0) throw _refused('at_us before 0');
  var d = doc;
  final existing = d.mediaOf(m.id);
  if (existing == null) {
    d = d.copyWith(media: [...d.media, m]);
  } else if (jsonEncode(existing.toJson()) != jsonEncode(m.toJson())) {
    throw _refused('media ${m.id} is another file');
  }
  var next = d.nextId;
  int take() => next++;
  var trackId = cmd.track;
  if (trackId != null) {
    final t = d.track(trackId);
    if (t == null || !t.isAudio) throw _refused('no audio track $trackId');
  } else if (d.voiceTrack case final t?) {
    trackId = t.id;
  } else {
    trackId = take();
    d = d.copyWith(
      tracks: [
        ...d.tracks,
        VideoTrack(id: trackId, kind: MediaKind.audio, role: AudioRole.voice),
      ],
    );
  }
  final from = cmd.atUs, to = cmd.atUs + m.durationUs;
  final clipId = take();
  final stream = m.streams.where((s) => s.kind == MediaKind.audio).firstOrNull;
  d = _mapTracks(d, (t) {
    if (t.id != trackId) return t;
    if (!cmd.overwrite &&
        t.clips.any((c) => c.startUs < to && c.endUs > from)) {
      throw _refused('the take overlaps a voice clip');
    }
    final cut = cmd.overwrite ? _cut(t, from, to, take) : t;
    return cut.copyWith(
      clips: [
        ...cut.clips,
        VideoClip(
          id: clipId,
          media: m.id,
          stream: stream?.index ?? 0,
          startUs: from,
          sourceInUs: 0,
          sourceOutUs: m.durationUs,
        ),
      ],
    );
  });
  d = _sorted(d.copyWith(nextId: next));
  _checkOverlaps(d);
  return (d, [clipId]);
}

/// The next free instance id of [root]: `<root>#<n>`, the smallest
/// `n >= 2` not taken (`showoff-timeline`'s `instance_id`).
String instanceId(Iterable<String> taken, String root) {
  final ids = taken.toSet();
  for (var n = 2; ; n++) {
    final id = '$root#$n';
    if (!ids.contains(id)) return id;
  }
}

(VideoDocument, List<int>) _narration(VideoDocument doc, NarrationTake take) {
  if (!doc.isStoryboard) throw _refused('narration is for storyboards');
  if (take.shown.isEmpty) throw _refused('the pass showed nothing');
  final shown = [...take.shown];
  for (final (i, s) in shown.indexed) {
    if (doc.mediaOf(s.media) == null) throw _refused('no media ${s.media}');
    if (s.toUs <= s.fromUs) throw _refused('a slide shown for no time');
    if (i > 0 && s.fromUs < shown[i - 1].toUs) {
      throw _refused('showings overlap');
    }
  }
  var next = doc.nextId;
  final media = [...doc.media];
  final objects = [...doc.annotations.objects];
  final seenRoots = <String>{};
  final used = <int, String>{}; // showing index -> media id
  for (final (i, s) in shown.indexed) {
    final m = doc.mediaOf(s.media)!;
    if (seenRoots.add(m.root)) {
      used[i] = s.media;
      continue;
    }
    final id = instanceId(media.map((e) => e.id), m.root);
    media.add(m.copyWith(id: id, instanceOf: Change(m.root)));
    used[i] = id;
    // What the media had before the pass comes along to the new showing.
    for (final o in doc.annotationsOn(s.media).toList()) {
      final json = o.toJson()
        ..['id'] = next++
        ..['media'] = id;
      objects.add(AnnotObject.fromJson(json));
    }
  }
  final firstVideo = doc.videoTracks.firstOrNull?.id;
  final clipsBy = <int, List<VideoClip>>{
    for (final t in doc.tracks) t.id: <VideoClip>[],
  };
  var tracks = [...doc.tracks];
  int videoTrack;
  if (firstVideo == null) {
    videoTrack = next++;
    tracks = [VideoTrack(id: videoTrack, kind: MediaKind.video), ...tracks];
    clipsBy[videoTrack] = [];
  } else {
    videoTrack = firstVideo;
  }
  int slideAudioTrack() {
    final t = tracks.where((t) => t.isAudio && t.role == null).firstOrNull;
    if (t != null) return t.id;
    final id = next++;
    tracks = [...tracks, VideoTrack(id: id, kind: MediaKind.audio)];
    clipsBy[id] = [];
    return id;
  }

  VideoClip? planned(String mediaId) =>
      doc.slides.where((c) => c.media == mediaId).firstOrNull;
  final touched = <int>[];
  for (final (i, s) in shown.indexed) {
    final m = doc.mediaOf(s.media)!;
    final plan = planned(s.media) ?? planned(m.root);
    final len = s.toUs - s.fromUs;
    final id = next++;
    touched.add(id);
    final plays = m.isImage
        ? len
        : math.max(0, math.min(len, m.durationUs - s.sourceInUs));
    if (m.isImage || plays > 0) {
      final audio = !m.isImage && m.hasAudio;
      clipsBy[videoTrack]!.add(
        VideoClip(
          id: id,
          media: used[i]!,
          startUs: s.fromUs,
          sourceInUs: s.sourceInUs,
          sourceOutUs: s.sourceInUs + plays,
          gainDb: plan?.gainDb ?? 0,
          link: audio ? id : null,
          notes: plan?.notes,
          fill: plan?.fill ?? false,
        ),
      );
      if (audio) {
        final track = slideAudioTrack();
        for (final st in m.streams.where((x) => x.kind == MediaKind.audio)) {
          clipsBy[track]!.add(
            VideoClip(
              id: next++,
              media: used[i]!,
              stream: st.index,
              startUs: s.fromUs,
              sourceInUs: s.sourceInUs,
              sourceOutUs: s.sourceInUs + plays,
              link: id,
            ),
          );
        }
      }
    }
    if (!m.isImage && plays < len) {
      // The rest holds the last frame; source time runs on.
      clipsBy[videoTrack]!.add(
        VideoClip(
          id: plays > 0 ? next++ : id,
          media: used[i]!,
          startUs: s.fromUs + plays,
          sourceInUs: s.sourceInUs + plays,
          sourceOutUs: s.sourceInUs + len,
          hold: true,
          notes: plays > 0 ? null : plan?.notes,
          fill: plan?.fill ?? false,
        ),
      );
    }
  }
  final voice = take.voice;
  if (voice != null) {
    if (!media.any((m) => m.id == voice.id)) media.add(voice);
    var track = tracks
        .where((t) => t.isAudio && t.role == AudioRole.voice)
        .firstOrNull
        ?.id;
    if (track == null) {
      track = next++;
      tracks = [
        ...tracks,
        VideoTrack(id: track, kind: MediaKind.audio, role: AudioRole.voice),
      ];
      clipsBy[track] = [];
    }
    final head = math.max(0, -take.voiceOffsetUs);
    if (head < voice.durationUs) {
      clipsBy[track]!.add(
        VideoClip(
          id: next++,
          media: voice.id,
          stream:
              voice.streams
                  .where((x) => x.kind == MediaKind.audio)
                  .firstOrNull
                  ?.index ??
              0,
          startUs: math.max(0, take.voiceOffsetUs),
          sourceInUs: head,
          sourceOutUs: voice.durationUs,
        ),
      );
    }
  }
  // Live annotations go to the showing of their media holding their in
  // point (else the last starting before it, else the first), in its
  // source time, out clamped to its end.
  for (final a in take.annotations) {
    final mine = [
      for (final (i, s) in shown.indexed)
        if (s.media == a.media) i,
    ];
    if (mine.isEmpty) continue;
    final i =
        mine
            .where((i) => a.inUs >= shown[i].fromUs && a.inUs < shown[i].toUs)
            .firstOrNull ??
        mine.where((i) => shown[i].fromUs <= a.inUs).lastOrNull ??
        mine.first;
    final s = shown[i];
    int src(int t) => s.sourceInUs + (t - s.fromUs);
    final inUs = src(a.inUs.clamp(s.fromUs, s.toUs));
    final outUs = src(a.outUs.clamp(s.fromUs, s.toUs));
    final json = a.object.toJson()
      ..['id'] = next++
      ..['media'] = used[i]
      ..['in_us'] = inUs
      ..['out_us'] = math.max(outUs, inUs + 1);
    objects.add(AnnotObject.fromJson(json));
  }
  final d = doc.copyWith(
    media: media,
    tracks: [for (final t in tracks) t.copyWith(clips: clipsBy[t.id] ?? [])],
    annotations: doc.annotations.copyWith(objects: objects, nextId: next),
    nextId: next,
  );
  return (_sorted(d), touched);
}
