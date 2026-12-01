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
final class LiveToolbarModel: ObservableObject, FloatTipModel {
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
  var tips: [FloatTip] = []
  let hover = FloatHover()
}

@MainActor
final class LiveToolbarController {
  private let model = LiveToolbarModel()
  private let panel = HUDPanel()
  private let hosting: FloatTipHostingView<LiveToolbarView>
  private var placed = false
  /// The toolbar's own tooltips (the shared float tooltip): system `.help`
  /// tooltips need an active app, and the overlay never activates it.
  private var tips: FloatTipController!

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
    hosting = FloatTipHostingView(rootView: LiveToolbarView(model: model))
    panel.contentView = hosting
    // One level above the overlay's panels. At the same level the overlay
    // came back in front whenever it re-ordered itself (each scene update),
    // and then took the toolbar's clicks as strokes.
    panel.level = NSWindow.Level(rawValue: LiveOverlayController.level.rawValue + 1)
    // Its tooltips take the toolbar's level when shown.
    tips = FloatTipController(window: panel, hosting: hosting, model: model)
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

  /// DEBUG HOOK (wave 20261201183521): see `FloatSnapshot`.
  func debugSnapshot() {
    FloatSnapshot.write(hosting, name: "live-toolbar")
    FloatSnapshot.write(FloatTipView(text: FloatTipText("Pen", keys: ["P"])), name: "tip-pen")
    FloatSnapshot.write(
      FloatTipView(text: FloatTipText("Laser pointer", keys: ["Q", "\(model.modsLabel)Q"], note: "anywhere")), name: "tip-laser")
  }

  func hide() {
    tips.hide()
    panel.orderOut(nil)
  }
}

struct LiveToolbarView: View {
  @ObservedObject var model: LiveToolbarModel

  var body: some View {
    VStack(alignment: .leading, spacing: Tok.Spacing.xs) {
      HStack(spacing: Tok.Spacing.xs) {
        Image(systemName: "pencil.tip.crop.circle")
          .font(.system(size: Tok.Floats.icon, weight: .regular))
          .foregroundColor(Tok.Colors.floatSecondary.color)
          .frame(width: Tok.Floats.toolButton, height: Tok.Floats.toolButton)
          .floatTip("Drawing on the screen", keys: [model.shortcutLabel], note: "for click-through")
        FloatSeparator()
        ForEach(LiveLogic.tools, id: \.tool) { entry in
          FloatToolButton(
            symbol: entry.symbol, tip: FloatTipText(entry.label, keys: [entry.key]), selected: model.tool == entry.tool,
            action: { model.actions.tool(entry.tool) })
        }
        FloatSeparator()
        ForEach(Array(LiveLogic.palette.enumerated()), id: \.offset) { index, hex in
          swatch(hex, key: index + 1)
        }
        FloatSeparator()
        FloatToolButton(symbol: "minus", tip: FloatTipText("Thinner", keys: ["["]), action: { model.actions.width(-1) })
        Text("\(Int(model.width))")
          .font(Tok.Typography.caption.digitsFont(weight: .semibold))
          .foregroundColor(Tok.Colors.floatText.color)
          .frame(width: 18)
        FloatToolButton(symbol: "plus", tip: FloatTipText("Thicker", keys: ["]"]), action: { model.actions.width(1) })
        FloatSeparator()
        FloatToolButton(
          symbol: "clock.arrow.circlepath", tip: FloatTipText(model.fade ? "Strokes fade" : "Strokes stay", keys: ["F"]),
          selected: model.fade, action: model.actions.fade)
        FloatToolButton(
          symbol: "smallcircle.filled.circle",
          tip: FloatTipText("Laser pointer", keys: ["Q", "\(model.modsLabel)Q"], note: "anywhere"),
          selected: model.pointer == "laser", action: { model.actions.pointer("laser") })
        FloatToolButton(
          symbol: "flashlight.on.fill",
          tip: FloatTipText("Spotlight", keys: ["G", "\(model.modsLabel)G"], note: "anywhere"),
          selected: model.pointer == "spotlight", action: { model.actions.pointer("spotlight") })
        FloatToolButton(
          symbol: "plus.magnifyingglass",
          tip: FloatTipText("Zoom lens", keys: ["Z", "\(model.modsLabel)Z"], note: "anywhere"),
          selected: model.pointer == "lens", action: { model.actions.pointer("lens") })
        FloatSeparator()
        FloatToolButton(symbol: "arrow.uturn.backward", tip: FloatTipText("Undo", keys: ["\u{2318}Z"]), action: model.actions.undo)
          .disabled(!model.canUndo)
        FloatToolButton(
          symbol: "arrow.uturn.forward", tip: FloatTipText("Redo", keys: ["\u{21E7}\u{2318}Z"]), action: model.actions.redo
        )
        .disabled(!model.canRedo)
        FloatToolButton(
          symbol: "trash", tip: FloatTipText("Clear the drawings", keys: ["C", "\(model.modsLabel)C"], note: "anywhere"),
          action: model.actions.clear
        )
        .disabled(model.objects == 0)
        FloatSeparator()
        FloatToolButton(
          symbol: "xmark", tip: FloatTipText("Done: click-through", keys: ["Esc", model.shortcutLabel]),
          action: model.actions.close)
      }
      if model.recording || !model.hotkeysFailed.isEmpty {
        HStack(spacing: Tok.Spacing.md) {
          if model.recording {
            Label("Kept in the recording", systemImage: "record.circle")
              .font(Tok.Typography.micro.font())
              .foregroundColor(Tok.Colors.recordingRed.color)
          }
          if !model.hotkeysFailed.isEmpty {
            Label("Taken by another app: \(model.hotkeysFailed.joined(separator: ", "))", systemImage: "exclamationmark.triangle")
              .font(Tok.Typography.micro.font())
              .foregroundColor(Tok.Colors.dangerDark.color)
              .lineLimit(1)
          }
        }
        .padding(.horizontal, Tok.Spacing.xs)
      }
    }
    .floatPanel()
    .fixedSize()
    .floatTipSpace(model)
  }

  private func swatch(_ hex: String, key: Int) -> some View {
    // The user's drawing colours are content (decision 7): drawn as they are.
    let colour = LiveColor(hex: hex) ?? LiveColor(r: 1, g: 0, b: 0)
    let on = (LiveColor(hex: model.color) ?? colour).hex.prefix(7) == colour.hex.prefix(7)
    return Button(action: { model.actions.color(hex) }) {
      Circle()
        .fill(Color(.sRGB, red: colour.r, green: colour.g, blue: colour.b, opacity: 1))
        .frame(width: Tok.Floats.icon, height: Tok.Floats.icon)
        .overlay(
          Circle().strokeBorder(
            on ? Tok.Colors.floatText.color : Tok.Colors.floatSecondary.color.opacity(0.35), lineWidth: on ? 2 : 1)
        )
        .frame(width: Tok.Floats.toolButton - Tok.Spacing.sm, height: Tok.Floats.toolButton)
    }
    .buttonStyle(.plain)
    .floatTip("Colour", keys: ["\(key)"])
    .accessibilityLabel("Colour \(key)")
  }
}
