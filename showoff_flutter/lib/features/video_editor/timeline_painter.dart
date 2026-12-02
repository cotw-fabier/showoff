import 'dart:math' as math;

import 'package:flutter/widgets.dart';

import '../../ui/theme.dart';

import 'package:showoff_core_api/showoff_core_api.dart';

import 'timeline_layout.dart';
import 'timeline_model.dart';

/// What the timeline highlights.
@immutable
class TimelineSelection {
  /// Creates the selection.
  const TimelineSelection({
    this.clips = const {},
    this.annot,
    this.cameraKeyUs,
    this.annotKeyUs,
  });

  /// Selected clips.
  final Set<int> clips;

  /// The selected annotation.
  final int? annot;

  /// The selected camera key (source time).
  final int? cameraKeyUs;

  /// The selected annotation key (source time).
  final int? annotKeyUs;
}

/// Paints the ruler, the rows, clips, waveforms, annotation bars, camera
/// keys, markers and the playhead. Filmstrip frames are widgets above it.
class TimelinePainter extends CustomPainter {
  /// Creates the painter.
  TimelinePainter({
    required this.layout,
    required this.colors,
    required this.playheadUs,
    required this.selection,
    this.peaks = const {},
    this.ghost,
    this.cutAt,
    this.filmstrip = false,
    this.rangeInUs,
    this.rangeOutUs,
    this.take,
    this.clipLabel,
    this.angleColor,
    this.angleNumber,
    this.activeCutUs,
  });

  /// The name a program clip shows (a show's scene label), or null.
  final String? Function(VideoClip clip)? clipLabel;

  /// The colour of a program clip's angle (a show), or null for the
  /// default.
  final Color? Function(VideoClip clip)? angleColor;

  /// The number of a program clip's angle (a show), or null.
  final int? Function(VideoClip clip)? angleNumber;

  /// The cut being rolled or nearest a roll key, drawn lit.
  final int? activeCutUs;

  /// The voiceover range's in point (`I` with nothing selected).
  final int? rangeInUs;

  /// The voiceover range's out point.
  final int? rangeOutUs;

  /// A take being recorded: from its start to the playhead.
  final (int, int)? take;

  /// Whether filmstrip frames sit under the video clips (drawn by widgets
  /// below this painter, which then leaves the background clear).
  final bool filmstrip;

  /// Where everything is.
  final TimelineLayout layout;

  /// The theme's colours.
  final ShowOffColors colors;

  /// The playhead, timeline time.
  final int playheadUs;

  /// What is selected.
  final TimelineSelection selection;

  /// Waveform peaks by audio track id, over the timeline's length.
  final Map<int, List<double>> peaks;

  /// A drag's preview: a rectangle outline.
  final Rect? ghost;

  /// A split line preview.
  final int? cutAt;

  static const _videoColor = ShowOffTimeline.video;
  static const _audioColor = ShowOffTimeline.audio;
  static const _slideColor = ShowOffTimeline.slide;
  static const _annotColor = ShowOffTimeline.annotation;
  static const _clipText = ShowOffTimeline.label;

  @override
  void paint(Canvas canvas, Size size) {
    final l = layout;
    if (!filmstrip) {
      canvas.drawRect(Offset.zero & size, Paint()..color = colors.well);
    }
    canvas
      ..save()
      ..clipRect(
        Rect.fromLTRB(TimelineLayout.header, 0, size.width, size.height),
      );
    _rows(canvas, size);
    _clips(canvas);
    _cuts(canvas);
    _annotations(canvas);
    _camera(canvas);
    _range(canvas, size);
    _take(canvas);
    _ruler(canvas, size);
    _rangeFlags(canvas);
    if (ghost != null) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          ghost!,
          const Radius.circular(ShowOffRadius.xs),
        ),
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1.5
          ..color = colors.accent,
      );
    }
    if (cutAt != null) {
      final x = l.x(cutAt!);
      canvas.drawLine(
        Offset(x, TimelineLayout.ruler),
        Offset(x, size.height),
        Paint()
          ..color = colors.danger
          ..strokeWidth = 1,
      );
    }
    _playhead(canvas, size);
    canvas.restore();
    _headers(canvas, size);
  }

  Color get _rangeColor => colors.accent;
  static const _takeColor = ShowOffTimeline.take;

  void _range(Canvas canvas, Size size) {
    if (rangeInUs == null && rangeOutUs == null) return;
    final l = layout;
    final a = l.x(rangeInUs ?? 0);
    final b = l.x(rangeOutUs ?? l.doc.durationUs);
    canvas.drawRect(
      Rect.fromLTRB(a, TimelineLayout.ruler, b, size.height),
      Paint()..color = _rangeColor.withValues(alpha: 0.10),
    );
  }

  void _rangeFlags(Canvas canvas) {
    final l = layout;
    final paint = Paint()..color = _rangeColor;
    for (final (t, isIn) in [(rangeInUs, true), (rangeOutUs, false)]) {
      if (t == null) continue;
      final x = l.x(t);
      canvas.drawRect(
        Rect.fromLTWH(isIn ? x : x - 2, 0, 2, TimelineLayout.ruler),
        paint,
      );
      _label(
        canvas,
        isIn ? 'I' : 'O',
        Offset(isIn ? x + 3 : x - 10, TimelineLayout.ruler - 13),
        _rangeColor,
      );
    }
  }

  void _take(Canvas canvas) {
    final t = take;
    final row = layout.voiceRow;
    if (t == null || row == null) return;
    final r = Rect.fromLTRB(
      layout.x(t.$1),
      TimelineLayout.ruler + row.top + 2,
      layout.x(math.max(t.$1, t.$2)),
      TimelineLayout.ruler + row.bottom - 2,
    );
    final rr = RRect.fromRectAndRadius(
      r,
      const Radius.circular(ShowOffRadius.xs),
    );
    canvas
      ..drawRRect(rr, Paint()..color = _takeColor.withValues(alpha: 0.35))
      ..drawRRect(
        rr,
        Paint()
          ..style = PaintingStyle.stroke
          ..color = _takeColor,
      );
  }

  void _rows(Canvas canvas, Size size) {
    final line = Paint()..color = colors.border;
    for (final r in layout.rows) {
      final y = TimelineLayout.ruler + r.bottom;
      canvas.drawLine(Offset(0, y), Offset(size.width, y), line);
    }
    // The end of the timeline.
    final end = layout.x(layout.doc.durationUs);
    if (end < size.width) {
      canvas.drawRect(
        Rect.fromLTRB(end, TimelineLayout.ruler, size.width, size.height),
        Paint()..color = colors.bar.withValues(alpha: 0.5),
      );
    }
  }

  void _clips(Canvas canvas) {
    final l = layout;
    for (final row in l.rows) {
      final track = row.track;
      if (track == null) {
        if (row.isVoice && take == null) {
          final at = Offset(
            TimelineLayout.header + 8,
            TimelineLayout.ruler + row.top + row.height / 2 - 7,
          );
          final w = _keycap(canvas, '⌥R', at + const Offset(0, 1));
          _label(
            canvas,
            'records a voiceover here',
            at + Offset(w + 6, 0),
            colors.secondary,
          );
        }
        continue;
      }
      final program = row == l.programRow;
      for (final c in track.clips) {
        final r = l.clipRect(row, c);
        if (r.right < TimelineLayout.header || r.left > l.width) continue;
        final slide = l.doc.isStoryboard && row.kind == RowKind.video;
        final base = row.kind == RowKind.video
            ? (program ? angleColor?.call(c) : null) ??
                  (slide ? _slideColor : _videoColor)
            : _audioColor;
        final selected = selection.clips.contains(c.id);
        final rr = RRect.fromRectAndRadius(
          r,
          const Radius.circular(ShowOffRadius.xs),
        );
        canvas.drawRRect(
          rr,
          Paint()..color = base.withValues(alpha: track.muted ? 0.4 : 1),
        );
        if (row.kind == RowKind.audio) _waveform(canvas, r, track);
        if (selected) {
          canvas.drawRRect(
            rr.deflate(1),
            Paint()
              ..style = PaintingStyle.stroke
              ..strokeWidth = 2
              ..color = colors.accent,
          );
        }
        if (selected) {
          // Trim handles.
          final h = Paint()..color = colors.accent;
          canvas
            ..drawRRect(
              RRect.fromRectAndRadius(
                Rect.fromLTWH(r.left, r.top, 5, r.height),
                const Radius.circular(ShowOffRadius.xs),
              ),
              h,
            )
            ..drawRRect(
              RRect.fromRectAndRadius(
                Rect.fromLTWH(r.right - 5, r.top, 5, r.height),
                const Radius.circular(ShowOffRadius.xs),
              ),
              h,
            );
        }
        final number = program ? angleNumber?.call(c) : null;
        final label = program ? clipLabel?.call(c) : null;
        final scene = label == null
            ? null
            : number == null
            ? label
            : '$number  $label';
        final badges = [
          ?scene,
          if (slide && scene == null) l.doc.mediaLabel(c.media),
          if (c.hold) 'hold',
          if (c.fill) 'fill',
          if (c.speed != 1) '${_num(c.speed)}×',
          if (c.gainDb != 0) '${c.gainDb > 0 ? '+' : ''}${_num(c.gainDb)} dB',
          if (l.advanced && c.link != null) '∞${c.link}',
        ];
        if (badges.isNotEmpty && r.width > 28) {
          _label(
            canvas,
            badges.join('  '),
            Offset(math.max(r.left, TimelineLayout.header) + 6, r.bottom - 15),
            _clipText,
            maxWidth: r.width - 10,
          );
        }
      }
    }
  }

  /// A show's cut lines on the program track, each with a grip.
  void _cuts(Canvas canvas) {
    final l = layout;
    final row = l.programRow;
    if (row == null || l.programCuts.isEmpty) return;
    final top = TimelineLayout.ruler + row.top + 1;
    final bottom = TimelineLayout.ruler + row.bottom - 1;
    for (final cut in l.programCuts) {
      final x = l.x(cut.atUs);
      if (x < TimelineLayout.header || x > l.width) continue;
      final lit = activeCutUs == cut.atUs;
      final color = lit ? colors.accent : _clipText;
      canvas
        ..drawLine(
          Offset(x, top),
          Offset(x, bottom),
          Paint()
            ..color = color
            ..strokeWidth = lit ? 2.5 : 1.5,
        )
        ..drawRRect(
          RRect.fromRectAndRadius(
            Rect.fromCenter(
              center: Offset(x, (top + bottom) / 2),
              width: 6,
              height: 14,
            ),
            const Radius.circular(ShowOffRadius.xs),
          ),
          Paint()..color = color,
        );
    }
  }

  void _waveform(Canvas canvas, Rect r, VideoTrack track) {
    final p = peaks[track.id];
    if (p == null || p.isEmpty) return;
    // Peaks span the track's own timeline length.
    final total = track.endUs;
    if (total <= 0) return;
    final paint = Paint()
      ..color = _clipText.withValues(alpha: track.muted ? 0.3 : 0.7)
      ..strokeWidth = 1;
    final mid = r.center.dy;
    final half = r.height / 2 - 3;
    final left = math.max(r.left, TimelineLayout.header);
    final right = math.min(r.right, layout.width);
    for (var x = left; x < right; x += 2) {
      final t = layout.tAt(x);
      final i = (t / total * p.length).floor();
      if (i < 0 || i >= p.length) continue;
      final v = p[i].clamp(0.0, 1.0) * half;
      canvas.drawLine(Offset(x, mid - v), Offset(x, mid + v), paint);
    }
  }

  void _annotations(Canvas canvas) {
    final l = layout;
    for (final s in l.segments) {
      final r = l.segmentRect(s);
      if (r.right < TimelineLayout.header || r.left > l.width) continue;
      final selected = selection.annot == s.annot.id;
      final rr = RRect.fromRectAndRadius(
        r,
        const Radius.circular(ShowOffRadius.xs),
      );
      canvas.drawRRect(rr, Paint()..color = _annotColor);
      if (selected) {
        canvas.drawRRect(
          rr.deflate(1),
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeWidth = 2
            ..color = colors.accent,
        );
      }
      _label(
        canvas,
        annotLabel(s.annot),
        Offset(math.max(r.left, TimelineLayout.header) + 5, r.top + 1),
        _clipText,
        maxWidth: r.width - 8,
      );
      for (final k in annotKeyTimes(s.annot)) {
        for (final kt in l.annotMap(s.annot).toTimeline(k)) {
          if (kt < s.startUs || kt > s.endUs) continue;
          _diamond(
            canvas,
            Offset(l.x(kt), r.center.dy),
            4,
            _clipText,
            selected: selected && selection.annotKeyUs == k,
          );
        }
      }
    }
  }

  void _camera(Canvas canvas) {
    final l = layout;
    final row = l.row(RowKind.camera);
    if (row == null) return;
    final y = TimelineLayout.ruler + row.top + row.height / 2;
    final keys = l.cameraKeyTimes.toList();
    // The spans between keys where the view is not the whole frame.
    final line = Paint()
      ..color = colors.secondary.withValues(alpha: 0.5)
      ..strokeWidth = 2;
    for (var i = 0; i < keys.length - 1; i++) {
      canvas.drawLine(
        Offset(l.x(keys[i].$2), y),
        Offset(l.x(keys[i + 1].$2), y),
        line,
      );
    }
    for (final (k, t) in keys) {
      _diamond(
        canvas,
        Offset(l.x(t), y),
        5.5,
        // A key the user set is Text; an automatic key is an accent outline
        // with no fill (DESIGN.md "Timeline").
        k.auto ? colors.accent : colors.text,
        hollow: k.auto || k.ease == Ease.hold,
        selected: selection.cameraKeyUs == k.tUs,
      );
    }
  }

  void _diamond(
    Canvas canvas,
    Offset c,
    double r,
    Color color, {
    bool hollow = false,
    bool selected = false,
  }) {
    final path = Path()
      ..moveTo(c.dx, c.dy - r)
      ..lineTo(c.dx + r, c.dy)
      ..lineTo(c.dx, c.dy + r)
      ..lineTo(c.dx - r, c.dy)
      ..close();
    if (!hollow) canvas.drawPath(path, Paint()..color = color);
    canvas.drawPath(
      path,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = selected ? 2.5 : 1.2
        ..color = selected ? colors.accent : color,
    );
  }

  void _ruler(Canvas canvas, Size size) {
    final l = layout;
    canvas.drawRect(
      Rect.fromLTWH(0, 0, size.width, TimelineLayout.ruler),
      Paint()..color = colors.bar,
    );
    final step = l.tickSeconds;
    final stepUs = (step * 1e6).round();
    final first = (l.scrollUs ~/ stepUs) * stepUs;
    final tick = Paint()
      ..color = colors.secondary
      ..strokeWidth = 1;
    for (var t = first; t <= l.endVisibleUs; t += stepUs) {
      final x = l.x(t);
      canvas.drawLine(
        Offset(x, TimelineLayout.ruler - 8),
        Offset(x, TimelineLayout.ruler),
        tick,
      );
      final minor = l.x(t + stepUs ~/ 2);
      canvas.drawLine(
        Offset(minor, TimelineLayout.ruler - 4),
        Offset(minor, TimelineLayout.ruler),
        tick,
      );
      if (t >= 0) {
        _label(
          canvas,
          formatTimecode(t, hundredths: step < 1),
          Offset(x + 3, 3),
          colors.secondary,
          style: _ruler10,
        );
      }
    }
    for (final (m, t) in l.markerTimes) {
      final x = l.x(t);
      // A small flag in Secondary, never red (DESIGN.md "Timeline").
      final path = Path()
        ..moveTo(x - 5, 9)
        ..lineTo(x + 5, 9)
        ..lineTo(x + 5, 17)
        ..lineTo(x, 22)
        ..lineTo(x - 5, 17)
        ..close();
      canvas
        ..drawPath(path, Paint()..color = colors.secondary)
        ..drawLine(
          Offset(x, TimelineLayout.ruler),
          Offset(x, size.height),
          Paint()
            ..color = colors.secondary.withValues(alpha: 0.4)
            ..strokeWidth = 1,
        );
      if (m.label != null) {
        _label(canvas, m.label!, Offset(x + 7, 9), colors.text);
      }
    }
  }

  void _playhead(Canvas canvas, Size size) {
    final x = layout.x(playheadUs);
    // An accent line with an accent handle on the ruler (DESIGN.md,
    // Timeline).
    final paint = Paint()
      ..color = colors.accent
      ..strokeWidth = 1;
    canvas
      ..drawLine(Offset(x, 0), Offset(x, size.height), paint)
      ..drawPath(
        Path()
          ..moveTo(x - 6, 0)
          ..lineTo(x + 6, 0)
          ..lineTo(x + 6, 8)
          ..lineTo(x, 14)
          ..lineTo(x - 6, 8)
          ..close(),
        Paint()..color = colors.accent,
      );
  }

  void _headers(Canvas canvas, Size size) {
    canvas.drawRect(
      Rect.fromLTWH(0, 0, TimelineLayout.header, size.height),
      Paint()..color = colors.bar,
    );
    canvas.drawLine(
      const Offset(TimelineLayout.header, 0),
      Offset(TimelineLayout.header, size.height),
      Paint()..color = colors.border,
    );
    for (final r in layout.rows) {
      final top = TimelineLayout.ruler + r.top;
      _label(
        canvas,
        r.label,
        Offset(8, top + 4),
        colors.text,
        maxWidth: TimelineLayout.header - 42,
      );
      final t = r.track;
      if (t != null) {
        // The mute toggle.
        final box = Rect.fromLTWH(TimelineLayout.header - 30, top + 4, 24, 18);
        canvas.drawRRect(
          RRect.fromRectAndRadius(box, const Radius.circular(ShowOffRadius.xs)),
          Paint()
            ..color = t.muted
                ? colors.danger.withValues(alpha: 0.25)
                : colors.surface,
        );
        _label(
          canvas,
          'M',
          box.topLeft + const Offset(7, 2),
          t.muted ? colors.danger : colors.secondary,
        );
        if (layout.advanced && t.gainDb != 0) {
          _label(
            canvas,
            '${t.gainDb > 0 ? '+' : ''}${_num(t.gainDb)} dB',
            Offset(8, top + 20),
            colors.secondary,
          );
        }
      }
      canvas.drawLine(
        Offset(0, TimelineLayout.ruler + r.bottom),
        Offset(TimelineLayout.header, TimelineLayout.ruler + r.bottom),
        Paint()..color = colors.border,
      );
    }
  }

  /// The ruler's labels: Micro with tabular digits.
  static const _ruler10 = TextStyle(
    fontFamily: systemFont,
    fontSize: ShowOffFontSize.micro,
    fontWeight: FontWeight.w500,
    height: 1.2,
    fontFeatures: [FontFeature.tabularFigures()],
  );

  /// Everything else: Caption.
  static const _caption = TextStyle(
    fontFamily: systemFont,
    fontSize: ShowOffFontSize.caption,
    height: 1.2,
  );

  /// A keycap (Micro in Secondary in a hairline box) at [at]; its width.
  double _keycap(Canvas canvas, String text, Offset at) {
    final tp = TextPainter(
      text: TextSpan(
        text: text,
        style: ShowOffType.micro.copyWith(color: colors.secondary),
      ),
      textDirection: TextDirection.ltr,
      maxLines: 1,
    )..layout();
    final box = Rect.fromLTWH(at.dx, at.dy, tp.width + 8, tp.height + 2);
    canvas.drawRRect(
      RRect.fromRectAndRadius(box, const Radius.circular(ShowOffRadius.xs)),
      Paint()
        ..style = PaintingStyle.stroke
        ..color = colors.border,
    );
    tp.paint(canvas, at + const Offset(4, 1));
    return box.width;
  }

  void _label(
    Canvas canvas,
    String text,
    Offset at,
    Color color, {
    double? maxWidth,
    Color? background,
    TextStyle style = _caption,
  }) {
    if (maxWidth != null && maxWidth < 8) return;
    final tp = TextPainter(
      text: TextSpan(
        text: text,
        style: style.copyWith(color: color),
      ),
      textDirection: TextDirection.ltr,
      maxLines: 1,
      ellipsis: '…',
    )..layout(maxWidth: maxWidth ?? double.infinity);
    if (background != null) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          (at & tp.size).inflate(2),
          const Radius.circular(ShowOffRadius.xs),
        ),
        Paint()..color = background,
      );
    }
    tp.paint(canvas, at);
  }

  static String _num(double v) => v == v.roundToDouble()
      ? '${v.round()}'
      : v.toStringAsFixed(2).replaceFirst(RegExp(r'0+$'), '');

  @override
  bool shouldRepaint(TimelinePainter old) => true;
}
