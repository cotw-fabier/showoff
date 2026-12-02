import AppKit
import CoreText
import Foundation
import Testing

// The icon table (wave 20261201211147, decision 1): `Icons.swift` maps the
// same ShowOff names to the same Lucide code points as `lib/ui/icons.dart`.
// Checked against `assets/icons/lucide.css` (the font's name -> code point
// table), against `icons.dart` itself (parsed here, so the Dart file is the
// other side of the comparison; no shared list), and against the font file.
// `Icons.swift` is compiled into this target too; no app module is imported.

/// `showoff_flutter/`, found by walking up from this file (with symlinks
/// resolved, so it also works from a scratch SwiftPM package that links to
/// this file).
private func flutterDir() throws -> URL {
  var dir = URL(fileURLWithPath: #filePath).resolvingSymlinksInPath().deletingLastPathComponent()
  for _ in 0..<8 {
    let candidate = dir.appendingPathComponent("showoff_flutter")
    if FileManager.default.fileExists(atPath: candidate.appendingPathComponent("assets/icons/lucide.css").path) {
      return candidate
    }
    if FileManager.default.fileExists(atPath: dir.appendingPathComponent("assets/icons/lucide.css").path) {
      return dir
    }
    dir = dir.deletingLastPathComponent()
  }
  throw CocoaError(.fileNoSuchFile)
}

private func read(_ relative: String) throws -> String {
  try String(contentsOf: flutterDir().appendingPathComponent(relative), encoding: .utf8)
}

private func matches(_ pattern: String, in text: String) throws -> [[String]] {
  let regex = try NSRegularExpression(pattern: pattern)
  return regex.matches(in: text, range: NSRange(text.startIndex..., in: text)).map { match in
    (1..<match.numberOfRanges).map { String(text[Range(match.range(at: $0), in: text)!]) }
  }
}

/// `lucide.css` as Lucide name -> code point.
private func lucideCss() throws -> [String: UInt32] {
  let entries = try matches(#"\.icon-([a-z0-9-]+)::before \{ content: "\\([0-9a-f]+)"; \}"#, in: read("assets/icons/lucide.css"))
  return Dictionary(entries.map { ($0[0], UInt32($0[1], radix: 16)!) }, uniquingKeysWith: { first, _ in first })
}

/// `icons.dart` as ShowOff name -> (code point, Lucide name in the comment).
private func dartIcons() throws -> [String: (UInt32, String)] {
  let entries = try matches(
    #"static const IconData (\w+) = IconData\(\s*0x([0-9a-f]+),\s*fontFamily: family,?\s*\);\s*// ([a-z0-9-]+)"#,
    in: read("lib/ui/icons.dart"))
  return Dictionary(uniqueKeysWithValues: entries.map { ($0[0], (UInt32($0[1], radix: 16)!, $0[2])) })
}

@Suite struct IconTableTests {
  @Test func everyCodePointIsInLucideCss() throws {
    let css = try lucideCss()
    #expect(css.count > 1000)
    for icon in ShowOffIcon.allCases {
      #expect(css[icon.lucideName] == icon.codePoint, "\(icon.rawValue) -> \(icon.lucideName)")
    }
  }

  @Test func namesAndCodePointsMatchTheDartTable() throws {
    let dart = try dartIcons()
    #expect(dart.count > 50)
    #expect(Set(dart.keys) == Set(ShowOffIcon.allCases.map(\.rawValue)))
    for icon in ShowOffIcon.allCases {
      #expect(dart[icon.rawValue]?.0 == icon.codePoint, "\(icon.rawValue)")
      #expect(dart[icon.rawValue]?.1 == icon.lucideName, "\(icon.rawValue)")
    }
  }

  @Test func theFontPathIsTheOnePubspecBundles() throws {
    let pubspec = try read("pubspec.yaml")
    #expect(pubspec.contains("- family: Lucide"))
    let asset = IconFont.flutterAssetPath.replacingOccurrences(of: "flutter_assets/", with: "")
    #expect(pubspec.contains("- asset: \(asset)"))
  }
}

@Suite struct IconFontTests {
  private func fontURL() throws -> URL { try flutterDir().appendingPathComponent("assets/icons/lucide.ttf") }

  @Test func everyIconHasAGlyphInTheFont() throws {
    #expect(IconFont.register(url: try fontURL()))
    let font = CTFontCreateWithName(IconFont.name as CFString, 16, nil)
    #expect(CTFontCopyPostScriptName(font) as String == IconFont.name)
    for icon in ShowOffIcon.allCases {
      var chars = Array(icon.glyph.utf16)
      var glyphs = [CGGlyph](repeating: 0, count: chars.count)
      #expect(CTFontGetGlyphsForCharacters(font, &chars, &glyphs, chars.count), "\(icon.rawValue)")
      #expect(glyphs.first != 0, "\(icon.rawValue)")
    }
  }

  @Test func aTemplateImageDrawsTheGlyph() throws {
    #expect(IconFont.register(url: try fontURL()))
    let image = ShowOffIcon.add.image(size: 16, accessibilityDescription: "Add")
    #expect(image.isTemplate)
    #expect(image.size == NSSize(width: 16, height: 16))
    let rep = NSBitmapImageRep(
      bitmapDataPlanes: nil, pixelsWide: 32, pixelsHigh: 32, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
      isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    image.draw(in: NSRect(x: 0, y: 0, width: 32, height: 32))
    NSGraphicsContext.restoreGraphicsState()
    // "plus": inked at the centre, clear in the corners (the glyph sits in
    // the em box, centred).
    #expect((rep.colorAt(x: 16, y: 16)?.alphaComponent ?? 0) > 0.5)
    #expect((rep.colorAt(x: 1, y: 1)?.alphaComponent ?? 1) == 0)
    // Lucide's plus runs from 5 to 19 of 24 units: 6.7 to 25.3 px here.
    for (x, y) in [(16, 8), (16, 24), (8, 16), (24, 16)] {
      #expect((rep.colorAt(x: x, y: y)?.alphaComponent ?? 0) > 0.3, "\(x),\(y)")
    }
    #expect((rep.colorAt(x: 16, y: 4)?.alphaComponent ?? 1) < 0.05)
  }
}
