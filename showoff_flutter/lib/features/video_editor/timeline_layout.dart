import 'dart:math' as math;

import 'package:flutter/widgets.dart';

import 'package:showoff_core_api/showoff_core_api.dart';

import 'timeline_model.dart';

/// `m:ss.cc` (hundredths); with hours when long.
String formatTimecode(int us, {bool hundredths = true}) {
  final neg = us < 0;
  var t = us.abs();
  final h = t ~/ 3600000000;
  t -= h * 3600000000;
  final m = t ~/ 60000000;
  t -= m * 60000000;
  final s = t ~/ 1000000;
  t -= s * 1000000;
  final cs = t ~/ 10000;
  final mm = h > 0 ? m.toString().padLeft(2, '0') : '$m';
  final body =
      '${h > 0 ? '$h:' : ''}$mm:${s.toString().padLeft(2, '0')}'
      '${hundredths ? '.${cs.toString().padLeft(2, '0')}' : ''}';
  return neg ? '-$body' : body;
}

/// The name of track [t].
String trackLabel(VideoTrack t) => switch ((t.isAudio, t.role)) {
  (true, AudioRole.system) => 'System audio',
  (true, AudioRole.mic) => 'Microphone',
  (true, AudioRole.voice) => 'Voice',
  (true, null) => 'Audio',
  _ => 'Video',
};

/// What a row of the timeline holds.
enum RowKind {
  /// A video track.
  video,

  /// The annotations.
  annotations,

  /// The camera keys.
  camera,

  /// An audio track.
  audio,
}

/// One row of the timeline below the ruler.
@immutable
class TimelineRow {
  /// Creates the row.
  const TimelineRow({
    required this.kind,
    required this.top,
    required this.height,
    required this.label,
    this.track,
  });

  /// What it holds.
  final RowKind kind;

  /// Its top, below the ruler, in the timeline's coordinates.
  final double top;

  /// Its height.
  final double height;

  /// Its name in the header.
  final String label;

  /// The track it shows (video and audio rows). Null for the voice row
  /// before the first take.
  final VideoTrack? track;

  /// Whether this is the voice row (a voice track, or its place).
  bool get isVoice =>
      kind == RowKind.audio &&
      (track == null || track!.role == AudioRole.voice);

  /// Its bottom.
  double get bottom => top + height;
}

/// Which edge of a span a pointer is on.
enum SpanPart {
  /// The start (a trim handle, an in point).
  start,

  /// The end.
  end,

  /// The body.
  body,
}

/// What is under a point of the timeline.
sealed class TimelineHit {
  const TimelineHit();
}

/// The ruler, at timeline time [tUs].
final class RulerHit extends TimelineHit {
  /// Creates the hit.
  const RulerHit(this.tUs);

  /// Timeline time.
  final int tUs;
}

/// A marker flag on the ruler.
final class MarkerHit extends TimelineHit {
  /// Creates the hit.
  const MarkerHit(this.marker, this.tUs);

  /// The marker.
  final VideoMarker marker;

  /// Where it shows on the timeline.
  final int tUs;
}

/// A clip.
final class ClipHit extends TimelineHit {
  /// Creates the hit.
  const ClipHit(this.clip, this.part, this.tUs);

  /// The clip.
  final VideoClip clip;

  /// Which part.
  final SpanPart part;

  /// Timeline time under the pointer.
  final int tUs;
}

/// An annotation bar.
final class AnnotHit extends TimelineHit {
  /// Creates the hit.
  const AnnotHit(this.annot, this.part, this.tUs, {this.keyUs});

  /// The annotation.
  final AnnotObject annot;

  /// Which part.
  final SpanPart part;

  /// Timeline time under the pointer.
  final int tUs;

  /// The key (source time) under the pointer, if one is.
  final int? keyUs;
}

/// A camera key diamond.
final class CameraKeyHit extends TimelineHit {
  /// Creates the hit.
  const CameraKeyHit(this.key, this.tUs);

  /// The key.
  final CameraKey key;

  /// Where it shows on the timeline.
  final int tUs;
}

/// A cut line on a show's program track (dragging it rolls the edit).
final class CutHit extends TimelineHit {
  /// Creates the hit.
  const CutHit(this.cut, this.tUs);

  /// The cut.
  final ProgramCut cut;

  /// Timeline time under the pointer.
  final int tUs;
}

/// A row's header.
final class HeaderHit extends TimelineHit {
  /// Creates the hit.
  const HeaderHit(this.row, {this.mute = false});

  /// The row.
  final TimelineRow row;

  /// On the mute button.
  final bool mute;
}

/// Nothing but the row, at timeline time [tUs].
final class EmptyHit extends TimelineHit {
  /// Creates the hit.
  const EmptyHit(this.tUs, this.row);

  /// Timeline time.
  final int tUs;

  /// The row, or null below the last.
  final TimelineRow? row;
}

/// A placed annotation segment: one timeline span of one annotation, on a
/// sub-row of the annotation lane.
@immutable
class AnnotSegment {
  /// Creates the segment.
  const AnnotSegment(this.annot, this.startUs, this.endUs, this.slot);

  /// The annotation.
  final AnnotObject annot;

  /// Timeline start.
  final int startUs;

  /// Timeline end.
  final int endUs;

  /// Its sub-row.
  final int slot;
}

/// Where everything on the timeline is: rows, the time scale, and hit
/// testing. Built for each paint from the document and the view state.
class TimelineLayout {
  /// Lays the timeline out.
  TimelineLayout({
    required this.doc,
    required this.width,
    required this.pxPerSecond,
    required this.scrollUs,
    this.advanced = false,
    this.cuts = false,
  }) {
    _build();
  }

  /// Whether the program track's cut lines are drawn and draggable (a
  /// show).
  final bool cuts;

  /// The program's cuts (empty unless [cuts]).
  late final List<ProgramCut> programCuts = cuts
      ? doc.programCuts
      : const <ProgramCut>[];

  /// The row of the program track (the main video track).
  TimelineRow? get programRow {
    final p = doc.primaryVideo;
    return rows
        .where((r) => r.kind == RowKind.video && r.track?.id == p?.id)
        .firstOrNull;
  }

  /// Width of the track headers.
  static const header = 116.0;

  /// Height of the ruler.
  static const ruler = 24.0;

  /// Height of a video row.
  static const videoHeight = 54.0;

  /// Height of an audio row.
  static const audioHeight = 40.0;

  /// Height of the camera row.
  static const cameraHeight = 22.0;

  /// Height of one annotation sub-row.
  static const annotSlot = 18.0;

  /// How far from an edge a pointer still grabs it.
  static const edgeReach = 6.0;

  /// The document.
  final VideoDocument doc;

  /// The timeline's width, headers included.
  final double width;

  /// The zoom.
  final double pxPerSecond;

  /// Timeline time at the left of the lanes.
  final int scrollUs;

  /// Every track, or the simple set.
  final bool advanced;

  /// The rows, top to bottom.
  final rows = <TimelineRow>[];

  /// The annotation lane's segments.
  final segments = <AnnotSegment>[];

  late final TimeMap _cameraMap = doc.cameraMap;

  /// Timeline to the time of camera keys and markers and back.
  TimeMap get cameraMap => _cameraMap;

  final _annotMaps = <String?, TimeMap>{};

  /// Timeline to [o]'s media's source time and back.
  TimeMap annotMap(AnnotObject o) =>
      _annotMaps.putIfAbsent(doc.mediaOfAnnot(o), () => doc.annotMap(o));

  /// Total height of the rows, ruler included.
  double get height => ruler + (rows.isEmpty ? 0 : rows.last.bottom);

  void _build() {
    var y = 0.0;
    void add(RowKind kind, double h, String label, [VideoTrack? t]) {
      rows.add(
        TimelineRow(kind: kind, top: y, height: h, label: label, track: t),
      );
      y += h;
    }

    final videos = advanced ? doc.videoTracks.toList() : [?doc.primaryVideo];
    for (final (i, t) in videos.indexed) {
      add(
        RowKind.video,
        videoHeight,
        videos.length > 1 ? 'Video ${i + 1}' : 'Video',
        t,
      );
    }
    _placeSegments();
    final slots = segments.fold(0, (m, s) => math.max(m, s.slot + 1));
    add(
      RowKind.annotations,
      math.max(1, math.min(slots, 6)) * annotSlot + 4,
      'Annotations',
    );
    add(RowKind.camera, cameraHeight, 'Camera');
    final seen = <String>{};
    for (final t in doc.audioTracks) {
      if (!advanced && !seen.add(t.role?.name ?? '${t.id}')) continue;
      add(RowKind.audio, audioHeight, trackLabel(t), t);
    }
    // The voice lane is always there, so a take has somewhere to go.
    if (doc.voiceTrack == null) add(RowKind.audio, audioHeight, 'Voice');
  }

  /// The voice row.
  TimelineRow? get voiceRow => rows.where((r) => r.isVoice).firstOrNull;

  void _placeSegments() {
    final ends = <int>[];
    final all = <(AnnotObject, int, int)>[
      for (final a in doc.annotations.objects)
        for (final (s, e) in annotMap(a).spans(a.inUs, a.outUs)) (a, s, e),
    ]..sort((a, b) => a.$2.compareTo(b.$2));
    for (final (a, s, e) in all) {
      var slot = ends.indexWhere((end) => end <= s);
      if (slot < 0) {
        slot = ends.length;
        ends.add(e);
      } else {
        ends[slot] = e;
      }
      segments.add(AnnotSegment(a, s, e, math.min(slot, 5)));
    }
  }

  /// Width of the lanes.
  double get lanesWidth => math.max(0, width - header);

  /// The view x of timeline time [t].
  double x(int t) => header + (t - scrollUs) / 1e6 * pxPerSecond;

  /// The timeline time at view x [dx].
  int tAt(double dx) => scrollUs + ((dx - header) / pxPerSecond * 1e6).round();

  /// Microseconds per view point.
  double get usPerPx => 1e6 / pxPerSecond;

  /// The timeline time at the right edge.
  int get endVisibleUs => tAt(width);

  /// The row at view y [dy] (in the timeline's coordinates), or null.
  TimelineRow? rowAt(double dy) {
    final y = dy - ruler;
    for (final r in rows) {
      if (y >= r.top && y < r.bottom) return r;
    }
    return null;
  }

  /// The first row of [kind].
  TimelineRow? row(RowKind kind) =>
      rows.where((r) => r.kind == kind).firstOrNull;

  /// The view rectangle of [clip] in [row].
  Rect clipRect(TimelineRow row, VideoClip clip) => Rect.fromLTRB(
    x(clip.startUs),
    ruler + row.top + 2,
    x(clip.endUs),
    ruler + row.bottom - 2,
  );

  /// The view rectangle of [s] in the annotation row.
  Rect segmentRect(AnnotSegment s) {
    final r = row(RowKind.annotations)!;
    final top = ruler + r.top + 2 + s.slot * annotSlot;
    return Rect.fromLTRB(x(s.startUs), top, x(s.endUs), top + annotSlot - 2);
  }

  /// Where markers show on the timeline.
  Iterable<(VideoMarker, int)> get markerTimes sync* {
    for (final m in doc.markers) {
      for (final t in _cameraMap.toTimeline(m.tUs)) {
        yield (m, t);
      }
    }
  }

  /// Where camera keys show on the timeline.
  Iterable<(CameraKey, int)> get cameraKeyTimes sync* {
    for (final k in doc.camera.keys) {
      final ts = _cameraMap.toTimeline(k.tUs);
      if (ts.isEmpty) continue;
      for (final t in ts) {
        yield (k, t);
      }
    }
  }

  /// What is at [p] (timeline coordinates).
  TimelineHit hitAt(Offset p) {
    final t = tAt(p.dx);
    if (p.dy < ruler) {
      for (final (m, mt) in markerTimes) {
        if ((x(mt) - p.dx).abs() <= 5) return MarkerHit(m, mt);
      }
      return RulerHit(math.max(0, t));
    }
    final row = rowAt(p.dy);
    if (row == null) return EmptyHit(t, null);
    if (p.dx < header) {
      final mute =
          row.track != null &&
          Rect.fromLTWH(header - 30, ruler + row.top + 4, 24, 18).contains(p);
      return HeaderHit(row, mute: mute);
    }
    switch (row.kind) {
      case RowKind.video || RowKind.audio:
        if (cuts && row.kind == RowKind.video && row == programRow) {
          // Cut lines before trim handles: on a show's program the edge
          // between two clips rolls.
          ProgramCut? best;
          var bestD = edgeReach;
          for (final c in programCuts) {
            final d = (x(c.atUs) - p.dx).abs();
            if (d <= bestD) {
              bestD = d;
              best = c;
            }
          }
          if (best != null) return CutHit(best, t);
        }
        for (final c in row.track?.clips ?? const <VideoClip>[]) {
          final r = clipRect(row, c);
          if (!r.inflate(1).contains(p)) continue;
          final reach = math.min(edgeReach, r.width / 3);
          final part = p.dx - r.left <= reach
              ? SpanPart.start
              : r.right - p.dx <= reach
              ? SpanPart.end
              : SpanPart.body;
          return ClipHit(c, part, t);
        }
      case RowKind.annotations:
        for (final s in segments.reversed) {
          final r = segmentRect(s);
          if (!r.inflate(1).contains(p)) continue;
          // Edges first (a key often sits on an in or out point), then keys.
          final reach = math.min(4.0, r.width / 4);
          if (p.dx - r.left <= reach) {
            return AnnotHit(s.annot, SpanPart.start, t);
          }
          if (r.right - p.dx <= reach) {
            return AnnotHit(s.annot, SpanPart.end, t);
          }
          for (final k in annotKeyTimes(s.annot)) {
            for (final kt in annotMap(s.annot).toTimeline(k)) {
              if ((x(kt) - p.dx).abs() <= 4) {
                return AnnotHit(s.annot, SpanPart.body, t, keyUs: k);
              }
            }
          }
          return AnnotHit(s.annot, SpanPart.body, t);
        }
      case RowKind.camera:
        CameraKeyHit? best;
        var bestD = 7.0;
        for (final (k, kt) in cameraKeyTimes) {
          final d = (x(kt) - p.dx).abs();
          if (d <= bestD) {
            bestD = d;
            best = CameraKeyHit(k, kt);
          }
        }
        if (best != null) return best;
    }
    return EmptyHit(t, row);
  }

  /// A tick step (seconds) for the ruler at this zoom.
  double get tickSeconds {
    const steps = [
      0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, //
      300.0, 600.0,
    ];
    for (final s in steps) {
      if (s * pxPerSecond >= 72) return s;
    }
    return steps.last;
  }
}
