import CoreGraphics
import Foundation

// The design tokens (wave 20261201183521, decision 1): the same names and
// values as the frontmatter of `DESIGN.md` at the repo root, kept by hand.
// `lib/ui/theme.dart` carries the Dart copy. `RunnerTests/DesignTokensTests`
// pins every value against `DESIGN.md`, so drift fails a test.
//
// Pure Foundation and CoreGraphics: the tests compile this file on its own.
// The AppKit and SwiftUI side (the system accent, fonts, the float
// components) is `FloatKit.swift`.

enum DesignTokens {
  /// An sRGB colour with alpha, from `#RRGGBB` or `#RRGGBBAA`.
  struct RGBA: Equatable, Hashable {
    let r: Double
    let g: Double
    let b: Double
    let a: Double

    init(r: Double, g: Double, b: Double, a: Double = 1) {
      self.r = r
      self.g = g
      self.b = b
      self.a = a
    }

    /// nil for anything but `#RRGGBB` or `#RRGGBBAA`.
    init?(hex: String) {
      var s = hex.trimmingCharacters(in: .whitespaces)
      guard s.hasPrefix("#") else { return nil }
      s.removeFirst()
      guard s.count == 6 || s.count == 8, let v = UInt64(s, radix: 16) else { return nil }
      let full = s.count == 6 ? (v << 8) | 0xFF : v
      r = Double((full >> 24) & 0xFF) / 255
      g = Double((full >> 16) & 0xFF) / 255
      b = Double((full >> 8) & 0xFF) / 255
      a = Double(full & 0xFF) / 255
    }

    /// `#RRGGBB`, upper case, alpha left out (the appearance contract's form).
    var hex6: String {
      String(format: "#%02X%02X%02X", byte(r), byte(g), byte(b))
    }

    /// `#RRGGBB`, or `#RRGGBBAA` when not opaque (`DESIGN.md`'s form).
    var hex: String {
      a >= 1 ? hex6 : hex6 + String(format: "%02X", byte(a))
    }

    func with(alpha: Double) -> RGBA { RGBA(r: r, g: g, b: b, a: alpha) }

    var cgColor: CGColor { CGColor(srgbRed: r, green: g, blue: b, alpha: a) }

    /// WCAG 2.1 relative luminance (alpha ignored).
    var luminance: Double {
      func lin(_ c: Double) -> Double { c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4) }
      return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    }

    private func byte(_ c: Double) -> Int { Int((min(max(c, 0), 1) * 255).rounded()) }
  }

  // MARK: Colours (`colors:`)

  enum Colors {
    static let accentFallbackLight = RGBA(hex: "#007AFF")!
    static let accentFallbackDark = RGBA(hex: "#0A84FF")!
    static let recordingRed = RGBA(hex: "#FF3B30")!
    static let butterflyYellow = RGBA(hex: "#F5C542")!
    static let windowLight = RGBA(hex: "#F6F6F7")!
    static let barLight = RGBA(hex: "#ECECEE")!
    static let surfaceLight = RGBA(hex: "#FCFCFD")!
    static let wellLight = RGBA(hex: "#E6E6E9")!
    static let borderLight = RGBA(hex: "#D6D6DB")!
    static let textLight = RGBA(hex: "#1D1D1F")!
    static let secondaryLight = RGBA(hex: "#6B6B72")!
    static let dangerLight = RGBA(hex: "#C9281C")!
    static let okLight = RGBA(hex: "#1F8A4C")!
    static let windowDark = RGBA(hex: "#1D1D1F")!
    static let barDark = RGBA(hex: "#262629")!
    static let surfaceDark = RGBA(hex: "#2C2C30")!
    static let wellDark = RGBA(hex: "#151517")!
    static let borderDark = RGBA(hex: "#3B3B40")!
    static let textDark = RGBA(hex: "#F2F2F4")!
    static let secondaryDark = RGBA(hex: "#9C9CA4")!
    static let dangerDark = RGBA(hex: "#FF6B5E")!
    static let okDark = RGBA(hex: "#4CC38A")!
    static let clipVideo = RGBA(hex: "#4A6078")!
    static let clipAudio = RGBA(hex: "#4B6B5C")!
    static let clipAnnotation = RGBA(hex: "#7A6A45")!
    static let clipSlide = RGBA(hex: "#5C5C66")!
    static let angle1 = RGBA(hex: "#3F6E73")!
    static let angle2 = RGBA(hex: "#7A6A45")!
    static let angle3 = RGBA(hex: "#7A5560")!
    static let angle4 = RGBA(hex: "#55607A")!
    static let floatBg = RGBA(hex: "#171719F5")!
    static let floatBorder = RGBA(hex: "#FFFFFF2E")!
    static let floatText = RGBA(hex: "#F2F2F4")!
    static let floatSecondary = RGBA(hex: "#F2F2F4B3")!

    /// Every colour by its `DESIGN.md` name.
    static let all: [String: RGBA] = [
      "accent-fallback-light": accentFallbackLight, "accent-fallback-dark": accentFallbackDark,
      "recording-red": recordingRed, "butterfly-yellow": butterflyYellow,
      "window-light": windowLight, "bar-light": barLight, "surface-light": surfaceLight, "well-light": wellLight,
      "border-light": borderLight, "text-light": textLight, "secondary-light": secondaryLight,
      "danger-light": dangerLight, "ok-light": okLight,
      "window-dark": windowDark, "bar-dark": barDark, "surface-dark": surfaceDark, "well-dark": wellDark,
      "border-dark": borderDark, "text-dark": textDark, "secondary-dark": secondaryDark,
      "danger-dark": dangerDark, "ok-dark": okDark,
      "clip-video": clipVideo, "clip-audio": clipAudio, "clip-annotation": clipAnnotation, "clip-slide": clipSlide,
      "angle-1": angle1, "angle-2": angle2, "angle-3": angle3, "angle-4": angle4,
      "float-bg": floatBg, "float-border": floatBorder, "float-text": floatText, "float-secondary": floatSecondary,
    ]

    // Derived, not in the frontmatter (DESIGN.md sections 2, 4 and 5).

    /// The float border with Increase Contrast on: the same hairline, opaque
    /// enough to hold the edge over any screen.
    static let floatBorderHighContrast = RGBA(hex: "#FFFFFF8C")!
    /// The float backing with Reduce Transparency on: solid.
    static let floatBgSolid = floatBg.with(alpha: 1)
    /// A tool button under the pointer: a 12 % white tint (section 5, Floats).
    static let floatHover = RGBA(r: 1, g: 1, b: 1, a: 0.12)
    /// A pressed or quietly filled control on a float: the "press" step.
    static let floatFill = RGBA(r: 1, g: 1, b: 1, a: 0.06)
  }

  // MARK: Typography (`typography:`)

  struct TypeRole: Equatable {
    let name: String
    let size: Double
    /// CSS weight: 400, 500, 600.
    let weight: Int
    let lineHeight: Double
    /// SF Mono with tabular figures.
    let mono: Bool
  }

  enum Typography {
    static let heading = TypeRole(name: "heading", size: 20, weight: 600, lineHeight: 1.2, mono: false)
    static let title = TypeRole(name: "title", size: 15, weight: 600, lineHeight: 1.25, mono: false)
    static let body = TypeRole(name: "body", size: 13, weight: 400, lineHeight: 1.3, mono: false)
    static let control = TypeRole(name: "control", size: 13, weight: 500, lineHeight: 1.2, mono: false)
    static let caption = TypeRole(name: "caption", size: 11, weight: 400, lineHeight: 1.3, mono: false)
    static let micro = TypeRole(name: "micro", size: 10, weight: 500, lineHeight: 1.2, mono: false)
    static let timecode = TypeRole(name: "timecode", size: 13, weight: 500, lineHeight: 1.2, mono: true)
    /// The recording HUD's timer (section 3: "17 pt semibold on the
    /// recording HUD"). Not a frontmatter role; the sixth allowed size.
    static let hudTimecode = TypeRole(name: "hud-timecode", size: 17, weight: 600, lineHeight: 1.2, mono: true)

    static let all: [TypeRole] = [heading, title, body, control, caption, micro, timecode]
    /// The Six Sizes Rule.
    static let allowedSizes: Set<Double> = [10, 11, 13, 15, 20, 17]
  }

  // MARK: Shape and space (`rounded:`, `spacing:`)

  enum Radius {
    static let xs: CGFloat = 4
    static let sm: CGFloat = 6
    static let md: CGFloat = 10
    static let lg: CGFloat = 14
    static let all: [String: CGFloat] = ["xs": xs, "sm": sm, "md": md, "lg": lg]
  }

  enum Spacing {
    static let xs: CGFloat = 4
    static let sm: CGFloat = 8
    static let md: CGFloat = 12
    static let lg: CGFloat = 16
    static let xl: CGFloat = 24
    static let all: [String: CGFloat] = ["xs": xs, "sm": sm, "md": md, "lg": lg, "xl": xl]
  }

  // MARK: Motion (section 1 and decision 6)

  enum Motion {
    /// Selection, popovers, tooltips, panel reveals.
    static let quick: TimeInterval = 0.15
    /// A sidebar or inspector opening.
    static let pane: TimeInterval = 0.2
    /// Before the first tooltip shows.
    static let tooltipDelay: TimeInterval = 0.4
    /// Ease out, `cubic-bezier(0.25, 1, 0.5, 1)`.
    static let easeOut: (Float, Float, Float, Float) = (0.25, 1, 0.5, 1)
    /// The fastest a recording dot may pulse.
    static let slowestPulse: TimeInterval = 2
    // The arrival pulse (section 1; wave 20261202082141, decision 10).
    /// The float rises and fades in, ease out.
    static let arrival: TimeInterval = 0.2
    /// How far it rises, points.
    static let arrivalRise: CGFloat = 8
    /// Then one accent ring grows out from its border and fades.
    static let ring: TimeInterval = 0.4
    /// How far the ring grows out, points.
    static let ringGrowth: CGFloat = 6
    /// Reduce Motion: the border shows the accent this long instead.
    static let reducedArrival: TimeInterval = 0.6
    /// The latest the float may follow the overlay's first frame.
    static let arrivalLatest: TimeInterval = 0.1
  }

  // MARK: Float components (section 5, "Floats" and "Tooltips and keycaps")

  enum Floats {
    static let padding: CGFloat = 6
    static let radius = Radius.lg
    static let borderWidth: CGFloat = 1
    /// The key-mode ring and the focus ring: 2 pt of accent.
    static let ringWidth: CGFloat = 2
    static let toolButton: CGFloat = 28
    static let toolRadius = Radius.sm
    static let icon: CGFloat = 16
    static let separatorHeight: CGFloat = 16
    static let separatorGap: CGFloat = 6
    static let tooltipRadius = Radius.xs
    static let tooltipPaddingV: CGFloat = 4
    static let tooltipPaddingH: CGFloat = 8
    static let keycapRadius = Radius.xs
    static let keycapPaddingV: CGFloat = 1
    static let keycapPaddingH: CGFloat = 4
    /// Between a tooltip and what it points at.
    static let tooltipGap: CGFloat = 6
    /// A small chip's vertical padding (the show HUD's scene chips, the
    /// Drawing chip): 2 pt, half the grid step.
    static let chipPaddingV: CGFloat = 2
    /// The widest a scene chip grows before its label truncates.
    static let chipMaxWidth: CGFloat = 180
    /// A key number inside a scene chip: a 16 pt square.
    static let chipKey: CGFloat = 16
    /// An icon beside a level meter or a status line: smaller than a tool's.
    static let smallIcon: CGFloat = 12
    /// The recording dot (section 5, "Recording state").
    static let recordingDot: CGFloat = 10
    /// A level meter.
    static let meterWidth: CGFloat = 64
    static let meterHeight: CGFloat = 5
    /// The fold chevron in a grouped tool button's corner (the live toolbar).
    static let foldMark: CGFloat = 8
    /// A disabled tool: the icon at half of Secondary (section 5, Buttons):
    /// `float-secondary` is 70 %, half of it 35 %.
    static let disabledOpacity: Double = 0.35
    /// An armed destructive control's fill: Danger at 25 %.
    static let armedFillOpacity: Double = 0.25
    /// Between a float and the edge of the visible screen.
    static let screenMargin: CGFloat = 12
  }

  // MARK: Rules

  /// WCAG contrast ratio of two opaque colours, 1...21.
  static func contrast(_ a: RGBA, _ b: RGBA) -> Double {
    let (hi, lo) = (max(a.luminance, b.luminance), min(a.luminance, b.luminance))
    return (hi + 0.05) / (lo + 0.05)
  }

  /// Below this, white on the accent gives way to `text-light`. The plan
  /// said 4.5:1; the integrator corrected it to 3.5:1 (white on the default
  /// Mac blue is 4.0:1 and 3.6:1), the same as the Dart side.
  static let onAccentThreshold = 3.5

  /// Text and icons on the accent (decision 2, as corrected): white unless
  /// white's contrast against the accent is under 3.5:1, then `text-light`.
  static func onAccent(_ accent: RGBA) -> RGBA {
    let white = RGBA(r: 1, g: 1, b: 1)
    return contrast(white, accent) < onAccentThreshold ? Colors.textLight : white
  }

  /// Body-size text on a filled chip (WCAG AA, 4.5:1): `float-text` if it
  /// reaches 4.5:1 against `fill`, else `text-light`. The show HUD's lit
  /// scene chip is solid `recording-red`, where `float-text` is 3.4:1 and
  /// `text-light` 4.7:1. Stricter than `onAccent` (3.5:1), which is for
  /// icons and control labels on the accent.
  static let onFillThreshold = 4.5

  static func onFill(_ fill: RGBA) -> RGBA {
    contrast(Colors.floatText, fill) >= onFillThreshold ? Colors.floatText : Colors.textLight
  }

  /// The selection fill: the accent at 14 % on light, 22 % on dark.
  static func selectionFill(_ accent: RGBA, dark: Bool) -> RGBA {
    accent.with(alpha: dark ? 0.22 : 0.14)
  }

  // MARK: Float control states

  /// How a float control (a tool button, a capture bar control) draws one
  /// state. Wave 20261203081857-5: there is one selected look on a float,
  /// the accent fill (section 5, "Floats": "Selected is an accent fill with
  /// a white icon"), for a chosen kind or target, an option that is on and a
  /// value control that is not Off alike. Before, the capture bar drew an
  /// option that was on with `floatFill` (6 % white, 1.17:1 against the
  /// backing), which read as almost nothing.
  struct FloatControlLook: Equatable {
    /// The control's fill, already composited from the accent and the
    /// hover or press step; nil draws no fill (the caller's rest fill, if
    /// any, shows).
    let fill: RGBA?
    /// The icon and label.
    let ink: RGBA
    /// The keycap's letter and its 1 pt border.
    let keyInk: RGBA
    let keyBorder: RGBA
    /// The whole control's opacity: `Floats.disabledOpacity` when disabled.
    let opacity: Double
  }

  /// `top` laid over opaque `base` (alpha compositing, `top.a` used).
  static func over(_ top: RGBA, _ base: RGBA) -> RGBA {
    let a = top.a
    return RGBA(r: top.r * a + base.r * (1 - a), g: top.g * a + base.g * (1 - a), b: top.b * a + base.b * (1 - a))
  }

  /// The press step on a float: the hover tint and the `floatFill` step
  /// together (12 % then 6 %, about 17 %), so pressed is a step past hover.
  static var floatPressAlpha: Double { 1 - (1 - Colors.floatHover.a) * (1 - Colors.floatFill.a) }

  /// The one decision for a float control's look.
  ///
  /// - Not selected: no fill at rest, the 12 % white hover tint, the press
  ///   step when pressed; `float-text` ink; the keycap in `float-secondary`
  ///   with the float border (the stronger one with Increase Contrast).
  /// - Selected: the accent fill with `onAccent` ink, the keycap in the same
  ///   ink. Hover and press move the fill one step away from the ink (darker
  ///   under white ink, lighter under dark ink), so selected+hover differs
  ///   from selected and the ink's contrast never drops below the rest
  ///   state's. With Increase Contrast the keycap's border is the full ink.
  /// - Disabled: no fill and no hover, the whole control at
  ///   `Floats.disabledOpacity`; a disabled control does not show as
  ///   selected (a dim accent chip reads as broken, not chosen).
  static func floatControl(
    selected: Bool, hovered: Bool = false, pressed: Bool = false, enabled: Bool = true, accent: RGBA,
    increaseContrast: Bool = false
  ) -> FloatControlLook {
    let border = increaseContrast ? Colors.floatBorderHighContrast : Colors.floatBorder
    guard enabled else {
      return FloatControlLook(
        fill: nil, ink: Colors.floatText, keyInk: Colors.floatSecondary, keyBorder: border,
        opacity: Floats.disabledOpacity)
    }
    let step = pressed ? floatPressAlpha : hovered ? Colors.floatHover.a : 0
    guard selected else {
      return FloatControlLook(
        fill: step > 0 ? Colors.floatHover.with(alpha: step) : nil, ink: Colors.floatText,
        keyInk: Colors.floatSecondary, keyBorder: border, opacity: 1)
    }
    let base = accent.with(alpha: 1)
    let ink = onAccent(base)
    // Away from the ink: a white ink gets a darker fill, a dark one lighter.
    let away = ink == Colors.textLight ? RGBA(r: 1, g: 1, b: 1) : Colors.textLight
    let fill = step > 0 ? over(away.with(alpha: step), base) : base
    return FloatControlLook(
      fill: fill, ink: ink, keyInk: ink,
      keyBorder: increaseContrast ? ink : ink.with(alpha: Floats.disabledOpacity), opacity: 1)
  }
}
