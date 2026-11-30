import 'package:material_ui/material_ui.dart';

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
