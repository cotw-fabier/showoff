import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import 'icons.dart';
import 'theme.dart';

/// A shortcut, drawn as a key legend: Micro in Secondary inside a 1-point
/// Border box with a 4 pt radius.
class Keycap extends StatelessWidget {
  /// Creates a legend reading [keys], for example `⌘C`.
  const Keycap(this.keys, {super.key, this.color, this.borderColor});

  /// The glyphs to show.
  final String keys;

  /// The text colour; Secondary by default.
  final Color? color;

  /// The box's colour; Border by default, or [color] faded when [color] is
  /// given.
  final Color? borderColor;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final color = this.color ?? c.secondary;
    final border =
        borderColor ??
        (this.color == null ? c.border : color.withValues(alpha: 0.45));
    return Container(
      padding: const EdgeInsets.symmetric(
        horizontal: ShowOffSpace.xs,
        vertical: 1,
      ),
      decoration: BoxDecoration(
        border: Border.all(color: border),
        borderRadius: BorderRadius.circular(ShowOffRadius.xs),
      ),
      child: Text(keys, style: ShowOffType.micro.copyWith(color: color)),
    );
  }
}

/// The float tooltip, the same in every window: the name, then the shortcut
/// as a keycap ("Pen  ⇧P"), on the dark float backing.
///
/// [entries] are name and shortcut pairs, shown one after another, separated
/// by a middle dot; most tooltips have one.
class ShowOffTooltip extends StatelessWidget {
  /// A tooltip reading [name], then [shortcut] as a keycap.
  ShowOffTooltip({
    super.key,
    required String name,
    String? shortcut,
    required this.child,
  }) : entries = [(name, shortcut)];

  /// A tooltip with several name and shortcut pairs.
  const ShowOffTooltip.entries({
    super.key,
    required this.entries,
    required this.child,
  });

  /// The names and their shortcuts.
  final List<(String, String?)> entries;

  /// What the tooltip is for.
  final Widget child;

  /// The tooltip as words, for VoiceOver and tests: "Pen, ⇧P".
  String get message => [
    for (final (name, shortcut) in entries)
      shortcut == null ? name : '$name, $shortcut',
  ].join('; ');

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final spans = <InlineSpan>[];
    for (final (i, (name, shortcut)) in entries.indexed) {
      if (i > 0) spans.add(const TextSpan(text: '  ·  '));
      spans.add(TextSpan(text: name));
      if (shortcut != null) {
        spans
          ..add(const TextSpan(text: '  '))
          ..add(
            WidgetSpan(
              alignment: PlaceholderAlignment.middle,
              child: Keycap(
                shortcut,
                color: c.floatSecondary,
                borderColor: c.floatBorder,
              ),
            ),
          );
      }
    }
    return Tooltip(
      richMessage: TextSpan(children: spans),
      excludeFromSemantics: true,
      child: Semantics(tooltip: message, child: child),
    );
  }
}

/// A button that shows its shortcut beside its label.
class ActionButton extends StatelessWidget {
  /// Creates the button.
  const ActionButton({
    super.key,
    required this.label,
    required this.onPressed,
    this.shortcut,
    this.primary = false,
    this.danger = false,
  });

  /// What the button does.
  final String label;

  /// The shortcut that does the same, as glyphs.
  final String? shortcut;

  /// Called on press; null disables the button.
  final VoidCallback? onPressed;

  /// Draws the button filled with the accent colour.
  final bool primary;

  /// Draws the label in the danger colour.
  final bool danger;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final enabled = onPressed != null;
    final color = !enabled
        ? null
        : primary
        ? c.onAccent
        : danger
        ? c.danger
        : null;
    final child = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        Text(label, style: color == null ? null : TextStyle(color: color)),
        if (shortcut != null) ...[
          const SizedBox(width: 6),
          Opacity(
            opacity: enabled ? 1 : 0.5,
            child: Keycap(shortcut!, color: primary ? c.onAccent : null),
          ),
        ],
      ],
    );
    return primary
        ? FilledButton(onPressed: onPressed, child: child)
        : TextButton(onPressed: onPressed, child: child);
  }
}

/// A row of mutually exclusive choices, like an AppKit segmented control.
class Segmented<T> extends StatelessWidget {
  /// Creates the control.
  const Segmented({
    super.key,
    required this.segments,
    required this.selected,
    required this.onSelected,
  });

  /// The choices: value, label and an optional shortcut legend.
  final List<(T, String, String?)> segments;

  /// The current choice.
  final T selected;

  /// Called with the choice the user makes.
  final ValueChanged<T> onSelected;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Container(
      height: controlHeight,
      padding: const EdgeInsets.all(2),
      decoration: BoxDecoration(
        color: c.well,
        borderRadius: BorderRadius.circular(controlRadius),
      ),
      // Scrolls rather than overflows at a large text size.
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            for (final (value, label, shortcut) in segments)
              _Segment(
                label: label,
                shortcut: shortcut,
                selected: value == selected,
                onTap: () => onSelected(value),
              ),
          ],
        ),
      ),
    );
  }
}

class _Segment extends StatefulWidget {
  const _Segment({
    required this.label,
    required this.shortcut,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final String? shortcut;
  final bool selected;
  final VoidCallback onTap;

  @override
  State<_Segment> createState() => _SegmentState();
}

class _SegmentState extends State<_Segment> {
  var _focused = false;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Semantics(
      button: true,
      selected: widget.selected,
      label: widget.label,
      child: FocusableActionDetector(
        mouseCursor: SystemMouseCursors.click,
        onShowFocusHighlight: (value) => setState(() => _focused = value),
        actions: {
          ActivateIntent: CallbackAction<ActivateIntent>(
            onInvoke: (_) => widget.onTap(),
          ),
        },
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.onTap,
          child: Container(
            padding: const EdgeInsets.symmetric(horizontal: 9),
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: widget.selected ? c.surface : null,
              borderRadius: BorderRadius.circular(ShowOffRadius.xs),
              border: Border.all(
                color: _focused
                    ? c.accent
                    : widget.selected
                    ? c.border
                    : ShowOffPalette.transparent,
              ),
            ),
            child: ExcludeSemantics(
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    widget.label,
                    style: ShowOffType.control.copyWith(
                      color: widget.selected ? c.text : c.secondary,
                    ),
                  ),
                  if (widget.shortcut != null) ...[
                    const SizedBox(width: 5),
                    Keycap(widget.shortcut!),
                  ],
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// A pop-up button: the current choice in a box, the others in a menu.
class PickerBox<T> extends StatelessWidget {
  /// Creates the control.
  const PickerBox({
    super.key,
    required this.items,
    required this.selected,
    required this.onSelected,
    this.enabled = true,
  });

  /// The choices: value and label.
  final List<(T, String)> items;

  /// The current choice.
  final T selected;

  /// Called with a new choice.
  final ValueChanged<T> onSelected;

  /// Whether it can be changed.
  final bool enabled;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Container(
      height: controlHeight,
      padding: const EdgeInsets.symmetric(horizontal: 8),
      decoration: BoxDecoration(
        color: c.surface,
        border: Border.all(color: c.border),
        borderRadius: BorderRadius.circular(controlRadius),
      ),
      child: DropdownButtonHideUnderline(
        child: DropdownButton<T>(
          icon: Icon(ShowOffIcons.chevronDown, size: 14, color: c.secondary),
          value: items.any((i) => i.$1 == selected) ? selected : null,
          isExpanded: true,
          isDense: true,
          style: ShowOffType.body.copyWith(
            color: enabled ? c.text : c.secondary,
          ),
          dropdownColor: c.surface,
          borderRadius: BorderRadius.circular(ShowOffRadius.md),
          focusColor: ShowOffPalette.transparent,
          onChanged: !enabled
              ? null
              : (v) {
                  if (v != null && v != selected) onSelected(v as T);
                },
          items: [
            for (final (value, label) in items)
              DropdownMenuItem<T>(
                value: value,
                child: Text(label, overflow: TextOverflow.ellipsis),
              ),
          ],
        ),
      ),
    );
  }
}

/// A slider that reports its value when the drag ends, with the value
/// written beside it.
class ValueSlider extends StatefulWidget {
  /// Creates the control.
  const ValueSlider({
    super.key,
    required this.value,
    required this.min,
    required this.max,
    required this.onChanged,
    required this.label,
    this.divisions,
    this.semantics,
  });

  /// The value now.
  final double value;

  /// The smallest value.
  final double min;

  /// The largest value.
  final double max;

  /// Steps between [min] and [max], if any.
  final int? divisions;

  /// Called once, when a drag ends or a key moves it.
  final ValueChanged<double> onChanged;

  /// The text beside the slider for a value.
  final String Function(double value) label;

  /// What a screen reader says for a value; [label] by default.
  final String Function(double value)? semantics;

  @override
  State<ValueSlider> createState() => _ValueSliderState();
}

class _ValueSliderState extends State<ValueSlider> {
  double? _dragging;

  @override
  Widget build(BuildContext context) {
    final value = (_dragging ?? widget.value).clamp(widget.min, widget.max);
    return Row(
      children: [
        Expanded(
          child: SliderTheme(
            data: showOffSliderTheme(context),
            child: Slider(
              value: value,
              min: widget.min,
              max: widget.max,
              divisions: widget.divisions,
              semanticFormatterCallback: widget.semantics ?? widget.label,
              onChanged: (v) => setState(() => _dragging = v),
              onChangeEnd: (v) {
                setState(() => _dragging = null);
                widget.onChanged(v);
              },
            ),
          ),
        ),
        const SizedBox(width: 10),
        SizedBox(
          width: 40,
          child: Text(widget.label(value), textAlign: TextAlign.right),
        ),
      ],
    );
  }
}

/// A row of round colour swatches; the selected one ringed.
class ColorSwatches extends StatelessWidget {
  /// Creates the row.
  const ColorSwatches({
    super.key,
    required this.colors,
    required this.selected,
    required this.onSelected,
  });

  /// The choices, in order.
  final List<AnnotColor> colors;

  /// The current colour; ringed when it is one of [colors].
  final AnnotColor selected;

  /// Called with the colour clicked.
  final ValueChanged<AnnotColor> onSelected;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Wrap(
      spacing: 4,
      runSpacing: 4,
      children: [
        for (final (i, color) in colors.indexed)
          Semantics(
            button: true,
            selected: color == selected,
            label: 'Colour ${i + 1}, ${color.hex.substring(0, 7)}',
            child: MouseRegion(
              cursor: SystemMouseCursors.click,
              child: GestureDetector(
                onTap: () => onSelected(color),
                child: Container(
                  key: ValueKey('swatch.${color.hex}'),
                  width: 22,
                  height: 22,
                  decoration: BoxDecoration(
                    color: Color(color.argb),
                    shape: BoxShape.circle,
                    border: Border.all(
                      color: color == selected ? c.accent : c.border,
                      width: color == selected ? 2.5 : 1,
                    ),
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}

/// The slider look: a 3-point accent track and a flat knob with a hairline,
/// no shadow and no overlay.
SliderThemeData showOffSliderTheme(BuildContext context) {
  final c = context.colors;
  final dark = Theme.of(context).brightness == Brightness.dark;
  return SliderThemeData(
    trackHeight: 3,
    activeTrackColor: c.accent,
    inactiveTrackColor: c.border,
    overlayShape: SliderComponentShape.noOverlay,
    thumbShape: HairlineThumb(
      fill: dark ? ShowOffPalette.textDark : c.surface,
      edge: dark ? c.surface : c.border,
    ),
  );
}

/// A round slider knob: a fill and a 1-point edge, flat.
class HairlineThumb extends SliderComponentShape {
  /// Creates the knob.
  const HairlineThumb({required this.fill, required this.edge});

  /// Radius of the knob.
  static const double radius = 8;

  /// The knob's fill.
  final Color fill;

  /// Its edge.
  final Color edge;

  @override
  Size getPreferredSize(bool isEnabled, bool isDiscrete) =>
      const Size.fromRadius(radius);

  @override
  void paint(
    PaintingContext context,
    Offset center, {
    required Animation<double> activationAnimation,
    required Animation<double> enableAnimation,
    required bool isDiscrete,
    required TextPainter labelPainter,
    required RenderBox parentBox,
    required SliderThemeData sliderTheme,
    required TextDirection textDirection,
    required double value,
    required double textScaleFactor,
    required Size sizeWithOverflow,
  }) {
    context.canvas
      ..drawCircle(center, radius, Paint()..color = fill)
      ..drawCircle(
        center,
        radius - 0.5,
        Paint()
          ..color = edge
          ..style = PaintingStyle.stroke,
      );
  }
}

/// A line of shortcut hints for a bar: each a keycap and a few words
/// ("Space plays"), 12 points apart. Clipped, not wrapped, when the bar is
/// too narrow.
class KeyHints extends StatelessWidget {
  /// Creates the line from key and words pairs.
  const KeyHints(this.hints, {super.key});

  /// The keys (as glyphs) and what they do; an empty key is words alone.
  final List<(String, String)> hints;

  /// The hints as one string, for VoiceOver: "Space plays, J K L shuttle".
  String get message =>
      [for (final (k, w) in hints) k.isEmpty ? w : '$k $w'].join(', ');

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final words = ShowOffType.caption.copyWith(color: c.secondary);
    final row = Row(
      mainAxisSize: MainAxisSize.min,
      children: [
        for (final (i, (keys, what)) in hints.indexed) ...[
          if (i > 0) const SizedBox(width: ShowOffSpace.md),
          if (keys.isNotEmpty) ...[
            Keycap(keys),
            const SizedBox(width: ShowOffSpace.xs),
          ],
          Text(what, style: words),
        ],
      ],
    );
    return Semantics(
      label: message,
      child: ExcludeSemantics(
        child: LayoutBuilder(
          builder: (context, box) => !box.hasBoundedWidth
              ? row
              : ClipRect(
                  child: SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    physics: const NeverScrollableScrollPhysics(),
                    child: row,
                  ),
                ),
        ),
      ),
    );
  }
}

/// A section's name in a sidebar, inspector or settings pane: Title weight,
/// sentence case, with its shortcut as a keycap when it has one.
class SectionTitle extends StatelessWidget {
  /// Creates the title.
  const SectionTitle(this.text, {super.key, this.shortcut});

  /// The section's name.
  final String text;

  /// Its shortcut, as glyphs.
  final String? shortcut;

  @override
  Widget build(BuildContext context) {
    final title = Text(
      text,
      style: ShowOffType.title.copyWith(color: context.colors.text),
    );
    if (shortcut == null) return title;
    return Row(
      children: [
        Flexible(child: title),
        const SizedBox(width: ShowOffSpace.sm),
        Keycap(shortcut!),
      ],
    );
  }
}
