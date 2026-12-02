// The ShowOff mark (`assets/brand/mark.svg`) drawn without an SVG package.
//
// The logo files are plain on purpose (DESIGN.md "Logo", wave plan Decision
// 2): solid fills, no gradients, filters, text or masks. That needs only a
// path reader, so this file reads `<path>`, `<circle>`, `<ellipse>` and
// `<rect>` elements with a solid `fill` (and `fill-rule`), and the SVG path
// commands M L H V C S Q T A Z, absolute and relative. Anything else in the
// file is skipped.

import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';

import 'theme.dart';

/// One filled shape of a mark.
typedef MarkShape = ({Path path, Color color});

/// A parsed SVG: its view box and shapes, in drawing order.
@immutable
class MarkDrawing {
  /// Creates the drawing.
  const MarkDrawing(this.viewBox, this.shapes);

  /// The SVG's `viewBox`.
  final Rect viewBox;

  /// The filled shapes, back to front.
  final List<MarkShape> shapes;

  /// Reads [svg]. Unknown elements and unreadable shapes are skipped.
  factory MarkDrawing.parse(String svg) {
    final box = RegExp(r'viewBox="([^"]*)"').firstMatch(svg);
    var viewBox = const Rect.fromLTWH(0, 0, 256, 256);
    if (box != null) {
      final v = _numbers(box.group(1)!);
      if (v.length == 4) viewBox = Rect.fromLTWH(v[0], v[1], v[2], v[3]);
    }
    final shapes = <MarkShape>[];
    for (final m in RegExp(
      r'<(path|circle|ellipse|rect)\b([^>]*)>',
    ).allMatches(svg)) {
      final attrs = <String, String>{
        for (final a in RegExp(r'([\w:-]+)="([^"]*)"').allMatches(m.group(2)!))
          a.group(1)!: a.group(2)!,
      };
      final fill = attrs['fill'] ?? _style(attrs['style'], 'fill') ?? '#000000';
      if (fill == 'none') continue;
      final color = parseHexColor(_expandHex(fill));
      if (color == null) continue;
      double n(String key) => double.tryParse(attrs[key] ?? '') ?? 0;
      final Path path;
      switch (m.group(1)) {
        case 'path':
          path = parseSvgPath(attrs['d'] ?? '');
        case 'circle':
          path = Path()
            ..addOval(
              Rect.fromCircle(center: Offset(n('cx'), n('cy')), radius: n('r')),
            );
        case 'ellipse':
          path = Path()
            ..addOval(
              Rect.fromCenter(
                center: Offset(n('cx'), n('cy')),
                width: 2 * n('rx'),
                height: 2 * n('ry'),
              ),
            );
        default:
          final r = Rect.fromLTWH(n('x'), n('y'), n('width'), n('height'));
          final rx = attrs.containsKey('rx') ? n('rx') : n('ry');
          final ry = attrs.containsKey('ry') ? n('ry') : rx;
          path = Path()..addRRect(RRect.fromRectXY(r, rx, ry));
      }
      final rule = attrs['fill-rule'] ?? _style(attrs['style'], 'fill-rule');
      if (rule == 'evenodd') path.fillType = PathFillType.evenOdd;
      final opacity =
          double.tryParse(attrs['fill-opacity'] ?? attrs['opacity'] ?? '') ?? 1;
      shapes.add((
        path: path,
        color: color.withValues(alpha: color.a * opacity.clamp(0, 1)),
      ));
    }
    return MarkDrawing(viewBox, shapes);
  }

  static String? _style(String? style, String key) {
    if (style == null) return null;
    final m = RegExp('(?:^|;)\\s*$key\\s*:\\s*([^;]+)').firstMatch(style);
    return m?.group(1)?.trim();
  }

  static String _expandHex(String hex) {
    final h = hex.trim();
    if (RegExp(r'^#[0-9a-fA-F]{3}$').hasMatch(h)) {
      return '#${h[1]}${h[1]}${h[2]}${h[2]}${h[3]}${h[3]}';
    }
    return h;
  }
}

List<double> _numbers(String s) => [
  for (final m in RegExp(
    r'[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?',
  ).allMatches(s))
    double.parse(m.group(0)!),
];

/// Reads an SVG path's `d`. Unknown commands, or a command short of its
/// numbers, end the path where they are.
Path parseSvgPath(String d) {
  final path = Path();
  try {
    _readPath(d, path);
  } on RangeError {
    // Short of numbers: keep what was read.
  }
  return path;
}

void _readPath(String d, Path path) {
  final tokens = RegExp(
    r'[MmLlHhVvCcSsQqTtAaZz]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?',
  ).allMatches(d).map((m) => m.group(0)!).toList();
  var i = 0;
  var cmd = '';
  var cur = Offset.zero;
  var start = Offset.zero;
  Offset? lastCubic;
  Offset? lastQuad;
  bool isCmd(String t) => RegExp(r'^[A-Za-z]$').hasMatch(t);
  double next() => double.parse(tokens[i++]);
  bool hasNumber() => i < tokens.length && !isCmd(tokens[i]);
  while (i < tokens.length) {
    if (isCmd(tokens[i])) {
      cmd = tokens[i++];
    } else if (cmd.isEmpty) {
      break;
    }
    final rel = cmd == cmd.toLowerCase();
    Offset pt(double x, double y) => rel ? cur + Offset(x, y) : Offset(x, y);
    switch (cmd.toUpperCase()) {
      case 'M':
        cur = pt(next(), next());
        start = cur;
        path.moveTo(cur.dx, cur.dy);
        // Pairs after a moveto are linetos.
        cmd = rel ? 'l' : 'L';
        lastCubic = lastQuad = null;
      case 'L':
        cur = pt(next(), next());
        path.lineTo(cur.dx, cur.dy);
        lastCubic = lastQuad = null;
      case 'H':
        final x = next();
        cur = Offset(rel ? cur.dx + x : x, cur.dy);
        path.lineTo(cur.dx, cur.dy);
        lastCubic = lastQuad = null;
      case 'V':
        final y = next();
        cur = Offset(cur.dx, rel ? cur.dy + y : y);
        path.lineTo(cur.dx, cur.dy);
        lastCubic = lastQuad = null;
      case 'C':
        final c1 = pt(next(), next());
        final c2 = pt(next(), next());
        final e = pt(next(), next());
        path.cubicTo(c1.dx, c1.dy, c2.dx, c2.dy, e.dx, e.dy);
        lastCubic = c2;
        lastQuad = null;
        cur = e;
      case 'S':
        final c1 = lastCubic == null ? cur : cur * 2 - lastCubic;
        final c2 = pt(next(), next());
        final e = pt(next(), next());
        path.cubicTo(c1.dx, c1.dy, c2.dx, c2.dy, e.dx, e.dy);
        lastCubic = c2;
        lastQuad = null;
        cur = e;
      case 'Q':
        final c = pt(next(), next());
        final e = pt(next(), next());
        path.quadraticBezierTo(c.dx, c.dy, e.dx, e.dy);
        lastQuad = c;
        lastCubic = null;
        cur = e;
      case 'T':
        final c = lastQuad == null ? cur : cur * 2 - lastQuad;
        final e = pt(next(), next());
        path.quadraticBezierTo(c.dx, c.dy, e.dx, e.dy);
        lastQuad = c;
        lastCubic = null;
        cur = e;
      case 'A':
        final rx = next().abs();
        final ry = next().abs();
        final rotation = next();
        final large = next() != 0;
        final sweep = next() != 0;
        final e = pt(next(), next());
        path.arcToPoint(
          e,
          radius: Radius.elliptical(rx, ry),
          rotation: rotation,
          largeArc: large,
          clockwise: sweep,
        );
        lastCubic = lastQuad = null;
        cur = e;
      case 'Z':
        path.close();
        cur = start;
        lastCubic = lastQuad = null;
        // Z takes no numbers; a number after it is an implicit lineto.
        if (hasNumber()) cmd = rel ? 'l' : 'L';
        continue;
      default:
        return;
    }
  }
}

/// The mark, read once from the bundle.
abstract final class BrandMark {
  /// The full mark: an open hand presenting a butterfly.
  static const asset = 'assets/brand/mark.svg';

  static Future<MarkDrawing?>? _mark;

  /// The parsed mark once [load] has read it, for drawing it at once.
  static MarkDrawing? cached;

  /// The parsed mark, or null when the file cannot be read.
  static Future<MarkDrawing?> load([AssetBundle? bundle]) =>
      _mark ??= (bundle ?? rootBundle)
          .loadString(asset)
          .then<MarkDrawing?>((svg) => cached = MarkDrawing.parse(svg))
          .catchError((Object _) {
            // Try again next time (the bundle may not have been ready).
            _mark = null;
            return null;
          });
}

/// The mark at [size] points square (DESIGN.md "Empty states": the
/// illustration at small size, the one place Butterfly Yellow appears in a
/// window). Draws nothing until the file is read, or if it cannot be.
class MarkView extends StatefulWidget {
  /// Creates the view.
  const MarkView({super.key, this.size = 64});

  /// Its width and height.
  final double size;

  @override
  State<MarkView> createState() => _MarkViewState();
}

class _MarkViewState extends State<MarkView> {
  MarkDrawing? _drawing = BrandMark.cached;

  @override
  void initState() {
    super.initState();
    if (_drawing != null) return;
    BrandMark.load().then((d) {
      if (mounted && d != null) setState(() => _drawing = d);
    });
  }

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
    child: SizedBox.square(
      dimension: widget.size,
      child: _drawing == null
          ? null
          : CustomPaint(painter: _MarkPainter(_drawing!)),
    ),
  );
}

class _MarkPainter extends CustomPainter {
  _MarkPainter(this.drawing);

  final MarkDrawing drawing;

  @override
  void paint(Canvas canvas, Size size) {
    final box = drawing.viewBox;
    if (box.isEmpty) return;
    final k = math.min(size.width / box.width, size.height / box.height);
    canvas
      ..save()
      ..translate(
        (size.width - box.width * k) / 2,
        (size.height - box.height * k) / 2,
      )
      ..scale(k)
      ..translate(-box.left, -box.top);
    for (final s in drawing.shapes) {
      canvas.drawPath(s.path, Paint()..color = s.color);
    }
    canvas.restore();
  }

  @override
  bool shouldRepaint(_MarkPainter old) => old.drawing != drawing;
}
