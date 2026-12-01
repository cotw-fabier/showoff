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
  var actions = LiveToolbarActions()
}

@MainActor
final class LiveToolbarController {
  private let model = LiveToolbarModel()
  private let panel = HUDPanel()
  private let hosting: FirstMouseHostingView<LiveToolbarView>
  private var placed = false

  var actions: LiveToolbarActions {
    get { model.actions }
    set { model.actions = newValue }
  }

  var shortcut = "ctrl+alt+a" {
    didSet { model.shortcutLabel = RecordingController.symbols(shortcut) }
  }

  init() {
    hosting = FirstMouseHostingView(rootView: LiveToolbarView(model: model))
    panel.contentView = hosting
    // Above the overlay's panels (same level, ordered after them).
    panel.level = LiveOverlayController.level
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
          .help("Drawing on the screen (\(model.shortcutLabel) for click-through)")
        separator
        ForEach(LiveLogic.tools, id: \.tool) { entry in
          LiveToolButton(
            symbol: entry.symbol, help: "\(entry.label) (\(entry.key))", on: model.tool == entry.tool,
            action: { model.actions.tool(entry.tool) })
        }
        separator
        ForEach(Array(LiveLogic.palette.enumerated()), id: \.offset) { index, hex in
          swatch(hex, key: index + 1)
        }
        separator
        LiveToolButton(symbol: "minus", help: "Thinner ([)", on: false, action: { model.actions.width(-1) })
        Text("\(Int(model.width))")
          .font(.system(size: 11, weight: .semibold).monospacedDigit())
          .foregroundColor(.white)
          .frame(width: 18)
        LiveToolButton(symbol: "plus", help: "Thicker (])", on: false, action: { model.actions.width(1) })
        separator
        LiveToolButton(
          symbol: "clock.arrow.circlepath", help: model.fade ? "Strokes fade (F)" : "Strokes stay (F)", on: model.fade,
          action: model.actions.fade)
        LiveToolButton(
          symbol: "smallcircle.filled.circle", help: "Laser pointer (Q)", on: model.pointer == "laser",
          action: { model.actions.pointer("laser") })
        LiveToolButton(
          symbol: "flashlight.on.fill", help: "Spotlight (G)", on: model.pointer == "spotlight",
          action: { model.actions.pointer("spotlight") })
        LiveToolButton(
          symbol: "plus.magnifyingglass", help: "Zoom lens (Z)", on: model.pointer == "lens",
          action: { model.actions.pointer("lens") })
        separator
        LiveToolButton(symbol: "arrow.uturn.backward", help: "Undo (\u{2318}Z)", on: false, action: model.actions.undo)
          .disabled(!model.canUndo)
        LiveToolButton(
          symbol: "arrow.uturn.forward", help: "Redo (\u{21E7}\u{2318}Z)", on: false, action: model.actions.redo
        )
        .disabled(!model.canRedo)
        LiveToolButton(symbol: "trash", help: "Clear the drawings (C)", on: false, action: model.actions.clear)
          .disabled(model.objects == 0)
        separator
        LiveToolButton(symbol: "xmark", help: "Done: click-through (Esc)", on: false, action: model.actions.close)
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
    .help("Colour \(key)")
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
    .help(help)
    .accessibilityLabel(help)
  }
}
