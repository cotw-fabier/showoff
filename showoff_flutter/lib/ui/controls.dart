import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import 'theme.dart';

/// A shortcut, drawn as a key legend.
class Keycap extends StatelessWidget {
  /// Creates a legend reading [keys], for example `⌘C`.
  const Keycap(this.keys, {super.key, this.color});

  /// The glyphs to show.
  final String keys;

  /// The text colour; secondary text by default.
  final Color? color;

  @override
  Widget build(BuildContext context) {
    final color = this.color ?? context.colors.secondary;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 1),
      decoration: BoxDecoration(
        border: Border.all(color: color.withValues(alpha: 0.45)),
        borderRadius: BorderRadius.circular(4),
      ),
      child: Text(
        keys,
        style: TextStyle(fontSize: 11, height: 1.2, color: color),
      ),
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
              borderRadius: BorderRadius.circular(controlRadius - 2),
              border: Border.all(
                color: _focused
                    ? c.accent
                    : widget.selected
                    ? c.border
                    : const Color(0x00000000),
              ),
            ),
            child: ExcludeSemantics(
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Text(
                    widget.label,
                    style: TextStyle(
                      fontSize: 12.5,
                      fontWeight: widget.selected
                          ? FontWeight.w600
                          : FontWeight.w400,
                      color: widget.selected ? c.text : c.secondary,
                    ),
                  ),
                  if (widget.shortcut != null) ...[
                    const SizedBox(width: 5),
                    Text(
                      widget.shortcut!,
                      style: TextStyle(fontSize: 11, color: c.secondary),
                    ),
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
        border: Border.all(color: c.border),
        borderRadius: BorderRadius.circular(controlRadius),
      ),
      child: DropdownButtonHideUnderline(
        child: DropdownButton<T>(
          value: items.any((i) => i.$1 == selected) ? selected : null,
          isExpanded: true,
          isDense: true,
          style: TextStyle(fontSize: 13, color: enabled ? c.text : c.secondary),
          dropdownColor: c.surface,
          focusColor: const Color(0x00000000),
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
    final c = context.colors;
    final value = (_dragging ?? widget.value).clamp(widget.min, widget.max);
    return Row(
      children: [
        Expanded(
          child: SliderTheme(
            data: SliderThemeData(
              trackHeight: 3,
              activeTrackColor: c.accent,
              inactiveTrackColor: c.border,
              thumbColor: const Color(0xFFF4F4F6),
              overlayShape: SliderComponentShape.noOverlay,
              thumbShape: const RoundSliderThumbShape(
                enabledThumbRadius: 8,
                elevation: 2,
              ),
            ),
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
