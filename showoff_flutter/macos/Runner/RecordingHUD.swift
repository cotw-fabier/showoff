import AppKit
import QuartzCore
import SwiftUI

// The recording HUD (spec 4.4: "floating panel, SwiftUI content") and the
// thin frame drawn around a recorded region. View state only: everything
// shown comes from `RecordingState` and `record.levels`, set by
// `RecordingController`. Both windows are ShowOff's own, so the core's
// content filter keeps them out of the recording (wave 20261130195709,
// decision 13).

/// What the HUD's buttons do. Set once by `RecordingController`.
@MainActor
struct HUDActions {
  var togglePause: () -> Void = {}
  var stop: () -> Void = {}
  var restart: () -> Void = {}
  var discard: () -> Void = {}
  var marker: () -> Void = {}
  var toggleMic: () -> Void = {}
  /// nil is "system default".
  var chooseMic: (String?) -> Void = { _ in }
}

@MainActor
final class HUDModel: ObservableObject, FloatTipModel {
  /// "countdown" | "recording" | "paused" | "stopping"
  @Published var phase = "recording"
  @Published var elapsedText = "0:00"
  /// Whole seconds left, while counting down.
  @Published var countdown = 0
  @Published var micEnabled = false
  @Published var micDevice: String?
  @Published var micDeviceName: String?
  @Published var devices: [AudioDevice] = []
  @Published var systemAudio = true
  /// 0...1, from dBFS.
  @Published var micLevel: Double = 0
  @Published var systemLevel: Double = 0
  @Published var markerCount = 0
  /// Key mode (decision 7): the HUD's keys are held for a moment.
  @Published var keyMode = false
  /// The first of the two presses discard needs.
  @Published var discardArmed = false
  /// A notice in place of the key hints: a failure, a marker, a mic note.
  @Published var message: String?
  @Published var messageIsError = false
  /// The primary shortcut as symbols, for the key hint.
  @Published var shortcutLabel = "\u{2318}\u{21E7}2"
  /// Live annotation runs (wave 20261201065826): the "Drawing" chip.
  @Published var drawing = false
  var actions = HUDActions()
  var tips: [FloatTip] = []
  let hover = FloatHover()
}

struct HUDView: View {
  static let width: CGFloat = 600

  @ObservedObject var model: HUDModel

  var body: some View {
    VStack(spacing: Tok.Spacing.xs) {
      HStack(spacing: 0) {
        time
        Spacer(minLength: Tok.Spacing.xs)
        if model.drawing { DrawingChip() }
        FloatSeparator()
        FloatToolButton(
          symbol: model.phase == "paused" ? "play.fill" : "pause.fill",
          tip: FloatTipText(model.phase == "paused" ? "Resume" : "Pause", keys: ["P"]), action: model.actions.togglePause
        )
        .disabled(model.phase != "recording" && model.phase != "paused")
        FloatToolButton(
          symbol: "stop.fill", tip: FloatTipText("Stop and save", keys: ["S"]), tint: Tok.Colors.recordingRed.color,
          action: model.actions.stop
        )
        .disabled(model.phase == "stopping")
        FloatSeparator()
        FloatToolButton(
          symbol: "flag.fill", tip: FloatTipText("Add a marker", keys: ["M"]),
          badge: model.markerCount > 0 ? "\(model.markerCount)" : nil, action: model.actions.marker
        )
        .disabled(model.phase != "recording" && model.phase != "paused")
        FloatToolButton(symbol: "arrow.counterclockwise", tip: FloatTipText("Restart", keys: ["R"]), action: model.actions.restart)
          .disabled(model.phase == "stopping")
        FloatToolButton(
          symbol: model.discardArmed ? "trash.fill" : "trash",
          tip: model.discardArmed ? FloatTipText("Click again to discard") : FloatTipText("Discard (press twice)", keys: ["\u{232B}"]),
          tint: model.discardArmed ? Tok.Colors.dangerDark.color : nil,
          fill: model.discardArmed ? Tok.Colors.dangerDark.color.opacity(0.25) : nil, action: model.actions.discard
        )
        .disabled(model.phase == "stopping")
        FloatSeparator()
        mic
        meters
          .padding(.leading, Tok.Spacing.sm)
          .padding(.trailing, Tok.Spacing.xs)
      }
      hintLine
        .padding(.horizontal, Tok.Spacing.xs)
    }
    .floatPanel(ring: model.keyMode)
    .frame(width: Self.width)
    .floatTipSpace(model)
  }

  @ViewBuilder private var time: some View {
    HStack(spacing: Tok.Spacing.sm) {
      RecordingDot(on: model.phase == "recording")
      switch model.phase {
      case "countdown":
        Text("Starting in \(model.countdown)")
          .font(Tok.Typography.title.digitsFont())
      case "stopping":
        Text("Saving\u{2026}").font(Tok.Typography.title.font())
      default:
        Text(model.elapsedText)
          .font(Tok.Typography.hudTimecode.font())
          .foregroundColor(model.phase == "recording" ? Tok.Colors.recordingRed.color : Tok.Colors.floatText.color)
        if model.phase == "paused" {
          Text("PAUSED").font(Tok.Typography.micro.font(weight: .semibold)).foregroundColor(Tok.Colors.floatSecondary.color)
        }
      }
    }
    .foregroundColor(Tok.Colors.floatText.color)
    .padding(.leading, Tok.Spacing.xs)
    .fixedSize()
  }

  private var mic: some View {
    HStack(spacing: 0) {
      FloatToolButton(
        symbol: model.micEnabled ? "mic.fill" : "mic.slash",
        tip: FloatTipText(model.micEnabled ? "Turn the microphone off" : "Turn the microphone on", keys: ["A"]),
        tint: model.micEnabled ? nil : Tok.Colors.floatSecondary.color, action: model.actions.toggleMic)
      Menu {
        Button(check(model.micDevice == nil) + "System default") { model.actions.chooseMic(nil) }
        if !model.devices.isEmpty { Divider() }
        ForEach(model.devices, id: \.id) { device in
          Button(check(model.micDevice == device.id) + device.name) { model.actions.chooseMic(device.id) }
        }
      } label: {
        Image(systemName: "chevron.down").font(.system(size: Tok.Typography.micro.size, weight: .semibold))
      }
      .menuStyle(.borderlessButton)
      .menuIndicator(.hidden)
      .fixedSize()
      .floatTip(model.micDeviceName.map { "Microphone: \($0)" } ?? "Choose the microphone")
    }
  }

  private func check(_ on: Bool) -> String { on ? "\u{2713} " : "    " }

  private var meters: some View {
    VStack(alignment: .leading, spacing: Tok.Spacing.xs) {
      HStack(spacing: Tok.Spacing.xs) {
        Image(systemName: "mic").font(.system(size: Tok.Typography.micro.size)).frame(width: 12)
        LevelMeter(level: model.micLevel, enabled: model.micEnabled)
      }
      HStack(spacing: Tok.Spacing.xs) {
        Image(systemName: "speaker.wave.2").font(.system(size: Tok.Typography.micro.size)).frame(width: 12)
        LevelMeter(level: model.systemLevel, enabled: model.systemAudio)
      }
    }
    .foregroundColor(Tok.Colors.floatSecondary.color)
    .floatTip("Microphone and system audio levels")
  }

  @ViewBuilder private var hintLine: some View {
    if let message = model.message {
      Text(message)
        .font(Tok.Typography.caption.font(weight: .medium))
        .foregroundColor(model.messageIsError ? Tok.Colors.dangerDark.color : Tok.Colors.floatText.color)
        .lineLimit(1)
        .truncationMode(.tail)
        .frame(maxWidth: .infinity)
    } else {
      keyHints
    }
  }

  private var keyHints: some View {
    let keys: [(String, String)] = [
      ("S", "stop"), ("P", "pause"), ("M", "marker"), ("R", "restart"), ("\u{232B}\u{232B}", "discard"), ("A", "mic"),
      ("Esc", "close"),
    ]
    return KeyHints(keys: keys, prefix: model.keyMode ? "Keys:" : "\(model.shortcutLabel) then:", emphasis: model.keyMode)
      .frame(maxWidth: .infinity)
  }
}

/// The Recording Red dot (section 5, "Recording state"): still. It never
/// pulses, so Reduce Motion has nothing to stop. Grey while not recording.
struct RecordingDot: View {
  let on: Bool

  var body: some View {
    Circle()
      .fill(on ? Tok.Colors.recordingRed.color : Tok.Colors.floatSecondary.color)
      .frame(width: 10, height: 10)
  }
}

/// "Drawing": live annotation runs, and its strokes are kept in this
/// recording or show (wave 20261201065826, decision 12).
struct DrawingChip: View {
  var body: some View {
    HStack(spacing: Tok.Spacing.xs) {
      Image(systemName: "pencil.tip").font(.system(size: Tok.Typography.micro.size, weight: .semibold))
      Text("Drawing").font(Tok.Typography.micro.font(weight: .semibold))
    }
    .foregroundColor(Tok.Colors.floatText.color)
    .padding(.horizontal, Tok.Floats.keycapPaddingH + 2)
    .padding(.vertical, 2)
    .background(RoundedRectangle(cornerRadius: Tok.Radius.xs, style: .continuous).fill(Tok.Colors.floatHover.color))
    .fixedSize()
    .floatTip("Live annotation is on; strokes are kept as annotations")
  }
}

struct LevelMeter: View {
  let level: Double
  let enabled: Bool

  var body: some View {
    GeometryReader { geometry in
      ZStack(alignment: .leading) {
        Capsule().fill(Tok.Colors.floatBorder.color)
        if enabled {
          Capsule()
            .fill(level > 0.92 ? Tok.Colors.dangerDark.color : Tok.Colors.okDark.color)
            .frame(width: max(geometry.size.width * min(max(level, 0), 1), 2))
        }
      }
    }
    .frame(width: 64, height: 5)
  }
}

/// An `NSHostingView` that takes the first click: the HUD's panel is never
/// key, so without this the first click would only try to make it key.
final class FirstMouseHostingView<Content: View>: NSHostingView<Content> {
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

/// The HUD's window: floating, non-activating, never key (the recorded app
/// keeps the keyboard and keeps drawing active), movable by its background.
final class HUDPanel: NSPanel {
  override var canBecomeKey: Bool { false }
  override var canBecomeMain: Bool { false }

  init() {
    super.init(
      contentRect: NSRect(x: 0, y: 0, width: HUDView.width, height: 70),
      styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    isOpaque = false
    backgroundColor = .clear
    hasShadow = true
    isFloatingPanel = true
    level = .statusBar  // After isFloatingPanel, which resets it.
    collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
    hidesOnDeactivate = false
    isReleasedWhenClosed = false
    animationBehavior = .none
    // Drag the HUD by its background, off whatever it covers.
    isMovableByWindowBackground = true
  }
}

/// The thin frame around a recorded region: a click-through panel just
/// outside the region, so the line is never part of what is recorded (and
/// the content filter leaves it out anyway).
@MainActor
final class RegionFrame {
  private static let outset: CGFloat = 4
  private let panel: NSPanel
  private let border = CAShapeLayer()

  init() {
    panel = NSPanel(
      contentRect: NSRect(x: 0, y: 0, width: 10, height: 10), styleMask: [.borderless, .nonactivatingPanel],
      backing: .buffered, defer: false)
    panel.isOpaque = false
    panel.backgroundColor = .clear
    panel.hasShadow = false
    panel.ignoresMouseEvents = true
    panel.isFloatingPanel = true
    panel.level = .statusBar
    panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
    panel.hidesOnDeactivate = false
    panel.isReleasedWhenClosed = false
    panel.animationBehavior = .none
    let view = NSView()
    view.wantsLayer = true
    view.layer?.addSublayer(border)
    panel.contentView = view
    border.fillColor = nil
    border.lineWidth = 2
    border.lineDashPattern = [6, 4]
  }

  var isVisible: Bool { panel.isVisible }

  /// `rect` is the recorded area in AppKit global points.
  func show(around rect: CGRect, paused: Bool) {
    let outer = rect.insetBy(dx: -Self.outset, dy: -Self.outset)
    if panel.frame != outer { panel.setFrame(outer, display: false) }
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    border.frame = CGRect(origin: .zero, size: outer.size)
    border.contentsScale = panel.backingScaleFactor
    // A 2 pt line centred 2 pt outside the region's edge, never on it.
    border.path = CGPath(
      rect: CGRect(origin: .zero, size: outer.size).insetBy(dx: Self.outset - 2, dy: Self.outset - 2), transform: nil)
    // Recording Red while recording (Red Means Live); grey while paused.
    border.strokeColor = (paused ? Tok.Colors.secondaryDark : Tok.Colors.recordingRed).cgColor
    CATransaction.commit()
    if !panel.isVisible { panel.orderFrontRegardless() }
  }

  func hide() {
    panel.orderOut(nil)
  }
}
