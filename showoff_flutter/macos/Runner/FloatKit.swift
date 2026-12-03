import AppKit
import QuartzCore
import SwiftUI

// The float components (wave 20261201183521; DESIGN.md section 5, "Floats"
// and "Tooltips and keycaps"): one panel, tool button, separator, tooltip
// and keycap that every surface over the user's screen is built from, plus
// the system appearance they follow (the accent, Reduce Motion, Reduce
// Transparency, Increase Contrast) and its half of the appearance contract
// on the app channel. Token values are in `DesignTokens.swift`.

typealias Tok = DesignTokens

// MARK: - Appearance

/// The Mac's accent and accessibility display options, read now and kept up
/// to date. Floats are always dark, so they use `accentDark`.
@MainActor
final class FloatAppearance: ObservableObject {
  static let shared = FloatAppearance()

  @Published private(set) var accentLight = Tok.Colors.accentFallbackLight
  @Published private(set) var accentDark = Tok.Colors.accentFallbackDark
  @Published private(set) var reduceMotion = false
  @Published private(set) var reduceTransparency = false
  @Published private(set) var increaseContrast = false

  /// Called after every change, with the contract's map.
  private var listeners: [(Int, ([String: Any]) -> Void)] = []
  private var nextListener = 0
  private var observers: [NSObjectProtocol] = []

  private init() {
    read()
    let center = NotificationCenter.default
    observers.append(
      center.addObserver(forName: NSColor.systemColorsDidChangeNotification, object: nil, queue: .main) { [weak self] _ in
        MainActor.assumeIsolated { self?.changed() }
      })
    observers.append(
      NSWorkspace.shared.notificationCenter.addObserver(
        forName: NSWorkspace.accessibilityDisplayOptionsDidChangeNotification, object: nil, queue: .main
      ) { [weak self] _ in
        MainActor.assumeIsolated { self?.changed() }
      })
    // The accent itself is announced here; `systemColorsDidChange` follows
    // it on most releases, but not every one.
    observers.append(
      DistributedNotificationCenter.default().addObserver(
        forName: NSNotification.Name("AppleColorPreferencesChangedNotification"), object: nil, queue: .main
      ) { [weak self] _ in
        MainActor.assumeIsolated { self?.changed() }
      })
  }

  /// The contract's map (`WAVE_20261201183521.md`, "Contract").
  var map: [String: Any] {
    [
      "accent_light": accentLight.hex6, "accent_dark": accentDark.hex6, "reduce_motion": reduceMotion,
      "reduce_transparency": reduceTransparency, "increase_contrast": increaseContrast,
    ]
  }

  /// The accent on a float.
  var accent: Tok.RGBA { accentDark }

  /// Returns a token to pass to `removeListener`.
  @discardableResult
  func addListener(_ listener: @escaping ([String: Any]) -> Void) -> Int {
    nextListener += 1
    listeners.append((nextListener, listener))
    return nextListener
  }

  func removeListener(_ token: Int) { listeners.removeAll { $0.0 == token } }

  private func changed() {
    let before = map as NSDictionary
    read()
    if before.isEqual(to: map) { return }
    let now = map
    for (_, listener) in listeners { listener(now) }
  }

  private func read() {
    let workspace = NSWorkspace.shared
    var light = Self.accent(in: .aqua) ?? Tok.Colors.accentFallbackLight
    var dark = Self.accent(in: .darkAqua) ?? Tok.Colors.accentFallbackDark
    #if DEBUG
      // DEBUG HOOK (wave 20261201211147): `SHOWOFF_DEBUG_ACCENT=#RRGGBB`
      // stands in for the system accent, so the floats can be checked with a
      // graphite or yellow accent without changing System Settings. Debug
      // builds only.
      if let hex = ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_ACCENT"], let forced = Tok.RGBA(hex: hex) {
        light = forced
        dark = forced
      }
    #endif
    if accentLight != light { accentLight = light }
    if accentDark != dark { accentDark = dark }
    if reduceMotion != workspace.accessibilityDisplayShouldReduceMotion {
      reduceMotion = workspace.accessibilityDisplayShouldReduceMotion
    }
    if reduceTransparency != workspace.accessibilityDisplayShouldReduceTransparency {
      reduceTransparency = workspace.accessibilityDisplayShouldReduceTransparency
    }
    if increaseContrast != workspace.accessibilityDisplayShouldIncreaseContrast {
      increaseContrast = workspace.accessibilityDisplayShouldIncreaseContrast
    }
  }

  /// `controlAccentColor` resolved in an appearance, in sRGB.
  private static func accent(in name: NSAppearance.Name) -> Tok.RGBA? {
    guard let appearance = NSAppearance(named: name) else { return nil }
    var out: Tok.RGBA?
    appearance.performAsCurrentDrawingAppearance {
      if let c = NSColor.controlAccentColor.usingColorSpace(.sRGB) {
        out = Tok.RGBA(
          r: Double(c.redComponent), g: Double(c.greenComponent), b: Double(c.blueComponent), a: 1)
      }
    }
    return out
  }

  // Derived float colours.

  var floatBg: Tok.RGBA { reduceTransparency ? Tok.Colors.floatBgSolid : Tok.Colors.floatBg }
  var floatBorder: Tok.RGBA { increaseContrast ? Tok.Colors.floatBorderHighContrast : Tok.Colors.floatBorder }
  var onAccent: Tok.RGBA { Tok.onAccent(accent) }

  /// `body` animated over `duration` with the ease-out curve, or at once
  /// with Reduce Motion.
  func animate(_ duration: TimeInterval = Tok.Motion.quick, _ body: @escaping (NSAnimationContext) -> Void) {
    guard !reduceMotion else {
      NSAnimationContext.runAnimationGroup { context in
        context.duration = 0
        body(context)
      }
      return
    }
    NSAnimationContext.runAnimationGroup { context in
      context.duration = duration
      let c = Tok.Motion.easeOut
      context.timingFunction = CAMediaTimingFunction(controlPoints: c.0, c.1, c.2, c.3)
      body(context)
    }
  }
}

// MARK: - Colours and fonts from tokens

extension Tok.RGBA {
  var ns: NSColor { NSColor(srgbRed: r, green: g, blue: b, alpha: a) }
  var color: Color { Color(.sRGB, red: r, green: g, blue: b, opacity: a) }
}

extension Tok.TypeRole {
  private var nsWeight: NSFont.Weight {
    switch weight {
    case ..<450: return .regular
    case ..<550: return .medium
    case ..<650: return .semibold
    default: return .bold
    }
  }

  private var swiftWeight: Font.Weight {
    switch weight {
    case ..<450: return .regular
    case ..<550: return .medium
    case ..<650: return .semibold
    default: return .bold
    }
  }

  /// The role's font; `weight` overrides the role's weight, never its size.
  func nsFont(weight: NSFont.Weight? = nil) -> NSFont {
    mono
      ? NSFont.monospacedSystemFont(ofSize: size, weight: weight ?? nsWeight)
      : NSFont.systemFont(ofSize: size, weight: weight ?? nsWeight)
  }

  /// Proportional with tabular digits (pixel sizes, counts).
  func nsDigitsFont(weight: NSFont.Weight? = nil) -> NSFont {
    NSFont.monospacedDigitSystemFont(ofSize: size, weight: weight ?? nsWeight)
  }

  func font(weight: Font.Weight? = nil) -> Font {
    mono
      ? .system(size: size, weight: weight ?? swiftWeight, design: .monospaced)
      : .system(size: size, weight: weight ?? swiftWeight)
  }

  func digitsFont(weight: Font.Weight? = nil) -> Font {
    .system(size: size, weight: weight ?? swiftWeight).monospacedDigit()
  }
}

// MARK: - Panel

/// The float panel's backing (section 5): `float-bg`, 14 pt radius, 1 pt
/// `float-border` (stronger with Increase Contrast; a 2 pt accent ring when
/// `ring`), solid with Reduce Transparency. The window draws the shadow.
struct FloatPanelBacking: ViewModifier {
  var ring = false
  var radius: CGFloat = Tok.Floats.radius
  @ObservedObject private var appearance = FloatAppearance.shared

  func body(content: Content) -> some View {
    let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
    return
      content
      .background(shape.fill(appearance.floatBg.color))
      .overlay(
        shape.strokeBorder(
          ring ? appearance.accent.color : appearance.floatBorder.color,
          lineWidth: ring ? Tok.Floats.ringWidth : Tok.Floats.borderWidth)
      )
      .foregroundColor(Tok.Colors.floatText.color)
      .environment(\.colorScheme, .dark)
  }
}

extension View {
  /// The float panel around this content, with its 6 pt padding.
  func floatPanel(ring: Bool = false) -> some View {
    padding(Tok.Floats.padding).modifier(FloatPanelBacking(ring: ring))
  }
}

/// A layer drawn as the float backing, for AppKit and Core Animation
/// surfaces (the corner thumbnail, the capture overlay's labels, the live
/// text field). Call `apply` again when `FloatAppearance` changes.
enum FloatLayerStyle {
  @MainActor
  static func apply(to layer: CALayer, radius: CGFloat = Tok.Floats.radius) {
    let appearance = FloatAppearance.shared
    layer.backgroundColor = appearance.floatBg.cgColor
    layer.cornerRadius = radius
    layer.cornerCurve = .continuous
    layer.borderWidth = Tok.Floats.borderWidth
    layer.borderColor = appearance.floatBorder.cgColor
  }
}

// MARK: - Tool button, separator, keycap

/// What the pointer is over in one float (the tip's id), set by its
/// `FloatTipController` from a tracking area that works while the app is not
/// active (SwiftUI's own hover does not).
@MainActor
final class FloatHover: ObservableObject {
  @Published var id: String?
}

private struct FloatHoverKey: EnvironmentKey {
  static let defaultValue: FloatHover? = nil
}

extension EnvironmentValues {
  var floatHover: FloatHover? {
    get { self[FloatHoverKey.self] }
    set { self[FloatHoverKey.self] = newValue }
  }
}

// MARK: - Control states (one look for every float control)

private struct FloatPressedKey: EnvironmentKey {
  static let defaultValue = false
}

extension EnvironmentValues {
  /// The float control's button is held down (set by `FloatControlStyle`).
  var floatPressed: Bool {
    get { self[FloatPressedKey.self] }
    set { self[FloatPressedKey.self] = newValue }
  }
}

/// The button style of every float control: no chrome of its own (the face
/// draws it, from `FloatAppearance.look`), and the press passed down so the
/// face can show the press step.
struct FloatControlStyle: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label.environment(\.floatPressed, configuration.isPressed)
  }
}

extension FloatAppearance {
  /// The look of a float control in a state, with this Mac's accent and
  /// Increase Contrast: `Tok.floatControl`, the one place it is decided
  /// (wave 20261203081857-5). The tool button and the capture bar's controls
  /// both draw from it, so selected cannot drift between them again.
  func look(selected: Bool, hovered: Bool, pressed: Bool, enabled: Bool) -> Tok.FloatControlLook {
    Tok.floatControl(
      selected: selected, hovered: hovered, pressed: pressed, enabled: enabled, accent: accent,
      increaseContrast: increaseContrast)
  }
}

extension View {
  /// A float control's 6 pt rounded fill from its look, over `rest` (the
  /// caller's own rest fill: an open fold, an armed discard) when the look
  /// has none.
  func floatControlFill(_ look: Tok.FloatControlLook, rest: Color = .clear) -> some View {
    background(
      RoundedRectangle(cornerRadius: Tok.Floats.toolRadius, style: .continuous).fill(look.fill?.color ?? rest))
  }
}

/// A control's key inside the control: Micro in the look's key ink, inside a
/// 1 pt box in the look's key border, 4 pt radius.
struct FloatControlKeycap: View {
  let key: String
  let look: Tok.FloatControlLook

  var body: some View {
    Text(key)
      .font(Tok.Typography.micro.font())
      .foregroundColor(look.keyInk.color)
      .padding(.horizontal, Tok.Floats.keycapPaddingH)
      .padding(.vertical, Tok.Floats.keycapPaddingV)
      .overlay(
        RoundedRectangle(cornerRadius: Tok.Floats.keycapRadius, style: .continuous)
          .strokeBorder(look.keyBorder.color, lineWidth: Tok.Floats.borderWidth))
  }
}

/// 28 by 28, 6 pt radius, a 16 pt icon in `float-text`. Its states are
/// `FloatAppearance.look`: hover a 12 % white tint, instant; selected the
/// accent fill with a white icon (dark on an accent under 3.5:1 against
/// white). `tint` colours the icon when not selected (stop is Recording
/// Red), `fill` replaces the rest fill (an armed discard).
struct FloatToolButton: View {
  let icon: ShowOffIcon
  let tip: FloatTipText
  var selected = false
  var tint: Color?
  var fill: Color?
  var badge: String?
  var width: CGFloat = Tok.Floats.toolButton
  /// A grouped control (the live toolbar's folds): a small chevron in the
  /// corner, pointing up while the group is open.
  var fold: FloatFold?
  let action: () -> Void
  @Environment(\.floatHover) private var hover

  var body: some View {
    Button(action: action) {
      FloatToolFace(
        icon: icon, id: tip.id, selected: selected, tint: tint, fill: fill, badge: badge, width: width, fold: fold,
        hover: hover ?? FloatHover())
    }
    .buttonStyle(FloatControlStyle())
    .floatTip(tip)
    .accessibilityLabel(tip.spoken)
    .accessibilityAddTraits(selected ? .isSelected : [])
  }
}

private struct FloatToolFace: View {
  let icon: ShowOffIcon
  let id: String
  let selected: Bool
  let tint: Color?
  let fill: Color?
  let badge: String?
  let width: CGFloat
  let fold: FloatFold?
  @ObservedObject var hover: FloatHover
  @ObservedObject private var appearance = FloatAppearance.shared
  @Environment(\.isEnabled) private var enabled
  @Environment(\.floatPressed) private var pressed

  var body: some View {
    let look = appearance.look(selected: selected, hovered: hover.id == id, pressed: pressed, enabled: enabled)
    let rest: Color = fold == .open ? Tok.Colors.floatFill.color : (fill ?? Color.clear)
    let ink = selected && enabled ? look.ink.color : (tint ?? look.ink.color)
    ZStack(alignment: .topTrailing) {
      IconView(icon, size: Tok.Floats.icon)
        .foregroundColor(ink)
        .frame(width: width, height: Tok.Floats.toolButton)
        .floatControlFill(look, rest: rest)
        .overlay(alignment: .bottomTrailing) {
          if let fold { FloatFoldMark(fold: fold).foregroundColor(ink) }
        }
        // Disabled: the icon at half of Secondary (section 5, Buttons).
        .opacity(look.opacity)
      if let badge {
        Text(badge)
          .font(Tok.Typography.micro.digitsFont(weight: .semibold))
          .foregroundColor(Tok.Colors.textLight.color)
          .padding(.horizontal, Tok.Floats.keycapPaddingH - 1)
          .background(Capsule().fill(Tok.Colors.floatText.color))
          .offset(x: 3, y: -3)
      }
    }
  }
}

/// Whether a grouped control's items are showing.
enum FloatFold {
  case closed, open
}

/// The small chevron in a grouped control's bottom-right corner: down while
/// closed, up while open.
struct FloatFoldMark: View {
  let fold: FloatFold

  var body: some View {
    IconView(.chevronDown, size: Tok.Floats.foldMark)
      .rotationEffect(.degrees(fold == .open ? 180 : 0))
      .padding(Tok.Floats.chipPaddingV)
  }
}

/// A 1 pt, 16 pt tall `float-border` line with 6 pt either side.
struct FloatSeparator: View {
  @ObservedObject private var appearance = FloatAppearance.shared

  var body: some View {
    Rectangle()
      .fill(appearance.floatBorder.color)
      .frame(width: Tok.Floats.borderWidth, height: Tok.Floats.separatorHeight)
      .padding(.horizontal, Tok.Floats.separatorGap)
  }
}

/// A shortcut: Micro in Secondary inside a 1 pt border box with a 4 pt
/// radius. On a float, Secondary and Border are the float's.
struct Keycap: View {
  let key: String
  var emphasis = false
  @ObservedObject private var appearance = FloatAppearance.shared

  var body: some View {
    Text(key)
      .font(Tok.Typography.micro.font())
      .foregroundColor(emphasis ? Tok.Colors.floatText.color : Tok.Colors.floatSecondary.color)
      .padding(.horizontal, Tok.Floats.keycapPaddingH)
      .padding(.vertical, Tok.Floats.keycapPaddingV)
      .overlay(
        RoundedRectangle(cornerRadius: Tok.Floats.keycapRadius, style: .continuous)
          .strokeBorder(appearance.floatBorder.color, lineWidth: Tok.Floats.borderWidth)
      )
      .fixedSize()
  }
}

/// A row of key hints on a float: each key as a keycap, then its label.
struct KeyHints: View {
  let keys: [(String, String)]
  var prefix = ""
  /// Key mode: the hints are live, drawn in `float-text`.
  var emphasis = false

  var body: some View {
    HStack(spacing: Tok.Spacing.sm) {
      if !prefix.isEmpty {
        Text(prefix).font(Tok.Typography.caption.font())
      }
      ForEach(Array(keys.enumerated()), id: \.offset) { _, entry in
        HStack(spacing: Tok.Spacing.xs) {
          Keycap(key: entry.0, emphasis: emphasis)
          Text(entry.1).font(Tok.Typography.caption.font())
        }
      }
    }
    .foregroundColor(emphasis ? Tok.Colors.floatText.color : Tok.Colors.floatSecondary.color)
    .lineLimit(1)
    .fixedSize()
  }
}

// MARK: - Size

private struct FloatSizeKey: PreferenceKey {
  static let defaultValue: CGSize = .zero
  static func reduce(value: inout CGSize, nextValue: () -> CGSize) { value = nextValue() }
}

extension View {
  /// Reports this view's own size whenever it changes, so its panel can
  /// follow it (a row that appears later, a group that opens). Apply after
  /// `fixedSize`, so the size is the content's and not the panel's.
  func floatSize(_ report: @escaping @MainActor (CGSize) -> Void) -> some View {
    background(GeometryReader { g in Color.clear.preference(key: FloatSizeKey.self, value: g.size) })
      .onPreferenceChange(FloatSizeKey.self) { size in
        MainActor.assumeIsolated { report(size) }
      }
  }
}

enum FloatResize {
  /// Gives a float's panel a new content size where it is now: the edge
  /// nearest the screen's edge stays put (the top in the upper half of the
  /// screen, the bottom in the lower half), so a row that appears grows away
  /// from it; the left edge stays, so the controls under the pointer do not
  /// move. Kept inside the visible frame.
  @MainActor
  static func fit(_ panel: NSWindow, to size: CGSize) {
    let size = CGSize(width: ceil(size.width), height: ceil(size.height))
    guard size.width >= 10, size.height >= 10, panel.frame.size != size else { return }
    let old = panel.frame
    let screen = panel.screen ?? NSScreen.screens.first { $0.frame.intersects(old) } ?? NSScreen.main
    var origin = CGPoint(x: old.minX, y: old.minY)
    if let screen, old.midY > screen.frame.midY { origin.y = old.maxY - size.height }
    if let v = screen?.visibleFrame {
      let m = Tok.Floats.screenMargin
      origin.x = min(max(origin.x, v.minX + m), max(v.maxX - size.width - m, v.minX + m))
      origin.y = min(max(origin.y, v.minY), max(v.maxY - size.height, v.minY))
    }
    panel.setFrame(NSRect(origin: origin, size: size), display: true)
  }
}

// MARK: - Debug snapshots

/// DEBUG HOOK (wave 20261201183521): a float's own view drawn into a PNG,
/// for checking its look without capturing the screen.
@MainActor
enum FloatSnapshot {
  static func write(_ view: NSView, name: String) {
    guard let dir = ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_FLOATS_DIR"], !dir.isEmpty else { return }
    view.layoutSubtreeIfNeeded()
    guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
    view.cacheDisplay(in: view.bounds, to: rep)
    let path = (dir as NSString).appendingPathComponent("\(name).png")
    try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
    FileHandle.standardError.write(Data("showoff[swift] snapshot \(name) \(view.bounds.size)\n".utf8))
  }

  /// A SwiftUI view on its own, at 2x.
  static func write(_ view: some View, name: String) {
    guard let dir = ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_FLOATS_DIR"], !dir.isEmpty else { return }
    let renderer = ImageRenderer(content: view)
    renderer.scale = 2
    guard let image = renderer.cgImage else { return }
    let rep = NSBitmapImageRep(cgImage: image)
    let path = (dir as NSString).appendingPathComponent("\(name).png")
    try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
    FileHandle.standardError.write(
      Data("showoff[swift] snapshot \(name) \(CGFloat(image.width) / 2)x\(CGFloat(image.height) / 2) pt\n".utf8))
  }

  /// An image at 4x on a mid grey, a template drawn black as the menu bar
  /// would in light mode.
  static func write(image: NSImage?, name: String, template: Bool) {
    guard let dir = ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_FLOATS_DIR"], !dir.isEmpty, let image else { return }
    let size = image.size
    let scale: CGFloat = 4
    guard
      let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: Int(size.width * scale), pixelsHigh: Int(size.height * scale),
        bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)
    else { return }
    rep.size = size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let rect = NSRect(origin: .zero, size: size)
    Tok.Colors.wellLight.ns.setFill()
    rect.fill()
    if template {
      let ink = NSImage(size: size, flipped: false) { r in
        image.draw(in: r)
        Tok.Colors.textLight.ns.set()
        r.fill(using: .sourceAtop)
        return true
      }
      ink.draw(in: rect)
    } else {
      image.draw(in: rect)
    }
    NSGraphicsContext.restoreGraphicsState()
    let path = (dir as NSString).appendingPathComponent("\(name).png")
    try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
    FileHandle.standardError.write(Data("showoff[swift] snapshot \(name) \(size)\n".utf8))
  }

  /// A Core Animation layer tree (the capture overlay's labels) at 2x.
  static func write(layer: CALayer, name: String) {
    guard let dir = ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_FLOATS_DIR"], !dir.isEmpty else { return }
    let size = layer.bounds.size
    let scale: CGFloat = 2
    guard size.width >= 1, size.height >= 1,
      let ctx = CGContext(
        data: nil, width: Int(size.width * scale), height: Int(size.height * scale), bitsPerComponent: 8,
        bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return }
    ctx.scaleBy(x: scale, y: scale)
    layer.render(in: ctx)
    guard let image = ctx.makeImage() else { return }
    let path = (dir as NSString).appendingPathComponent("\(name).png")
    try? NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])?.write(
      to: URL(fileURLWithPath: path))
    FileHandle.standardError.write(Data("showoff[swift] snapshot \(name) \(size)\n".utf8))
  }
}

// MARK: - Tooltips

/// A tooltip's words: the name, then its shortcuts as keycaps ("Pen  ⇧P").
/// Several keys read "or"; `note` follows the keys ("anywhere").
struct FloatTipText: Equatable {
  let name: String
  var keys: [String] = []
  var note: String?

  init(_ name: String, keys: [String] = [], note: String? = nil) {
    self.name = name
    self.keys = keys
    self.note = note
  }

  var id: String { ([name] + keys + [note ?? ""]).joined(separator: "\u{1F}") }

  /// For VoiceOver and logs.
  var spoken: String {
    var s = name
    if !keys.isEmpty { s += ", " + keys.joined(separator: " or ") }
    if let note { s += " " + note }
    return s
  }
}

/// A view's tooltip and where it is, in its float's tip space.
struct FloatTip: Equatable {
  let text: FloatTipText
  let frame: CGRect
}

struct FloatTipKey: PreferenceKey {
  static let defaultValue: [FloatTip] = []
  static func reduce(value: inout [FloatTip], nextValue: () -> [FloatTip]) { value += nextValue() }
}

private let floatTipSpaceName = "floatTips"

/// What a float with tooltips keeps: the tips its view reported and what
/// the pointer is over.
@MainActor
protocol FloatTipModel: AnyObject {
  var tips: [FloatTip] { get set }
  var hover: FloatHover { get }
}

extension View {
  /// Reports this view's tooltip to its float's own tooltips: `.help` never
  /// shows on a float, as ShowOff is not the active app while it is used.
  func floatTip(_ text: FloatTipText) -> some View {
    background(
      GeometryReader { g in
        Color.clear.preference(key: FloatTipKey.self, value: [FloatTip(text: text, frame: g.frame(in: .named(floatTipSpaceName)))])
      })
  }

  func floatTip(_ name: String, keys: [String] = [], note: String? = nil) -> some View {
    floatTip(FloatTipText(name, keys: keys, note: note))
  }

  /// The float's root: tips are measured from here, which must be the
  /// hosting view's whole bounds (apply it last).
  func floatTipSpace(_ model: FloatTipModel) -> some View {
    coordinateSpace(name: floatTipSpaceName)
      .onPreferenceChange(FloatTipKey.self) { tips in
        MainActor.assumeIsolated { model.tips = tips }
      }
      .environment(\.floatHover, model.hover)
  }
}

/// A float's hosting view: takes the first click (the float's panel is never
/// key), and tracks the pointer even though the app is not active.
final class FloatTipHostingView<Content: View>: NSHostingView<Content> {
  var hover: (CGPoint?) -> Void = { _ in }
  private var area: NSTrackingArea?

  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

  override func updateTrackingAreas() {
    super.updateTrackingAreas()
    if let area { removeTrackingArea(area) }
    let a = NSTrackingArea(
      rect: .zero, options: [.activeAlways, .mouseMoved, .mouseEnteredAndExited, .inVisibleRect], owner: self)
    addTrackingArea(a)
    area = a
  }

  /// In this view's coordinates with a top-left origin, as SwiftUI's.
  private func local(_ event: NSEvent) -> CGPoint {
    let p = convert(event.locationInWindow, from: nil)
    return isFlipped ? p : CGPoint(x: p.x, y: bounds.height - p.y)
  }

  override func mouseMoved(with event: NSEvent) {
    super.mouseMoved(with: event)
    hover(local(event))
  }
  override func mouseEntered(with event: NSEvent) {
    super.mouseEntered(with: event)
    hover(local(event))
  }
  override func mouseExited(with event: NSEvent) {
    super.mouseExited(with: event)
    hover(nil)
  }
  override func mouseDown(with event: NSEvent) {
    hover(nil)
    super.mouseDown(with: event)
  }
}

/// The tooltip's face: Caption in `float-text` on `float-bg`, 4 pt radius,
/// 4 by 8 pt padding, the keys as keycaps after the name.
struct FloatTipView: View {
  let text: FloatTipText

  var body: some View {
    HStack(spacing: Tok.Spacing.sm) {
      Text(text.name).font(Tok.Typography.caption.font())
      if !text.keys.isEmpty {
        HStack(spacing: Tok.Spacing.xs) {
          ForEach(Array(text.keys.enumerated()), id: \.offset) { index, key in
            if index > 0 {
              Text("or").font(Tok.Typography.caption.font()).foregroundColor(Tok.Colors.floatSecondary.color)
            }
            Keycap(key: key)
          }
          if let note = text.note {
            Text(note).font(Tok.Typography.caption.font()).foregroundColor(Tok.Colors.floatSecondary.color)
          }
        }
      }
    }
    .lineLimit(1)
    .padding(.vertical, Tok.Floats.tooltipPaddingV)
    .padding(.horizontal, Tok.Floats.tooltipPaddingH)
    .modifier(FloatPanelBacking(radius: Tok.Floats.tooltipRadius))
    .fixedSize()
  }
}

/// The tooltip's window: a small click-through panel beside its float.
@MainActor
final class FloatTipPanel {
  private let panel: NSPanel
  private let hosting = NSHostingView(rootView: FloatTipView(text: FloatTipText("")))

  init() {
    panel = NSPanel(
      contentRect: NSRect(x: 0, y: 0, width: 10, height: 10), styleMask: [.borderless, .nonactivatingPanel],
      backing: .buffered, defer: true)
    panel.isOpaque = false
    panel.backgroundColor = .clear
    panel.hasShadow = true
    panel.ignoresMouseEvents = true
    panel.isFloatingPanel = true
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
    panel.hidesOnDeactivate = false
    panel.isReleasedWhenClosed = false
    panel.animationBehavior = .none
    panel.contentView = hosting
  }

  var isVisible: Bool { panel.isVisible }
  var windowNumber: Int? { panel.isVisible ? panel.windowNumber : nil }

  /// Under `anchor` (screen coordinates), centred on it; above it when
  /// there is no room below. `fade` reveals it over 150 ms (none with Reduce
  /// Motion); moving between neighbours does not fade.
  func show(_ text: FloatTipText, under anchor: NSRect, level: NSWindow.Level, fade: Bool) {
    hosting.rootView = FloatTipView(text: text)
    let fitting = hosting.fittingSize
    let size = CGSize(width: ceil(fitting.width), height: ceil(fitting.height))
    let gap = Tok.Floats.tooltipGap
    var origin = CGPoint(x: anchor.midX - size.width / 2, y: anchor.minY - size.height - gap)
    if let screen = NSScreen.screens.first(where: { $0.frame.intersects(anchor) }) {
      let v = screen.visibleFrame
      if origin.y < v.minY { origin.y = anchor.maxY + gap }
      origin.x = min(max(origin.x, v.minX + Tok.Spacing.xs), v.maxX - size.width - Tok.Spacing.xs)
    }
    panel.level = level  // After isFloatingPanel, which resets it.
    panel.setFrame(NSRect(origin: origin, size: size), display: true)
    let appearance = FloatAppearance.shared
    if fade && !appearance.reduceMotion && !panel.isVisible {
      panel.alphaValue = 0
      panel.orderFrontRegardless()
      appearance.animate { _ in self.panel.animator().alphaValue = 1 }
    } else {
      panel.alphaValue = 1
      panel.orderFrontRegardless()
    }
  }

  func hide() { panel.orderOut(nil) }
}

/// One float's tooltips: the first waits 400 ms, then moving to the next
/// button shows its own at once while one is up (section 5). Driven by the
/// float's `FloatTipHostingView`.
@MainActor
final class FloatTipController {
  private weak var window: NSWindow?
  private weak var view: NSView?
  private weak var model: FloatTipModel?
  private let tip = FloatTipPanel()
  private var current: String?
  private var timer: Timer?
  private var shown = false

  /// For an AppKit float (the corner thumbnail): the view calls `hovered`
  /// itself, with points and tip frames in a top-left origin.
  init(window: NSWindow, view: NSView, model: FloatTipModel) {
    self.window = window
    self.view = view
    self.model = model
  }

  convenience init<Content: View>(window: NSWindow, hosting: FloatTipHostingView<Content>, model: FloatTipModel) {
    self.init(window: window, view: hosting, model: model)
    hosting.hover = { [weak self] point in self?.hovered(point) }
  }

  var windowNumber: Int? { tip.windowNumber }

  /// The pointer moved over the float (nil: it left, or clicked).
  func hovered(_ point: CGPoint?) {
    let found = point.flatMap { p in model?.tips.first { $0.frame.contains(p) } }
    if model?.hover.id != found?.text.id { model?.hover.id = found?.text.id }
    guard let found else {
      current = nil
      timer?.invalidate()
      timer = nil
      if point == nil { shown = false }
      tip.hide()
      return
    }
    if found.text.id == current { return }
    current = found.text.id
    timer?.invalidate()
    if shown {
      show(found, fade: false)
    } else {
      timer = Timer.scheduledTimer(withTimeInterval: Tok.Motion.tooltipDelay, repeats: false) { [weak self] _ in
        MainActor.assumeIsolated { self?.show(found, fade: true) }
      }
    }
  }

  private func show(_ t: FloatTip, fade: Bool) {
    guard let window, let view, window.isVisible, current == t.text.id else { return }
    // SwiftUI frames are top-left in the hosting view; the window is not.
    let h = view.bounds.height
    let inView =
      view.isFlipped
      ? t.frame : NSRect(x: t.frame.minX, y: h - t.frame.maxY, width: t.frame.width, height: t.frame.height)
    let onScreen = window.convertToScreen(view.convert(inView, to: nil))
    tip.show(t.text, under: onScreen, level: window.level, fade: fade)
    shown = true
  }

  func hide() {
    timer?.invalidate()
    timer = nil
    current = nil
    shown = false
    model?.hover.id = nil
    tip.hide()
  }
}
