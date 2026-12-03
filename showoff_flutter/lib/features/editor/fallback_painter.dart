// FAKE-ONLY FALLBACK.
//
// In the app the picture is rendered by the core (FilmCraft) into an
// IOSurface and shown in a `Texture`. This painter exists so that the editor
// can be worked on and tested against `showoff_core_fake`, which cannot
// render, and so that a missing texture plugin still leaves a usable (if
// approximate) window. It is not what gets exported, and it does not try to
// match the engine: blur and pixelate are drawn as hatched boxes.

import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart' show mapEquals;
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/theme.dart';
import 'editor_controller.dart';

/// Paints [objects] over the base image, approximately. See the file
/// comment: this is the fallback for when there is no texture.
class FallbackPainter extends CustomPainter {
  /// Creates the painter.
  FallbackPainter({
    required this.view,
    required this.objects,
    required this.stepNumbers,
    this.replaced,
    this.changed = const {},
    this.drawing,
  });

  /// How the picture is placed.
  final EditorView view;

  /// The objects, back to front.
  final List<AnnotObject> objects;

  /// Each step badge's number.
  final Map<int, int> stepNumbers;

  /// An object a drag is changing, as it looks now.
  final (int, AnnotShape)? replaced;

  /// The objects a drag is changing, as they look now (with [replaced]).
  final Map<int, AnnotShape> changed;

  /// An object being drawn that the core has not named yet.
  final AnnotShape? drawing;

  @override
  void paint(Canvas canvas, Size size) {
    canvas
      ..save()
      ..clipRect(view.rectToView(view.area))
      ..translate(view.origin.dx, view.origin.dy)
      ..scale(view.scale)
      ..translate(-view.area.x, -view.area.y);
    final shapes = [
      for (final o in objects)
        (
          o.id,
          changed[o.id] ??
              (replaced != null && replaced!.$1 == o.id
                  ? replaced!.$2
                  : o.shape),
        ),
      if (drawing != null) (-1, drawing!),
    ];
    // Image effects sit under every drawn object, as in the engine.
    for (final (_, s) in shapes) {
      if (s is BlurShape || s is PixelateShape) _effect(canvas, s);
    }
    final spots = [
      for (final (_, s) in shapes)
        if (s is SpotlightShape) s,
    ];
    if (spots.isNotEmpty) _spotlights(canvas, spots);
    for (final (id, s) in shapes) {
      _shape(canvas, id, s);
    }
    canvas.restore();
  }

  static Color _c(AnnotColor c, [double opacity = 1]) =>
      Color(c.argb).withValues(alpha: c.a / 255 * opacity);

  static Rect _r(PixelRect r) => Rect.fromLTWH(r.x, r.y, r.w, r.h);

  static Offset _o(PixelPoint p) => Offset(p.x, p.y);

  Paint _stroke(Stroke s, double opacity) => Paint()
    ..style = PaintingStyle.stroke
    ..strokeWidth = s.width
    ..strokeCap = StrokeCap.round
    ..strokeJoin = StrokeJoin.round
    ..color = _c(s.color, opacity);

  void _effect(Canvas canvas, AnnotShape s) {
    final r = _r(s.estimatedBounds());
    canvas.drawRect(r, Paint()..color = ShowOffCanvas.effect);
    final hatch = Paint()
      ..color = ShowOffCanvas.effectHatch
      ..strokeWidth = 2;
    canvas
      ..save()
      ..clipRect(r);
    for (var x = r.left - r.height; x < r.right; x += 12) {
      canvas.drawLine(Offset(x, r.bottom), Offset(x + r.height, r.top), hatch);
    }
    canvas.restore();
  }

  void _spotlights(Canvas canvas, List<SpotlightShape> spots) {
    final dim = spots.map((s) => s.dim).reduce(math.max).clamp(0.0, 0.9);
    final lit = Path();
    for (final s in spots) {
      final r = _r(s.rect.normalized());
      if (s.shape == RegionShape.ellipse) {
        lit.addOval(r);
      } else {
        lit.addRRect(
          RRect.fromRectAndRadius(r, Radius.circular(s.cornerRadius)),
        );
      }
    }
    final all = Path()..addRect(_r(view.area).inflate(1));
    canvas.drawPath(
      Path.combine(PathOperation.difference, all, lit),
      Paint()..color = Color.fromRGBO(0, 0, 0, dim),
    );
  }

  void _shape(Canvas canvas, int id, AnnotShape s) {
    switch (s) {
      case ArrowShape():
        _arrow(canvas, s);
      case LineShape():
        canvas.drawLine(_o(s.from), _o(s.to), _stroke(s.stroke, s.opacity));
      case RectangleShape():
        final rr = RRect.fromRectAndRadius(
          _r(s.rect.normalized()),
          Radius.circular(s.cornerRadius),
        );
        if (s.fill != null) {
          canvas.drawRRect(rr, Paint()..color = _c(s.fill!, s.opacity));
        }
        if (s.stroke.width > 0) {
          canvas.drawRRect(rr, _stroke(s.stroke, s.opacity));
        }
      case EllipseShape():
        final r = _r(s.rect.normalized());
        if (s.fill != null) {
          canvas.drawOval(r, Paint()..color = _c(s.fill!, s.opacity));
        }
        if (s.stroke.width > 0) {
          canvas.drawOval(r, _stroke(s.stroke, s.opacity));
        }
      case FreehandShape():
        if (s.points.isEmpty) return;
        final path = Path()..moveTo(s.points.first.x, s.points.first.y);
        for (final p in s.points.skip(1)) {
          path.lineTo(p.x, p.y);
        }
        canvas.drawPath(path, _stroke(s.stroke, s.opacity));
      case TextShape():
        final painter = _text(
          s.text,
          s.fontSize,
          _c(s.color, s.opacity),
          s.width,
        );
        if (s.background != null) {
          canvas.drawRect(
            _r(s.estimatedBounds()),
            Paint()..color = _c(s.background!, s.opacity),
          );
        }
        painter.paint(canvas, _o(s.origin));
      case CalloutShape():
        final bubble = s.estimatedBubble();
        final paint = Paint()..color = _c(s.fill, s.opacity);
        if (!bubble.contains(s.tip)) {
          final c = bubble.center;
          final half = math.min(
            math.max(s.fontSize * 0.5, 6.0),
            math.min(bubble.w, bubble.h) / 2,
          );
          final angle = math.atan2(s.tip.y - c.y, s.tip.x - c.x) + math.pi / 2;
          final off = Offset(math.cos(angle) * half, math.sin(angle) * half);
          canvas.drawPath(
            Path()
              ..moveTo(c.x + off.dx, c.y + off.dy)
              ..lineTo(s.tip.x, s.tip.y)
              ..lineTo(c.x - off.dx, c.y - off.dy)
              ..close(),
            paint,
          );
        }
        canvas.drawRRect(
          RRect.fromRectAndRadius(_r(bubble), Radius.circular(s.cornerRadius)),
          paint,
        );
        final pad = s.fontSize * calloutPadding;
        _text(
          s.text,
          s.fontSize,
          _c(s.color, s.opacity),
          math.max(s.rect.normalized().w - 2 * pad, s.fontSize),
        ).paint(canvas, Offset(bubble.x + pad, bubble.y + pad));
      case StepShape():
        final c = _o(s.center);
        canvas
          ..drawCircle(c, s.radius, Paint()..color = _c(s.fill, s.opacity))
          ..drawCircle(
            c,
            s.radius,
            Paint()
              ..style = PaintingStyle.stroke
              ..strokeWidth = stepRingWidth(s.radius)
              ..color = _c(s.color, s.opacity),
          );
        final number = _text(
          '${stepNumbers[id] ?? '?'}',
          s.radius,
          _c(s.color, s.opacity),
          null,
          bold: true,
        );
        number.paint(canvas, c - Offset(number.width / 2, number.height / 2));
      case HighlightShape():
        canvas.drawRect(
          _r(s.rect.normalized()),
          Paint()
            ..blendMode = BlendMode.multiply
            ..color = _c(s.color, s.opacity),
        );
      case LaserShape():
        // The whole path, thin, and the dot at its end (the engine draws the
        // timed trail).
        if (s.points.isEmpty) return;
        final color = _c(s.color, 1);
        final path = Path()..moveTo(s.points.first.x, s.points.first.y);
        for (final p in s.points.skip(1)) {
          path.lineTo(p.x, p.y);
        }
        canvas
          ..drawPath(
            path,
            Paint()
              ..style = PaintingStyle.stroke
              ..strokeWidth = s.width / 3
              ..strokeCap = StrokeCap.round
              ..color = color.withValues(alpha: 0.5),
          )
          ..drawCircle(
            Offset(s.points.last.x, s.points.last.y),
            s.width / 2,
            Paint()..color = color,
          );
      case SpotlightShape() || BlurShape() || PixelateShape() || UnknownShape():
        break;
    }
  }

  void _arrow(Canvas canvas, ArrowShape s) {
    final paint = _stroke(s.stroke, s.opacity);
    final from = _o(s.from), to = _o(s.to);
    final len = math.max(s.stroke.width * 4, 14.0);
    void head(Offset tip, Offset other, ArrowHead style) {
      if (style == ArrowHead.none) return;
      final d = tip - other;
      if (d.distance == 0) return;
      final u = d / d.distance, n = Offset(-u.dy, u.dx);
      final base = tip - u * len;
      final a = base + n * len / 2, b = base - n * len / 2;
      if (style == ArrowHead.triangle) {
        canvas.drawPath(
          Path()
            ..moveTo(tip.dx, tip.dy)
            ..lineTo(a.dx, a.dy)
            ..lineTo(b.dx, b.dy)
            ..close(),
          Paint()..color = paint.color,
        );
      } else {
        canvas
          ..drawLine(tip, a, paint)
          ..drawLine(tip, b, paint);
      }
    }

    final d = to - from;
    final u = d.distance == 0 ? Offset.zero : d / d.distance;
    canvas.drawLine(
      s.tail == ArrowHead.triangle ? from + u * len * 0.8 : from,
      s.head == ArrowHead.triangle ? to - u * len * 0.8 : to,
      paint,
    );
    head(to, from, s.head);
    head(from, to, s.tail);
  }

  static TextPainter _text(
    String text,
    double size,
    Color color,
    double? width, {
    bool bold = false,
  }) => TextPainter(
    text: TextSpan(
      text: text,
      style: TextStyle(
        fontSize: size,
        color: color,
        height: textLineHeight,
        fontWeight: bold ? FontWeight.w700 : FontWeight.w400,
      ),
    ),
    textDirection: ui.TextDirection.ltr,
  )..layout(maxWidth: width ?? double.infinity);

  @override
  bool shouldRepaint(FallbackPainter old) =>
      old.view.scale != view.scale ||
      old.view.origin != view.origin ||
      old.view.area != view.area ||
      !identical(old.objects, objects) ||
      old.replaced != replaced ||
      !mapEquals(old.changed, changed) ||
      old.drawing != drawing;
}
