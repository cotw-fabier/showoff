import 'dart:io';

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_flutter/app/appearance.dart';
import 'package:showoff_flutter/ui/controls.dart';
import 'package:showoff_flutter/ui/theme.dart';
import 'package:showoff_flutter/ui/window_frame.dart';

/// DESIGN.md's frontmatter, read from the repo root, as a flat map of
/// `section.name.key` (or `section.name`) to its raw value.
Map<String, String> designTokens() {
  final text = File('../DESIGN.md').readAsStringSync();
  final front = text.split('\n---\n').first.replaceFirst('---\n', '');
  final tokens = <String, String>{};
  final path = <int, String>{};
  for (final line in front.split('\n')) {
    final m = RegExp(r'^( *)([\w-]+):\s*(.*)$').firstMatch(line);
    if (m == null) continue;
    final depth = m.group(1)!.length ~/ 2;
    path
      ..[depth] = m.group(2)!
      ..removeWhere((d, _) => d > depth);
    final value = m.group(3)!.replaceAll('"', '');
    if (value.isEmpty) continue;
    tokens[[for (var d = 0; d <= depth; d++) path[d]].join('.')] = value;
  }
  return tokens;
}

double px(String value) => double.parse(value.replaceAll('px', ''));

Color hex(String value) => parseHexColor(value)!;

void main() {
  final design = designTokens();

  group('tokens equal DESIGN.md', () {
    test('colours', () {
      const dart = {
        'accent-fallback-light': ShowOffPalette.accentFallbackLight,
        'accent-fallback-dark': ShowOffPalette.accentFallbackDark,
        'recording-red': ShowOffPalette.recordingRed,
        'butterfly-yellow': ShowOffPalette.butterflyYellow,
        'window-light': ShowOffPalette.windowLight,
        'bar-light': ShowOffPalette.barLight,
        'surface-light': ShowOffPalette.surfaceLight,
        'well-light': ShowOffPalette.wellLight,
        'border-light': ShowOffPalette.borderLight,
        'text-light': ShowOffPalette.textLight,
        'secondary-light': ShowOffPalette.secondaryLight,
        'danger-light': ShowOffPalette.dangerLight,
        'ok-light': ShowOffPalette.okLight,
        'window-dark': ShowOffPalette.windowDark,
        'bar-dark': ShowOffPalette.barDark,
        'surface-dark': ShowOffPalette.surfaceDark,
        'well-dark': ShowOffPalette.wellDark,
        'border-dark': ShowOffPalette.borderDark,
        'text-dark': ShowOffPalette.textDark,
        'secondary-dark': ShowOffPalette.secondaryDark,
        'danger-dark': ShowOffPalette.dangerDark,
        'ok-dark': ShowOffPalette.okDark,
        'clip-video': ShowOffPalette.clipVideo,
        'clip-audio': ShowOffPalette.clipAudio,
        'clip-annotation': ShowOffPalette.clipAnnotation,
        'clip-slide': ShowOffPalette.clipSlide,
        'angle-1': ShowOffPalette.angle1,
        'angle-2': ShowOffPalette.angle2,
        'angle-3': ShowOffPalette.angle3,
        'angle-4': ShowOffPalette.angle4,
        'float-bg': ShowOffPalette.floatBg,
        'float-border': ShowOffPalette.floatBorder,
        'float-text': ShowOffPalette.floatText,
        'float-secondary': ShowOffPalette.floatSecondary,
      };
      final names = {
        for (final k in design.keys)
          if (k.startsWith('colors.')) k.substring('colors.'.length),
      };
      expect(names, dart.keys.toSet(), reason: 'every DESIGN.md colour');
      for (final MapEntry(:key, :value) in dart.entries) {
        expect(value, hex(design['colors.$key']!), reason: key);
      }
      // The pinned hex values themselves, so a DESIGN.md edit is a decision.
      expect(ShowOffPalette.surfaceLight, const Color(0xFFFCFCFD));
      expect(ShowOffPalette.floatBg, const Color(0xF5171719));
      expect(ShowOffPalette.accentFallbackDark, const Color(0xFF0A84FF));
    });

    test('the resolved colour sets', () {
      final light = ShowOffColors.of(Brightness.light);
      final dark = ShowOffColors.of(Brightness.dark);
      expect(light.window, hex(design['colors.window-light']!));
      expect(light.bar, hex(design['colors.bar-light']!));
      expect(light.surface, hex(design['colors.surface-light']!));
      expect(light.well, hex(design['colors.well-light']!));
      expect(light.border, hex(design['colors.border-light']!));
      expect(light.text, hex(design['colors.text-light']!));
      expect(light.secondary, hex(design['colors.secondary-light']!));
      expect(light.danger, hex(design['colors.danger-light']!));
      expect(light.ok, hex(design['colors.ok-light']!));
      expect(light.accent, hex(design['colors.accent-fallback-light']!));
      expect(dark.window, hex(design['colors.window-dark']!));
      expect(dark.bar, hex(design['colors.bar-dark']!));
      expect(dark.surface, hex(design['colors.surface-dark']!));
      expect(dark.well, hex(design['colors.well-dark']!));
      expect(dark.border, hex(design['colors.border-dark']!));
      expect(dark.text, hex(design['colors.text-dark']!));
      expect(dark.secondary, hex(design['colors.secondary-dark']!));
      expect(dark.danger, hex(design['colors.danger-dark']!));
      expect(dark.ok, hex(design['colors.ok-dark']!));
      expect(dark.accent, hex(design['colors.accent-fallback-dark']!));
      for (final c in [light, dark]) {
        expect(c.recording, hex(design['colors.recording-red']!));
        expect(c.floatBg, hex(design['colors.float-bg']!));
        expect(c.floatBorder, hex(design['colors.float-border']!));
        expect(c.floatText, hex(design['colors.float-text']!));
        expect(c.floatSecondary, hex(design['colors.float-secondary']!));
        expect(c.floatAccent, hex(design['colors.accent-fallback-dark']!));
      }
      // Selection: the accent at 14 % on light and 22 % on dark.
      expect(light.selection.a, closeTo(0.14, 0.002));
      expect(dark.selection.a, closeTo(0.22, 0.002));
      expect(light.selection.withValues(alpha: 1), light.accent);
    });

    test('type roles', () {
      const roles = {
        'heading': ShowOffType.heading,
        'title': ShowOffType.title,
        'body': ShowOffType.body,
        'control': ShowOffType.control,
        'caption': ShowOffType.caption,
        'micro': ShowOffType.micro,
        'timecode': ShowOffType.timecode,
      };
      for (final MapEntry(:key, :value) in roles.entries) {
        final t = 'typography.$key';
        expect(value.fontSize, px(design['$t.fontSize']!), reason: key);
        expect(
          value.fontWeight!.value,
          int.parse(design['$t.fontWeight']!),
          reason: key,
        );
        expect(value.height, double.parse(design['$t.lineHeight']!));
      }
      expect(ShowOffType.timecode.fontFeatures, [
        const FontFeature.tabularFigures(),
      ]);
      expect(ShowOffType.body.fontFamily, '.AppleSystemUIFont');
      // The Six Sizes Rule.
      expect(
        {
          ShowOffFontSize.micro,
          ShowOffFontSize.caption,
          ShowOffFontSize.body,
          ShowOffFontSize.title,
          ShowOffFontSize.hud,
          ShowOffFontSize.heading,
        },
        {10.0, 11.0, 13.0, 15.0, 17.0, 20.0},
      );
      expect(ShowOffType.hudTimecode.fontSize, 17);
      expect(ShowOffType.hudTimecode.fontWeight, FontWeight.w600);
    });

    test('radii and spacing', () {
      expect(ShowOffRadius.xs, px(design['rounded.xs']!));
      expect(ShowOffRadius.sm, px(design['rounded.sm']!));
      expect(ShowOffRadius.md, px(design['rounded.md']!));
      expect(ShowOffRadius.lg, px(design['rounded.lg']!));
      expect(ShowOffSpace.xs, px(design['spacing.xs']!));
      expect(ShowOffSpace.sm, px(design['spacing.sm']!));
      expect(ShowOffSpace.md, px(design['spacing.md']!));
      expect(ShowOffSpace.lg, px(design['spacing.lg']!));
      expect(ShowOffSpace.xl, px(design['spacing.xl']!));
      expect(controlRadius, ShowOffRadius.sm);
      expect(controlHeight, px(design['components.button-plain.height']!));
    });

    test('motion', () {
      expect(ShowOffMotion.fastDuration, const Duration(milliseconds: 150));
      expect(ShowOffMotion.panelDuration, const Duration(milliseconds: 200));
      expect(ShowOffMotion.tooltipWait, const Duration(milliseconds: 400));
      const curve = ShowOffMotion.curve;
      expect([curve.a, curve.b, curve.c, curve.d], [0.25, 1, 0.5, 1]);
      const reduced = ShowOffMotion(reduced: true);
      expect(reduced.fast, Duration.zero);
      expect(reduced.panel, Duration.zero);
      expect(const ShowOffMotion().fast, ShowOffMotion.fastDuration);
    });
  });

  group('text on the accent', () {
    test('white on the blues, dark on graphite and yellow', () {
      const darkText = Color(0xFF1D1D1F);
      const white = Color(0xFFFFFFFF);
      expect(textOnAccent(const Color(0xFF007AFF)), white);
      expect(textOnAccent(const Color(0xFF0A84FF)), white);
      expect(textOnAccent(const Color(0xFF8C8C8C)), darkText);
      expect(textOnAccent(const Color(0xFFFFC600)), darkText);
      // Dark text clears AA (4.5:1) where it is chosen.
      expect(
        contrastRatio(darkText, const Color(0xFF8C8C8C)),
        greaterThan(4.5),
      );
      expect(
        contrastRatio(darkText, const Color(0xFFFFC600)),
        greaterThan(4.5),
      );
    });

    test('the colour sets follow the accent', () {
      for (final (accent, on) in [
        (const Color(0xFF007AFF), const Color(0xFFFFFFFF)),
        (const Color(0xFF8C8C8C), const Color(0xFF1D1D1F)),
        (const Color(0xFFFFC600), const Color(0xFF1D1D1F)),
      ]) {
        final appearance = Appearance(accentLight: accent, accentDark: accent);
        for (final b in Brightness.values) {
          final c = ShowOffColors.of(b, appearance);
          expect(c.accent, accent);
          expect(c.onAccent, on, reason: '$accent');
          expect(c.onFloatAccent, on, reason: '$accent on a float');
        }
      }
    });

    test('contrast ratio matches WCAG', () {
      expect(
        contrastRatio(const Color(0xFF000000), const Color(0xFFFFFFFF)),
        closeTo(21, 0.01),
      );
      expect(
        contrastRatio(const Color(0xFFFFFFFF), const Color(0xFF007AFF)),
        closeTo(4.02, 0.02),
      );
    });
  });

  group('appearance from the runner', () {
    TestWidgetsFlutterBinding.ensureInitialized();
    const channel = MethodChannel('showoff/app');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    tearDown(() => messenger.setMockMethodCallHandler(channel, null));

    test('falls back when the channel is absent', () async {
      final source = AppearanceSource(channel);
      await source.attach();
      expect(source.value, Appearance.fallback);
      final light = ShowOffColors.of(Brightness.light, source.value);
      final dark = ShowOffColors.of(Brightness.dark, source.value);
      expect(light.accent, const Color(0xFF007AFF));
      expect(dark.accent, const Color(0xFF0A84FF));
      expect(source.value.reduceMotion, isFalse);
      expect(source.value.reduceTransparency, isFalse);
      expect(source.value.increaseContrast, isFalse);
      source.detach();
    });

    test('falls back when the runner fails', () async {
      messenger.setMockMethodCallHandler(
        channel,
        (call) async => throw PlatformException(code: 'nope'),
      );
      final source = AppearanceSource(channel);
      await source.attach();
      expect(source.value, Appearance.fallback);
      source.detach();
    });

    test('reads the reply and follows appearanceChanged', () async {
      messenger.setMockMethodCallHandler(channel, (call) async {
        expect(call.method, 'appearance');
        return {
          'accent_light': '#8C8C8C',
          'accent_dark': '#FFC600',
          'reduce_motion': true,
          'reduce_transparency': false,
          'increase_contrast': true,
        };
      });
      final source = AppearanceSource(channel);
      await source.attach();
      expect(source.value.accentLight, const Color(0xFF8C8C8C));
      expect(source.value.accentDark, const Color(0xFFFFC600));
      expect(source.value.reduceMotion, isTrue);
      expect(source.value.increaseContrast, isTrue);

      var notified = 0;
      source.addListener(() => notified++);
      await messenger.handlePlatformMessage(
        'showoff/app',
        const StandardMethodCodec().encodeMethodCall(
          const MethodCall('appearanceChanged', {
            'accent_light': '#FF3B30',
            'accent_dark': '#0A84FF',
            'reduce_motion': false,
            'reduce_transparency': true,
            'increase_contrast': false,
          }),
        ),
        (_) {},
      );
      expect(notified, 1);
      expect(source.value.accentLight, const Color(0xFFFF3B30));
      expect(source.value.reduceTransparency, isTrue);
      expect(source.value.reduceMotion, isFalse);
      source.detach();
    });

    test('a malformed entry takes its fallback', () {
      final a = Appearance.fromMap({
        'accent_light': 'blue',
        'accent_dark': 12,
        'reduce_motion': 'yes',
      });
      expect(a, Appearance.fallback);
    });

    test('the flags change the colours', () {
      final plain = ShowOffColors.of(Brightness.light);
      final strong = ShowOffColors.of(
        Brightness.light,
        const Appearance(increaseContrast: true, reduceTransparency: true),
      );
      expect(strong.border, plain.secondary);
      expect(strong.floatBorder, const Color(0x8CFFFFFF));
      expect(strong.floatBg.a, 1);
      expect(plain.floatBg.a, lessThan(1));
    });
  });

  testWidgets('windows follow the appearance live', (tester) async {
    final appearance = ValueNotifier(Appearance.fallback);
    late BuildContext inner;
    await tester.pumpWidget(
      WindowFrame(
        title: 'Test',
        appearance: appearance,
        child: Builder(
          builder: (context) {
            inner = context;
            return const SizedBox();
          },
        ),
      ),
    );
    final brightness = Theme.of(inner).brightness;
    final fallback = brightness == Brightness.dark
        ? ShowOffPalette.accentFallbackDark
        : ShowOffPalette.accentFallbackLight;
    expect(inner.colors.accent, fallback);
    expect(inner.motion.reduced, isFalse);

    appearance.value = const Appearance(
      accentLight: Color(0xFFFFC600),
      accentDark: Color(0xFFFFC600),
      reduceMotion: true,
    );
    await tester.pump();
    expect(inner.colors.accent, const Color(0xFFFFC600));
    expect(inner.colors.onAccent, const Color(0xFF1D1D1F));
    expect(inner.motion.reduced, isTrue);
    expect(inner.motion.fast, Duration.zero);
  });

  testWidgets('the tooltip is the float tooltip: name, then a keycap', (
    tester,
  ) async {
    await tester.pumpWidget(
      WindowFrame(
        title: 'Test',
        child: Center(
          child: ShowOffTooltip(
            name: 'Pen',
            shortcut: '⇧P',
            child: const SizedBox(width: 40, height: 40),
          ),
        ),
      ),
    );
    final theme = TooltipTheme.of(tester.element(find.byType(Tooltip)));
    expect(theme.waitDuration, const Duration(milliseconds: 400));
    final decoration = theme.decoration! as BoxDecoration;
    expect(decoration.color, ShowOffPalette.floatBg);
    expect(decoration.borderRadius, BorderRadius.circular(4));
    expect(theme.textStyle!.fontSize, 11);
    expect(theme.textStyle!.color, ShowOffPalette.floatText);

    final tooltip = tester.widget<Tooltip>(find.byType(Tooltip));
    final span = tooltip.richMessage! as TextSpan;
    expect((span.children!.first as TextSpan).text, 'Pen');
    expect(((span.children!.last as WidgetSpan).child as Keycap).keys, '⇧P');
    expect(
      tester.widget<ShowOffTooltip>(find.byType(ShowOffTooltip)).message,
      'Pen, ⇧P',
    );

    final gesture = await tester.createGesture(kind: PointerDeviceKind.mouse);
    addTearDown(gesture.removePointer);
    await gesture.addPointer(location: Offset.zero);
    await gesture.moveTo(tester.getCenter(find.byType(SizedBox).last));
    await tester.pump(const Duration(milliseconds: 450));
    await tester.pumpAndSettle();
    expect(find.textContaining('Pen', findRichText: true), findsOneWidget);
    expect(find.text('⇧P'), findsOneWidget);
  });
}
