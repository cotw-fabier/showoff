// ShowOff's design tokens: the Dart half of the one token set. The Swift half
// is `macos/Runner/DesignTokens.swift`; both carry DESIGN.md's frontmatter
// names and values, by hand, and each side pins them in a test
// (`test/theme_test.dart` here).

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

/// DESIGN.md `colors`, by name. Views do not read these directly: they read
/// [ShowOffColors] (which resolves brightness, the system accent and the
/// accessibility flags), except for floats, which are the same in both
/// appearances.
abstract final class ShowOffPalette {
  /// `accent-fallback-light`: the accent on light when the system gives none.
  static const accentFallbackLight = Color(0xFF007AFF);

  /// `accent-fallback-dark`: the accent on dark and on floats.
  static const accentFallbackDark = Color(0xFF0A84FF);

  /// `recording-red`: recording and live state only.
  static const recordingRed = Color(0xFFFF3B30);

  /// `butterfly-yellow`: the logo's colour, never an interface colour.
  static const butterflyYellow = Color(0xFFF5C542);

  /// `window-light`.
  static const windowLight = Color(0xFFF6F6F7);

  /// `bar-light`.
  static const barLight = Color(0xFFECECEE);

  /// `surface-light`.
  static const surfaceLight = Color(0xFFFCFCFD);

  /// `well-light`.
  static const wellLight = Color(0xFFE6E6E9);

  /// `border-light`.
  static const borderLight = Color(0xFFD6D6DB);

  /// `text-light`.
  static const textLight = Color(0xFF1D1D1F);

  /// `secondary-light`.
  static const secondaryLight = Color(0xFF6B6B72);

  /// `danger-light`.
  static const dangerLight = Color(0xFFC9281C);

  /// `ok-light`.
  static const okLight = Color(0xFF1F8A4C);

  /// `window-dark`.
  static const windowDark = Color(0xFF1D1D1F);

  /// `bar-dark`.
  static const barDark = Color(0xFF262629);

  /// `surface-dark`.
  static const surfaceDark = Color(0xFF2C2C30);

  /// `well-dark`.
  static const wellDark = Color(0xFF151517);

  /// `border-dark`.
  static const borderDark = Color(0xFF3B3B40);

  /// `text-dark`.
  static const textDark = Color(0xFFF2F2F4);

  /// `secondary-dark`.
  static const secondaryDark = Color(0xFF9C9CA4);

  /// `danger-dark`.
  static const dangerDark = Color(0xFFFF6B5E);

  /// `ok-dark`.
  static const okDark = Color(0xFF4CC38A);

  /// `clip-video`: a video clip's muted fill.
  static const clipVideo = Color(0xFF4A6078);

  /// `clip-audio`: an audio clip's muted fill.
  static const clipAudio = Color(0xFF4B6B5C);

  /// `clip-annotation`: an annotation segment's muted fill.
  static const clipAnnotation = Color(0xFF7A6A45);

  /// `clip-slide`: a slide clip's muted fill.
  static const clipSlide = Color(0xFF5C5C66);

  /// `angle-1`: the first camera angle (and every fourth after it).
  static const angle1 = Color(0xFF3F6E73);

  /// `angle-2`.
  static const angle2 = Color(0xFF7A6A45);

  /// `angle-3`.
  static const angle3 = Color(0xFF7A5560);

  /// `angle-4`.
  static const angle4 = Color(0xFF55607A);

  /// `float-bg`: the one dark backing of everything over the screen.
  static const floatBg = Color(0xF5171719);

  /// `float-border`: the float's 1-point edge.
  static const floatBorder = Color(0x2EFFFFFF);

  /// `float-text`.
  static const floatText = Color(0xFFF2F2F4);

  /// `float-secondary`.
  static const floatSecondary = Color(0xB3F2F2F4);

  /// The float's edge with Increase Contrast on (not in DESIGN.md; the same
  /// value as `floatBorderHighContrast` in `DesignTokens.swift`).
  static const floatBorderHighContrast = Color(0x8CFFFFFF);

  /// A microphone level meter in its safe range (on floats).
  static const meterOk = okDark;

  /// A level meter near the top: not in DESIGN.md, which has no warning
  /// colour; kept from the old meter.
  static const meterHot = Color(0xFFFFD60A);

  /// A level meter clipping.
  static const meterClip = dangerDark;

  /// The text colour on an accent too light for white (Decision 2).
  static const onLightAccent = textLight;

  /// White, for text on the accent. Not a surface colour.
  static const white = Color(0xFFFFFFFF);

  /// The dim over a window while a sheet is attached to it. Not in
  /// DESIGN.md; light enough that the window still reads behind it.
  static const sheetScrim = Color(0x1F000000);

  /// Nothing.
  static const transparent = Color(0x00000000);

  /// Where the user's media has no pixels: behind a letterboxed preview, a
  /// stage or presenter screen. Media, not chrome (the user's black).
  static const mediaBlack = Color(0xFF000000);
}

/// What the editors draw over the user's picture (crop, selection handles,
/// guides). It sits on arbitrary content, so it is light on a dark scrim, in
/// both appearances, like the floats.
abstract final class ShowOffCanvas {
  /// The dim outside a crop or a camera frame.
  static const scrim = Color(0x8C000000);

  /// Thin guides over the picture (rule of thirds, frame edges).
  static const guide = Color(0x66FFFFFF);

  /// The light halo under a selection outline, so it holds over dark media.
  static const halo = Color(0x99FFFFFF);

  /// A crop frame and the fill of a handle.
  static const handle = ShowOffPalette.white;

  /// The opacity of the accent filling a selection marquee (its outline is
  /// the accent itself).
  static const marqueeFill = 0.10;

  /// The stand-in for a blur or pixelate effect where the core cannot draw
  /// it, and its hatching.
  static const effect = Color(0x99808080);

  /// The hatching over [effect].
  static const effectHatch = guide;
}

/// The video editor's timeline kinds and the camera angles (DESIGN.md
/// "Timeline"): a muted fill per kind, labels in `float-text`. Markers and
/// keys take theme colours (Secondary, Text, the accent), resolved by the
/// painter, so they are not here.
abstract final class ShowOffTimeline {
  /// A video clip.
  static const video = ShowOffPalette.clipVideo;

  /// An audio clip, and a voiceover take that is kept.
  static const audio = ShowOffPalette.clipAudio;

  /// An annotation segment.
  static const annotation = ShowOffPalette.clipAnnotation;

  /// A slide clip (a storyboard's video track).
  static const slide = ShowOffPalette.clipSlide;

  /// Text on a clip.
  static const label = ShowOffPalette.floatText;

  /// A take being recorded: live state, so Recording Red.
  static const take = ShowOffPalette.recordingRed;

  /// The camera angles, in order; an angle takes `angles[i % length]` and
  /// always shows its number beside the colour.
  static const angles = [
    ShowOffPalette.angle1,
    ShowOffPalette.angle2,
    ShowOffPalette.angle3,
    ShowOffPalette.angle4,
  ];

  /// An angle whose source is not live (a slide or clip scene).
  static const angleOffline = ShowOffPalette.clipSlide;
}

/// The WCAG 2.1 contrast ratio of [a] against [b], 1 to 21. Alpha is ignored.
double contrastRatio(Color a, Color b) {
  final la = _luminance(a);
  final lb = _luminance(b);
  return (math.max(la, lb) + 0.05) / (math.min(la, lb) + 0.05);
}

double _luminance(Color c) {
  double channel(double v) =>
      v <= 0.04045 ? v / 12.92 : math.pow((v + 0.055) / 1.055, 2.4).toDouble();
  return 0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b);
}

/// The contrast white text must reach on the accent before ShowOff switches
/// to dark text. See [textOnAccent].
const double onAccentMinContrast = 3.5;

/// The text colour on [accent]: white, unless white's contrast against it is
/// under [onAccentMinContrast], then `#1D1D1F`.
///
/// Decision 2 of the wave plan says 4.5:1, but at 4.5 Apple's own blues
/// (white on `#007AFF` is 4.0:1, on `#0A84FF` 3.6:1) would take dark text,
/// against DESIGN.md's `button-primary` and `tool-button-selected` (white on
/// both fallbacks), which is normative. 3.5 keeps white on both blues and
/// switches graphite (`#8C8C8C`, 3.4:1) and yellow (`#FFC600`, 1.6:1) to
/// dark text. Recorded in `docs/notes/20261201183521-1.md`.
Color textOnAccent(Color accent) =>
    contrastRatio(ShowOffPalette.white, accent) < onAccentMinContrast
    ? ShowOffPalette.onLightAccent
    : ShowOffPalette.white;

/// What the system says about colour and the accessibility display options,
/// from the runner (`appearance` / `appearanceChanged` on `showoff/app`).
@immutable
class Appearance {
  /// Creates an appearance.
  const Appearance({
    this.accentLight = ShowOffPalette.accentFallbackLight,
    this.accentDark = ShowOffPalette.accentFallbackDark,
    this.reduceMotion = false,
    this.reduceTransparency = false,
    this.increaseContrast = false,
  });

  /// What Dart uses when the runner does not answer: the fallback accents
  /// and every flag off.
  static const fallback = Appearance();

  /// Reads the contract's map. A missing or malformed entry takes its
  /// [fallback] value.
  factory Appearance.fromMap(Map<Object?, Object?> map) {
    Color accent(Object? value, Color otherwise) =>
        (value is String ? parseHexColor(value) : null) ?? otherwise;
    bool flag(Object? value) => value == true;
    return Appearance(
      accentLight: accent(
        map['accent_light'],
        ShowOffPalette.accentFallbackLight,
      ),
      accentDark: accent(map['accent_dark'], ShowOffPalette.accentFallbackDark),
      reduceMotion: flag(map['reduce_motion']),
      reduceTransparency: flag(map['reduce_transparency']),
      increaseContrast: flag(map['increase_contrast']),
    );
  }

  /// `controlAccentColor` in the aqua appearance.
  final Color accentLight;

  /// `controlAccentColor` in the dark aqua appearance; also the floats'.
  final Color accentDark;

  /// System Settings, Accessibility, Display, Reduce motion.
  final bool reduceMotion;

  /// Reduce transparency.
  final bool reduceTransparency;

  /// Increase contrast.
  final bool increaseContrast;

  @override
  bool operator ==(Object other) =>
      other is Appearance &&
      other.accentLight == accentLight &&
      other.accentDark == accentDark &&
      other.reduceMotion == reduceMotion &&
      other.reduceTransparency == reduceTransparency &&
      other.increaseContrast == increaseContrast;

  @override
  int get hashCode => Object.hash(
    accentLight,
    accentDark,
    reduceMotion,
    reduceTransparency,
    increaseContrast,
  );

  @override
  String toString() =>
      'Appearance($accentLight, $accentDark, motion: ${!reduceMotion}, '
      'transparency: ${!reduceTransparency}, contrast+: $increaseContrast)';
}

/// `#RRGGBB` or `#RRGGBBAA` as a colour; null when it is neither.
Color? parseHexColor(String hex) {
  final digits = hex.startsWith('#') ? hex.substring(1) : hex;
  if (digits.length != 6 && digits.length != 8) return null;
  final value = int.tryParse(digits, radix: 16);
  if (value == null) return null;
  return digits.length == 6
      ? Color(0xFF000000 | value)
      : Color(((value & 0xFF) << 24) | (value >> 8));
}

/// ShowOff's colours. One set per brightness and appearance; everything on
/// screen takes its colour from here, not from Material's generated scheme.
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
    required this.floatAccent,
    required this.onFloatAccent,
    required this.floatBg,
    required this.floatBorder,
    this.recording = ShowOffPalette.recordingRed,
    this.floatText = ShowOffPalette.floatText,
    this.floatSecondary = ShowOffPalette.floatSecondary,
  });

  /// The colours for [brightness] under [appearance].
  ///
  /// Increase Contrast draws hairlines in Secondary (and float edges at 55 %
  /// white); Reduce Transparency makes the float backing opaque.
  factory ShowOffColors.of(
    Brightness brightness, [
    Appearance appearance = Appearance.fallback,
  ]) {
    final dark = brightness == Brightness.dark;
    final accent = dark ? appearance.accentDark : appearance.accentLight;
    final secondary = dark
        ? ShowOffPalette.secondaryDark
        : ShowOffPalette.secondaryLight;
    final contrast = appearance.increaseContrast;
    return ShowOffColors(
      window: dark ? ShowOffPalette.windowDark : ShowOffPalette.windowLight,
      bar: dark ? ShowOffPalette.barDark : ShowOffPalette.barLight,
      surface: dark ? ShowOffPalette.surfaceDark : ShowOffPalette.surfaceLight,
      well: dark ? ShowOffPalette.wellDark : ShowOffPalette.wellLight,
      border: contrast
          ? secondary
          : dark
          ? ShowOffPalette.borderDark
          : ShowOffPalette.borderLight,
      text: dark ? ShowOffPalette.textDark : ShowOffPalette.textLight,
      secondary: secondary,
      accent: accent,
      onAccent: textOnAccent(accent),
      selection: accent.withValues(
        alpha: dark ? selectionDark : selectionLight,
      ),
      danger: dark ? ShowOffPalette.dangerDark : ShowOffPalette.dangerLight,
      ok: dark ? ShowOffPalette.okDark : ShowOffPalette.okLight,
      floatAccent: appearance.accentDark,
      onFloatAccent: textOnAccent(appearance.accentDark),
      floatBg: appearance.reduceTransparency
          ? ShowOffPalette.floatBg.withValues(alpha: 1)
          : ShowOffPalette.floatBg,
      floatBorder: contrast
          ? ShowOffPalette.floatBorderHighContrast
          : ShowOffPalette.floatBorder,
    );
  }

  /// The selection fill's opacity of the accent on light.
  static const selectionLight = 0.14;

  /// The selection fill's opacity of the accent on dark.
  static const selectionDark = 0.22;

  /// The window background.
  final Color window;

  /// Toolbars, the action bar, sidebars and inspectors.
  final Color bar;

  /// Fields, menus and popovers.
  final Color surface;

  /// Behind thumbnails, the viewer and the timeline.
  final Color well;

  /// Hairlines.
  final Color border;

  /// Primary text.
  final Color text;

  /// Labels, icons at rest and hints.
  final Color secondary;

  /// The Mac's accent: selection, focus, the primary button.
  final Color accent;

  /// Text on [accent].
  final Color onAccent;

  /// The fill behind a selected item: the accent at 14 % or 22 %.
  final Color selection;

  /// Destructive actions and errors.
  final Color danger;

  /// A granted permission or a finished export.
  final Color ok;

  /// Recording and live state only.
  final Color recording;

  /// The accent on a float (always the dark-appearance accent).
  final Color floatAccent;

  /// Text and icons on [floatAccent].
  final Color onFloatAccent;

  /// The float backing.
  final Color floatBg;

  /// The float's 1-point edge.
  final Color floatBorder;

  /// Text on a float.
  final Color floatText;

  /// Secondary text on a float.
  final Color floatSecondary;

  /// The 6 % Text tint of a hovered control.
  Color get hover => text.withValues(alpha: 0.06);

  /// The 12 % Text tint of a pressed control.
  Color get pressed => text.withValues(alpha: 0.12);

  /// The 12 % white tint of a hovered tool button on a float.
  Color get floatHover => ShowOffPalette.white.withValues(alpha: 0.12);

  @override
  ShowOffColors copyWith() => this;

  @override
  ShowOffColors lerp(ShowOffColors? other, double t) =>
      t < 0.5 ? this : other ?? this;
}

/// DESIGN.md `rounded`. Four radii only.
abstract final class ShowOffRadius {
  /// 4: thumbnails, clips, tooltips, keycaps.
  static const double xs = 4;

  /// 6: controls.
  static const double sm = 6;

  /// 10: popovers and menus.
  static const double md = 10;

  /// 14: floats.
  static const double lg = 14;
}

/// DESIGN.md `spacing`: the 4-point grid.
abstract final class ShowOffSpace {
  /// 4.
  static const double xs = 4;

  /// 8.
  static const double sm = 8;

  /// 12.
  static const double md = 12;

  /// 16.
  static const double lg = 16;

  /// 24.
  static const double xl = 24;
}

/// DESIGN.md's six font sizes (the Six Sizes Rule).
abstract final class ShowOffFontSize {
  /// 10: keycaps, ruler ticks, badges. Nothing smaller exists.
  static const double micro = 10;

  /// 11: secondary lines, hints, tooltips, metadata.
  static const double caption = 11;

  /// 13: body, controls and timecode.
  static const double body = 13;

  /// 15: section and item names.
  static const double title = 15;

  /// 17: the recording HUD's timecode.
  static const double hud = 17;

  /// 20: one heading per window at most.
  static const double heading = 20;
}

/// Text on a presenter or stage screen, read from across the room. Content,
/// not chrome, so above the six sizes (wave plan Decision 4).
abstract final class StageFontSize {
  /// A large badge over the slide ("Paused  ·  P to go on").
  static const double badge = 22;

  /// The countdown numeral before a pass starts.
  static const double countdown = 96;
}

/// The system font.
const systemFont = '.AppleSystemUIFont';

/// SF Mono, for timecode and durations only.
const monoFont = '.AppleSystemUIFontMonospaced';

/// Where [monoFont] does not resolve.
const monoFallback = ['SF Mono', 'Menlo'];

/// DESIGN.md `typography`: the type roles. Colour comes from the theme.
abstract final class ShowOffType {
  /// Heading: 600, 20, 1.2.
  static const heading = TextStyle(
    fontFamily: systemFont,
    fontSize: ShowOffFontSize.heading,
    fontWeight: FontWeight.w600,
    height: 1.2,
  );

  /// Title: 600, 15, 1.25.
  static const title = TextStyle(
    fontFamily: systemFont,
    fontSize: ShowOffFontSize.title,
    fontWeight: FontWeight.w600,
    height: 1.25,
  );

  /// Body: 400, 13, 1.3.
  static const body = TextStyle(
    fontFamily: systemFont,
    fontSize: ShowOffFontSize.body,
    fontWeight: FontWeight.w400,
    height: 1.3,
  );

  /// Control: 500, 13, 1.2.
  static const control = TextStyle(
    fontFamily: systemFont,
    fontSize: ShowOffFontSize.body,
    fontWeight: FontWeight.w500,
    height: 1.2,
  );

  /// Caption: 400, 11, 1.3.
  static const caption = TextStyle(
    fontFamily: systemFont,
    fontSize: ShowOffFontSize.caption,
    fontWeight: FontWeight.w400,
    height: 1.3,
  );

  /// Micro: 500, 10, 1.2.
  static const micro = TextStyle(
    fontFamily: systemFont,
    fontSize: ShowOffFontSize.micro,
    fontWeight: FontWeight.w500,
    height: 1.2,
  );

  /// Timecode: SF Mono 500, 13, 1.2, tabular figures.
  static const timecode = TextStyle(
    fontFamily: monoFont,
    fontFamilyFallback: monoFallback,
    fontSize: ShowOffFontSize.body,
    fontWeight: FontWeight.w500,
    height: 1.2,
    fontFeatures: [FontFeature.tabularFigures()],
  );

  /// The recording HUD's timecode: SF Mono 600, 17.
  static const hudTimecode = TextStyle(
    fontFamily: monoFont,
    fontFamilyFallback: monoFallback,
    fontSize: ShowOffFontSize.hud,
    fontWeight: FontWeight.w600,
    height: 1.2,
    fontFeatures: [FontFeature.tabularFigures()],
  );
}

/// DESIGN.md's motion, resolved for Reduce Motion: with it on every duration
/// is zero.
@immutable
class ShowOffMotion extends ThemeExtension<ShowOffMotion> {
  /// Motion with Reduce Motion [reduced] or not.
  const ShowOffMotion({this.reduced = false});

  /// Selection, popovers, tooltips and panel reveals.
  static const fastDuration = Duration(milliseconds: 150);

  /// A sidebar or inspector opening.
  static const panelDuration = Duration(milliseconds: 200);

  /// How long the pointer rests before a tooltip shows. Not motion: it holds
  /// with Reduce Motion too.
  static const tooltipWait = Duration(milliseconds: 400);

  /// Ease out, `cubic-bezier(0.25, 1, 0.5, 1)`. Nothing springs.
  static const curve = Cubic(0.25, 1, 0.5, 1);

  /// Whether Reduce Motion is on.
  final bool reduced;

  /// [fastDuration], or zero with Reduce Motion.
  Duration get fast => reduced ? Duration.zero : fastDuration;

  /// [panelDuration], or zero with Reduce Motion.
  Duration get panel => reduced ? Duration.zero : panelDuration;

  @override
  ShowOffMotion copyWith({bool? reduced}) =>
      ShowOffMotion(reduced: reduced ?? this.reduced);

  @override
  ShowOffMotion lerp(ShowOffMotion? other, double t) =>
      t < 0.5 ? this : other ?? this;
}

/// The tokens in effect at a [BuildContext].
extension ShowOffTheme on BuildContext {
  /// The colours in effect here.
  ShowOffColors get colors => Theme.of(this).extension<ShowOffColors>()!;

  /// The motion in effect here: Reduce Motion from the runner or from the
  /// platform's own accessibility features.
  ShowOffMotion get motion {
    final motion =
        Theme.of(this).extension<ShowOffMotion>() ?? const ShowOffMotion();
    final platform = MediaQuery.maybeDisableAnimationsOf(this) ?? false;
    return platform && !motion.reduced
        ? const ShowOffMotion(reduced: true)
        : motion;
  }
}

/// Control height: macOS regular controls are 22 to 28 points.
const double controlHeight = 26;

/// Corner radius of controls.
const double controlRadius = ShowOffRadius.sm;

/// The float tooltip's shadow (DESIGN.md section 4, Tooltip).
const tooltipShadow = [
  BoxShadow(color: Color(0x40000000), offset: Offset(0, 2), blurRadius: 8),
];

/// The shadow of a popover or menu inside a window (DESIGN.md section 4).
const popoverShadow = [
  BoxShadow(color: Color(0x38000000), offset: Offset(0, 8), blurRadius: 24),
];

/// The float tooltip's decoration.
BoxDecoration floatTooltipDecoration(ShowOffColors c) => BoxDecoration(
  color: c.floatBg,
  border: Border.all(color: c.floatBorder),
  borderRadius: BorderRadius.circular(ShowOffRadius.xs),
  boxShadow: tooltipShadow,
);

/// The float panel's decoration: `float-bg`, 14 pt radius, 1-point
/// `float-border`.
BoxDecoration floatPanelDecoration(ShowOffColors c) => BoxDecoration(
  color: c.floatBg,
  border: Border.all(color: c.floatBorder),
  borderRadius: BorderRadius.circular(ShowOffRadius.lg),
);

/// The theme for [brightness] under [appearance]: system font at 13 points,
/// compact, no ink, hairline borders, instant hover and press.
ThemeData showOffTheme(
  Brightness brightness, [
  Appearance appearance = Appearance.fallback,
]) {
  final c = ShowOffColors.of(brightness, appearance);
  final motion = ShowOffMotion(reduced: appearance.reduceMotion);
  final base = ThemeData(
    brightness: brightness,
    fontFamily: systemFont,
    visualDensity: VisualDensity.compact,
    splashFactory: NoSplash.splashFactory,
    colorScheme:
        ColorScheme.fromSeed(
          seedColor: c.accent,
          brightness: brightness,
        ).copyWith(
          primary: c.accent,
          onPrimary: c.onAccent,
          secondary: c.accent,
          onSecondary: c.onAccent,
          surface: c.window,
          onSurface: c.text,
          onSurfaceVariant: c.secondary,
          surfaceContainerHighest: c.well,
          error: c.danger,
          outline: c.border,
          outlineVariant: c.border,
          shadow: const Color(0x38000000),
          surfaceTint: ShowOffPalette.transparent,
        ),
  );
  final shape = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(ShowOffRadius.sm),
  );
  OutlineInputBorder field(Color color, [double width = 1]) =>
      OutlineInputBorder(
        borderRadius: BorderRadius.circular(ShowOffRadius.sm),
        borderSide: BorderSide(color: color, width: width),
      );
  // Hover 6 %, press 12 %, both instant: the tint is the background, which
  // changes with no animation, instead of an ink overlay, which fades.
  Color? tint(Set<WidgetState> states) => states.contains(WidgetState.disabled)
      ? null
      : states.contains(WidgetState.pressed)
      ? c.pressed
      : states.contains(WidgetState.hovered)
      ? c.hover
      : null;
  const noOverlay = WidgetStatePropertyAll<Color?>(ShowOffPalette.transparent);
  final focusRing = WidgetStateProperty.resolveWith(
    (states) => states.contains(WidgetState.focused)
        ? BorderSide(color: c.accent, width: 2)
        : null,
  );
  return base.copyWith(
    extensions: [c, motion],
    scaffoldBackgroundColor: c.window,
    canvasColor: c.window,
    hoverColor: c.hover,
    focusColor: ShowOffPalette.transparent,
    highlightColor: ShowOffPalette.transparent,
    splashColor: ShowOffPalette.transparent,
    dividerColor: c.border,
    dividerTheme: DividerThemeData(color: c.border, thickness: 1, space: 1),
    textTheme: base.textTheme
        .copyWith(
          headlineSmall: ShowOffType.heading,
          titleLarge: ShowOffType.heading,
          titleMedium: ShowOffType.title,
          titleSmall: ShowOffType.title,
          bodyLarge: ShowOffType.body,
          bodyMedium: ShowOffType.body,
          bodySmall: ShowOffType.caption,
          labelLarge: ShowOffType.control,
          labelMedium: ShowOffType.caption,
          labelSmall: ShowOffType.micro,
        )
        .apply(bodyColor: c.text, displayColor: c.text),
    textSelectionTheme: TextSelectionThemeData(
      cursorColor: c.accent,
      selectionColor: c.selection,
    ),
    inputDecorationTheme: InputDecorationThemeData(
      isDense: true,
      filled: true,
      fillColor: c.surface,
      hoverColor: c.surface,
      contentPadding: const EdgeInsets.symmetric(
        horizontal: ShowOffSpace.sm,
        vertical: 7,
      ),
      hintStyle: ShowOffType.body.copyWith(color: c.secondary),
      errorStyle: ShowOffType.caption.copyWith(color: c.danger),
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
          EdgeInsets.symmetric(horizontal: ShowOffSpace.sm),
        ),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        animationDuration: Duration.zero,
        splashFactory: NoSplash.splashFactory,
        overlayColor: noOverlay,
        backgroundColor: WidgetStateProperty.resolveWith(tint),
        shape: WidgetStatePropertyAll(shape),
        textStyle: const WidgetStatePropertyAll(ShowOffType.control),
        foregroundColor: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.disabled)
              ? c.secondary.withValues(alpha: 0.5)
              : c.text,
        ),
        side: focusRing,
      ),
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: ButtonStyle(
        minimumSize: const WidgetStatePropertyAll(Size(0, controlHeight)),
        padding: const WidgetStatePropertyAll(
          EdgeInsets.symmetric(horizontal: 10),
        ),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        animationDuration: Duration.zero,
        splashFactory: NoSplash.splashFactory,
        overlayColor: noOverlay,
        shape: WidgetStatePropertyAll(shape),
        textStyle: const WidgetStatePropertyAll(ShowOffType.control),
        elevation: const WidgetStatePropertyAll(0),
        shadowColor: noOverlay,
        backgroundColor: WidgetStateProperty.resolveWith((states) {
          if (states.contains(WidgetState.disabled)) {
            return c.accent.withValues(alpha: 0.5);
          }
          final t = tint(states);
          return t == null ? c.accent : Color.alphaBlend(t, c.accent);
        }),
        foregroundColor: WidgetStatePropertyAll(c.onAccent),
        side: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.focused)
              ? BorderSide(color: c.accent.withValues(alpha: 0.5), width: 2)
              : null,
        ),
      ),
    ),
    iconButtonTheme: IconButtonThemeData(
      style: ButtonStyle(
        minimumSize: const WidgetStatePropertyAll(
          Size(controlHeight, controlHeight),
        ),
        iconSize: const WidgetStatePropertyAll(16),
        padding: const WidgetStatePropertyAll(EdgeInsets.zero),
        tapTargetSize: MaterialTapTargetSize.shrinkWrap,
        animationDuration: Duration.zero,
        splashFactory: NoSplash.splashFactory,
        overlayColor: noOverlay,
        backgroundColor: WidgetStateProperty.resolveWith(tint),
        shape: WidgetStatePropertyAll(shape),
        foregroundColor: WidgetStateProperty.resolveWith(
          (states) => states.contains(WidgetState.disabled)
              ? c.secondary.withValues(alpha: 0.5)
              : states.contains(WidgetState.hovered)
              ? c.text
              : c.secondary,
        ),
        side: focusRing,
      ),
    ),
    checkboxTheme: CheckboxThemeData(
      splashRadius: 0,
      overlayColor: noOverlay,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(ShowOffRadius.xs),
      ),
      fillColor: WidgetStateProperty.resolveWith(
        (states) => states.contains(WidgetState.selected) ? c.accent : null,
      ),
      checkColor: WidgetStatePropertyAll(c.onAccent),
      side: WidgetStateBorderSide.resolveWith(
        (states) => states.contains(WidgetState.selected)
            ? null
            : BorderSide(color: c.secondary),
      ),
    ),
    switchTheme: SwitchThemeData(
      splashRadius: 0,
      overlayColor: noOverlay,
      trackColor: WidgetStateProperty.resolveWith(
        (states) => states.contains(WidgetState.selected) ? c.accent : c.well,
      ),
      trackOutlineColor: WidgetStatePropertyAll(c.border),
      thumbColor: WidgetStatePropertyAll(
        brightness == Brightness.dark ? ShowOffPalette.textDark : c.surface,
      ),
    ),
    sliderTheme: SliderThemeData(
      activeTrackColor: c.accent,
      inactiveTrackColor: c.border,
      thumbColor: c.surface,
      overlayShape: SliderComponentShape.noOverlay,
    ),
    progressIndicatorTheme: ProgressIndicatorThemeData(
      color: c.accent,
      linearTrackColor: c.well,
    ),
    // Popovers, menus and the remaining Material dialogs: Surface, 10 pt
    // radius, a hairline and the popover shadow (DESIGN.md section 4); no
    // tint.
    dialogTheme: DialogThemeData(
      backgroundColor: c.surface,
      surfaceTintColor: ShowOffPalette.transparent,
      elevation: 8,
      shadowColor: popoverShadow.first.color,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(ShowOffRadius.md),
        side: BorderSide(color: c.border),
      ),
      titleTextStyle: ShowOffType.title.copyWith(color: c.text),
      contentTextStyle: ShowOffType.body.copyWith(color: c.text),
    ),
    popupMenuTheme: PopupMenuThemeData(
      color: c.surface,
      surfaceTintColor: ShowOffPalette.transparent,
      elevation: 8,
      shadowColor: popoverShadow.first.color,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(ShowOffRadius.md),
        side: BorderSide(color: c.border),
      ),
      textStyle: ShowOffType.body.copyWith(color: c.text),
    ),
    tooltipTheme: TooltipThemeData(
      waitDuration: ShowOffMotion.tooltipWait,
      padding: const EdgeInsets.symmetric(
        horizontal: ShowOffSpace.sm,
        vertical: ShowOffSpace.xs,
      ),
      textStyle: ShowOffType.caption.copyWith(color: c.floatText),
      decoration: floatTooltipDecoration(c),
    ),
  );
}
