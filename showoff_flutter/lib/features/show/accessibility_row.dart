import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../app/platform_bridge.dart';
import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';

/// The optional Accessibility permission that lets a window scene raise
/// its exact window (not just its app). Reads `accessibilityStatus` when
/// built and whenever the app comes back to the front; asks
/// (`requestAccessibility`) only when the user clicks Allow.
///
/// With [hideWhenGranted] (the planner) nothing shows once granted;
/// otherwise (settings) a short note says it is on. Nothing shows where the
/// runner cannot tell.
class AccessibilityRow extends ConsumerStatefulWidget {
  /// Creates the row.
  const AccessibilityRow({super.key, this.hideWhenGranted = false});

  /// Show nothing once granted.
  final bool hideWhenGranted;

  /// The Allow button, for tests.
  static const allowKey = ValueKey('accessibility.allow');

  @override
  ConsumerState<AccessibilityRow> createState() => _AccessibilityRowState();
}

class _AccessibilityRowState extends ConsumerState<AccessibilityRow> {
  bool? _granted;
  late final AppLifecycleListener _lifecycle;

  @override
  void initState() {
    super.initState();
    _lifecycle = AppLifecycleListener(
      onResume: () => unawaited(_refresh()),
      onShow: () => unawaited(_refresh()),
    );
    unawaited(_refresh());
  }

  @override
  void dispose() {
    _lifecycle.dispose();
    super.dispose();
  }

  Future<void> _refresh() async {
    final granted = await ref
        .read(platformBridgeProvider)
        .accessibilityGranted();
    if (mounted && granted != _granted) setState(() => _granted = granted);
  }

  Future<void> _allow() async {
    final granted = await ref
        .read(platformBridgeProvider)
        .requestAccessibility();
    if (mounted) setState(() => _granted = granted ?? _granted);
  }

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final granted = _granted;
    if (granted == null || (granted && widget.hideWhenGranted)) {
      return const SizedBox.shrink();
    }
    if (granted) {
      return Text(
        'On: a window scene brings its exact window to the front.',
        key: const ValueKey('accessibility.granted'),
        style: TextStyle(color: c.secondary, fontSize: ShowOffFontSize.caption),
      );
    }
    return Row(
      key: const ValueKey('accessibility.row'),
      children: [
        Icon(ShowOffIcons.info, size: 15, color: c.secondary),
        const SizedBox(width: 6),
        Expanded(
          child: Text(
            'Raise the exact window (needs Accessibility)',
            style: TextStyle(color: c.text, fontSize: ShowOffFontSize.body),
          ),
        ),
        ActionButton(
          key: AccessibilityRow.allowKey,
          label: 'Allow…',
          onPressed: () => unawaited(_allow()),
        ),
      ],
    );
  }
}
