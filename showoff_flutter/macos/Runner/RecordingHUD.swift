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
final class HUDModel: ObservableObject {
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
}

struct HUDView: View {
  static let width: CGFloat = 600

  @ObservedObject var model: HUDModel

  var body: some View {
    VStack(spacing: 7) {
      HStack(spacing: 8) {
        time
        Spacer(minLength: 4)
        if model.drawing { DrawingChip() }
        separator
        HUDButton(
          symbol: model.phase == "paused" ? "play.fill" : "pause.fill",
          help: model.phase == "paused" ? "Resume (P)" : "Pause (P)", action: model.actions.togglePause
        )
        .disabled(model.phase != "recording" && model.phase != "paused")
        HUDButton(symbol: "stop.fill", help: "Stop and save (S)", tint: .red, action: model.actions.stop)
          .disabled(model.phase == "stopping")
        separator
        HUDButton(
          symbol: "flag.fill", help: "Add a marker (M)", badge: model.markerCount > 0 ? "\(model.markerCount)" : nil,
          action: model.actions.marker
        )
        .disabled(model.phase != "recording" && model.phase != "paused")
        HUDButton(symbol: "arrow.counterclockwise", help: "Restart (R)", action: model.actions.restart)
          .disabled(model.phase == "stopping")
        HUDButton(
          symbol: model.discardArmed ? "trash.fill" : "trash",
          help: model.discardArmed ? "Click again to discard" : "Discard (press twice)",
          tint: model.discardArmed ? .red : nil, highlighted: model.discardArmed, action: model.actions.discard
        )
        .disabled(model.phase == "stopping")
        separator
        mic
        meters
      }
      hintLine
    }
    .padding(.horizontal, 14)
    .padding(.vertical, 9)
    .frame(width: Self.width)
    .background(
      RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color(white: 0.09, opacity: 0.95))
    )
    .overlay(
      RoundedRectangle(cornerRadius: 14, style: .continuous)
        .strokeBorder(model.keyMode ? Color.yellow : Color.white.opacity(0.18), lineWidth: model.keyMode ? 2 : 1)
    )
    .environment(\.colorScheme, .dark)
  }

  private var separator: some View {
    Rectangle().fill(Color.white.opacity(0.15)).frame(width: 1, height: 22)
  }

  @ViewBuilder private var time: some View {
    HStack(spacing: 8) {
      Circle()
        .fill(model.phase == "recording" ? Color.red : Color.gray)
        .frame(width: 10, height: 10)
      switch model.phase {
      case "countdown":
        Text("Starting in \(model.countdown)")
          .font(.system(size: 15, weight: .semibold).monospacedDigit())
      case "stopping":
        Text("Saving\u{2026}").font(.system(size: 15, weight: .semibold))
      default:
        Text(model.elapsedText)
          .font(.system(size: 17, weight: .semibold, design: .monospaced))
        if model.phase == "paused" {
          Text("PAUSED").font(.system(size: 10, weight: .heavy)).foregroundColor(.orange)
        }
      }
    }
    .foregroundColor(.white)
    .fixedSize()
  }

  private var mic: some View {
    HStack(spacing: 0) {
      HUDButton(
        symbol: model.micEnabled ? "mic.fill" : "mic.slash",
        help: model.micEnabled ? "Turn the microphone off (A)" : "Turn the microphone on (A)",
        tint: model.micEnabled ? nil : .gray, action: model.actions.toggleMic)
      Menu {
        Button(check(model.micDevice == nil) + "System default") { model.actions.chooseMic(nil) }
        if !model.devices.isEmpty { Divider() }
        ForEach(model.devices, id: \.id) { device in
          Button(check(model.micDevice == device.id) + device.name) { model.actions.chooseMic(device.id) }
        }
      } label: {
        Image(systemName: "chevron.down").font(.system(size: 9, weight: .bold))
      }
      .menuStyle(.borderlessButton)
      .menuIndicator(.hidden)
      .fixedSize()
      .help(model.micDeviceName.map { "Microphone: \($0)" } ?? "Choose the microphone")
    }
  }

  private func check(_ on: Bool) -> String { on ? "\u{2713} " : "    " }

  private var meters: some View {
    VStack(alignment: .leading, spacing: 5) {
      HStack(spacing: 4) {
        Image(systemName: "mic").font(.system(size: 8)).frame(width: 10)
        LevelMeter(level: model.micLevel, enabled: model.micEnabled)
      }
      HStack(spacing: 4) {
        Image(systemName: "speaker.wave.2").font(.system(size: 8)).frame(width: 10)
        LevelMeter(level: model.systemLevel, enabled: model.systemAudio)
      }
    }
    .foregroundColor(.white.opacity(0.7))
    .help("Microphone and system audio levels")
  }

  @ViewBuilder private var hintLine: some View {
    if let message = model.message {
      Text(message)
        .font(.system(size: 11, weight: .medium))
        .foregroundColor(model.messageIsError ? Color(red: 1, green: 0.55, blue: 0.5) : .white)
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
    let colour = model.keyMode ? Color.yellow : Color.white.opacity(0.45)
    var text = AttributedString(model.keyMode ? "Keys: " : "\(model.shortcutLabel) then: ")
    text.font = .system(size: 11)
    for (key, label) in keys {
      var k = AttributedString("  \(key)")
      k.font = .system(size: 11, weight: .bold, design: .monospaced)
      var l = AttributedString(" \(label)")
      l.font = .system(size: 11)
      text += k + l
    }
    text.foregroundColor = colour
    return Text(text).lineLimit(1).frame(maxWidth: .infinity)
  }
}

/// "Drawing": live annotation runs, and its strokes are kept in this
/// recording or show (wave 20261201065826, decision 12).
struct DrawingChip: View {
  var body: some View {
    HStack(spacing: 4) {
      Image(systemName: "pencil.tip").font(.system(size: 10, weight: .semibold))
      Text("Drawing").font(.system(size: 10, weight: .semibold))
    }
    .foregroundColor(.black)
    .padding(.horizontal, 6)
    .padding(.vertical, 2)
    .background(Capsule().fill(Color.yellow.opacity(0.9)))
    .fixedSize()
    .help("Live annotation is on; strokes are kept as annotations")
  }
}

struct HUDButton: View {
  let symbol: String
  let help: String
  var badge: String?
  var tint: Color?
  var highlighted = false
  let action: () -> Void
  @Environment(\.isEnabled) private var enabled

  var body: some View {
    Button(action: action) {
      ZStack(alignment: .topTrailing) {
        Image(systemName: symbol)
          .font(.system(size: 14, weight: .semibold))
          .foregroundColor(tint ?? .white)
          .frame(width: 30, height: 26)
          .background(
            RoundedRectangle(cornerRadius: 6).fill(highlighted ? Color.red.opacity(0.25) : Color.white.opacity(0.08)))
        if let badge {
          Text(badge)
            .font(.system(size: 8, weight: .bold))
            .foregroundColor(.black)
            .padding(.horizontal, 3)
            .background(Capsule().fill(Color.white))
            .offset(x: 3, y: -3)
        }
      }
      .opacity(enabled ? 1 : 0.35)
    }
    .buttonStyle(.plain)
    .help(help)
    .accessibilityLabel(help)
  }
}

struct LevelMeter: View {
  let level: Double
  let enabled: Bool

  var body: some View {
    GeometryReader { geometry in
      ZStack(alignment: .leading) {
        Capsule().fill(Color.white.opacity(0.14))
        if enabled {
          Capsule()
            .fill(level > 0.92 ? Color.red : level > 0.75 ? Color.yellow : Color.green)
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
    border.strokeColor = (paused ? NSColor.systemOrange : NSColor.systemRed).cgColor
    CATransaction.commit()
    if !panel.isVisible { panel.orderFrontRegardless() }
  }

  func hide() {
    panel.orderOut(nil)
  }
}
