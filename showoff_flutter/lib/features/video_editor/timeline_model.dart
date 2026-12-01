import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

/// Lookups on the video document the editor needs (wave 20261130221546,
/// "The document"). Times are microseconds: timeline time is the output's,
/// source time the primary recording's. Annotation in and out points, every
/// keyframe and the markers are in source time, so they are placed on the
/// timeline through [TimeMap].

/// The eased fraction of [ease] for a linear fraction [t] (0 to 1).
double easeApply(Ease ease, double t) => switch (ease) {
  Ease.linear => t,
  Ease.hold => 0,
  // As `showoff-annot`'s `Ease::apply` (cubic).
  Ease.easeIn => t * t * t,
  Ease.easeOut => 1 - math.pow(1 - t, 3).toDouble(),
  Ease.easeInOut =>
    t < 0.5 ? 4 * t * t * t : 1 - math.pow(-2 * t + 2, 3).toDouble() / 2,
};

/// The name of [ease] as shown.
String easeLabel(Ease ease) => switch (ease) {
  Ease.linear => 'Linear',
  Ease.hold => 'Hold',
  Ease.easeIn => 'Ease in',
  Ease.easeOut => 'Ease out',
  Ease.easeInOut => 'Ease in and out',
};

/// [a] moved towards [b] by [t].
PixelRect lerpRect(PixelRect a, PixelRect b, double t) => PixelRect(
  a.x + (b.x - a.x) * t,
  a.y + (b.y - a.y) * t,
  a.w + (b.w - a.w) * t,
  a.h + (b.h - a.h) * t,
);

/// [r] rounded to whole pixels.
PixelRect roundRect(PixelRect r) => PixelRect(
  r.x.roundToDouble(),
  r.y.roundToDouble(),
  r.w.roundToDouble(),
  r.h.roundToDouble(),
);

/// The resting value of each animatable annotation property.
const annotPropRest = {
  AnnotProp.x: 0.0,
  AnnotProp.y: 0.0,
  AnnotProp.scale: 1.0,
  AnnotProp.rotation: 0.0,
  AnnotProp.opacity: 1.0,
};

/// The name of an annotation property as shown.
String propLabel(String prop) => switch (prop) {
  AnnotProp.x => 'X offset',
  AnnotProp.y => 'Y offset',
  AnnotProp.scale => 'Scale',
  AnnotProp.rotation => 'Rotation',
  AnnotProp.opacity => 'Opacity',
  _ => prop,
};

/// The value of a property keyed by [keys] at source time [t], or [rest]
/// when it has no keys.
double keyValueAt(List<VideoKey> keys, int t, double rest) {
  if (keys.isEmpty) return rest;
  final sorted = [...keys]..sort((a, b) => a.tUs.compareTo(b.tUs));
  if (t <= sorted.first.tUs) return sorted.first.value;
  if (t >= sorted.last.tUs) return sorted.last.value;
  for (var i = 0; i < sorted.length - 1; i++) {
    final a = sorted[i], b = sorted[i + 1];
    if (t >= a.tUs && t < b.tUs) {
      final f = (t - a.tUs) / (b.tUs - a.tUs);
      return a.value + (b.value - a.value) * easeApply(a.ease, f);
    }
  }
  return sorted.last.value;
}

/// The name of an annotation as the timeline shows it: its text, or its
/// kind.
String annotLabel(AnnotObject o) {
  final shape = o.shape;
  final text = switch (shape) {
    TextShape(:final text) || CalloutShape(:final text) => text,
    _ => '',
  };
  if (text.trim().isNotEmpty) return text.trim().split('\n').first;
  return switch (shape.kind) {
    'freehand' => 'Pen',
    'step' => 'Step',
    '' => 'Object',
    final k => '${k[0].toUpperCase()}${k.substring(1)}',
  };
}

/// Every key time of [o], once each, in order (source time).
List<int> annotKeyTimes(AnnotObject o) {
  final s = <int>{
    for (final list in o.keys.values)
      for (final k in list) k.tUs,
  };
  return s.toList()..sort();
}

/// [c]'s source time at timeline time [t].
int clipSourceAt(VideoClip c, int t) =>
    c.sourceInUs + ((t - c.startUs) * c.speed).round();

/// The timeline time at which [c] shows source time [s], or null.
int? clipTimelineAt(VideoClip c, int s) {
  if (s < c.sourceInUs || s >= c.sourceOutUs) return null;
  return c.startUs + ((s - c.sourceInUs) / c.speed).round();
}

/// Maps between timeline and source time through one media's clips on the
/// main video track (the primary recording's, or a slide's). An identity
/// map stands for timeline time itself (a storyboard's camera keys and
/// markers).
@immutable
class TimeMap {
  /// Creates the map over [clips] (sorted by start).
  const TimeMap(this.clips) : identity = false;

  /// The map of timeline time to itself.
  const TimeMap.identity() : clips = const [], identity = true;

  /// The media's clips, by start.
  final List<VideoClip> clips;

  /// Whether this maps timeline time to itself.
  final bool identity;

  /// The source time shown at timeline time [t]: the clip under [t], or the
  /// nearest edge in a gap.
  int toSource(int t) {
    if (identity || clips.isEmpty) return t;
    VideoClip? before;
    for (final c in clips) {
      if (t >= c.startUs && t < c.endUs) return clipSourceAt(c, t);
      if (c.startUs > t) {
        return before == null ? c.sourceInUs : before.sourceOutUs;
      }
      before = c;
    }
    return clips.last.sourceOutUs;
  }

  /// Whether timeline time [t] shows the media.
  bool covers(int t) =>
      identity || clips.any((c) => t >= c.startUs && t < c.endUs);

  /// Every timeline time at which source time [s] shows (none when cut
  /// away, several when repeated).
  List<int> toTimeline(int s) =>
      identity ? [s] : [for (final c in clips) ?clipTimelineAt(c, s)];

  /// The first timeline time showing [s], or the nearest one that shows
  /// something close after it.
  int? firstTimeline(int s) {
    final all = toTimeline(s);
    if (all.isNotEmpty) return all.first;
    for (final c in clips) {
      if (c.sourceInUs >= s) return c.startUs;
    }
    return null;
  }

  /// The timeline spans that show source time [sIn] to [sOut] (null for the
  /// start or the end of the media).
  List<(int, int)> spans(int? sIn, int? sOut) {
    if (identity) return [(sIn ?? 0, sOut ?? 1 << 50)];
    final out = <(int, int)>[];
    for (final c in clips) {
      final a = math.max(sIn ?? c.sourceInUs, c.sourceInUs);
      final b = math.min(sOut ?? c.sourceOutUs, c.sourceOutUs);
      if (b <= a) continue;
      out.add((
        c.startUs + ((a - c.sourceInUs) / c.speed).round(),
        c.startUs + ((b - c.sourceInUs) / c.speed).round(),
      ));
    }
    return out;
  }
}

/// The editor's lookups on the document.
extension VideoDocumentLookups on VideoDocument {
  /// The frame's width and height: the primary video's, or a storyboard's
  /// output. Camera rectangles are in its pixels.
  (int, int) get sourceSize {
    if (isStoryboard || primary == null) return (outputWidthPx, outputHeightPx);
    final m = primaryMedia;
    return (
      m?.widthPx ?? annotations.base.widthPx,
      m?.heightPx ?? annotations.base.heightPx,
    );
  }

  /// The frame, in its own pixels (the primary video's, or the output).
  PixelRect get sourceRect {
    final (w, h) = sourceSize;
    return PixelRect(0, 0, w.toDouble(), h.toDouble());
  }

  /// Where media [id]'s picture lands in the frame: the primary fills it;
  /// any other picture is fitted inside it, centred (with [fill], cropped
  /// to fill it).
  PixelRect mediaRect(String id, {bool fill = false}) {
    final frame = sourceRect;
    final m = mediaOf(id);
    if (id == primary || m == null) return frame;
    final w = (m.widthPx ?? frame.w.round()).toDouble();
    final h = (m.heightPx ?? frame.h.round()).toDouble();
    if (w <= 0 || h <= 0) return frame;
    final sx = frame.w / w, sy = frame.h / h;
    final s = fill ? math.max(sx, sy) : math.min(sx, sy);
    return PixelRect(
      frame.x + (frame.w - w * s) / 2,
      frame.y + (frame.h - h * s) / 2,
      w * s,
      h * s,
    );
  }

  /// Media [id]'s picture size, pixels (annotations on it use these).
  PixelRect mediaPixels(String id) {
    final m = mediaOf(id);
    if (id == primary || m == null) return sourceRect;
    return PixelRect(
      0,
      0,
      (m.widthPx ?? outputWidthPx).toDouble(),
      (m.heightPx ?? outputHeightPx).toDouble(),
    );
  }

  /// The track holding the primary recording's picture (a storyboard's
  /// slides).
  VideoTrack? get primaryVideo =>
      videoTracks
          .where((t) => t.clips.any((c) => c.media == primary))
          .firstOrNull ??
      videoTracks.firstOrNull;

  /// Timeline to source time and back for media [id], through its clips on
  /// the main video track.
  TimeMap timeMapOf(String? id) => TimeMap(
    [
      for (final c in primaryVideo?.clips ?? const <VideoClip>[])
        if (c.media == id) c,
    ]..sort((a, b) => a.startUs.compareTo(b.startUs)),
  );

  /// Timeline to the primary's source time and back.
  TimeMap get timeMap => timeMapOf(primary);

  /// The time camera keys and markers are in: the primary's source time,
  /// or timeline time in a storyboard.
  TimeMap get cameraMap =>
      isStoryboard || primary == null ? const TimeMap.identity() : timeMap;

  /// The media annotation [o] sits on.
  String? mediaOfAnnot(AnnotObject o) => o.media ?? primary;

  /// Timeline to [o]'s media's source time and back.
  TimeMap annotMap(AnnotObject o) => timeMapOf(mediaOfAnnot(o));

  /// The clip of the main video track under timeline time [t] (the one
  /// ending there when [t] is the end).
  VideoClip? mainClipAt(int t) {
    final clips = primaryVideo?.clips ?? const <VideoClip>[];
    for (final c in clips) {
      if (t >= c.startUs && t < c.endUs) return c;
    }
    for (final c in clips) {
      if (t == c.endUs && t >= durationUs) return c;
    }
    return null;
  }

  /// The name of media [id] as shown.
  String mediaLabel(String id) {
    final m = mediaOf(id);
    if (m == null) return id;
    final name = m.originalName ?? mediaOf(m.root)?.originalName;
    if (name != null && name.isNotEmpty) return name;
    final path = m.path.split('/').last;
    return path.isEmpty ? id : path;
  }

  /// The clips linked with [id], itself included.
  List<VideoClip> linkedWith(int id) {
    final c = clip(id);
    if (c == null) return const [];
    if (c.link == null) return [c];
    return clips.where((o) => o.link == c.link).toList();
  }

  /// Camera keys by time.
  List<CameraKey> get cameraKeys =>
      [...camera.keys]..sort((a, b) => a.tUs.compareTo(b.tUs));

  /// The camera view at source time [s].
  PixelRect cameraAt(int s) {
    final keys = cameraKeys;
    if (keys.isEmpty) return camera.base;
    if (s <= keys.first.tUs) return keys.first.rect;
    if (s >= keys.last.tUs) return keys.last.rect;
    for (var i = 0; i < keys.length - 1; i++) {
      final a = keys[i], b = keys[i + 1];
      if (s >= a.tUs && s < b.tUs) {
        return lerpRect(
          a.rect,
          b.rect,
          easeApply(a.ease, (s - a.tUs) / (b.tUs - a.tUs)),
        );
      }
    }
    return keys.last.rect;
  }

  /// The camera key at source time [s], within [slackUs].
  CameraKey? cameraKeyAt(int s, {int slackUs = 0}) {
    CameraKey? best;
    for (final k in camera.keys) {
      final d = (k.tUs - s).abs();
      if (d <= slackUs && (best == null || d < (best.tUs - s).abs())) best = k;
    }
    return best;
  }

  /// The timeline times of every clip edge and marker, for jumping between
  /// edits.
  List<int> get editPoints {
    final map = cameraMap;
    final s = <int>{0};
    for (final c in clips) {
      s
        ..add(c.startUs)
        ..add(c.endUs);
    }
    for (final m in markers) {
      s.addAll(map.toTimeline(m.tUs));
    }
    return s.toList()..sort();
  }

  /// The annotation [id].
  AnnotObject? annotation(int id) => annotations.object(id);

  /// The cuts of the program (a show's main video track): each pair of
  /// clips that touch, in order. A roll moves the edge between them.
  List<ProgramCut> get programCuts {
    final clips = [...?primaryVideo?.clips]
      ..sort((a, b) => a.startUs.compareTo(b.startUs));
    return [
      for (var i = 0; i + 1 < clips.length; i++)
        if (clips[i].endUs == clips[i + 1].startUs)
          ProgramCut(clips[i], clips[i + 1]),
    ];
  }

  /// The program cut nearest timeline time [t], or null without one.
  ProgramCut? nearestCut(int t) {
    ProgramCut? best;
    for (final c in programCuts) {
      if (best == null || (c.atUs - t).abs() < (best.atUs - t).abs()) {
        best = c;
      }
    }
    return best;
  }
}

/// A cut on the program: [left] ends where [right] starts.
@immutable
class ProgramCut {
  /// Creates the cut.
  const ProgramCut(this.left, this.right);

  /// The clip before the cut.
  final VideoClip left;

  /// The clip after it.
  final VideoClip right;

  /// Where it is, timeline time.
  int get atUs => left.endUs;

  /// [edgeUs] kept inside both clips, at least [minUs] from their far ends,
  /// so a roll never swallows a clip.
  int clampRoll(int edgeUs, {int minUs = 1000}) {
    final lo = left.startUs + minUs, hi = right.endUs - minUs;
    if (hi < lo) return atUs;
    return edgeUs.clamp(lo, hi).toInt();
  }
}
