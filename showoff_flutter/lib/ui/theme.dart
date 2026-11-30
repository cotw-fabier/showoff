import 'package:material_ui/material_ui.dart';

/// ShowOff's colours. One set per brightness; everything on screen takes its
/// colour from here, not from Material's generated scheme.
@immutable
class ShowOffColors extends ThemeExtension<ShowOffColors> {
  /// Creates a colour set.
  const ShowOffColors({
    required this.window,
    required this.bar,
    required this.surface,
    required this.well,
    required this.border,
    required this.text,
    required this.secondary,
    required this.accent,
    required this.onAccent,
    required this.selection,
    required this.danger,
    required this.ok,
  });

  /// The colours for [brightness].
  factory ShowOffColors.of(Brightness brightness) =>
      brightness == Brightness.dark ? _dark : _light;

  static const _light = ShowOffColors(
    window: Color(0xFFF6F6F7),
    bar: Color(0xFFECECEE),
    surface: Color(0xFFFFFFFF),
    well: Color(0xFFE6E6E9),
    border: Color(0xFFD6D6DB),
    text: Color(0xFF1D1D1F),
    secondary: Color(0xFF6B6B72),
    accent: Color(0xFF4F4FCF),
    onAccent: Color(0xFFFFFFFF),
    selection: Color(0x244F4FCF),
    danger: Color(0xFFC9281C),
    ok: Color(0xFF1F8A4C),
  );

  static const _dark = ShowOffColors(
    window: Color(0xFF1D1D1F),
    bar: Color(0xFF262629),
    surface: Color(0xFF2C2C30),
    well: Color(0xFF151517),
    border: Color(0xFF3B3B40),
    text: Color(0xFFF2F2F4),
    secondary: Color(0xFF9C9CA4),
    accent: Color(0xFF8F8FF7),
    onAccent: Color(0xFF111114),
    selection: Color(0x388F8FF7),
    danger: Color(0xFFFF6B5E),
    ok: Color(0xFF4CC38A),
  );

  /// The window background.
  final Color window;

  /// Toolbars and the action bar.
  final Color bar;

  /// Fields, buttons and cards.
  final Color surface;

  /// Behind thumbnails and previews.
  final Color well;

  /// Hairlines.
  final Color border;

  /// Primary text.
  final Color text;

  /// Secondary text and icons.
  final Color secondary;

  /// The one accent: selection, focus, the primary button.
  final Color accent;

  /// Text on [accent].
  final Color onAccent;

  /// The fill behind a selected item.
  final Color selection;

  /// Destructive actions and errors.
  final Color danger;

  /// A granted permission.
  final Color ok;

  @override
  ShowOffColors copyWith() => this;

  @override
  ShowOffColors lerp(ShowOffColors? other, double t) =>
      t < 0.5 ? this : other ?? this;
}

/// The colours in effect at [context].
extension ShowOffTheme on BuildContext {
  /// The colours in effect here.
  ShowOffColors get colors => Theme.of(this).extension<ShowOffColors>()!;
}

const _systemFont = '.AppleSystemUIFont';

/// Control height: macOS regular controls are 22 to 28 points.
const double controlHeight = 26;

/// Corner radius of controls.
const double controlRadius = 6;

/// The theme for [brightness]: system font at 13 points, compact, no ink
/// splashes, hairline borders.
ThemeData showOffTheme(Brightness brightness) {
  final c = ShowOffColors.of(brightness);
  final base = ThemeData(
    brightness: brightness,
    fontFamily: _systemFont,
    visualDensity: VisualDensity.compact,
    splashFactory: NoSplash.splashFactory,
    colorScheme:
        ColorScheme.fromSeed(
          seedColor: c.accent,
          brightness: brightness,
        ).copyWith(
          primary: c.accent,
          onPrimary: c.onAccent,
          surface: c.window,
          onSurface: c.text,
          error: c.danger,
          outline: c.border,
        ),
  );
  final shape = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(controlRadius),
  );
  const label = TextStyle(
    fontFamily: _systemFont,
    fontSize: 13,
    fontWeight: FontWeight.w500,
  );
  OutlineInputBorder field(Color color, [double width = 1]) =>
      OutlineInputBorder(
        borderRadius: BorderRadius.circular(controlRadius),
        borderSide: BorderSide(color: color, width: width),
      );
  return base.copyWith(
    extensions: [c],
    scaffoldBackgroundColor: c.window,
    hoverColor: c.text.withValues(alpha: 0.06),
    highlightColor: const Color(0x00000000),
    dividerColor: c.border,
    textTheme: base.textTheme
        .copyWith(
          bodyMedium: const TextStyle(fontSize: 13, height: 1.3),
          bodySmall: const TextStyle(fontSize: 11.5, height: 1.3),
          titleSmall: const TextStyle(
            fontSize: 11.5,
            fontWeight: FontWeight.w600,
            letterSpacing: 0.3,
          ),
          titleMedium: const TextStyle(
            fontSize: 15,
            fontWeight: FontWeight.w600,
          ),
        )
        .apply(
          // The replaced styles above carry no family of their own.
          fontFamily: _systemFont,
          bodyColor: c.text,
          displayColor: c.text,
        ),
    textSelectionTheme: TextSelectionThemeData(
      cursorColor: c.accent,
      selectionColor: c.selection,
    ),
    inputDecorationTheme: InputDecorationThemeData(
      isDense: true,
      filled: true,
      fillColor: c.surface,
      hoverColor: c.surface,
      contentPadding: const EdgeInsets.symmetric(horizontal: 8, vertical: 7),
      hintStyle: TextStyle(fontSize: 13, color: c.secondary),
      errorStyle: TextStyle(fontSize: 11.5, color: c.danger),
      border: field(c.border),
      enabledBorder: field(c.border),
      focusedBorder: field(c.accent, 2),
      errorBorder: field(c.danger),
      focusedErrorBorder: field(c.danger, 2),
    ),
    textButtonTheme: TextButtonThemeData(
      style: ButtonStyle(
        minimumSize: const WidgetStatePropertyAll(Size(0, controlHeight)),
        padding: const WidgetStatePropertyAll(
          EdgeInsets.symmetric(horizontal: 8),
        ),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        shape: WidgetStatePropertyAll(shape),
        textStyle: const WidgetStatePropertyAll(label),
        foregroundColor: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.disabled)
              ? c.secondary.withValues(alpha: 0.5)
              : c.text,
        ),
        side: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.focused)
              ? BorderSide(color: c.accent, width: 2)
              : null,
        ),
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: ButtonStyle(
        minimumSize: const WidgetStatePropertyAll(Size(0, controlHeight)),
        padding: const WidgetStatePropertyAll(
          EdgeInsets.symmetric(horizontal: 10),
        ),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        shape: WidgetStatePropertyAll(shape),
        textStyle: const WidgetStatePropertyAll(label),
        elevation: const WidgetStatePropertyAll(0),
        backgroundColor: WidgetStatePropertyAll(c.accent),
        foregroundColor: WidgetStatePropertyAll(c.onAccent),
      ),
    ),
    tooltipTheme: TooltipThemeData(
      waitDuration: const Duration(milliseconds: 600),
      textStyle: TextStyle(fontSize: 11.5, color: c.window),
      decoration: BoxDecoration(
        color: c.text,
        borderRadius: BorderRadius.circular(4),
      ),
    ),
  );
}
