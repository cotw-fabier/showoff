import 'package:material_ui/material_ui.dart';

import 'brand_mark.dart';
import 'controls.dart';
import 'theme.dart';

/// An empty pane (DESIGN.md "Empty states"): centred, the mark at small
/// size, one Heading line, one Body line, and the action with its keycap.
class EmptyState extends StatelessWidget {
  /// Creates the empty state.
  const EmptyState({
    super.key,
    required this.heading,
    required this.body,
    this.action,
    this.shortcut,
    this.onAction,
    this.markSize = 64,
  });

  /// The one Heading line.
  final String heading;

  /// The one Body line.
  final String body;

  /// The action's label, if there is one.
  final String? action;

  /// The action's shortcut, as glyphs.
  final String? shortcut;

  /// Does the action; without it the keycap is shown alone ("⌘N"), with
  /// [action] as words beside it.
  final VoidCallback? onAction;

  /// The mark's size.
  final double markSize;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return Center(
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(ShowOffSpace.xl),
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              MarkView(size: markSize),
              const SizedBox(height: ShowOffSpace.lg),
              Text(
                heading,
                textAlign: TextAlign.center,
                style: ShowOffType.heading.copyWith(color: c.text),
              ),
              const SizedBox(height: ShowOffSpace.sm),
              Text(
                body,
                textAlign: TextAlign.center,
                style: ShowOffType.body.copyWith(color: c.secondary),
              ),
              if (action != null) ...[
                const SizedBox(height: ShowOffSpace.lg),
                if (onAction != null)
                  ActionButton(
                    label: action!,
                    shortcut: shortcut,
                    onPressed: onAction,
                  )
                else
                  Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (shortcut != null) ...[
                        Keycap(shortcut!),
                        const SizedBox(width: ShowOffSpace.sm),
                      ],
                      Text(
                        action!,
                        style: ShowOffType.body.copyWith(color: c.secondary),
                      ),
                    ],
                  ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}
