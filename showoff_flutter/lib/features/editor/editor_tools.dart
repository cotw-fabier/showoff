import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/icons.dart';

/// The editor's tools, each with its one key (wave 20261130164613, "Editor
/// behaviour").
enum EditorTool {
  /// Select, move, resize.
  select('Select', 'V', LogicalKeyboardKey.keyV, ShowOffIcons.select),

  /// Arrow.
  arrow('Arrow', 'A', LogicalKeyboardKey.keyA, ShowOffIcons.arrow),

  /// Line.
  line('Line', 'L', LogicalKeyboardKey.keyL, ShowOffIcons.line),

  /// Rectangle.
  rectangle('Rectangle', 'R', LogicalKeyboardKey.keyR, ShowOffIcons.rectangle),

  /// Ellipse.
  ellipse('Ellipse', 'O', LogicalKeyboardKey.keyO, ShowOffIcons.ellipse),

  /// Freehand pen.
  pen('Pen', 'P', LogicalKeyboardKey.keyP, ShowOffIcons.pen),

  /// Text.
  text('Text', 'T', LogicalKeyboardKey.keyT, ShowOffIcons.text),

  /// Speech bubble.
  callout('Callout', 'C', LogicalKeyboardKey.keyC, ShowOffIcons.callout),

  /// Numbered step badge.
  step('Step Number', 'N', LogicalKeyboardKey.keyN, ShowOffIcons.step),

  /// Highlighter.
  highlight('Highlight', 'H', LogicalKeyboardKey.keyH, ShowOffIcons.highlight),

  /// Spotlight.
  spotlight('Spotlight', 'S', LogicalKeyboardKey.keyS, ShowOffIcons.spotlight),

  /// Blur.
  blur('Blur', 'B', LogicalKeyboardKey.keyB, ShowOffIcons.blur),

  /// Pixelate.
  pixelate('Pixelate', 'X', LogicalKeyboardKey.keyX, ShowOffIcons.pixelate),

  /// Crop.
  crop('Crop', 'K', LogicalKeyboardKey.keyK, ShowOffIcons.crop);

  const EditorTool(this.label, this.keyLabel, this.key, this.icon);

  /// The name shown in the tooltip.
  final String label;

  /// The key, as shown.
  final String keyLabel;

  /// The key that arms it.
  final LogicalKeyboardKey key;

  /// The toolbar icon.
  final IconData icon;

  /// Whether a drag with this tool draws an object.
  bool get draws => this != select && this != crop;

  /// The tool whose style a shape of [kind] follows.
  static EditorTool? forKind(String kind) => switch (kind) {
    'arrow' => arrow,
    'line' => line,
    'rectangle' => rectangle,
    'ellipse' => ellipse,
    'freehand' => pen,
    'text' => text,
    'callout' => callout,
    'step' => step,
    'highlight' => highlight,
    'spotlight' => spotlight,
    'blur' => blur,
    'pixelate' => pixelate,
    _ => null,
  };

  /// The style controls that apply to this tool.
  Set<StyleControl> get controls => switch (this) {
    arrow || line || pen => {StyleControl.color, StyleControl.width},
    rectangle ||
    ellipse => {StyleControl.color, StyleControl.width, StyleControl.fill},
    text => {StyleControl.color, StyleControl.fontSize, StyleControl.fill},
    callout => {StyleControl.color, StyleControl.fontSize},
    step || highlight => {StyleControl.color},
    spotlight => {StyleControl.dim},
    blur => {StyleControl.blurRadius},
    pixelate => {StyleControl.cellSize},
    select || crop => const {},
  };
}

/// One control of the style bar.
enum StyleControl {
  /// Colour.
  color,

  /// Stroke width.
  width,

  /// Fill on or off (a text's background plate).
  fill,

  /// Font size.
  fontSize,

  /// Blur radius.
  blurRadius,

  /// Pixelate cell size.
  cellSize,

  /// Spotlight dimming.
  dim,
}

/// The small fixed palette; "custom" takes any `#rrggbb`.
const editorPalette = [
  AnnotColor.red,
  AnnotColor(0xff, 0x9f, 0x0a),
  AnnotColor.yellow,
  AnnotColor(0x30, 0xd1, 0x58),
  AnnotColor.blue,
  AnnotColor(0xbf, 0x5a, 0xf2),
  AnnotColor.black,
  AnnotColor.white,
];

/// Stroke widths offered, in base-image pixels.
const editorWidths = [2.0, 4.0, 6.0, 10.0, 16.0];

/// Font sizes offered, in base-image pixels.
const editorFontSizes = [16.0, 24.0, 32.0, 48.0, 72.0];

/// Blur radii offered.
const editorBlurRadii = [6.0, 12.0, 24.0, 40.0];

/// Pixelate cell sizes offered.
const editorCellSizes = [6.0, 12.0, 20.0, 32.0];

/// Spotlight dims offered.
const editorDims = [0.4, 0.6, 0.8];

/// The style a tool draws with. One per tool; what the style bar shows.
@immutable
class ToolStyle {
  /// Creates the style.
  const ToolStyle({
    this.color = AnnotColor.red,
    this.width = 6,
    this.fill = false,
    this.fontSize = 32,
    this.blurRadius = 12,
    this.cellSize = 12,
    this.dim = 0.6,
  });

  /// The colour (a callout's and a step's fill; a highlight's marker).
  final AnnotColor color;

  /// Stroke width.
  final double width;

  /// Filled (rectangle, ellipse) or with a background plate (text).
  final bool fill;

  /// Font size (text, callout).
  final double fontSize;

  /// Blur radius.
  final double blurRadius;

  /// Pixelate cell size.
  final double cellSize;

  /// Spotlight dimming.
  final double dim;

  /// A copy with the fields of [change] that are set.
  ToolStyle merge(StyleChange change) => ToolStyle(
    color: change.color ?? color,
    width: change.width ?? width,
    fill: change.fill ?? fill,
    fontSize: change.fontSize ?? fontSize,
    blurRadius: change.blurRadius ?? blurRadius,
    cellSize: change.cellSize ?? cellSize,
    dim: change.dim ?? dim,
  );

  /// The style [shape] is drawn in, over [base] for what it does not have.
  static ToolStyle of(AnnotShape shape, ToolStyle base) => switch (shape) {
    ArrowShape(:final stroke) || LineShape(:final stroke) => base.merge(
      StyleChange(color: stroke.color, width: stroke.width),
    ),
    FreehandShape(:final stroke) => base.merge(
      StyleChange(color: stroke.color, width: stroke.width),
    ),
    RectangleShape(:final stroke, :final fill) ||
    EllipseShape(:final stroke, :final fill) => base.merge(
      StyleChange(color: stroke.color, width: stroke.width, fill: fill != null),
    ),
    TextShape(:final color, :final fontSize, :final background) => base.merge(
      StyleChange(color: color, fontSize: fontSize, fill: background != null),
    ),
    CalloutShape(:final fill, :final fontSize) => base.merge(
      StyleChange(color: fill, fontSize: fontSize),
    ),
    StepShape(:final fill) => base.merge(StyleChange(color: fill)),
    HighlightShape(:final color) => base.merge(StyleChange(color: color)),
    SpotlightShape(:final dim) => base.merge(StyleChange(dim: dim)),
    BlurShape(:final radius) => base.merge(StyleChange(blurRadius: radius)),
    PixelateShape(:final cellSize) => base.merge(
      StyleChange(cellSize: cellSize),
    ),
    LaserShape(:final color, :final width) => base.merge(
      StyleChange(color: color, width: width),
    ),
    UnknownShape() => base,
  };
}

/// Some fields of a [ToolStyle]: what one click in the style bar changes.
@immutable
class StyleChange {
  /// Creates the change.
  const StyleChange({
    this.color,
    this.width,
    this.fill,
    this.fontSize,
    this.blurRadius,
    this.cellSize,
    this.dim,
  });

  /// See [ToolStyle.color].
  final AnnotColor? color;

  /// See [ToolStyle.width].
  final double? width;

  /// See [ToolStyle.fill].
  final bool? fill;

  /// See [ToolStyle.fontSize].
  final double? fontSize;

  /// See [ToolStyle.blurRadius].
  final double? blurRadius;

  /// See [ToolStyle.cellSize].
  final double? cellSize;

  /// See [ToolStyle.dim].
  final double? dim;
}

/// A translucent fill in [color] for rectangles and ellipses.
AnnotColor fillFor(AnnotColor color) => color.withAlpha(0x59);

/// [shape] with [change] applied to what it has.
AnnotShape restyle(AnnotShape shape, StyleChange change) {
  Stroke stroke(Stroke s) =>
      s.copyWith(color: change.color, width: change.width);
  return switch (shape) {
    ArrowShape() => shape.copyWith(stroke: stroke(shape.stroke)),
    LineShape() => shape.copyWith(stroke: stroke(shape.stroke)),
    FreehandShape() => shape.copyWith(stroke: stroke(shape.stroke)),
    RectangleShape() => shape.copyWith(
      stroke: stroke(shape.stroke),
      fill: (change.fill ?? shape.fill != null)
          ? fillFor(change.color ?? shape.stroke.color)
          : null,
      noFill: !(change.fill ?? shape.fill != null),
    ),
    EllipseShape() => shape.copyWith(
      stroke: stroke(shape.stroke),
      fill: (change.fill ?? shape.fill != null)
          ? fillFor(change.color ?? shape.stroke.color)
          : null,
      noFill: !(change.fill ?? shape.fill != null),
    ),
    TextShape() => shape.copyWith(
      color: change.color,
      fontSize: change.fontSize,
      background: (change.fill ?? shape.background != null)
          ? _plateFor(change.color ?? shape.color)
          : null,
      noBackground: !(change.fill ?? shape.background != null),
    ),
    CalloutShape() => shape.copyWith(
      fill: change.color,
      color: change.color == null ? null : _textOn(change.color!),
      fontSize: change.fontSize,
    ),
    StepShape() => shape.copyWith(
      fill: change.color,
      color: change.color == null ? null : _textOn(change.color!),
    ),
    HighlightShape() => shape.copyWith(color: change.color),
    SpotlightShape() => shape.copyWith(dim: change.dim),
    BlurShape() => shape.copyWith(radius: change.blurRadius),
    PixelateShape() => shape.copyWith(cellSize: change.cellSize),
    LaserShape() => shape.copyWith(color: change.color, width: change.width),
    UnknownShape() => shape,
  };
}

/// White, or black on a light colour.
AnnotColor _textOn(AnnotColor c) =>
    (0.299 * c.r + 0.587 * c.g + 0.114 * c.b) > 186
    ? AnnotColor.black
    : AnnotColor.white;

/// A plate that keeps [text] readable.
AnnotColor _plateFor(AnnotColor text) =>
    _textOn(text) == AnnotColor.black ? AnnotColor.white : AnnotColor.black;

/// The default style of each tool, as `showoff-annot`'s defaults have it.
const defaultToolStyles = {
  EditorTool.arrow: ToolStyle(),
  EditorTool.line: ToolStyle(),
  EditorTool.rectangle: ToolStyle(),
  EditorTool.ellipse: ToolStyle(),
  EditorTool.pen: ToolStyle(),
  EditorTool.text: ToolStyle(fontSize: 32),
  EditorTool.callout: ToolStyle(fontSize: 24),
  EditorTool.step: ToolStyle(),
  EditorTool.highlight: ToolStyle(color: AnnotColor.yellow),
  EditorTool.spotlight: ToolStyle(),
  EditorTool.blur: ToolStyle(),
  EditorTool.pixelate: ToolStyle(),
};

/// The style each tool draws with. A style chosen for a selection becomes
/// its tool's default, for every editor window, until the app quits.
class ToolStyles extends Notifier<Map<EditorTool, ToolStyle>> {
  @override
  Map<EditorTool, ToolStyle> build() => defaultToolStyles;

  /// [tool]'s style.
  ToolStyle of(EditorTool tool) => state[tool] ?? const ToolStyle();

  /// Changes [tool]'s style.
  void change(EditorTool tool, StyleChange change) {
    state = {...state, tool: of(tool).merge(change)};
  }
}

/// See [ToolStyles].
final toolStylesProvider =
    NotifierProvider<ToolStyles, Map<EditorTool, ToolStyle>>(ToolStyles.new);

/// The shape [tool] draws for a drag from [a] to [b] in [style]. With
/// [constrain] (Shift), boxes are square and lines snap to 45 degrees.
/// Null for a tool that does not draw by dragging.
AnnotShape? shapeFor(
  EditorTool tool,
  PixelPoint a,
  PixelPoint b,
  ToolStyle style, {
  bool constrain = false,
}) {
  if (constrain) b = _constrain(tool, a, b);
  final box = PixelRect.fromPoints(a, b);
  final stroke = Stroke(color: style.color, width: style.width);
  return switch (tool) {
    EditorTool.arrow => ArrowShape(from: a, to: b, stroke: stroke),
    EditorTool.line => LineShape(from: a, to: b, stroke: stroke),
    EditorTool.rectangle => RectangleShape(
      rect: box,
      stroke: stroke,
      fill: style.fill ? fillFor(style.color) : null,
    ),
    EditorTool.ellipse => EllipseShape(
      rect: box,
      stroke: stroke,
      fill: style.fill ? fillFor(style.color) : null,
    ),
    EditorTool.pen => FreehandShape(points: [a, b], stroke: stroke),
    EditorTool.callout => CalloutShape(
      rect: box,
      tip: calloutTipFor(box),
      text: '',
      fontSize: style.fontSize,
      fill: style.color,
      color: _textOn(style.color),
    ),
    EditorTool.highlight => HighlightShape(rect: box, color: style.color),
    EditorTool.spotlight => SpotlightShape(rect: box, dim: style.dim),
    EditorTool.blur => BlurShape(rect: box, radius: style.blurRadius),
    EditorTool.pixelate => PixelateShape(rect: box, cellSize: style.cellSize),
    EditorTool.step => StepShape(
      center: b,
      fill: style.color,
      color: _textOn(style.color),
    ),
    EditorTool.text => TextShape(
      origin: a,
      text: '',
      fontSize: style.fontSize,
      color: style.color,
      background: style.fill ? _plateFor(style.color) : null,
    ),
    EditorTool.select || EditorTool.crop => null,
  };
}

/// Where a new callout's tail points: below its box, a little in from the
/// left.
PixelPoint calloutTipFor(PixelRect box) =>
    PixelPoint(box.x + box.w * 0.25, box.bottom + math.max(28, box.h * 0.5));

PixelPoint _constrain(EditorTool tool, PixelPoint a, PixelPoint b) {
  final dx = b.x - a.x, dy = b.y - a.y;
  switch (tool) {
    case EditorTool.arrow || EditorTool.line:
      final angle = (math.atan2(dy, dx) / (math.pi / 4)).round() * math.pi / 4;
      final len = math.sqrt(dx * dx + dy * dy);
      return PixelPoint(
        a.x + len * math.cos(angle),
        a.y + len * math.sin(angle),
      );
    case EditorTool.pen:
      return b;
    default:
      final side = math.max(dx.abs(), dy.abs());
      return PixelPoint(a.x + side * dx.sign, a.y + side * dy.sign);
  }
}
