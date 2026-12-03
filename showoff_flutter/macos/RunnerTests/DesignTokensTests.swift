import Foundation
import Testing

// The Swift token pin (wave 20261201183521, decision 1): `DesignTokens.swift`
// carries the same names and values as `DESIGN.md`'s frontmatter. Each value
// is written out here, and the frontmatter itself is read and compared, so a
// change on either side alone fails. `DesignTokens.swift` is compiled into
// this target too; no app module is imported.

private typealias T = DesignTokens

/// `DESIGN.md` at the repo root, found by walking up from this file (with
/// symlinks resolved, so it also works from a scratch SwiftPM package that
/// links to this file).
private func designMarkdown() throws -> String {
  var dir = URL(fileURLWithPath: #filePath).resolvingSymlinksInPath().deletingLastPathComponent()
  for _ in 0..<8 {
    let candidate = dir.appendingPathComponent("DESIGN.md")
    if FileManager.default.fileExists(atPath: candidate.path) {
      return try String(contentsOf: candidate, encoding: .utf8)
    }
    dir = dir.deletingLastPathComponent()
  }
  throw CocoaError(.fileNoSuchFile)
}

/// The frontmatter's sections as `section -> [line]`, keeping nesting by
/// indentation: `colors.recording-red`, `typography.body.fontSize`.
private func frontmatter() throws -> [String: String] {
  let text = try designMarkdown()
  let lines = text.components(separatedBy: "\n")
  guard lines.first == "---", let end = lines.dropFirst().firstIndex(of: "---") else {
    throw CocoaError(.fileReadCorruptFile)
  }
  var out: [String: String] = [:]
  var path: [(indent: Int, key: String)] = []
  for line in lines[1..<end] where !line.trimmingCharacters(in: .whitespaces).isEmpty {
    let indent = line.prefix { $0 == " " }.count
    let body = line.trimmingCharacters(in: .whitespaces)
    guard let colon = body.firstIndex(of: ":") else { continue }
    let key = String(body[..<colon])
    var value = body[body.index(after: colon)...].trimmingCharacters(in: .whitespaces)
    if value.hasPrefix("\""), value.hasSuffix("\""), value.count >= 2 { value = String(value.dropFirst().dropLast()) }
    while let last = path.last, last.indent >= indent { path.removeLast() }
    let full = (path.map(\.key) + [key]).joined(separator: ".")
    if value.isEmpty { path.append((indent, key)) } else { out[full] = value }
  }
  return out
}

private func px(_ s: String?) -> Double? { s.flatMap { Double($0.replacingOccurrences(of: "px", with: "")) } }

@Suite struct DesignTokenPinTests {
  @Test func coloursArePinned() {
    let expected: [String: String] = [
      "accent-fallback-light": "#007AFF", "accent-fallback-dark": "#0A84FF", "recording-red": "#FF3B30",
      "butterfly-yellow": "#F5C542", "window-light": "#F6F6F7", "bar-light": "#ECECEE", "surface-light": "#FCFCFD",
      "well-light": "#E6E6E9", "border-light": "#D6D6DB", "text-light": "#1D1D1F", "secondary-light": "#6B6B72",
      "danger-light": "#C9281C", "ok-light": "#1F8A4C", "window-dark": "#1D1D1F", "bar-dark": "#262629",
      "surface-dark": "#2C2C30", "well-dark": "#151517", "border-dark": "#3B3B40", "text-dark": "#F2F2F4",
      "secondary-dark": "#9C9CA4", "danger-dark": "#FF6B5E", "ok-dark": "#4CC38A", "float-bg": "#171719F5",
      "float-border": "#FFFFFF2E", "float-text": "#F2F2F4", "float-secondary": "#F2F2F4B3",
      "clip-video": "#4A6078", "clip-audio": "#4B6B5C", "clip-annotation": "#7A6A45", "clip-slide": "#5C5C66",
      "angle-1": "#3F6E73", "angle-2": "#7A6A45", "angle-3": "#7A5560", "angle-4": "#55607A",
    ]
    #expect(Set(T.Colors.all.keys) == Set(expected.keys))
    for (name, hex) in expected {
      #expect(T.Colors.all[name]?.hex == hex, "\(name)")
    }
    #expect(T.Colors.surfaceLight.hex == "#FCFCFD")  // decision 3: not white
  }

  @Test func coloursMatchDesignMarkdown() throws {
    let fm = try frontmatter()
    let names = fm.keys.filter { $0.hasPrefix("colors.") }.map { String($0.dropFirst("colors.".count)) }
    #expect(Set(names) == Set(T.Colors.all.keys))
    for name in names {
      #expect(T.Colors.all[name]?.hex == fm["colors.\(name)"]?.uppercased(), "\(name)")
    }
  }

  @Test func typographyIsPinned() throws {
    let expected: [(DesignTokens.TypeRole, Double, Int, Double, Bool)] = [
      (T.Typography.heading, 20, 600, 1.2, false), (T.Typography.title, 15, 600, 1.25, false),
      (T.Typography.body, 13, 400, 1.3, false), (T.Typography.control, 13, 500, 1.2, false),
      (T.Typography.caption, 11, 400, 1.3, false), (T.Typography.micro, 10, 500, 1.2, false),
      (T.Typography.timecode, 13, 500, 1.2, true),
    ]
    let fm = try frontmatter()
    let roles = Set(fm.keys.filter { $0.hasPrefix("typography.") }.map { $0.split(separator: ".")[1] }.map(String.init))
    #expect(roles == Set(T.Typography.all.map(\.name)))
    for (role, size, weight, line, mono) in expected {
      #expect(role.size == size && role.weight == weight && role.lineHeight == line && role.mono == mono, "\(role.name)")
      #expect(px(fm["typography.\(role.name).fontSize"]) == role.size, "\(role.name) size")
      #expect(fm["typography.\(role.name).fontWeight"] == "\(role.weight)", "\(role.name) weight")
      #expect(Double(fm["typography.\(role.name).lineHeight"] ?? "") == role.lineHeight, "\(role.name) line height")
      #expect((fm["typography.\(role.name).fontFamily"] ?? "").hasPrefix("SF Mono") == role.mono, "\(role.name) family")
    }
    // The Six Sizes Rule: every role, plus the HUD's 17.
    #expect(T.Typography.hudTimecode.size == 17 && T.Typography.hudTimecode.weight == 600 && T.Typography.hudTimecode.mono)
    #expect(Set(T.Typography.all.map(\.size) + [T.Typography.hudTimecode.size]) == T.Typography.allowedSizes)
  }

  @Test func radiiAndSpacingArePinned() throws {
    #expect(T.Radius.all == ["xs": 4, "sm": 6, "md": 10, "lg": 14])
    #expect(T.Spacing.all == ["xs": 4, "sm": 8, "md": 12, "lg": 16, "xl": 24])
    let fm = try frontmatter()
    let radii = fm.filter { $0.key.hasPrefix("rounded.") }
    #expect(radii.count == T.Radius.all.count)
    for (key, value) in radii { #expect(px(value).map { CGFloat($0) } == T.Radius.all[String(key.dropFirst(8))], "\(key)") }
    let spacing = fm.filter { $0.key.hasPrefix("spacing.") }
    #expect(spacing.count == T.Spacing.all.count)
    for (key, value) in spacing { #expect(px(value).map { CGFloat($0) } == T.Spacing.all[String(key.dropFirst(8))], "\(key)") }
  }

  @Test func floatComponentsMatchDesign() throws {
    let fm = try frontmatter()
    #expect(px(fm["components.tool-button.size"]).map { CGFloat($0) } == T.Floats.toolButton)
    #expect(fm["components.float-panel.rounded"] == "{rounded.lg}" && T.Floats.radius == 14)
    #expect(px(fm["components.float-panel.padding"]).map { CGFloat($0) } == T.Floats.padding)
    #expect(fm["components.tooltip.rounded"] == "{rounded.xs}" && T.Floats.tooltipRadius == 4)
    #expect(fm["components.tooltip.padding"] == "\(Int(T.Floats.tooltipPaddingV))px \(Int(T.Floats.tooltipPaddingH))px")
    #expect(fm["components.keycap.padding"] == "\(Int(T.Floats.keycapPaddingV))px \(Int(T.Floats.keycapPaddingH))px")
    #expect(T.Floats.icon == 16 && T.Floats.separatorHeight == 16 && T.Floats.separatorGap == 6)
  }

  @Test func motionIsPinned() {
    #expect(T.Motion.quick == 0.15 && T.Motion.pane == 0.2 && T.Motion.tooltipDelay == 0.4)
    let c = T.Motion.easeOut
    #expect(c.0 == 0.25 && c.1 == 1 && c.2 == 0.5 && c.3 == 1)
  }
}

@Suite struct DesignTokenRuleTests {
  private let white = DesignTokens.RGBA(r: 1, g: 1, b: 1)

  @Test func hexRoundTrips() {
    #expect(DesignTokens.RGBA(hex: "#171719F5")?.hex == "#171719F5")
    #expect(DesignTokens.RGBA(hex: "#0a84ff")?.hex6 == "#0A84FF")
    #expect(DesignTokens.RGBA(hex: "#0A84FF")?.a == 1)
    #expect(DesignTokens.RGBA(hex: "0A84FF") == nil)
    #expect(DesignTokens.RGBA(hex: "#0A84F") == nil)
  }

  @Test func contrastMatchesWCAG() {
    #expect(abs(DesignTokens.contrast(white, DesignTokens.RGBA(r: 0, g: 0, b: 0)) - 21) < 0.001)
    #expect(abs(DesignTokens.contrast(white, white) - 1) < 0.001)
  }

  /// Decision 2 as corrected by the integrator: white on the accent unless
  /// white's contrast against it is under 3.5:1, then `#1D1D1F`, for text
  /// and icons alike. Blue stays white; graphite and yellow go dark.
  @Test func onAccent() {
    let dark = DesignTokens.Colors.textLight
    #expect(DesignTokens.onAccentThreshold == 3.5)
    // The Mac's blue, light and dark: 4.0:1 and 3.6:1 against white.
    let blueLight = DesignTokens.Colors.accentFallbackLight
    let blueDark = DesignTokens.Colors.accentFallbackDark
    #expect(abs(DesignTokens.contrast(white, blueLight) - 4.02) < 0.01)
    #expect(abs(DesignTokens.contrast(white, blueDark) - 3.65) < 0.01)
    #expect(DesignTokens.onAccent(blueLight) == white)
    #expect(DesignTokens.onAccent(blueDark) == white)
    // Graphite: 3.36:1, under the bar.
    let graphite = DesignTokens.RGBA(hex: "#8C8C8C")!
    #expect(abs(DesignTokens.contrast(white, graphite) - 3.36) < 0.01)
    #expect(DesignTokens.onAccent(graphite) == dark)
    let yellow = DesignTokens.RGBA(hex: "#FFC600")!
    #expect(DesignTokens.onAccent(yellow) == dark)
    // A deep blue stays white too.
    #expect(DesignTokens.onAccent(DesignTokens.RGBA(hex: "#0058D0")!) == white)
  }

  @Test func sceneChipLabelReachesAA() {
    // The show HUD's lit scene chip: solid Recording Red with the label from
    // `onFill` (wave 20261201211147). Pass 1's float-text on 85 % red was 4.1:1.
    let red = DesignTokens.Colors.recordingRed
    let label = DesignTokens.onFill(red)
    #expect(label == DesignTokens.Colors.textLight)
    #expect(DesignTokens.contrast(label, red) >= 4.5)
    #expect(DesignTokens.contrast(DesignTokens.Colors.floatText, red) < 4.5)
    // On the float backing itself, float text stays.
    #expect(DesignTokens.onFill(DesignTokens.Colors.floatBgSolid) == DesignTokens.Colors.floatText)
  }

  @Test func selectionFill() {
    let accent = DesignTokens.Colors.accentFallbackDark
    #expect(DesignTokens.selectionFill(accent, dark: false).a == 0.14)
    #expect(DesignTokens.selectionFill(accent, dark: true).a == 0.22)
    #expect(DesignTokens.selectionFill(accent, dark: true).hex6 == accent.hex6)
  }

  @Test func floatContrastHolds() {
    // Float text and secondary on the float backing (composited over black,
    // the worst case for a translucent light-on-dark pair is the backing
    // itself, which is near-opaque).
    let bg = DesignTokens.Colors.floatBgSolid
    #expect(DesignTokens.contrast(DesignTokens.Colors.floatText, bg) >= 4.5)
    let secondary = DesignTokens.Colors.floatSecondary
    let composited = DesignTokens.RGBA(
      r: secondary.r * secondary.a + bg.r * (1 - secondary.a), g: secondary.g * secondary.a + bg.g * (1 - secondary.a),
      b: secondary.b * secondary.a + bg.b * (1 - secondary.a))
    #expect(DesignTokens.contrast(composited, bg) >= 4.5)
    #expect(DesignTokens.contrast(DesignTokens.Colors.recordingRed, bg) >= 4.5)
    #expect(DesignTokens.contrast(DesignTokens.Colors.dangerDark, bg) >= 4.5)
  }
}

// Wave 20261203081857-5: the one look of a float control's states
// (`DesignTokens.floatControl`), used by the tool button and the capture
// bar's controls alike.
@Suite struct FloatControlLookTests {
  private let accents = [
    T.Colors.accentFallbackDark, T.RGBA(hex: "#989898")!, T.RGBA(hex: "#FFD60A")!, T.RGBA(hex: "#BF5AF2")!,
    T.RGBA(hex: "#FF453A")!, T.RGBA(hex: "#32D74B")!,
  ]
  private let bg = T.Colors.floatBgSolid

  @Test func selectedIsTheAccentWithOnAccentInk() {
    for accent in accents {
      let look = T.floatControl(selected: true, accent: accent)
      #expect(look.fill == accent)
      #expect(look.ink == T.onAccent(accent) && look.keyInk == look.ink)
      #expect(look.opacity == 1)
    }
  }

  @Test func selectedStandsOutFromTheBacking() {
    // The old quiet "on" fill (6 % white) was 1.17:1 against the backing.
    #expect(T.contrast(T.over(T.Colors.floatFill, bg), bg) < 1.2)
    for accent in accents {
      let fill = T.floatControl(selected: true, accent: accent).fill!
      #expect(T.contrast(fill, bg) >= 3, "\(accent.hex6)")
    }
  }

  @Test func inkKeepsItsContrastInEveryState() {
    for accent in accents {
      let rest = T.floatControl(selected: true, accent: accent)
      let restRatio = T.contrast(rest.ink, rest.fill!)
      #expect(restRatio >= T.onAccentThreshold, "\(accent.hex6) rest \(restRatio)")
      for (hovered, pressed) in [(true, false), (false, true), (true, true)] {
        let look = T.floatControl(selected: true, hovered: hovered, pressed: pressed, accent: accent)
        #expect(look.ink == rest.ink, "ink does not flip on hover")
        #expect(T.contrast(look.ink, look.fill!) >= restRatio, "\(accent.hex6) \(hovered) \(pressed)")
      }
    }
    // Not selected: float-text on the backing under the press step.
    let pressed = T.floatControl(selected: false, pressed: true, accent: accents[0])
    #expect(T.contrast(T.Colors.floatText, T.over(pressed.fill!, bg)) >= 4.5)
  }

  @Test func everyStateIsDistinct() {
    for accent in accents {
      let looks = [
        T.floatControl(selected: false, accent: accent),
        T.floatControl(selected: false, hovered: true, accent: accent),
        T.floatControl(selected: false, pressed: true, accent: accent),
        T.floatControl(selected: true, accent: accent),
        T.floatControl(selected: true, hovered: true, accent: accent),
        T.floatControl(selected: true, pressed: true, accent: accent),
        T.floatControl(selected: true, enabled: false, accent: accent),
      ]
      #expect(Set(looks.map { "\($0)" }).count == looks.count, "\(accent.hex6)")
    }
    let off = T.floatControl(selected: false, accent: accents[0])
    #expect(off.fill == nil && off.ink == T.Colors.floatText && off.keyInk == T.Colors.floatSecondary)
    #expect(T.floatControl(selected: false, hovered: true, accent: accents[0]).fill == T.Colors.floatHover)
    #expect(abs(T.floatPressAlpha - 0.1728) < 0.0001)
  }

  @Test func disabledShowsNoFillOrHover() {
    for selected in [false, true] {
      let look = T.floatControl(selected: selected, hovered: true, pressed: true, enabled: false, accent: accents[0])
      #expect(look.fill == nil && look.opacity == T.Floats.disabledOpacity)
      #expect(look.ink == T.Colors.floatText)
    }
  }

  @Test func increaseContrastStrengthensTheKeycap() {
    let accent = accents[0]
    let plain = T.floatControl(selected: false, accent: accent, increaseContrast: true)
    #expect(plain.keyBorder == T.Colors.floatBorderHighContrast)
    #expect(T.floatControl(selected: false, accent: accent).keyBorder == T.Colors.floatBorder)
    let selected = T.floatControl(selected: true, accent: accent, increaseContrast: true)
    #expect(selected.keyBorder == selected.ink)
    #expect(T.floatControl(selected: true, accent: accent).keyBorder.a == T.Floats.disabledOpacity)
  }
}
