import AppKit
import SwiftUI

// The Text kind's confirmation (wave 20261203081857, decision 2): after a
// text capture a small float at the bottom centre of the display says what
// reached the clipboard ("Copied 4 lines", "No text found") for 2 s, or what
// went wrong. Built from the float kit; click-through, never key. Nothing is
// added to the library and no thumbnail is shown. The words are
// `TextCaptureWording`; the recognised text itself is never shown or logged.

@MainActor
final class TextResultModel: ObservableObject {
  enum Tone { case copied, empty, failed }
  @Published var text = ""
  @Published var tone = Tone.copied
}

/// The float: an icon and one line. A failure carries the error icon in
/// Danger with its words (never colour alone, never red).
struct TextResultView: View {
  @ObservedObject var model: TextResultModel

  var body: some View {
    HStack(spacing: Tok.Spacing.sm) {
      switch model.tone {
      case .copied: IconView(.copy, size: Tok.Floats.icon)
      case .empty: IconView(.info, size: Tok.Floats.icon).foregroundColor(Tok.Colors.floatSecondary.color)
      case .failed: IconView(.error, size: Tok.Floats.icon).foregroundColor(Tok.Colors.dangerDark.color)
      }
      Text(model.text)
        .font(Tok.Typography.control.digitsFont())
        .lineLimit(1)
    }
    .padding(.horizontal, Tok.Spacing.xs)
    .frame(minHeight: Tok.Floats.toolButton)
    .floatPanel()
    .fixedSize()
    .accessibilityElement(children: .combine)
  }
}

@MainActor
final class TextResultController {
  private let model = TextResultModel()
  private let float = HUDPanel()
  private let hosting: NSHostingView<TextResultView>
  private var timer: Timer?
  private var shown = 0

  /// How long a result stays (decision 2); a failure has more to read.
  static let lifetime: TimeInterval = 2
  static let failureLifetime: TimeInterval = 4

  init() {
    hosting = NSHostingView(rootView: TextResultView(model: model))
    float.contentView = hosting
    float.ignoresMouseEvents = true
    float.isMovableByWindowBackground = false
  }

  var isVisible: Bool { float.isVisible }

  /// The result of a `capture.text`, on the display that holds `area` (AppKit
  /// global points), else the one under the pointer.
  func show(lines: Int, copied: Bool, near area: CGRect?) {
    present(TextCaptureWording.result(lines: lines, copied: copied), tone: lines > 0 ? .copied : .empty, near: area)
  }

  func showFailure(_ error: CoreError, near area: CGRect?) {
    present(TextCaptureWording.failure(code: error.code, message: error.message), tone: .failed, near: area)
  }

  private func present(_ text: String, tone: TextResultModel.Tone, near area: CGRect?) {
    model.text = text
    model.tone = tone
    if ProcessInfo.processInfo.environment["SHOWOFF_TRACE"] != nil {
      // The float's words (a count or an error), never the recognised text.
      FileHandle.standardError.write(Data("showoff[swift] text float \"\(text)\" \(tone)\n".utf8))
    }
    let screen =
      area.flatMap { a in NSScreen.screens.first { $0.frame.intersects(a) } }
      ?? NSScreen.screens.first { NSMouseInRect(NSEvent.mouseLocation, $0.frame, false) } ?? NSScreen.main
    guard let screen else { return }
    hosting.layoutSubtreeIfNeeded()
    let size = hosting.fittingSize
    let v = screen.visibleFrame
    float.setFrame(
      NSRect(x: (v.midX - size.width / 2).rounded(), y: v.minY + Tok.Spacing.xl, width: size.width, height: size.height),
      display: true)
    shown += 1
    let current = shown
    if !float.isVisible {
      float.alphaValue = 0
      float.orderFrontRegardless()
    }
    // A panel reveal: 150 ms, ease out; at once with Reduce Motion.
    FloatAppearance.shared.animate { _ in self.float.animator().alphaValue = 1 }
    NSAccessibility.post(
      element: NSApp as Any, notification: .announcementRequested,
      userInfo: [.announcement: text, .priority: NSAccessibilityPriorityLevel.high.rawValue])
    timer?.invalidate()
    timer = Timer.scheduledTimer(
      withTimeInterval: tone == .failed ? Self.failureLifetime : Self.lifetime, repeats: false
    ) { [weak self] _ in
      MainActor.assumeIsolated { self?.hide(current) }
    }
  }

  private func hide(_ which: Int) {
    guard which == shown else { return }
    FloatAppearance.shared.animate { _ in self.float.animator().alphaValue = 0 }
    DispatchQueue.main.asyncAfter(deadline: .now() + Tok.Motion.quick + 0.05) { [weak self] in
      MainActor.assumeIsolated {
        guard let self, which == self.shown else { return }
        self.float.orderOut(nil)
      }
    }
  }

  func dismiss() {
    timer?.invalidate()
    timer = nil
    shown += 1
    float.orderOut(nil)
  }

  /// DEBUG HOOK (wave 20261203081857): the float's three states as PNGs.
  static func debugSnapshot() {
    let cases: [(String, String, TextResultModel.Tone)] = [
      ("text-copied", TextCaptureWording.result(lines: 4, copied: true), .copied),
      ("text-copied-one", TextCaptureWording.result(lines: 1, copied: true), .copied),
      ("text-none", TextCaptureWording.result(lines: 0, copied: true), .empty),
      ("text-failed", TextCaptureWording.failure(code: "unsupported", message: ""), .failed),
    ]
    for (name, text, tone) in cases {
      let model = TextResultModel()
      model.text = text
      model.tone = tone
      FloatSnapshot.write(TextResultView(model: model), name: name)
    }
  }
}
