import AppKit
import QuartzCore
import SwiftUI

// A delayed screenshot (wave 20261202082141, decision 11): the overlay has
// closed so menus and hovers can be set up; a thin click-through outline of
// the area and a small countdown float stay, `Esc` cancels, then the still
// is taken. Both are ShowOff windows, which the core's content filter
// leaves out of every capture; they are ordered out before the still anyway.
// Swift counts down; the core only stores `still_delay_s`. The Text kind's
// delay is the same (wave 20261203081857).

@MainActor
final class StillDelayModel: ObservableObject {
  @Published var remaining = 0
  /// The Text kind waits the same way (wave 20261203081857).
  @Published var text = false
}

/// The countdown float: the seconds left and how to cancel.
struct StillDelayView: View {
  @ObservedObject var model: StillDelayModel

  var body: some View {
    HStack(spacing: Tok.Spacing.sm) {
      IconView(.fade, size: Tok.Floats.icon)
      Text(model.text ? "Copying text in \(model.remaining)" : "Screenshot in \(model.remaining)")
        .font(Tok.Typography.control.digitsFont())
      KeyHints(keys: [("Esc", "Cancel")])
    }
    .padding(.horizontal, Tok.Spacing.xs)
    .frame(minHeight: Tok.Floats.toolButton)
    .floatPanel()
    .fixedSize()
  }
}

@MainActor
final class StillDelayController {
  private let keys: TemporaryHotkeys
  private let model = StillDelayModel()
  private let outline: NSPanel
  private let outlineLayer = CAShapeLayer()
  private let float = HUDPanel()
  private let hosting: NSHostingView<StillDelayView>
  private var timer: Timer?
  private var choice: CaptureChoice?

  /// The countdown reached zero: take the still.
  var onFire: ((CaptureChoice) -> Void)?

  /// Above menus, so the outline shows over one being set up.
  private static let level = NSWindow.Level(rawValue: NSWindow.Level.popUpMenu.rawValue + 1)

  init(client: CoreClient) {
    keys = TemporaryHotkeys(client: client, prefix: "delay.key.", keys: [("escape", "Escape")])
    outline = NSPanel(
      contentRect: NSRect(x: 0, y: 0, width: 10, height: 10), styleMask: [.borderless, .nonactivatingPanel],
      backing: .buffered, defer: true)
    outline.isOpaque = false
    outline.backgroundColor = .clear
    outline.hasShadow = false
    outline.ignoresMouseEvents = true
    outline.isFloatingPanel = true
    outline.level = Self.level
    outline.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
    outline.hidesOnDeactivate = false
    outline.isReleasedWhenClosed = false
    outline.animationBehavior = .none
    let view = NSView()
    view.wantsLayer = true
    outlineLayer.fillColor = nil
    outlineLayer.lineWidth = 1
    view.layer?.addSublayer(outlineLayer)
    outline.contentView = view
    hosting = NSHostingView(rootView: StillDelayView(model: model))
    float.contentView = hosting
    float.ignoresMouseEvents = true
    float.level = Self.level
  }

  var isActive: Bool { choice != nil }

  func start(_ new: CaptureChoice) {
    cancel()
    choice = new
    model.remaining = Int(new.delayS)
    model.text = new.text
    let screen =
      new.area.flatMap { area in NSScreen.screens.first { $0.frame.intersects(area) } }
      ?? NSScreen.screens.first { NSMouseInRect(NSEvent.mouseLocation, $0.frame, false) } ?? NSScreen.main
    if let area = new.area {
      // Just outside the area, so the line is never part of it.
      let frame = area.insetBy(dx: -2, dy: -2)
      outline.setFrame(frame, display: false)
      CATransaction.begin()
      CATransaction.setDisableActions(true)
      outlineLayer.frame = CGRect(origin: .zero, size: frame.size)
      outlineLayer.path = CGPath(rect: CGRect(origin: .zero, size: frame.size).insetBy(dx: 1, dy: 1), transform: nil)
      outlineLayer.strokeColor = FloatAppearance.shared.accent.cgColor
      CATransaction.commit()
      outline.orderFrontRegardless()
    }
    if let screen {
      let size = hosting.fittingSize
      let v = screen.visibleFrame
      float.setFrame(
        NSRect(x: (v.midX - size.width / 2).rounded(), y: v.minY + Tok.Spacing.xl, width: size.width, height: size.height),
        display: true)
      float.orderFrontRegardless()
    }
    keys.activate()
    timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated { self?.tick() }
    }
  }

  private func tick() {
    model.remaining -= 1
    guard model.remaining <= 0, let fired = choice else { return }
    hide()
    choice = nil
    onFire?(fired)
  }

  func cancel() {
    guard choice != nil else { return }
    choice = nil
    hide()
  }

  private func hide() {
    timer?.invalidate()
    timer = nil
    keys.deactivate()
    outline.orderOut(nil)
    float.orderOut(nil)
    CATransaction.flush()
  }

  /// `Esc` while counting down.
  func handleHotkey(id: String) -> Bool {
    guard let name = keys.name(forEvent: id) else { return false }
    if name == "escape" { cancel() }
    return true
  }

  /// DEBUG HOOK (wave 20261202082141): the countdown float, as a PNG.
  static func debugSnapshot() {
    let model = StillDelayModel()
    model.remaining = 5
    FloatSnapshot.write(StillDelayView(model: model), name: "still-delay")
    model.text = true
    FloatSnapshot.write(StillDelayView(model: model), name: "text-delay")
  }
}
