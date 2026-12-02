// The window's sheet (DESIGN.md "Dialogs and sheets"): a panel attached to
// the top edge of the window, the way a macOS sheet hangs from the title
// bar. It replaces Material dialogs everywhere: Return takes the default
// action, Esc cancels, and nothing about it is Material but the text fields
// it may hold.

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../app/platform_bridge.dart';
import 'controls.dart';
import 'theme.dart';

/// Shows the sheet [builder] makes over the window of [context], and
/// resolves to what it pops with (null when cancelled).
///
/// The sheet slides down from the top edge in 200 ms, easing out (none with
/// Reduce Motion); the window behind it is dimmed slightly and takes no
/// clicks.
Future<T?> showSheet<T>(
  BuildContext context, {
  required WidgetBuilder builder,
}) {
  final colors = context.colors;
  final motion = context.motion;
  return Navigator.of(context)
      .push(SheetRoute<T>(builder: builder, colors: colors, motion: motion));
}

/// The route [showSheet] pushes.
class SheetRoute<T> extends PopupRoute<T> {
  /// Creates the route.
  SheetRoute({
    required this.builder,
    required this.colors,
    required this.motion,
  });

  /// Builds the sheet's content (usually a [ShowOffSheet]).
  final WidgetBuilder builder;

  /// The colours at the opener.
  final ShowOffColors colors;

  /// The motion at the opener.
  final ShowOffMotion motion;

  @override
  Color? get barrierColor => ShowOffPalette.sheetScrim;

  @override
  bool get barrierDismissible => false;

  @override
  String? get barrierLabel => 'Sheet';

  @override
  Duration get transitionDuration => motion.panel;

  @override
  Duration get reverseTransitionDuration => motion.fast;

  @override
  Widget buildPage(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
  ) => Align(
    alignment: Alignment.topCenter,
    child: Material(type: MaterialType.transparency, child: builder(context)),
  );

  @override
  Widget buildTransitions(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) => ClipRect(
    child: SlideTransition(
      position: Tween(
        begin: const Offset(0, -1),
        end: Offset.zero,
      ).animate(CurvedAnimation(parent: animation, curve: ShowOffMotion.curve)),
      child: child,
    ),
  );
}

/// A sheet: a Heading title, the content, and the buttons at the bottom
/// right. Return calls [onReturn] (the default action), Esc calls [onEscape]
/// (cancel; by default it pops with null).
///
/// It sits on Surface with a hairline on its sides and bottom and 10 pt
/// bottom corners, and casts the popover shadow: it is a layer above the
/// window, not part of it.
class ShowOffSheet extends StatelessWidget {
  /// Creates the sheet.
  const ShowOffSheet({
    super.key,
    this.title,
    required this.child,
    this.actions = const [],
    this.onReturn,
    this.onEscape,
    this.width = 480,
    this.keys = const {},
  });

  /// The sheet's one Heading line.
  final String? title;

  /// What it asks.
  final Widget child;

  /// Its buttons, cancel first and the default last.
  final List<Widget> actions;

  /// Return: the default action; null when there is none (or it is off).
  final VoidCallback? onReturn;

  /// Esc: cancel. Pops with null when not given.
  final VoidCallback? onEscape;

  /// The sheet's width; it never exceeds the window less 32 points.
  final double width;

  /// More keys the sheet answers (digits for a choice, for example).
  final Map<ShortcutActivator, VoidCallback> keys;

  /// The sheet itself, for finding it.
  static const sheetKey = ValueKey('sheet');

  KeyEventResult _onKey(BuildContext context, KeyEvent event) {
    if (event is! KeyDownEvent || PlatformBridge.panelHasTheKeys) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.escape) {
      (onEscape ?? () => Navigator.of(context).pop())();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.enter ||
        key == LogicalKeyboardKey.numpadEnter) {
      if (onReturn == null) return KeyEventResult.ignored;
      onReturn!();
      return KeyEventResult.handled;
    }
    for (final MapEntry(key: activator, value: action) in keys.entries) {
      if (activator.accepts(event, HardwareKeyboard.instance)) {
        action();
        return KeyEventResult.handled;
      }
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final size = MediaQuery.sizeOf(context);
    final radius = const Radius.circular(ShowOffRadius.md);
    return Focus(
      autofocus: true,
      onKeyEvent: (_, event) => _onKey(context, event),
      child: Semantics(
        scopesRoute: true,
        namesRoute: true,
        explicitChildNodes: true,
        label: title,
        child: Container(
          key: sheetKey,
          constraints: BoxConstraints(
            maxWidth: (size.width - 2 * ShowOffSpace.lg).clamp(0, width),
            maxHeight: (size.height - ShowOffSpace.xl).clamp(0, size.height),
          ),
          decoration: BoxDecoration(
            color: c.surface,
            border: Border(
              left: BorderSide(color: c.border),
              right: BorderSide(color: c.border),
              bottom: BorderSide(color: c.border),
            ),
            borderRadius: BorderRadius.only(
              bottomLeft: radius,
              bottomRight: radius,
            ),
            boxShadow: popoverShadow,
          ),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(
              ShowOffSpace.xl,
              ShowOffSpace.lg,
              ShowOffSpace.xl,
              ShowOffSpace.lg,
            ),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (title != null) ...[
                  Text(
                    title!,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: ShowOffType.heading.copyWith(color: c.text),
                  ),
                  const SizedBox(height: ShowOffSpace.lg),
                ],
                Flexible(child: child),
                if (actions.isNotEmpty) ...[
                  const SizedBox(height: ShowOffSpace.xl),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.end,
                    children: [
                      for (final (i, a) in actions.indexed) ...[
                        if (i > 0) const SizedBox(width: ShowOffSpace.sm),
                        a,
                      ],
                    ],
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}

/// The Cancel button of a sheet: Esc.
class SheetCancel extends StatelessWidget {
  /// Creates the button; [onPressed] pops with null by default.
  const SheetCancel({super.key, this.onPressed});

  /// What Cancel does.
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) => ActionButton(
    label: 'Cancel',
    shortcut: 'Esc',
    onPressed: onPressed ?? () => Navigator.of(context).pop(),
  );
}
