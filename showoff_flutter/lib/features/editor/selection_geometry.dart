import 'package:showoff_core_api/showoff_core_api.dart';

import 'editor_controller.dart';

/// Four edges, not yet normalised: a frame being dragged can turn inside
/// out, and the mapping keeps that (a flip).
typedef Edges = ({double l, double t, double r, double b});

/// [rect]'s edges after its [handle] moved by ([dx], [dy]) base-image
/// pixels. [keepRatio] (Shift) keeps the proportion; [fromCenter] (Option)
/// moves the opposite edges by as much the other way.
Edges resizeEdges(
  PixelRect rect,
  Handle handle,
  double dx,
  double dy, {
  bool keepRatio = false,
  bool fromCenter = false,
}) {
  final r0 = rect.normalized();
  var l = r0.x, t = r0.y, r = r0.right, b = r0.bottom;
  if (handle.dx < 0) l += dx;
  if (handle.dx > 0) r += dx;
  if (handle.dy < 0) t += dy;
  if (handle.dy > 0) b += dy;
  if (fromCenter) {
    if (handle.dx < 0) r -= dx;
    if (handle.dx > 0) l -= dx;
    if (handle.dy < 0) b -= dy;
    if (handle.dy > 0) t -= dy;
  }
  if (!keepRatio || r0.w <= 0 || r0.h <= 0) return (l: l, t: t, r: r, b: b);

  final sx = (r - l) / r0.w, sy = (b - t) / r0.h;
  final double s;
  if (handle.dx != 0 && handle.dy != 0) {
    s = sx.abs() > sy.abs() ? sx.abs() : sy.abs();
  } else {
    s = handle.dx != 0 ? sx.abs() : sy.abs();
  }
  double sign(double v) => v < 0 ? -1 : 1;
  (double, double) axis(int side, double lo, double hi, double size, double f) {
    final scaled = size * s * f;
    if (side == 0 || fromCenter) {
      final c = (lo + hi) / 2;
      return (c - scaled / 2, c + scaled / 2);
    }
    return side > 0 ? (lo, lo + scaled) : (hi - scaled, hi);
  }

  final (nl, nr) = axis(
    handle.dx,
    r0.x,
    r0.right,
    r0.w,
    handle.dx == 0 ? 1 : sign(sx),
  );
  final (nt, nb) = axis(
    handle.dy,
    r0.y,
    r0.bottom,
    r0.h,
    handle.dy == 0 ? 1 : sign(sy),
  );
  return (l: nl, t: nt, r: nr, b: nb);
}

/// Maps base-image positions from the frame [from] onto [to].
class FrameMap {
  /// Creates the map.
  FrameMap(PixelRect from, this.to)
    : _from = from.normalized(),
      sx = from.w == 0 ? 1 : (to.r - to.l) / from.normalized().w,
      sy = from.h == 0 ? 1 : (to.b - to.t) / from.normalized().h;

  final PixelRect _from;

  /// The frame's new edges.
  final Edges to;

  /// Horizontal factor (negative for a flip).
  final double sx;

  /// Vertical factor (negative for a flip).
  final double sy;

  /// [p] mapped.
  PixelPoint point(PixelPoint p) =>
      PixelPoint(to.l + (p.x - _from.x) * sx, to.t + (p.y - _from.y) * sy);

  /// [r] mapped (normalised).
  PixelRect rect(PixelRect r) => PixelRect.fromPoints(
    point(PixelPoint(r.x, r.y)),
    point(PixelPoint(r.right, r.bottom)),
  );
}

/// [shape], whose frame was [bounds], scaled by [map] as part of a group.
///
/// Geometry scales: points, boxes, endpoints, a callout's box and tip.
/// Style values do not: stroke widths, font sizes, blur radius, cell size,
/// a step badge's radius. A text keeps its size and moves with its frame's
/// top-left corner; a wrapped text's wrap width scales with the frame.
AnnotShape scaleShape(AnnotShape shape, PixelRect bounds, FrameMap map) {
  switch (shape) {
    case ArrowShape():
      return shape.copyWith(
        from: map.point(shape.from),
        to: map.point(shape.to),
      );
    case LineShape():
      return shape.copyWith(
        from: map.point(shape.from),
        to: map.point(shape.to),
      );
    case FreehandShape():
      return shape.copyWith(
        points: [for (final p in shape.points) map.point(p)],
      );
    case CalloutShape():
      return shape.copyWith(
        rect: map.rect(shape.rect),
        tip: map.point(shape.tip),
      );
    case RectangleShape() ||
        EllipseShape() ||
        HighlightShape() ||
        SpotlightShape() ||
        BlurShape() ||
        PixelateShape():
      return shape.withBox(map.rect(shape.box!));
    case TextShape():
      final nb = map.rect(bounds);
      final width = shape.width;
      return shape.copyWith(
        origin: PixelPoint(
          nb.x + shape.origin.x - bounds.x,
          nb.y + shape.origin.y - bounds.y,
        ),
        width: width == null
            ? null
            : (width * map.sx.abs()).clamp(shape.fontSize, double.infinity),
      );
    case StepShape() || LaserShape() || UnknownShape():
      final c = bounds.center, nc = map.rect(bounds).center;
      return shape.translate(nc.x - c.x, nc.y - c.y);
  }
}

/// Whether [a] and [b] overlap or touch (a marquee of zero height still
/// catches what it crosses).
bool touches(PixelRect a, PixelRect b) {
  final x = a.normalized(), y = b.normalized();
  return x.x <= y.right && y.x <= x.right && x.y <= y.bottom && y.y <= x.bottom;
}
