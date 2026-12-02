import 'package:material_ui/material_ui.dart';

import 'icons.dart';
import 'theme.dart';

/// A transient message in a window's bar (DESIGN.md "Dialogs and sheets":
/// transient messages go in the window's bar): Caption, Secondary, or Danger
/// with an icon for an error, or Secondary with a warning icon for a
/// lasting problem.
class BarMessage extends StatelessWidget {
  /// Creates the message.
  const BarMessage(
    this.text, {
    super.key,
    this.error = false,
    this.warning = false,
  });

  /// What it says.
  final String text;

  /// Whether it is an error (Danger, with an icon).
  final bool error;

  /// Whether it is a lasting problem (Secondary, with a warning icon).
  final bool warning;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final color = error ? c.danger : c.secondary;
    return Semantics(
      liveRegion: true,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (error || warning) ...[
            Icon(
              error ? ShowOffIcons.error : ShowOffIcons.warning,
              size: 14,
              color: color,
            ),
            const SizedBox(width: ShowOffSpace.xs),
          ],
          Flexible(
            child: Text(
              text,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: ShowOffType.caption.copyWith(color: color),
            ),
          ),
        ],
      ),
    );
  }
}
