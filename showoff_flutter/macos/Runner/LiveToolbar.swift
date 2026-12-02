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
  /// The grouped control whose items show in the row under the toolbar.
  @Published var open: LiveToolbarFold?
  /// The folded tool the "more tools" control shows when none is selected:
  /// the last one used.
  @Published var lastFolded = LiveToolbarView.foldedTools[0].tool
  /// Where each grouped control starts, in the toolbar (its fold row lines
  /// up under it).
  @Published var foldAnchors: [LiveToolbarFold: CGFloat] = [:]
  var actions = LiveToolbarActions()
  /// Each button's tooltip and frame in the toolbar view (top-left origin).
  var tips: [FloatTip] = []
  let hover = FloatHover()
  var resized: (CGSize) -> Void = { _ in }
}

/// The live toolbar's grouped controls (wave 20261201211147): folded so the
/// toolbar fits a 1280 pt wide display. Each opens a row under the toolbar
/// whose items keep their own tooltips; their keys work whether it is open
/// or not.
enum LiveToolbarFold: Hashable {
  case colours, tools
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
    // The panel follows the toolbar's size: the "Kept in the recording" row
    // and an open group's row appear after the first show.
    model.resized = { [weak self] size in self?.resized(size) }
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
    if let tool = state.tool, model.tool != tool {
      model.tool = tool
      if LiveToolbarView.isFolded(tool) { model.lastFolded = tool }
      if model.open == .tools { model.open = nil }
    }
    if let color = state.color, model.color != color {
      model.color = color
      if model.open == .colours { model.open = nil }
    }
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

  /// After the first show, the panel takes the toolbar's new size in place.
  private func resized(_ size: CGSize) {
    guard placed else { return }
    FloatResize.fit(panel, to: size)
  }

  /// DEBUG HOOK (wave 20261201183521): see `FloatSnapshot`. Also the two
  /// groups open, and the recording row (wave 20261201211147).
  func debugSnapshot() {
    FloatSnapshot.write(LiveToolbarView(model: model), name: "live-toolbar")
    model.open = .colours
    FloatSnapshot.write(LiveToolbarView(model: model), name: "live-toolbar-colours")
    model.open = .tools
    model.tool = "highlight"
    model.recording = true
    FloatSnapshot.write(LiveToolbarView(model: model), name: "live-toolbar-tools")
    model.open = nil
    model.tool = "pen"
    model.recording = false
    FloatSnapshot.write(FloatTipView(text: FloatTipText("Pen", keys: ["P"])), name: "tip-pen")
    FloatSnapshot.write(
      FloatTipView(text: FloatTipText("Laser pointer", keys: ["Q", "\(model.modsLabel)Q"], note: "anywhere")), name: "tip-laser")
  }

  func hide() {
    tips.hide()
    model.open = nil
    panel.orderOut(nil)
  }
}

struct LiveToolbarView: View {
  @ObservedObject var model: LiveToolbarModel

  /// The tools behind the "more tools" control; the rest stay on the bar.
  static let foldedTools = LiveLogic.tools.filter { ["callout", "step", "highlight", "spotlight"].contains($0.tool) }
  static let mainTools = LiveLogic.tools.filter { !isFolded($0.tool) }
  static func isFolded(_ tool: String) -> Bool { ["callout", "step", "highlight", "spotlight"].contains(tool) }

  var body: some View {
    VStack(alignment: .leading, spacing: Tok.Spacing.xs) {
      HStack(spacing: 0) {
        IconView(.drawing, size: Tok.Floats.icon)
          .foregroundColor(Tok.Colors.floatSecondary.color)
          .frame(width: Tok.Floats.toolButton, height: Tok.Floats.toolButton)
          .floatTip("Drawing on the screen", keys: [model.shortcutLabel], note: "for click-through")
        FloatSeparator()
        group {
          ForEach(Self.mainTools, id: \.tool) { entry in toolButton(entry) }
          moreTools.foldAnchor(.tools)
        }
        FloatSeparator()
        colourButton.foldAnchor(.colours)
        FloatSeparator()
        group {
          FloatToolButton(icon: .remove, tip: FloatTipText("Thinner", keys: ["["]), action: { act { model.actions.width(-1) } })
          Text("\(Int(model.width))")
            .font(Tok.Typography.caption.digitsFont(weight: .semibold))
            .foregroundColor(Tok.Colors.floatText.color)
            .frame(width: Tok.Spacing.lg)
          FloatToolButton(icon: .add, tip: FloatTipText("Thicker", keys: ["]"]), action: { act { model.actions.width(1) } })
        }
        FloatSeparator()
        group {
          FloatToolButton(
            icon: .fade, tip: FloatTipText(model.fade ? "Strokes fade" : "Strokes stay", keys: ["F"]),
            selected: model.fade, action: { act(model.actions.fade) })
          FloatToolButton(
            icon: .laser,
            tip: FloatTipText("Laser pointer", keys: ["Q", "\(model.modsLabel)Q"], note: "anywhere"),
            selected: model.pointer == "laser", action: { act { model.actions.pointer("laser") } })
          FloatToolButton(
            icon: .spotlightPointer,
            tip: FloatTipText("Spotlight", keys: ["G", "\(model.modsLabel)G"], note: "anywhere"),
            selected: model.pointer == "spotlight", action: { act { model.actions.pointer("spotlight") } })
          FloatToolButton(
            icon: .lens,
            tip: FloatTipText("Zoom lens", keys: ["Z", "\(model.modsLabel)Z"], note: "anywhere"),
            selected: model.pointer == "lens", action: { act { model.actions.pointer("lens") } })
        }
        FloatSeparator()
        group {
          FloatToolButton(icon: .undo, tip: FloatTipText("Undo", keys: ["\u{2318}Z"]), action: { act(model.actions.undo) })
            .disabled(!model.canUndo)
          FloatToolButton(
            icon: .redo, tip: FloatTipText("Redo", keys: ["\u{21E7}\u{2318}Z"]), action: { act(model.actions.redo) }
          )
          .disabled(!model.canRedo)
          FloatToolButton(
            icon: .trash, tip: FloatTipText("Clear the drawings", keys: ["C", "\(model.modsLabel)C"], note: "anywhere"),
            action: { act(model.actions.clear) }
          )
          .disabled(model.objects == 0)
        }
        FloatSeparator()
        FloatToolButton(
          icon: .close, tip: FloatTipText("Done: click-through", keys: ["Esc", model.shortcutLabel]),
          action: { act(model.actions.close) })
      }
      .coordinateSpace(name: Self.barSpace)
      .onPreferenceChange(FoldAnchorKey.self) { anchors in
        MainActor.assumeIsolated { if model.foldAnchors != anchors { model.foldAnchors = anchors } }
      }
      if let open = model.open {
        foldRow(open)
          .padding(.leading, model.foldAnchors[open] ?? 0)
      }
      if model.recording || !model.hotkeysFailed.isEmpty {
        HStack(spacing: Tok.Spacing.md) {
          if model.recording {
            Label { Text("Kept in the recording") } icon: { IconView(.record, size: Tok.Typography.micro.size) }
              .font(Tok.Typography.micro.font())
              .foregroundColor(Tok.Colors.recordingRed.color)
          }
          if !model.hotkeysFailed.isEmpty {
            Label {
              Text("Taken by another app: \(model.hotkeysFailed.joined(separator: ", "))")
            } icon: {
              IconView(.warning, size: Tok.Typography.micro.size)
            }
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
    .floatSize { model.resized($0) }
    .floatTipSpace(model)
  }

  fileprivate static let barSpace = "liveToolbarBar"

  /// Controls inside a group: 4 pt apart (section 1: 4 or 8 inside a group).
  private func group<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
    HStack(spacing: Tok.Spacing.xs, content: content)
  }

  /// Every action closes an open group first.
  private func act(_ action: () -> Void) {
    model.open = nil
    action()
  }

  private func toggle(_ fold: LiveToolbarFold) {
    model.open = model.open == fold ? nil : fold
  }

  private func toolButton(_ entry: (tool: String, key: String, label: String, icon: ShowOffIcon)) -> some View {
    FloatToolButton(
      icon: entry.icon, tip: FloatTipText(entry.label, keys: [entry.key]), selected: model.tool == entry.tool,
      action: { act { model.actions.tool(entry.tool) } })
  }

  /// The folded tools as one control: the selected one (or the last used),
  /// selected when one of them is the tool; a click shows all four.
  private var moreTools: some View {
    let current = Self.isFolded(model.tool) ? model.tool : model.lastFolded
    let entry = Self.foldedTools.first { $0.tool == current } ?? Self.foldedTools[0]
    return FloatToolButton(
      icon: entry.icon, tip: FloatTipText("More tools", keys: Self.foldedTools.map(\.key)),
      selected: Self.isFolded(model.tool), fold: model.open == .tools ? .open : .closed,
      action: { toggle(.tools) })
  }

  /// The colours as one control: the current colour; a click shows all six.
  private var colourButton: some View {
    let current = LiveColor(hex: model.color) ?? LiveColor(r: 1, g: 0, b: 0)
    let fold: FloatFold = model.open == .colours ? .open : .closed
    return Button(action: { toggle(.colours) }) {
      swatchFace(current, on: true)
        .frame(width: Tok.Floats.toolButton, height: Tok.Floats.toolButton)
        .background(
          RoundedRectangle(cornerRadius: Tok.Floats.toolRadius, style: .continuous)
            .fill(fold == .open ? Tok.Colors.floatFill.color : Color.clear))
        .overlay(alignment: .bottomTrailing) {
          FloatFoldMark(fold: fold).foregroundColor(Tok.Colors.floatText.color)
        }
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .floatTip("Colour", keys: ["1\u{2013}\(LiveLogic.palette.count)"])
    .accessibilityLabel("Colour")
  }

  @ViewBuilder private func foldRow(_ fold: LiveToolbarFold) -> some View {
    switch fold {
    case .tools:
      group { ForEach(Self.foldedTools, id: \.tool) { entry in toolButton(entry) } }
    case .colours:
      group {
        ForEach(Array(LiveLogic.palette.enumerated()), id: \.offset) { index, hex in
          swatch(hex, key: index + 1)
        }
      }
    }
  }

  private func swatchFace(_ colour: LiveColor, on: Bool) -> some View {
    // The user's drawing colours are content (decision 7): drawn as they are.
    Circle()
      .fill(Color(.sRGB, red: colour.r, green: colour.g, blue: colour.b, opacity: 1))
      .frame(width: Tok.Floats.icon, height: Tok.Floats.icon)
      .overlay(
        Circle().strokeBorder(
          on ? Tok.Colors.floatText.color : Tok.Colors.floatSecondary.color.opacity(Tok.Floats.disabledOpacity),
          lineWidth: on ? Tok.Floats.ringWidth : Tok.Floats.borderWidth)
      )
  }

  private func swatch(_ hex: String, key: Int) -> some View {
    let colour = LiveColor(hex: hex) ?? LiveColor(r: 1, g: 0, b: 0)
    let on = (LiveColor(hex: model.color) ?? colour).hex.prefix(7) == colour.hex.prefix(7)
    return Button(action: { act { model.actions.color(hex) } }) {
      swatchFace(colour, on: on)
        .frame(width: Tok.Floats.toolButton - Tok.Spacing.sm, height: Tok.Floats.toolButton)
        .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .floatTip("Colour", keys: ["\(key)"])
    .accessibilityLabel("Colour \(key)")
  }
}

private struct FoldAnchorKey: PreferenceKey {
  static let defaultValue: [LiveToolbarFold: CGFloat] = [:]
  static func reduce(value: inout [LiveToolbarFold: CGFloat], nextValue: () -> [LiveToolbarFold: CGFloat]) {
    value.merge(nextValue()) { $1 }
  }
}

extension View {
  /// Reports where a grouped control starts in the toolbar's bar.
  fileprivate func foldAnchor(_ fold: LiveToolbarFold) -> some View {
    background(
      GeometryReader { g in
        Color.clear.preference(
          key: FoldAnchorKey.self, value: [fold: g.frame(in: .named(LiveToolbarView.barSpace)).minX])
      })
  }
}
