import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_flutter/ui/icons.dart';

/// `assets/icons/lucide.css` as Lucide name -> code point.
Map<String, int> lucideCss() {
  final css = File('assets/icons/lucide.css').readAsStringSync();
  final entry = RegExp(
    r'\.icon-([a-z0-9-]+)::before \{ content: "\\([0-9a-f]+)"; \}',
  );
  return {
    for (final m in entry.allMatches(css))
      m.group(1)!: int.parse(m.group(2)!, radix: 16),
  };
}

/// `lib/ui/icons.dart`'s entries as name -> (code point, Lucide name), from
/// the source, so the Lucide name in each entry's comment is checked too.
Map<String, (int, String)> iconsSource() {
  final src = File('lib/ui/icons.dart').readAsStringSync();
  final entry = RegExp(
    r'static const IconData (\w+) = IconData\(\s*0x([0-9a-f]+),'
    r'\s*fontFamily: family,?\s*\);\s*// ([a-z0-9-]+)',
  );
  return {
    for (final m in entry.allMatches(src))
      m.group(1)!: (int.parse(m.group(2)!, radix: 16), m.group(3)!),
  };
}

void main() {
  test('every icon is in the Lucide family', () {
    expect(ShowOffIcons.all, isNotEmpty);
    for (final MapEntry(:key, :value) in ShowOffIcons.all.entries) {
      expect(value.fontFamily, 'Lucide', reason: key);
      expect(value.fontPackage, isNull, reason: key);
    }
  });

  test('every code point exists in lucide.css', () {
    final css = lucideCss();
    expect(css.length, greaterThan(1000));
    final known = css.values.toSet();
    for (final MapEntry(:key, :value) in ShowOffIcons.all.entries) {
      expect(
        known.contains(value.codePoint),
        isTrue,
        reason: '$key: 0x${value.codePoint.toRadixString(16)}',
      );
    }
  });

  test('each entry is the Lucide glyph its comment names', () {
    final css = lucideCss();
    final source = iconsSource();
    expect(source.keys.toSet(), ShowOffIcons.all.keys.toSet());
    for (final MapEntry(key: name, value: (codePoint, lucide))
        in source.entries) {
      expect(css[lucide], codePoint, reason: '$name -> $lucide');
      expect(ShowOffIcons.all[name]!.codePoint, codePoint, reason: name);
    }
  });

  test('pubspec declares the font family once, from the bundled file', () {
    final pubspec = File('pubspec.yaml').readAsStringSync();
    expect(pubspec, contains('- family: Lucide'));
    expect(pubspec, contains('- asset: assets/icons/lucide.ttf'));
    expect(File('assets/icons/lucide.ttf').existsSync(), isTrue);
  });

  test(
    'views use ShowOffIcons only: no Material icons, no raw code points',
    () {
      final material = RegExp(r'(?<![A-Za-z])Icons\.');
      final raw = RegExp(r'\bIconData\(');
      final offenders = <String>[];
      for (final file in Directory('lib').listSync(recursive: true)) {
        if (file is! File || !file.path.endsWith('.dart')) continue;
        if (file.path.endsWith('ui/icons.dart')) continue;
        final src = file.readAsStringSync();
        if (material.hasMatch(src)) offenders.add('${file.path}: Icons.');
        if (raw.hasMatch(src)) offenders.add('${file.path}: IconData(');
      }
      expect(offenders, isEmpty);
    },
  );
}
