/// The annotation model: `showoff-annot`'s `Document`, objects and commands,
/// as typed Dart values that round-trip its JSON.
///
/// The JSON is snake_case and tagged on `kind`; object fields sit flat beside
/// `id` and `kind`; colours are `"#rrggbbaa"`; rectangles `{"x","y","w","h"}`;
/// all geometry is in base-image pixels. Fields left out take the Rust
/// defaults. Keys this version does not know are kept and written back
/// unchanged, so a document from a newer core survives a round trip here;
/// an object of a kind this version does not know is an [UnknownShape].
///
/// The geometry helpers ([AnnotShape.translate], [AnnotShape.estimatedBounds],
/// [AnnotShape.hit]) follow `showoff-annot`'s estimates. The real core
/// measures text with the engine, so for display use `EditState.bounds`; the
/// estimates are for the fake and for tracking a drag between replies.
library;

import 'dart:math' as math;

typedef _Json = Map<String, Object?>;

_Json _map(Object? value) => (value! as Map).cast<String, Object?>();

double _f64(Object? value, [double fallback = 0]) =>
    value == null ? fallback : (value as num).toDouble();

/// The keys of [json] not in [known], to be written back unchanged.
_Json _extras(_Json json, Set<String> known) => {
  for (final MapEntry(:key, :value) in json.entries)
    if (!known.contains(key)) key: value,
};

/// A point in base-image pixels (origin top-left, y down).
class PixelPoint {
  /// Creates the point.
  const PixelPoint(this.x, this.y);

  /// Decodes the wire form.
  factory PixelPoint.fromJson(Object? json) {
    final m = _map(json);
    return PixelPoint(_f64(m['x']), _f64(m['y']));
  }

  /// Horizontal position.
  final double x;

  /// Vertical position.
  final double y;

  /// This point moved by ([dx], [dy]).
  PixelPoint offset(double dx, double dy) => PixelPoint(x + dx, y + dy);

  /// Distance to [other].
  double distance(PixelPoint other) =>
      math.sqrt((x - other.x) * (x - other.x) + (y - other.y) * (y - other.y));

  /// Distance from this point to the segment [a]..[b].
  double distanceToSegment(PixelPoint a, PixelPoint b) {
    final vx = b.x - a.x, vy = b.y - a.y;
    final len2 = vx * vx + vy * vy;
    if (len2 <= 1e-12) return distance(a);
    final t = (((x - a.x) * vx + (y - a.y) * vy) / len2).clamp(0.0, 1.0);
    return distance(PixelPoint(a.x + vx * t, a.y + vy * t));
  }

  /// The wire form.
  Map<String, Object?> toJson() => {'x': x, 'y': y};

  @override
  bool operator ==(Object other) =>
      other is PixelPoint && other.x == x && other.y == y;

  @override
  int get hashCode => Object.hash(x, y);

  @override
  String toString() => 'PixelPoint($x, $y)';
}

/// An axis-aligned rectangle in base-image pixels.
class PixelRect {
  /// Creates the rectangle.
  const PixelRect(this.x, this.y, this.w, this.h);

  /// The rectangle spanned by two opposite corners, in any order.
  factory PixelRect.fromPoints(PixelPoint a, PixelPoint b) => PixelRect(
    math.min(a.x, b.x),
    math.min(a.y, b.y),
    (a.x - b.x).abs(),
    (a.y - b.y).abs(),
  );

  /// The rectangle from its four edges, in any order.
  factory PixelRect.fromEdges(double l, double t, double r, double b) =>
      PixelRect.fromPoints(PixelPoint(l, t), PixelPoint(r, b));

  /// Decodes the wire form.
  factory PixelRect.fromJson(Object? json) {
    final m = _map(json);
    return PixelRect(_f64(m['x']), _f64(m['y']), _f64(m['w']), _f64(m['h']));
  }

  /// The smallest rectangle holding every point, or null for none.
  static PixelRect? bounding(Iterable<PixelPoint> points) {
    PixelRect? r;
    for (final p in points) {
      final here = PixelRect(p.x, p.y, 0, 0);
      r = r == null ? here : r.union(here);
    }
    return r;
  }

  /// Left edge.
  final double x;

  /// Top edge.
  final double y;

  /// Width.
  final double w;

  /// Height.
  final double h;

  /// Right edge.
  double get right => x + w;

  /// Bottom edge.
  double get bottom => y + h;

  /// Centre.
  PixelPoint get center => PixelPoint(x + w / 2, y + h / 2);

  /// Whether the area is zero.
  bool get isEmpty => w <= 0 || h <= 0;

  /// The same area with a non-negative size.
  PixelRect normalized() => PixelRect.fromEdges(x, y, right, bottom);

  /// Whether [p] lies inside or on the edge.
  bool contains(PixelPoint p) =>
      p.x >= x && p.x <= right && p.y >= y && p.y <= bottom;

  /// Grown by [d] on every side (never below zero size).
  PixelRect inflate(double d) {
    final nw = math.max(0.0, w + 2 * d), nh = math.max(0.0, h + 2 * d);
    final c = center;
    return PixelRect(c.x - nw / 2, c.y - nh / 2, nw, nh);
  }

  /// Moved by ([dx], [dy]).
  PixelRect translate(double dx, double dy) => PixelRect(x + dx, y + dy, w, h);

  /// The smallest rectangle holding both.
  PixelRect union(PixelRect o) {
    final l = math.min(x, o.x), t = math.min(y, o.y);
    return PixelRect(
      l,
      t,
      math.max(right, o.right) - l,
      math.max(bottom, o.bottom) - t,
    );
  }

  /// The overlap, or null.
  PixelRect? intersect(PixelRect o) {
    final l = math.max(x, o.x), t = math.max(y, o.y);
    final r = math.min(right, o.right), b = math.min(bottom, o.bottom);
    return r > l && b > t ? PixelRect(l, t, r - l, b - t) : null;
  }

  /// The wire form.
  Map<String, Object?> toJson() => {'x': x, 'y': y, 'w': w, 'h': h};

  @override
  bool operator ==(Object other) =>
      other is PixelRect &&
      other.x == x &&
      other.y == y &&
      other.w == w &&
      other.h == h;

  @override
  int get hashCode => Object.hash(x, y, w, h);

  @override
  String toString() => 'PixelRect($x, $y, $w, $h)';
}

/// A straight (not premultiplied) sRGB colour with alpha. The wire form is
/// `"#rrggbbaa"`; `"#rrggbb"` is read as opaque.
class AnnotColor {
  /// Creates the colour from 0 to 255 channels.
  const AnnotColor(this.r, this.g, this.b, [this.a = 255]);

  /// The colour for a 32-bit `0xAARRGGBB` value.
  factory AnnotColor.fromArgb(int argb) => AnnotColor(
    (argb >> 16) & 0xff,
    (argb >> 8) & 0xff,
    argb & 0xff,
    (argb >> 24) & 0xff,
  );

  /// Parses `#rrggbb` or `#rrggbbaa` (the `#` optional); null if malformed.
  static AnnotColor? tryParse(String text) {
    final h = text.trim().startsWith('#') ? text.trim().substring(1) : text;
    if ((h.length != 6 && h.length != 8) ||
        !RegExp(r'^[0-9a-fA-F]+$').hasMatch(h)) {
      return null;
    }
    int byte(int i) => int.parse(h.substring(i, i + 2), radix: 16);
    return AnnotColor(byte(0), byte(2), byte(4), h.length == 8 ? byte(6) : 255);
  }

  /// Decodes the wire form.
  factory AnnotColor.fromJson(Object? json) =>
      tryParse(json! as String) ?? (throw FormatException('bad colour', json));

  /// Opaque black.
  static const black = AnnotColor(0, 0, 0);

  /// Opaque white.
  static const white = AnnotColor(255, 255, 255);

  /// The default annotation red.
  static const red = AnnotColor(0xff, 0x3b, 0x30);

  /// The default highlighter yellow.
  static const yellow = AnnotColor(0xff, 0xe6, 0x00);

  /// The default badge blue.
  static const blue = AnnotColor(0x0a, 0x84, 0xff);

  /// Red.
  final int r;

  /// Green.
  final int g;

  /// Blue.
  final int b;

  /// Alpha; 255 is opaque.
  final int a;

  /// `0xAARRGGBB`, as Flutter's `Color` takes it.
  int get argb => (a << 24) | (r << 16) | (g << 8) | b;

  /// The same colour with another alpha.
  AnnotColor withAlpha(int alpha) => AnnotColor(r, g, b, alpha);

  /// `#rrggbbaa`.
  String get hex =>
      '#${[r, g, b, a].map((v) => v.toRadixString(16).padLeft(2, '0')).join()}';

  /// The wire form.
  String toJson() => hex;

  @override
  bool operator ==(Object other) =>
      other is AnnotColor &&
      other.r == r &&
      other.g == g &&
      other.b == b &&
      other.a == a;

  @override
  int get hashCode => argb;

  @override
  String toString() => 'AnnotColor($hex)';
}

/// Outline colour and width.
class Stroke {
  /// Creates the stroke; red, 6 px by default.
  const Stroke({this.color = AnnotColor.red, this.width = 6, this.extra});

  /// Decodes the wire form; a missing value is the default stroke.
  factory Stroke.fromJson(Object? json, [Stroke fallback = const Stroke()]) {
    if (json == null) return fallback;
    final m = _map(json);
    return Stroke(
      color: m['color'] == null
          ? AnnotColor.red
          : AnnotColor.fromJson(m['color']),
      width: _f64(m['width'], 6),
      extra: _extrasOrNull(m, const {'color', 'width'}),
    );
  }

  /// Line colour.
  final AnnotColor color;

  /// Line width in base-image pixels.
  final double width;

  /// Keys this version does not know, written back unchanged.
  final Map<String, Object?>? extra;

  /// A copy with the given fields replaced.
  Stroke copyWith({AnnotColor? color, double? width}) => Stroke(
    color: color ?? this.color,
    width: width ?? this.width,
    extra: extra,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'color': color.hex,
    'width': width,
  };

  @override
  bool operator ==(Object other) =>
      other is Stroke && other.color == color && other.width == width;

  @override
  int get hashCode => Object.hash(color, width);
}

_Json? _extrasOrNull(_Json json, Set<String> known) {
  final e = _extras(json, known);
  return e.isEmpty ? null : e;
}

/// The head drawn at an end of an arrow.
enum ArrowHead {
  /// No head.
  none,

  /// A filled triangle.
  triangle,

  /// Two strokes forming a V.
  open;

  /// The value for a wire name; [triangle] for one this version does not
  /// know.
  static ArrowHead fromWire(Object? wire, [ArrowHead fallback = triangle]) =>
      values.firstWhere((h) => h.name == wire, orElse: () => fallback);
}

/// The outline of a spotlight region.
enum RegionShape {
  /// A rectangle, with the object's corner radius.
  rectangle,

  /// The ellipse inscribed in the rectangle.
  ellipse;

  /// The value for a wire name; [rectangle] for one this version does not
  /// know.
  static RegionShape fromWire(Object? wire) =>
      values.firstWhere((s) => s.name == wire, orElse: () => rectangle);
}

/// Width of one character as a fraction of the font size, for estimates.
const textAvgAdvance = 0.56;

/// Height of one line as a fraction of the font size (Inter).
const textLineHeight = 1.21;

/// Padding of a text's background plate, as a fraction of the font size.
const textPlatePadding = 0.3;

/// Padding between a callout's box and its text, as a fraction of the font
/// size.
const calloutPadding = 0.5;

/// The estimated size of [text] at [fontSize], wrapped at [wrap] when given
/// (`showoff-annot`'s `EstimatedText`).
({double width, double height}) estimateTextSize(
  String text,
  double fontSize, {
  double? wrap,
}) {
  final advance = fontSize * textAvgAdvance;
  final fit = wrap != null && wrap > 0 && advance > 0
      ? math.max(1, (wrap / advance).floor())
      : null;
  var lines = 0, widest = 0;
  for (final paragraph in text.split('\n')) {
    lines++;
    if (fit == null) {
      widest = math.max(widest, paragraph.trimRight().runes.length);
      continue;
    }
    var column = 0;
    for (final word in paragraph.split(' ')) {
      final len = word.runes.length;
      if (column > 0 && column + 1 + len > fit) {
        lines++;
        column = len;
      } else {
        column += len + (column > 0 ? 1 : 0);
      }
      widest = math.max(widest, column);
    }
  }
  return (
    width: widest * advance,
    height: math.max(1, lines) * fontSize * textLineHeight,
  );
}

double _arrowHeadLength(double width) => math.max(width * 4, 14);

/// Width of the ring around a step badge of [radius].
double stepRingWidth(double radius) => math.max(radius * 0.12, 1.5);

/// What an object is: one subclass per kind, plus [UnknownShape].
sealed class AnnotShape {
  const AnnotShape({this.extra});

  /// Decodes an object's or a shape's wire form (the `id` key, if any, is
  /// ignored here).
  factory AnnotShape.fromJson(Map<String, Object?> json) {
    final kind = json['kind'];
    return switch (kind) {
      'arrow' => ArrowShape._fromJson(json),
      'line' => LineShape._fromJson(json),
      'rectangle' => RectangleShape._fromJson(json),
      'ellipse' => EllipseShape._fromJson(json),
      'freehand' => FreehandShape._fromJson(json),
      'text' => TextShape._fromJson(json),
      'callout' => CalloutShape._fromJson(json),
      'step' => StepShape._fromJson(json),
      'highlight' => HighlightShape._fromJson(json),
      'spotlight' => SpotlightShape._fromJson(json),
      'blur' => BlurShape._fromJson(json),
      'pixelate' => PixelateShape._fromJson(json),
      'laser' => LaserShape._fromJson(json),
      _ => UnknownShape(Map.of(json)..remove('id')),
    };
  }

  /// Keys this version does not know, written back unchanged.
  final Map<String, Object?>? extra;

  /// The JSON tag of this kind.
  String get kind;

  /// The kind's own fields, without `kind` and the extras.
  Map<String, Object?> _fields();

  /// The wire form, `kind` included.
  Map<String, Object?> toJson() => {...?extra, 'kind': kind, ..._fields()};

  /// The same shape moved by ([dx], [dy]).
  AnnotShape translate(double dx, double dy);

  /// The area the shape can paint, stroke included, with text sizes
  /// estimated. The real core's `EditState.bounds` measures text.
  PixelRect estimatedBounds();

  /// Whether a click at [p] selects the shape, with [tolerance] pixels of
  /// slack (estimated for text).
  bool hit(PixelPoint p, double tolerance) =>
      estimatedBounds().inflate(math.max(0, tolerance)).contains(p);

  /// The rectangle the shape's geometry is defined by (the box handles
  /// resize), or null for a shape that is not box-shaped.
  PixelRect? get box => null;

  /// The same shape with its [box] replaced by [rect]; the shape itself if
  /// it has no box.
  AnnotShape withBox(PixelRect rect) => this;

  @override
  bool operator ==(Object other) =>
      other is AnnotShape && _deepEquals(other.toJson(), toJson());

  @override
  int get hashCode => kind.hashCode;
}

/// A shape of a kind this version does not know, kept as its JSON.
final class UnknownShape extends AnnotShape {
  /// Creates the shape from its wire form.
  const UnknownShape(this.json);

  /// The wire form, `kind` included.
  final Map<String, Object?> json;

  @override
  String get kind => json['kind']?.toString() ?? '';

  @override
  Map<String, Object?> _fields() => {};

  @override
  Map<String, Object?> toJson() => Map.of(json);

  @override
  AnnotShape translate(double dx, double dy) => this;

  @override
  PixelRect estimatedBounds() => const PixelRect(0, 0, 0, 0);

  @override
  bool hit(PixelPoint p, double tolerance) => false;
}

/// A straight arrow from [from] to [to] with a head at [to] (and, when
/// [tail] is not none, at [from]).
final class ArrowShape extends AnnotShape {
  /// Creates the arrow.
  const ArrowShape({
    required this.from,
    required this.to,
    this.stroke = const Stroke(),
    this.head = ArrowHead.triangle,
    this.tail = ArrowHead.none,
    this.opacity = 1,
    super.extra,
  });

  static const _known = {
    'kind', 'id', 'from', 'to', 'stroke', 'head', 'tail', 'opacity', //
  };

  factory ArrowShape._fromJson(_Json j) => ArrowShape(
    from: PixelPoint.fromJson(j['from']),
    to: PixelPoint.fromJson(j['to']),
    stroke: Stroke.fromJson(j['stroke']),
    head: ArrowHead.fromWire(j['head']),
    tail: ArrowHead.fromWire(j['tail'], ArrowHead.none),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// Tail end.
  final PixelPoint from;

  /// Tip.
  final PixelPoint to;

  /// Colour and shaft width.
  final Stroke stroke;

  /// Head at [to].
  final ArrowHead head;

  /// Head at [from].
  final ArrowHead tail;

  /// Opacity, 0 to 1.
  final double opacity;

  @override
  String get kind => 'arrow';

  /// A copy with the given fields replaced.
  ArrowShape copyWith({
    PixelPoint? from,
    PixelPoint? to,
    Stroke? stroke,
    ArrowHead? head,
    ArrowHead? tail,
    double? opacity,
  }) => ArrowShape(
    from: from ?? this.from,
    to: to ?? this.to,
    stroke: stroke ?? this.stroke,
    head: head ?? this.head,
    tail: tail ?? this.tail,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'from': from.toJson(),
    'to': to.toJson(),
    'stroke': stroke.toJson(),
    'head': head.name,
    if (tail != ArrowHead.none) 'tail': tail.name,
    'opacity': opacity,
  };

  @override
  ArrowShape translate(double dx, double dy) =>
      copyWith(from: from.offset(dx, dy), to: to.offset(dx, dy));

  @override
  PixelRect estimatedBounds() {
    final pad = math.max(_arrowHeadLength(stroke.width) / 2, stroke.width / 2);
    return PixelRect.fromPoints(from, to).inflate(pad);
  }

  @override
  bool hit(PixelPoint p, double tolerance) {
    final tol = math.max(0.0, tolerance);
    final len = _arrowHeadLength(stroke.width), half = len / 2;
    final d = p.distanceToSegment(from, to);
    if (d <= stroke.width / 2 + tol) return true;
    final nearLine = d <= half + tol;
    return nearLine &&
        ((head != ArrowHead.none && p.distance(to) <= len + tol) ||
            (tail != ArrowHead.none && p.distance(from) <= len + tol));
  }
}

/// A straight line with round ends.
final class LineShape extends AnnotShape {
  /// Creates the line.
  const LineShape({
    required this.from,
    required this.to,
    this.stroke = const Stroke(),
    this.opacity = 1,
    super.extra,
  });

  static const _known = {'kind', 'id', 'from', 'to', 'stroke', 'opacity'};

  factory LineShape._fromJson(_Json j) => LineShape(
    from: PixelPoint.fromJson(j['from']),
    to: PixelPoint.fromJson(j['to']),
    stroke: Stroke.fromJson(j['stroke']),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// One end.
  final PixelPoint from;

  /// The other end.
  final PixelPoint to;

  /// Colour and width.
  final Stroke stroke;

  /// Opacity, 0 to 1.
  final double opacity;

  @override
  String get kind => 'line';

  /// A copy with the given fields replaced.
  LineShape copyWith({
    PixelPoint? from,
    PixelPoint? to,
    Stroke? stroke,
    double? opacity,
  }) => LineShape(
    from: from ?? this.from,
    to: to ?? this.to,
    stroke: stroke ?? this.stroke,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'from': from.toJson(),
    'to': to.toJson(),
    'stroke': stroke.toJson(),
    'opacity': opacity,
  };

  @override
  LineShape translate(double dx, double dy) =>
      copyWith(from: from.offset(dx, dy), to: to.offset(dx, dy));

  @override
  PixelRect estimatedBounds() =>
      PixelRect.fromPoints(from, to).inflate(stroke.width / 2);

  @override
  bool hit(PixelPoint p, double tolerance) =>
      p.distanceToSegment(from, to) <=
      stroke.width / 2 + math.max(0, tolerance);
}

/// A rectangle outline, optionally filled and rounded.
final class RectangleShape extends AnnotShape {
  /// Creates the rectangle.
  const RectangleShape({
    required this.rect,
    this.stroke = const Stroke(),
    this.fill,
    this.cornerRadius = 0,
    this.opacity = 1,
    super.extra,
  });

  static const _known = {
    'kind', 'id', 'rect', 'stroke', 'fill', 'corner_radius', 'opacity', //
  };

  factory RectangleShape._fromJson(_Json j) => RectangleShape(
    rect: PixelRect.fromJson(j['rect']),
    stroke: Stroke.fromJson(j['stroke']),
    fill: j['fill'] == null ? null : AnnotColor.fromJson(j['fill']),
    cornerRadius: _f64(j['corner_radius']),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// The rectangle; the stroke is centred on its edge.
  final PixelRect rect;

  /// Outline; width 0 draws none.
  final Stroke stroke;

  /// Fill, or none.
  final AnnotColor? fill;

  /// Corner radius in pixels.
  final double cornerRadius;

  /// Opacity, 0 to 1.
  final double opacity;

  @override
  String get kind => 'rectangle';

  /// A copy with the given fields replaced. [noFill] clears the fill.
  RectangleShape copyWith({
    PixelRect? rect,
    Stroke? stroke,
    AnnotColor? fill,
    bool noFill = false,
    double? cornerRadius,
    double? opacity,
  }) => RectangleShape(
    rect: rect ?? this.rect,
    stroke: stroke ?? this.stroke,
    fill: noFill ? null : fill ?? this.fill,
    cornerRadius: cornerRadius ?? this.cornerRadius,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'rect': rect.toJson(),
    'stroke': stroke.toJson(),
    'fill': fill?.hex,
    'corner_radius': cornerRadius,
    'opacity': opacity,
  };

  @override
  RectangleShape translate(double dx, double dy) =>
      copyWith(rect: rect.translate(dx, dy));

  @override
  PixelRect estimatedBounds() => rect.normalized().inflate(stroke.width / 2);

  @override
  bool hit(PixelPoint p, double tolerance) {
    final r = rect.normalized();
    final half = stroke.width / 2 + math.max(0, tolerance);
    if (!r.inflate(half).contains(p)) return false;
    if (fill != null) return true;
    final inner = r.inflate(-half);
    return inner.isEmpty ||
        !(p.x > inner.x &&
            p.x < inner.right &&
            p.y > inner.y &&
            p.y < inner.bottom);
  }

  @override
  PixelRect get box => rect;

  @override
  RectangleShape withBox(PixelRect rect) => copyWith(rect: rect);
}

/// The ellipse inscribed in [rect].
final class EllipseShape extends AnnotShape {
  /// Creates the ellipse.
  const EllipseShape({
    required this.rect,
    this.stroke = const Stroke(),
    this.fill,
    this.opacity = 1,
    super.extra,
  });

  static const _known = {'kind', 'id', 'rect', 'stroke', 'fill', 'opacity'};

  factory EllipseShape._fromJson(_Json j) => EllipseShape(
    rect: PixelRect.fromJson(j['rect']),
    stroke: Stroke.fromJson(j['stroke']),
    fill: j['fill'] == null ? null : AnnotColor.fromJson(j['fill']),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// Bounding rectangle of the ellipse.
  final PixelRect rect;

  /// Outline; width 0 draws none.
  final Stroke stroke;

  /// Fill, or none.
  final AnnotColor? fill;

  /// Opacity, 0 to 1.
  final double opacity;

  @override
  String get kind => 'ellipse';

  /// A copy with the given fields replaced. [noFill] clears the fill.
  EllipseShape copyWith({
    PixelRect? rect,
    Stroke? stroke,
    AnnotColor? fill,
    bool noFill = false,
    double? opacity,
  }) => EllipseShape(
    rect: rect ?? this.rect,
    stroke: stroke ?? this.stroke,
    fill: noFill ? null : fill ?? this.fill,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'rect': rect.toJson(),
    'stroke': stroke.toJson(),
    'fill': fill?.hex,
    'opacity': opacity,
  };

  @override
  EllipseShape translate(double dx, double dy) =>
      copyWith(rect: rect.translate(dx, dy));

  @override
  PixelRect estimatedBounds() => rect.normalized().inflate(stroke.width / 2);

  @override
  bool hit(PixelPoint p, double tolerance) {
    final r = rect.normalized();
    final half = stroke.width / 2 + math.max(0, tolerance);
    final c = r.center;
    double level(double rx, double ry) => rx <= 0 || ry <= 0
        ? double.infinity
        : math.pow((p.x - c.x) / rx, 2) + math.pow((p.y - c.y) / ry, 2) * 1.0;
    final inOuter = level(r.w / 2 + half, r.h / 2 + half) <= 1;
    if (fill != null) return inOuter;
    return inOuter && level(r.w / 2 - half, r.h / 2 - half) >= 1;
  }

  @override
  PixelRect get box => rect;

  @override
  EllipseShape withBox(PixelRect rect) => copyWith(rect: rect);
}

/// A freehand stroke through [points].
final class FreehandShape extends AnnotShape {
  /// Creates the stroke.
  const FreehandShape({
    required this.points,
    this.stroke = const Stroke(),
    this.opacity = 1,
    super.extra,
  });

  static const _known = {'kind', 'id', 'points', 'stroke', 'opacity'};

  factory FreehandShape._fromJson(_Json j) => FreehandShape(
    points: [for (final p in j['points']! as List) PixelPoint.fromJson(p)],
    stroke: Stroke.fromJson(j['stroke']),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// The pen positions, in drawing order.
  final List<PixelPoint> points;

  /// Colour and width.
  final Stroke stroke;

  /// Opacity, 0 to 1.
  final double opacity;

  @override
  String get kind => 'freehand';

  /// A copy with the given fields replaced.
  FreehandShape copyWith({
    List<PixelPoint>? points,
    Stroke? stroke,
    double? opacity,
  }) => FreehandShape(
    points: points ?? this.points,
    stroke: stroke ?? this.stroke,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'points': [for (final p in points) p.toJson()],
    'stroke': stroke.toJson(),
    'opacity': opacity,
  };

  @override
  FreehandShape translate(double dx, double dy) =>
      copyWith(points: [for (final p in points) p.offset(dx, dy)]);

  @override
  PixelRect estimatedBounds() =>
      (PixelRect.bounding(points) ?? const PixelRect(0, 0, 0, 0)).inflate(
        stroke.width / 2,
      );

  @override
  bool hit(PixelPoint p, double tolerance) {
    final reach = stroke.width / 2 + math.max(0, tolerance);
    if (points.isEmpty) return false;
    if (points.length == 1) return p.distance(points.single) <= reach;
    for (var i = 1; i < points.length; i++) {
      if (p.distanceToSegment(points[i - 1], points[i]) <= reach) return true;
    }
    return false;
  }

  @override
  PixelRect? get box => PixelRect.bounding(points);

  /// The points scaled from their bounding box into [rect].
  @override
  FreehandShape withBox(PixelRect rect) {
    final from = box;
    if (from == null) return this;
    double map(double v, double o, double s, double no, double ns) =>
        s == 0 ? no + ns / 2 : no + (v - o) / s * ns;
    return copyWith(
      points: [
        for (final p in points)
          PixelPoint(
            map(p.x, from.x, from.w, rect.x, rect.w),
            map(p.y, from.y, from.h, rect.y, rect.h),
          ),
      ],
    );
  }
}

/// A block of text; [origin] is the top-left corner of the first line.
final class TextShape extends AnnotShape {
  /// Creates the text.
  const TextShape({
    required this.origin,
    required this.text,
    this.width,
    this.fontSize = 32,
    this.color = AnnotColor.red,
    this.background,
    this.opacity = 1,
    super.extra,
  });

  static const _known = {
    'kind', 'id', 'origin', 'text', 'width', 'font_size', 'color', //
    'background', 'opacity',
  };

  factory TextShape._fromJson(_Json j) => TextShape(
    origin: PixelPoint.fromJson(j['origin']),
    text: j['text']! as String,
    width: j['width'] == null ? null : _f64(j['width']),
    fontSize: _f64(j['font_size'], 32),
    color: j['color'] == null
        ? AnnotColor.red
        : AnnotColor.fromJson(j['color']),
    background: j['background'] == null
        ? null
        : AnnotColor.fromJson(j['background']),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// Top-left corner.
  final PixelPoint origin;

  /// The text; `\n` starts a new line.
  final String text;

  /// The width the text wraps at, or null for lines broken at `\n` only.
  final double? width;

  /// Font size in pixels.
  final double fontSize;

  /// Text colour.
  final AnnotColor color;

  /// A plate behind the text, or none.
  final AnnotColor? background;

  /// Opacity, 0 to 1.
  final double opacity;

  @override
  String get kind => 'text';

  /// A copy with the given fields replaced. [noWidth] and [noBackground]
  /// clear those fields.
  TextShape copyWith({
    PixelPoint? origin,
    String? text,
    double? width,
    bool noWidth = false,
    double? fontSize,
    AnnotColor? color,
    AnnotColor? background,
    bool noBackground = false,
    double? opacity,
  }) => TextShape(
    origin: origin ?? this.origin,
    text: text ?? this.text,
    width: noWidth ? null : width ?? this.width,
    fontSize: fontSize ?? this.fontSize,
    color: color ?? this.color,
    background: noBackground ? null : background ?? this.background,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'origin': origin.toJson(),
    'text': text,
    'width': ?width,
    'font_size': fontSize,
    'color': color.hex,
    'background': background?.hex,
    'opacity': opacity,
  };

  @override
  TextShape translate(double dx, double dy) =>
      copyWith(origin: origin.offset(dx, dy));

  double? get _wrap => width != null && width! > 0 ? width : null;

  @override
  PixelRect estimatedBounds() {
    final e = estimateTextSize(text, fontSize, wrap: _wrap);
    final w = _wrap == null ? e.width : math.max(_wrap!, e.width);
    final r = PixelRect(origin.x, origin.y, w, e.height);
    return background == null ? r : r.inflate(fontSize * textPlatePadding);
  }
}

/// A speech bubble holding wrapped text, with a tail pointing at [tip].
final class CalloutShape extends AnnotShape {
  /// Creates the callout.
  const CalloutShape({
    required this.rect,
    required this.tip,
    required this.text,
    this.fontSize = 24,
    this.color = AnnotColor.white,
    this.fill = AnnotColor.red,
    this.stroke = const Stroke(color: AnnotColor.white, width: 0),
    this.cornerRadius = 10,
    this.opacity = 1,
    super.extra,
  });

  static const _known = {
    'kind', 'id', 'rect', 'tip', 'text', 'font_size', 'color', 'fill', //
    'stroke', 'corner_radius', 'opacity',
  };

  factory CalloutShape._fromJson(_Json j) => CalloutShape(
    rect: PixelRect.fromJson(j['rect']),
    tip: PixelPoint.fromJson(j['tip']),
    text: j['text']! as String,
    fontSize: _f64(j['font_size'], 24),
    color: j['color'] == null
        ? AnnotColor.white
        : AnnotColor.fromJson(j['color']),
    fill: j['fill'] == null ? AnnotColor.red : AnnotColor.fromJson(j['fill']),
    stroke: Stroke.fromJson(
      j['stroke'],
      const Stroke(color: AnnotColor.white, width: 0),
    ),
    cornerRadius: _f64(j['corner_radius'], 10),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// The bubble's box. Text wraps inside it; the bubble is drawn larger when
  /// the text needs more room.
  final PixelRect rect;

  /// Where the tail points; no tail when it lies inside [rect].
  final PixelPoint tip;

  /// The text.
  final String text;

  /// Font size in pixels.
  final double fontSize;

  /// Text colour.
  final AnnotColor color;

  /// Bubble fill.
  final AnnotColor fill;

  /// Bubble outline; width 0 draws none.
  final Stroke stroke;

  /// Corner radius of the bubble.
  final double cornerRadius;

  /// Opacity, 0 to 1.
  final double opacity;

  @override
  String get kind => 'callout';

  /// A copy with the given fields replaced.
  CalloutShape copyWith({
    PixelRect? rect,
    PixelPoint? tip,
    String? text,
    double? fontSize,
    AnnotColor? color,
    AnnotColor? fill,
    Stroke? stroke,
    double? cornerRadius,
    double? opacity,
  }) => CalloutShape(
    rect: rect ?? this.rect,
    tip: tip ?? this.tip,
    text: text ?? this.text,
    fontSize: fontSize ?? this.fontSize,
    color: color ?? this.color,
    fill: fill ?? this.fill,
    stroke: stroke ?? this.stroke,
    cornerRadius: cornerRadius ?? this.cornerRadius,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'rect': rect.toJson(),
    'tip': tip.toJson(),
    'text': text,
    'font_size': fontSize,
    'color': color.hex,
    'fill': fill.hex,
    'stroke': stroke.toJson(),
    'corner_radius': cornerRadius,
    'opacity': opacity,
  };

  @override
  CalloutShape translate(double dx, double dy) =>
      copyWith(rect: rect.translate(dx, dy), tip: tip.offset(dx, dy));

  /// The bubble as drawn, its text estimated (`Callout::layout`).
  PixelRect estimatedBubble() {
    final r = rect.normalized();
    if (r.isEmpty || text.trim().isEmpty || fontSize <= 0) return r;
    final pad = fontSize * calloutPadding;
    var wrap = math.max(r.w - 2 * pad, fontSize);
    var e = estimateTextSize(text, fontSize, wrap: wrap);
    if (e.width > wrap) {
      wrap = e.width + 0.01;
      e = estimateTextSize(text, fontSize, wrap: wrap);
    }
    return PixelRect(
      r.x,
      r.y,
      math.max(r.w, math.max(e.width, wrap) + 2 * pad),
      math.max(r.h, e.height + 2 * pad),
    );
  }

  @override
  PixelRect estimatedBounds() => estimatedBubble()
      .union(PixelRect(tip.x, tip.y, 0, 0))
      .inflate(stroke.width / 2);

  @override
  bool hit(PixelPoint p, double tolerance) {
    final tol = math.max(0.0, tolerance);
    final r = estimatedBubble();
    if (r.inflate(stroke.width / 2 + tol).contains(p)) return true;
    final half = math.min(
      math.max(fontSize * 0.5, 6.0),
      math.min(r.w, r.h) / 2,
    );
    return !r.contains(tip) && p.distanceToSegment(r.center, tip) <= half + tol;
  }

  @override
  PixelRect get box => rect;

  @override
  CalloutShape withBox(PixelRect rect) => copyWith(rect: rect);
}

/// A numbered badge. The number is derived by the core from the badge's
/// place among the step badges (`EditState.stepNumbers`).
final class StepShape extends AnnotShape {
  /// Creates the badge.
  const StepShape({
    required this.center,
    this.radius = 22,
    this.fill = AnnotColor.red,
    this.color = AnnotColor.white,
    this.opacity = 1,
    super.extra,
  });

  static const _known = {
    'kind', 'id', 'center', 'radius', 'fill', 'color', 'opacity', //
  };

  factory StepShape._fromJson(_Json j) => StepShape(
    center: PixelPoint.fromJson(j['center']),
    radius: _f64(j['radius'], 22),
    fill: j['fill'] == null ? AnnotColor.red : AnnotColor.fromJson(j['fill']),
    color: j['color'] == null
        ? AnnotColor.white
        : AnnotColor.fromJson(j['color']),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// Centre of the badge.
  final PixelPoint center;

  /// Radius of the disc.
  final double radius;

  /// Disc colour.
  final AnnotColor fill;

  /// Colour of the number and the ring.
  final AnnotColor color;

  /// Opacity, 0 to 1.
  final double opacity;

  @override
  String get kind => 'step';

  /// A copy with the given fields replaced.
  StepShape copyWith({
    PixelPoint? center,
    double? radius,
    AnnotColor? fill,
    AnnotColor? color,
    double? opacity,
  }) => StepShape(
    center: center ?? this.center,
    radius: radius ?? this.radius,
    fill: fill ?? this.fill,
    color: color ?? this.color,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'center': center.toJson(),
    'radius': radius,
    'fill': fill.hex,
    'color': color.hex,
    'opacity': opacity,
  };

  @override
  StepShape translate(double dx, double dy) =>
      copyWith(center: center.offset(dx, dy));

  @override
  PixelRect estimatedBounds() => PixelRect(
    center.x - radius,
    center.y - radius,
    2 * radius,
    2 * radius,
  ).inflate(stepRingWidth(radius));

  @override
  bool hit(PixelPoint p, double tolerance) =>
      p.distance(center) <=
      radius + stepRingWidth(radius) + math.max(0, tolerance);
}

/// A highlighter mark multiplied over [rect].
final class HighlightShape extends AnnotShape {
  /// Creates the mark.
  const HighlightShape({
    required this.rect,
    this.color = AnnotColor.yellow,
    this.opacity = 1,
    super.extra,
  });

  static const _known = {'kind', 'id', 'rect', 'color', 'opacity'};

  factory HighlightShape._fromJson(_Json j) => HighlightShape(
    rect: PixelRect.fromJson(j['rect']),
    color: j['color'] == null
        ? AnnotColor.yellow
        : AnnotColor.fromJson(j['color']),
    opacity: _f64(j['opacity'], 1),
    extra: _extrasOrNull(j, _known),
  );

  /// The marked area.
  final PixelRect rect;

  /// Marker colour.
  final AnnotColor color;

  /// Strength, 0 to 1.
  final double opacity;

  @override
  String get kind => 'highlight';

  /// A copy with the given fields replaced.
  HighlightShape copyWith({
    PixelRect? rect,
    AnnotColor? color,
    double? opacity,
  }) => HighlightShape(
    rect: rect ?? this.rect,
    color: color ?? this.color,
    opacity: opacity ?? this.opacity,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'rect': rect.toJson(),
    'color': color.hex,
    'opacity': opacity,
  };

  @override
  HighlightShape translate(double dx, double dy) =>
      copyWith(rect: rect.translate(dx, dy));

  @override
  PixelRect estimatedBounds() => rect.normalized();

  @override
  PixelRect get box => rect;

  @override
  HighlightShape withBox(PixelRect rect) => copyWith(rect: rect);
}

/// Dims the base image outside every spotlight region.
final class SpotlightShape extends AnnotShape {
  /// Creates the spotlight.
  const SpotlightShape({
    required this.rect,
    this.shape = RegionShape.rectangle,
    this.cornerRadius = 0,
    this.dim = 0.6,
    super.extra,
  });

  static const _known = {'kind', 'id', 'rect', 'shape', 'corner_radius', 'dim'};

  factory SpotlightShape._fromJson(_Json j) => SpotlightShape(
    rect: PixelRect.fromJson(j['rect']),
    shape: RegionShape.fromWire(j['shape']),
    cornerRadius: _f64(j['corner_radius']),
    dim: _f64(j['dim'], 0.6),
    extra: _extrasOrNull(j, _known),
  );

  /// The area that stays lit.
  final PixelRect rect;

  /// Rectangle or ellipse.
  final RegionShape shape;

  /// Corner radius, for the rectangle shape.
  final double cornerRadius;

  /// How dark the rest becomes, 0 to 1.
  final double dim;

  @override
  String get kind => 'spotlight';

  /// A copy with the given fields replaced.
  SpotlightShape copyWith({
    PixelRect? rect,
    RegionShape? shape,
    double? cornerRadius,
    double? dim,
  }) => SpotlightShape(
    rect: rect ?? this.rect,
    shape: shape ?? this.shape,
    cornerRadius: cornerRadius ?? this.cornerRadius,
    dim: dim ?? this.dim,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'rect': rect.toJson(),
    'shape': shape.name,
    'corner_radius': cornerRadius,
    'dim': dim,
  };

  @override
  SpotlightShape translate(double dx, double dy) =>
      copyWith(rect: rect.translate(dx, dy));

  @override
  PixelRect estimatedBounds() => rect.normalized();

  @override
  PixelRect get box => rect;

  @override
  SpotlightShape withBox(PixelRect rect) => copyWith(rect: rect);
}

/// Blurs the base image inside [rect].
final class BlurShape extends AnnotShape {
  /// Creates the blur.
  const BlurShape({
    required this.rect,
    this.radius = 12,
    this.feather = 0,
    super.extra,
  });

  static const _known = {'kind', 'id', 'rect', 'radius', 'feather'};

  factory BlurShape._fromJson(_Json j) => BlurShape(
    rect: PixelRect.fromJson(j['rect']),
    radius: _f64(j['radius'], 12),
    feather: _f64(j['feather']),
    extra: _extrasOrNull(j, _known),
  );

  /// The blurred area.
  final PixelRect rect;

  /// Blur radius in pixels.
  final double radius;

  /// Width of the soft edge inside the rectangle; 0 is a hard edge.
  final double feather;

  @override
  String get kind => 'blur';

  /// A copy with the given fields replaced.
  BlurShape copyWith({PixelRect? rect, double? radius, double? feather}) =>
      BlurShape(
        rect: rect ?? this.rect,
        radius: radius ?? this.radius,
        feather: feather ?? this.feather,
        extra: extra,
      );

  @override
  Map<String, Object?> _fields() => {
    'rect': rect.toJson(),
    'radius': radius,
    if (feather != 0) 'feather': feather,
  };

  @override
  BlurShape translate(double dx, double dy) =>
      copyWith(rect: rect.translate(dx, dy));

  @override
  PixelRect estimatedBounds() => rect.normalized();

  @override
  PixelRect get box => rect;

  @override
  BlurShape withBox(PixelRect rect) => copyWith(rect: rect);
}

/// Pixelates the base image inside [rect].
final class PixelateShape extends AnnotShape {
  /// Creates the pixelation.
  const PixelateShape({required this.rect, this.cellSize = 12, super.extra});

  static const _known = {'kind', 'id', 'rect', 'cell_size'};

  factory PixelateShape._fromJson(_Json j) => PixelateShape(
    rect: PixelRect.fromJson(j['rect']),
    cellSize: _f64(j['cell_size'], 12),
    extra: _extrasOrNull(j, _known),
  );

  /// The pixelated area.
  final PixelRect rect;

  /// Side of one mosaic cell in pixels.
  final double cellSize;

  @override
  String get kind => 'pixelate';

  /// A copy with the given fields replaced.
  PixelateShape copyWith({PixelRect? rect, double? cellSize}) => PixelateShape(
    rect: rect ?? this.rect,
    cellSize: cellSize ?? this.cellSize,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'rect': rect.toJson(),
    'cell_size': cellSize,
  };

  @override
  PixelateShape translate(double dx, double dy) =>
      copyWith(rect: rect.translate(dx, dy));

  @override
  PixelRect estimatedBounds() => rect.normalized();

  @override
  PixelRect get box => rect;

  @override
  PixelateShape withBox(PixelRect rect) => copyWith(rect: rect);
}

/// One sample of a laser pointer: a position and the time it was there, in
/// the object's own time (`in_us` + t).
class LaserPoint {
  /// Creates the sample.
  const LaserPoint(this.x, this.y, this.tUs);

  /// Decodes the wire form.
  factory LaserPoint.fromJson(Object? json) {
    final m = _map(json);
    return LaserPoint(
      _f64(m['x']),
      _f64(m['y']),
      (m['t_us'] as num?)?.toInt() ?? 0,
    );
  }

  /// Horizontal position.
  final double x;

  /// Vertical position.
  final double y;

  /// When, µs.
  final int tUs;

  /// The position.
  PixelPoint get point => PixelPoint(x, y);

  /// The wire form.
  Map<String, Object?> toJson() => {'x': x, 'y': y, 't_us': tUs};

  @override
  bool operator ==(Object other) =>
      other is LaserPoint && other.x == x && other.y == y && other.tUs == tUs;

  @override
  int get hashCode => Object.hash(x, y, tUs);
}

/// A laser pointer's path (M6): a glowing dot at the latest point and a
/// trail of the last [trailMs] that tapers and fades.
final class LaserShape extends AnnotShape {
  /// Creates the laser.
  const LaserShape({
    required this.points,
    this.color = AnnotColor.red,
    this.width = 12,
    this.trailMs = 400,
    super.extra,
  });

  static const _known = {'kind', 'id', 'points', 'color', 'width', 'trail_ms'};

  factory LaserShape._fromJson(_Json j) => LaserShape(
    points: [
      for (final p in (j['points'] as List?) ?? const [])
        LaserPoint.fromJson(p),
    ],
    color: j['color'] == null
        ? AnnotColor.red
        : AnnotColor.fromJson(j['color']),
    width: _f64(j['width'], 12),
    trailMs: (j['trail_ms'] as num?)?.toInt() ?? 400,
    extra: _extrasOrNull(j, _known),
  );

  /// The samples, oldest first.
  final List<LaserPoint> points;

  /// The dot's and the trail's colour.
  final AnnotColor color;

  /// The dot's diameter and the trail's widest width.
  final double width;

  /// How much of the path the trail shows, ms.
  final int trailMs;

  @override
  String get kind => 'laser';

  /// A copy with the given fields replaced.
  LaserShape copyWith({
    List<LaserPoint>? points,
    AnnotColor? color,
    double? width,
    int? trailMs,
  }) => LaserShape(
    points: points ?? this.points,
    color: color ?? this.color,
    width: width ?? this.width,
    trailMs: trailMs ?? this.trailMs,
    extra: extra,
  );

  @override
  Map<String, Object?> _fields() => {
    'points': [for (final p in points) p.toJson()],
    'color': color.hex,
    'width': width,
    'trail_ms': trailMs,
  };

  @override
  LaserShape translate(double dx, double dy) => copyWith(
    points: [for (final p in points) LaserPoint(p.x + dx, p.y + dy, p.tUs)],
  );

  @override
  PixelRect estimatedBounds() =>
      (PixelRect.bounding(points.map((p) => p.point)) ??
              const PixelRect(0, 0, 0, 0))
          .inflate(width / 2);

  @override
  bool hit(PixelPoint p, double tolerance) {
    final reach = width / 2 + math.max(0, tolerance);
    if (points.isEmpty) return false;
    if (points.length == 1) return p.distance(points.single.point) <= reach;
    for (var i = 1; i < points.length; i++) {
      if (p.distanceToSegment(points[i - 1].point, points[i].point) <= reach) {
        return true;
      }
    }
    return false;
  }
}

/// What an object drawn live over the screen belongs to (M6): a window
/// (it follows it) or a display.
sealed class LiveOwner {
  const LiveOwner();

  /// Owned by the window [window].
  const factory LiveOwner.window(int window) = LiveWindowOwner;

  /// Owned by the display [display].
  const factory LiveOwner.display(int display) = LiveDisplayOwner;

  /// Decodes `{"window": n}` or `{"display": n}`; null for anything else.
  static LiveOwner? fromJson(Object? json) {
    if (json is! Map) return null;
    if (json['window'] case final num w) return LiveWindowOwner(w.toInt());
    if (json['display'] case final num d) return LiveDisplayOwner(d.toInt());
    return null;
  }

  /// The wire form.
  Map<String, Object?> toJson();
}

/// See [LiveOwner.window].
final class LiveWindowOwner extends LiveOwner {
  /// Creates the owner.
  const LiveWindowOwner(this.window);

  /// The CG window id.
  final int window;

  @override
  Map<String, Object?> toJson() => {'window': window};

  @override
  bool operator ==(Object other) =>
      other is LiveWindowOwner && other.window == window;

  @override
  int get hashCode => window.hashCode;
}

/// See [LiveOwner.display].
final class LiveDisplayOwner extends LiveOwner {
  /// Creates the owner.
  const LiveDisplayOwner(this.display);

  /// The display id.
  final int display;

  @override
  Map<String, Object?> toJson() => {'display': display};

  @override
  bool operator ==(Object other) =>
      other is LiveDisplayOwner && other.display == display;

  @override
  int get hashCode => display.hashCode ^ 0x5f;
}

/// Whether an object was drawn live over the screen (M6). Kept in the
/// object's JSON as `live: {owner?}` ([AnnotShape.extra] here).
extension AnnotLive on AnnotObject {
  /// Whether it was drawn live (the editor says "drawn live").
  bool get drawnLive => shape.extra?['live'] is Map;

  /// What it belonged to when drawn, if known.
  LiveOwner? get liveOwner {
    final live = shape.extra?['live'];
    return live is Map ? LiveOwner.fromJson(live['owner']) : null;
  }
}

/// An object in a document: an id and a shape. The wire form is flat:
/// `{"id": 3, "kind": "arrow", "from": {...}, ...}`.
class AnnotObject {
  /// Creates the object.
  const AnnotObject(this.id, this.shape);

  /// Decodes the wire form.
  factory AnnotObject.fromJson(Map<String, Object?> json) =>
      AnnotObject(json['id']! as int, AnnotShape.fromJson(json));

  /// Unique within the document; never reused.
  final int id;

  /// Kind, geometry and style.
  final AnnotShape shape;

  /// The wire form.
  Map<String, Object?> toJson() => {'id': id, ...shape.toJson()};

  @override
  bool operator ==(Object other) =>
      other is AnnotObject && other.id == id && other.shape == shape;

  @override
  int get hashCode => Object.hash(id, shape);
}

/// Size of the image a document annotates.
class BaseImage {
  /// Creates the value.
  const BaseImage({
    required this.widthPx,
    required this.heightPx,
    required this.scale,
    this.extra,
  });

  /// Decodes the wire form.
  factory BaseImage.fromJson(Object? json) {
    final m = _map(json);
    return BaseImage(
      widthPx: m['width_px']! as int,
      heightPx: m['height_px']! as int,
      scale: _f64(m['scale'], 1),
      extra: _extrasOrNull(m, const {'width_px', 'height_px', 'scale'}),
    );
  }

  /// Width in pixels.
  final int widthPx;

  /// Height in pixels.
  final int heightPx;

  /// Pixels per point at capture time.
  final double scale;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// The whole image as a rectangle at the origin.
  PixelRect get rect =>
      PixelRect(0, 0, widthPx.toDouble(), heightPx.toDouble());

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'width_px': widthPx,
    'height_px': heightPx,
    'scale': scale,
  };
}

/// An annotated still. Objects are in paint order: the first is at the back.
class AnnotDocument {
  /// Creates the document.
  const AnnotDocument({
    this.version = 1,
    required this.base,
    this.crop,
    this.objects = const [],
    this.nextId = 1,
    this.extra,
  });

  /// An empty document over an image of the given size.
  factory AnnotDocument.empty(int widthPx, int heightPx, double scale) =>
      AnnotDocument(
        base: BaseImage(widthPx: widthPx, heightPx: heightPx, scale: scale),
      );

  /// Decodes the wire form.
  factory AnnotDocument.fromJson(Map<String, Object?> json) => AnnotDocument(
    version: (json['version'] as int?) ?? 1,
    base: BaseImage.fromJson(json['base']),
    crop: json['crop'] == null ? null : PixelRect.fromJson(json['crop']),
    objects: [
      for (final o in (json['objects'] as List?) ?? const [])
        AnnotObject.fromJson(_map(o)),
    ],
    nextId: (json['next_id'] as int?) ?? 1,
    extra: _extrasOrNull(json, const {
      'version',
      'base',
      'crop',
      'objects',
      'next_id',
    }),
  );

  /// Format version.
  final int version;

  /// The image under the annotations.
  final BaseImage base;

  /// The exported area, or null for the whole image.
  final PixelRect? crop;

  /// The objects, back to front.
  final List<AnnotObject> objects;

  /// The id the next added object gets.
  final int nextId;

  /// Keys this version does not know.
  final Map<String, Object?>? extra;

  /// The object with [id], or null.
  AnnotObject? object(int id) => objects.where((o) => o.id == id).firstOrNull;

  /// Position of [id] in paint order (0 is the back), or -1.
  int indexOf(int id) => objects.indexWhere((o) => o.id == id);

  /// The exported area: the crop, or the whole image.
  PixelRect get outputRect => crop ?? base.rect;

  /// Whether there is anything to render: objects or a crop.
  bool get hasEdits => objects.isNotEmpty || crop != null;

  /// Every step badge's number, by object id, in paint order.
  Map<int, int> stepNumbers() {
    var n = 0;
    return {
      for (final o in objects)
        if (o.shape is StepShape) o.id: ++n,
    };
  }

  /// A copy with the given fields replaced. [noCrop] clears the crop.
  AnnotDocument copyWith({
    PixelRect? crop,
    bool noCrop = false,
    List<AnnotObject>? objects,
    int? nextId,
  }) => AnnotDocument(
    version: version,
    base: base,
    crop: noCrop ? null : crop ?? this.crop,
    objects: objects ?? this.objects,
    nextId: nextId ?? this.nextId,
    extra: extra,
  );

  /// The wire form.
  Map<String, Object?> toJson() => {
    ...?extra,
    'version': version,
    'base': base.toJson(),
    'crop': crop?.toJson(),
    'objects': [for (final o in objects) o.toJson()],
    'next_id': nextId,
  };

  @override
  bool operator ==(Object other) =>
      other is AnnotDocument && _deepEquals(other.toJson(), toJson());

  @override
  int get hashCode => Object.hash(objects.length, nextId);
}

/// One edit. The only way a document changes.
sealed class EditCommand {
  const EditCommand();

  /// Add an object, at the front unless [index] places it.
  const factory EditCommand.add(AnnotShape shape, {int? index}) = AddCommand;

  /// Replace an object's shape; its id and place stay.
  const factory EditCommand.update(int id, AnnotShape shape) = UpdateCommand;

  /// Move an object.
  const factory EditCommand.move(int id, double dx, double dy) = MoveCommand;

  /// Delete an object.
  const factory EditCommand.remove(int id) = RemoveCommand;

  /// Move an object to [index] in paint order (0 is the back).
  const factory EditCommand.reorder(int id, int index) = ReorderCommand;

  /// Set the crop, or clear it with null.
  const factory EditCommand.setCrop(PixelRect? crop) = SetCropCommand;

  /// Delete every object; the crop stays.
  const factory EditCommand.clear() = ClearCommand;

  /// Decodes the wire form.
  factory EditCommand.fromJson(Map<String, Object?> json) =>
      switch (json['kind']) {
        'add' => AddCommand(
          AnnotShape.fromJson(_map(json['shape'])),
          index: json['index'] as int?,
        ),
        'update' => UpdateCommand(
          json['id']! as int,
          AnnotShape.fromJson(_map(json['shape'])),
        ),
        'move' => MoveCommand(
          json['id']! as int,
          _f64(json['dx']),
          _f64(json['dy']),
        ),
        'remove' => RemoveCommand(json['id']! as int),
        'reorder' => ReorderCommand(json['id']! as int, json['index']! as int),
        'set_crop' => SetCropCommand(
          json['crop'] == null ? null : PixelRect.fromJson(json['crop']),
        ),
        'clear' => const ClearCommand(),
        final kind => throw FormatException('unknown command kind', kind),
      };

  /// The wire form.
  Map<String, Object?> toJson();
}

/// See [EditCommand.add].
final class AddCommand extends EditCommand {
  /// Creates the command.
  const AddCommand(this.shape, {this.index});

  /// The new object.
  final AnnotShape shape;

  /// Its place in paint order; null for the front.
  final int? index;

  @override
  Map<String, Object?> toJson() => {
    'kind': 'add',
    'shape': shape.toJson(),
    'index': ?index,
  };
}

/// See [EditCommand.update].
final class UpdateCommand extends EditCommand {
  /// Creates the command.
  const UpdateCommand(this.id, this.shape);

  /// The object.
  final int id;

  /// Its new shape.
  final AnnotShape shape;

  @override
  Map<String, Object?> toJson() => {
    'kind': 'update',
    'id': id,
    'shape': shape.toJson(),
  };
}

/// See [EditCommand.move].
final class MoveCommand extends EditCommand {
  /// Creates the command.
  const MoveCommand(this.id, this.dx, this.dy);

  /// The object.
  final int id;

  /// Pixels to the right.
  final double dx;

  /// Pixels down.
  final double dy;

  @override
  Map<String, Object?> toJson() => {
    'kind': 'move',
    'id': id,
    'dx': dx,
    'dy': dy,
  };
}

/// See [EditCommand.remove].
final class RemoveCommand extends EditCommand {
  /// Creates the command.
  const RemoveCommand(this.id);

  /// The object.
  final int id;

  @override
  Map<String, Object?> toJson() => {'kind': 'remove', 'id': id};
}

/// See [EditCommand.reorder].
final class ReorderCommand extends EditCommand {
  /// Creates the command.
  const ReorderCommand(this.id, this.index);

  /// The object.
  final int id;

  /// Its new place in paint order.
  final int index;

  @override
  Map<String, Object?> toJson() => {
    'kind': 'reorder',
    'id': id,
    'index': index,
  };
}

/// See [EditCommand.setCrop].
final class SetCropCommand extends EditCommand {
  /// Creates the command.
  const SetCropCommand(this.crop);

  /// The exported area, or null for the whole image.
  final PixelRect? crop;

  @override
  Map<String, Object?> toJson() => {'kind': 'set_crop', 'crop': crop?.toJson()};
}

/// See [EditCommand.clear].
final class ClearCommand extends EditCommand {
  /// Creates the command.
  const ClearCommand();

  @override
  Map<String, Object?> toJson() => {'kind': 'clear'};
}

bool _deepEquals(Object? a, Object? b) {
  if (a is Map && b is Map) {
    if (a.length != b.length) return false;
    for (final key in a.keys) {
      if (!b.containsKey(key) || !_deepEquals(a[key], b[key])) return false;
    }
    return true;
  }
  if (a is List && b is List) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (!_deepEquals(a[i], b[i])) return false;
    }
    return true;
  }
  if (a is num && b is num) return a == b;
  return a == b;
}
