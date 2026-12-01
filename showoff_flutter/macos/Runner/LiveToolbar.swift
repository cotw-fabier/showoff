import AppKit
import SwiftUI

// Live annotation's toolbar (wave 20261201065826, decision 12): shown in
// drawing mode, movable, on the display under the pointer at the top centre.
// Tools, colours, width, fade, the pointer tools, undo, redo, clear and a
// close button (back to click-through). Clicks on it never draw: it is its
// own panel above the overlay. View state only; every button calls `live.*`
// through `LiveOverlayController`.

@MainActor
struct LiveToolbarActions {
  var tool: (String) -> Void = { _ in }
  var color: (String) -> Void = { _ in }
  var width: (Int) -> Void = { _ in }
  var fade: () -> Void = {}
  var pointer: (String) -> Void = { _ in }
  var undo: () -> Void = {}
  var redo: () -> Void = {}
  var clear: () -> Void = {}
  var close: () -> Void = {}
}

@MainActor
final class LiveToolbarModel: ObservableObject {
  @Published var tool = "pen"
  @Published var color = "#ff3b30ff"
  @Published var width = 6.0
  @Published var fade = false
  @Published var pointer = "none"
  @Published var canUndo = false
  @Published var canRedo = false
  @Published var objects = 0
  @Published var recording = false
  @Published var hotkeysFailed: [String] = []
  @Published var shortcutLabel = "\u{2303}\u{2325}A"
  /// The modifiers of the session keys (`show_hotkey_mods`), e.g. "⌃⌥".
  @Published var modsLabel = "\u{2303}\u{2325}"
  var actions = LiveToolbarActions()
  /// Each button's tooltip and frame in the toolbar view (top-left origin).
  var tips: [LiveTip] = []
}

/// A toolbar button's tooltip text and where it is.
struct LiveTip: Equatable {
  let text: String
  let frame: CGRect
}

struct LiveTipKey: PreferenceKey {
  static let defaultValue: [LiveTip] = []
  static func reduce(value: inout [LiveTip], nextValue: () -> [LiveTip]) { value += nextValue() }
}

extension View {
  /// Reports this view's tooltip for the toolbar's own tooltips: `.help`
  /// never shows, as the toolbar's app is not active while drawing.
  func liveTip(_ text: String) -> some View {
    background(
      GeometryReader { g in
        Color.clear.preference(key: LiveTipKey.self, value: [LiveTip(text: text, frame: g.frame(in: .named("liveToolbar")))])
      })
  }
}

/// The toolbar's hosting view: tracks the pointer even though the app is not
/// active, and reports which tooltip is under it.
final class LiveToolbarHostingView<Content: View>: NSHostingView<Content> {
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

/// The tooltip itself: a small click-through panel under the toolbar.
@MainActor
final class LiveTipPanel {
  private let panel: NSPanel
  private let label = NSTextField(labelWithString: "")

  init(level: NSWindow.Level) {
    panel = NSPanel(
      contentRect: NSRect(x: 0, y: 0, width: 10, height: 10), styleMask: [.borderless, .nonactivatingPanel],
      backing: .buffered, defer: true)
    panel.isOpaque = false
    panel.backgroundColor = .clear
    panel.hasShadow = true
    panel.ignoresMouseEvents = true
    panel.isFloatingPanel = true
    panel.level = level  // After isFloatingPanel, which resets it.
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
    panel.hidesOnDeactivate = false
    panel.isReleasedWhenClosed = false
    panel.animationBehavior = .none
    let box = NSView()
    box.wantsLayer = true
    box.layer?.backgroundColor = NSColor(white: 0.12, alpha: 0.96).cgColor
    box.layer?.cornerRadius = 6
    box.layer?.borderWidth = 1
    box.layer?.borderColor = NSColor(white: 1, alpha: 0.18).cgColor
    label.font = .systemFont(ofSize: 11, weight: .medium)
    label.textColor = .white
    label.translatesAutoresizingMaskIntoConstraints = true
    box.addSubview(label)
    panel.contentView = box
  }

  /// Under `anchor` (screen coordinates), centred on it; above it when
  /// there is no room below.
  func show(_ text: String, under anchor: NSRect) {
    label.stringValue = text
    label.sizeToFit()
    let size = CGSize(width: ceil(label.frame.width) + 16, height: ceil(label.frame.height) + 8)
    label.frame.origin = CGPoint(x: 8, y: 4)
    var origin = CGPoint(x: anchor.midX - size.width / 2, y: anchor.minY - size.height - 6)
    if let screen = NSScreen.screens.first(where: { $0.frame.intersects(anchor) }) {
      let v = screen.visibleFrame
      if origin.y < v.minY { origin.y = anchor.maxY + 6 }
      origin.x = min(max(origin.x, v.minX + 4), v.maxX - size.width - 4)
    }
    panel.setFrame(NSRect(origin: origin, size: size), display: true)
    panel.orderFrontRegardless()
  }

  func hide() { panel.orderOut(nil) }
}

@MainActor
final class LiveToolbarController {
  private let model = LiveToolbarModel()
  private let panel = HUDPanel()
  private let hosting: LiveToolbarHostingView<LiveToolbarView>
  private var placed = false
  private let tip: LiveTipPanel
  private var tipText: String?
  private var tipTimer: Timer?
  private var tipShown = false

  var actions: LiveToolbarActions {
    get { model.actions }
    set { model.actions = newValue }
  }

  var shortcut = "ctrl+alt+a" {
    didSet { model.shortcutLabel = RecordingController.symbols(shortcut) }
  }

  /// `show_hotkey_mods`: the modifiers of the session keys.
  var mods = "ctrl+alt" {
    didSet { model.modsLabel = RecordingController.symbols(mods) }
  }

  init() {
    hosting = LiveToolbarHostingView(rootView: LiveToolbarView(model: model))
    panel.contentView = hosting
    // One level above the overlay's panels. At the same level the overlay
    // came back in front whenever it re-ordered itself (each scene update),
    // and then took the toolbar's clicks as strokes.
    panel.level = NSWindow.Level(rawValue: LiveOverlayController.level.rawValue + 1)
    tip = LiveTipPanel(level: panel.level)
    hosting.hover = { [weak self] point in self?.hovered(point) }
  }

  /// The pointer moved over the toolbar (nil: it left, or clicked). The
  /// first tooltip waits 0.4 s; moving to the next button shows its own at
  /// once while one is up.
  private func hovered(_ point: CGPoint?) {
    let found = point.flatMap { p in model.tips.first { $0.frame.contains(p) } }
    guard let found else {
      tipText = nil
      tipTimer?.invalidate()
      tipTimer = nil
      if point == nil { tipShown = false }
      tip.hide()
      return
    }
    if found.text == tipText { return }
    tipText = found.text
    tipTimer?.invalidate()
    if tipShown {
      showTip(found)
    } else {
      tipTimer = Timer.scheduledTimer(withTimeInterval: 0.4, repeats: false) { [weak self] _ in
        MainActor.assumeIsolated { self?.showTip(found) }
      }
    }
  }

  private func showTip(_ t: LiveTip) {
    guard panel.isVisible, tipText == t.text else { return }
    // SwiftUI frames are top-left in the hosting view; the window is not.
    let h = hosting.bounds.height
    let inView =
      hosting.isFlipped
      ? t.frame : NSRect(x: t.frame.minX, y: h - t.frame.maxY, width: t.frame.width, height: t.frame.height)
    let onScreen = panel.convertToScreen(hosting.convert(inView, to: nil))
    tip.show(t.text, under: onScreen)
    tipShown = true
  }

  var windowNumber: Int? { panel.isVisible ? panel.windowNumber : nil }

  func update(_ state: LiveState) {
    if let tool = state.tool, model.tool != tool { model.tool = tool }
    if let color = state.color, model.color != color { model.color = color }
    if let width = state.width, model.width != width { model.width = width }
    if model.fade != (state.fade ?? false) { model.fade = state.fade ?? false }
    if model.pointer != state.pointerTool { model.pointer = state.pointerTool }
    model.canUndo = state.canUndo ?? false
    model.canRedo = state.canRedo ?? false
    model.objects = Int(state.objects ?? 0)
    model.recording = state.recording ?? false
    model.hotkeysFailed = (state.hotkeysFailed ?? []).map(RecordingController.symbols)
  }

  /// `mouse` in AppKit coordinates. Placed on the first show only; after
  /// that it stays where the user dragged it.
  func show(near mouse: CGPoint) {
    if !placed {
      var size = hosting.fittingSize
      if size.width < 10 || size.height < 10 { size = CGSize(width: 760, height: 48) }
      let screen = NSScreen.screens.first { NSMouseInRect(mouse, $0.frame, false) } ?? NSScreen.main
      if let screen {
        panel.setFrame(
          NSRect(origin: LiveLogic.toolbarOrigin(size: size, visible: screen.visibleFrame), size: size), display: true)
        placed = true
      }
    }
    panel.orderFrontRegardless()
  }

  func hide() {
    tipTimer?.invalidate()
    tipText = nil
    tipShown = false
    tip.hide()
    panel.orderOut(nil)
  }
}

struct LiveToolbarView: View {
  @ObservedObject var model: LiveToolbarModel

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      HStack(spacing: 4) {
        Image(systemName: "pencil.tip.crop.circle")
          .font(.system(size: 14, weight: .semibold))
          .foregroundColor(.white.opacity(0.75))
          .liveTip("Drawing on the screen \u{2014} \(model.shortcutLabel) for click-through")
        separator
        ForEach(LiveLogic.tools, id: \.tool) { entry in
          LiveToolButton(
            symbol: entry.symbol, help: "\(entry.label) \u{2014} \(entry.key)", on: model.tool == entry.tool,
            action: { model.actions.tool(entry.tool) })
        }
        separator
        ForEach(Array(LiveLogic.palette.enumerated()), id: \.offset) { index, hex in
          swatch(hex, key: index + 1)
        }
        separator
        LiveToolButton(symbol: "minus", help: "Thinner \u{2014} [", on: false, action: { model.actions.width(-1) })
        Text("\(Int(model.width))")
          .font(.system(size: 11, weight: .semibold).monospacedDigit())
          .foregroundColor(.white)
          .frame(width: 18)
        LiveToolButton(symbol: "plus", help: "Thicker \u{2014} ]", on: false, action: { model.actions.width(1) })
        separator
        LiveToolButton(
          symbol: "clock.arrow.circlepath", help: model.fade ? "Strokes fade \u{2014} F" : "Strokes stay \u{2014} F", on: model.fade,
          action: model.actions.fade)
        LiveToolButton(
          symbol: "smallcircle.filled.circle", help: "Laser pointer \u{2014} Q, or \(model.modsLabel)Q anywhere", on: model.pointer == "laser",
          action: { model.actions.pointer("laser") })
        LiveToolButton(
          symbol: "flashlight.on.fill", help: "Spotlight \u{2014} G, or \(model.modsLabel)G anywhere", on: model.pointer == "spotlight",
          action: { model.actions.pointer("spotlight") })
        LiveToolButton(
          symbol: "plus.magnifyingglass", help: "Zoom lens \u{2014} Z, or \(model.modsLabel)Z anywhere", on: model.pointer == "lens",
          action: { model.actions.pointer("lens") })
        separator
        LiveToolButton(symbol: "arrow.uturn.backward", help: "Undo \u{2014} \u{2318}Z", on: false, action: model.actions.undo)
          .disabled(!model.canUndo)
        LiveToolButton(
          symbol: "arrow.uturn.forward", help: "Redo \u{2014} \u{21E7}\u{2318}Z", on: false, action: model.actions.redo
        )
        .disabled(!model.canRedo)
        LiveToolButton(symbol: "trash", help: "Clear the drawings \u{2014} C, or \(model.modsLabel)C anywhere", on: false, action: model.actions.clear)
          .disabled(model.objects == 0)
        separator
        LiveToolButton(symbol: "xmark", help: "Done: click-through \u{2014} Esc or \(model.shortcutLabel)", on: false, action: model.actions.close)
      }
      if model.recording || !model.hotkeysFailed.isEmpty {
        HStack(spacing: 10) {
          if model.recording {
            Label("Kept in the recording", systemImage: "record.circle")
              .font(.system(size: 10, weight: .medium))
              .foregroundColor(Color(red: 1, green: 0.5, blue: 0.45))
          }
          if !model.hotkeysFailed.isEmpty {
            Text("Taken by another app: \(model.hotkeysFailed.joined(separator: ", "))")
              .font(.system(size: 10, weight: .medium))
              .foregroundColor(.orange)
              .lineLimit(1)
          }
        }
      }
    }
    .padding(.horizontal, 10)
    .padding(.vertical, 6)
    .coordinateSpace(name: "liveToolbar")
    .onPreferenceChange(LiveTipKey.self) { tips in
      MainActor.assumeIsolated { model.tips = tips }
    }
    .background(RoundedRectangle(cornerRadius: 12, style: .continuous).fill(Color(white: 0.09, opacity: 0.95)))
    .overlay(
      RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Color.white.opacity(0.18), lineWidth: 1)
    )
    .fixedSize()
    .environment(\.colorScheme, .dark)
  }

  private var separator: some View {
    Rectangle().fill(Color.white.opacity(0.15)).frame(width: 1, height: 20).padding(.horizontal, 2)
  }

  private func swatch(_ hex: String, key: Int) -> some View {
    let colour = LiveColor(hex: hex) ?? LiveColor(r: 1, g: 0, b: 0)
    let on = (LiveColor(hex: model.color) ?? colour).hex.prefix(7) == colour.hex.prefix(7)
    return Button(action: { model.actions.color(hex) }) {
      Circle()
        .fill(Color(.sRGB, red: colour.r, green: colour.g, blue: colour.b, opacity: 1))
        .frame(width: 16, height: 16)
        .overlay(Circle().strokeBorder(on ? Color.white : Color.white.opacity(0.25), lineWidth: on ? 2 : 1))
        .padding(3)
    }
    .buttonStyle(.plain)
    .liveTip("Colour \u{2014} \(key)")
  }
}

struct LiveToolButton: View {
  let symbol: String
  let help: String
  let on: Bool
  let action: () -> Void
  @Environment(\.isEnabled) private var enabled

  var body: some View {
    Button(action: action) {
      Image(systemName: symbol)
        .font(.system(size: 13, weight: .semibold))
        .foregroundColor(on ? .black : .white)
        .frame(width: 26, height: 24)
        .background(RoundedRectangle(cornerRadius: 6).fill(on ? Color.white : Color.white.opacity(0.08)))
        .opacity(enabled ? 1 : 0.35)
    }
    .buttonStyle(.plain)
    .liveTip(help)
    .accessibilityLabel(help)
  }
}
