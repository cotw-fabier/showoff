import AppKit
import SwiftUI

// The show HUD (wave 20261201054417): the recording HUD's look, for a live
// show. The scenes with their keys (the current one lit, click to switch),
// the elapsed show and scene time, the mic level, dropped frames, a warning
// for global shortcuts another app holds, pause and stop. View state only:
// everything comes from `ShowState` and the plan (`show.get`), set by
// `ShowController`. ShowOff's windows are never in a recording.

@MainActor
struct ShowHUDActions {
  var togglePause: () -> Void = {}
  var stop: () -> Void = {}
  var marker: () -> Void = {}
  var switchTo: (String) -> Void = { _ in }
}

struct ShowHUDScene: Equatable, Identifiable {
  let id: String
  let label: String
  let key: UInt8?
  /// "slide" | "clip" | "display" | "window" | "region"
  let kind: String
}

@MainActor
final class ShowHUDModel: ObservableObject {
  /// "countdown" | "live" | "paused" | "stopping"
  @Published var phase = "live"
  @Published var elapsedText = "0:00"
  @Published var sceneElapsedText = "0:00"
  @Published var countdown = 0
  @Published var scenes: [ShowHUDScene] = []
  @Published var current: String?
  @Published var currentIndex = 0
  @Published var sceneCount = 0
  /// 0...1 from dBFS; nil when the core reports no level (no mic).
  @Published var level: Double?
  @Published var dropped: UInt64 = 0
  /// Labels of live sources that stopped (window closed, display gone).
  @Published var lost: [String] = []
  /// The global shortcuts that could not be registered, as symbols.
  @Published var hotkeysFailed: [String] = []
  @Published var next: String?
  @Published var notes: String?
  @Published var keyMode = false
  @Published var message: String?
  @Published var messageIsError = false
  /// `show_hotkey_mods` as symbols (`⌃⌥`).
  @Published var modsLabel = "\u{2303}\u{2325}"
  @Published var shortcutLabel = "\u{2318}\u{21E7}2"
  /// Live annotation runs (wave 20261201065826): the "Drawing" chip.
  @Published var drawing = false
  var actions = ShowHUDActions()
}

struct ShowHUDView: View {
  static let width: CGFloat = 640

  @ObservedObject var model: ShowHUDModel

  var body: some View {
    VStack(alignment: .leading, spacing: 7) {
      HStack(spacing: 8) {
        time
        Spacer(minLength: 4)
        if model.drawing { DrawingChip() }
        if model.phase != "countdown" && model.phase != "stopping" {
          Text("Scene \(model.currentIndex + 1)/\(max(model.sceneCount, model.scenes.count))  \(model.sceneElapsedText)")
            .font(.system(size: 11, weight: .medium).monospacedDigit())
            .foregroundColor(.white.opacity(0.7))
            .fixedSize()
        }
        separator
        HUDButton(
          symbol: model.phase == "paused" ? "play.fill" : "pause.fill",
          help: model.phase == "paused" ? "Resume (P)" : "Pause (P)", action: model.actions.togglePause
        )
        .disabled(model.phase != "live" && model.phase != "paused")
        HUDButton(
          symbol: "stop.fill", help: model.phase == "countdown" ? "Cancel the show" : "Stop and edit (S)", tint: .red,
          action: model.actions.stop
        )
        .disabled(model.phase == "stopping")
        HUDButton(symbol: "flag.fill", help: "Add a marker (M)", action: model.actions.marker)
          .disabled(model.phase != "live" && model.phase != "paused")
        separator
        meter
        dropped
      }
      scenesRow
      if !model.hotkeysFailed.isEmpty {
        Text(
          "Taken by another app: \(model.hotkeysFailed.joined(separator: ", ")). Use the stage keys or \(model.shortcutLabel) then a key."
        )
        .font(.system(size: 11, weight: .medium))
        .foregroundColor(.orange)
        .lineLimit(1)
        .truncationMode(.tail)
      }
      if !model.lost.isEmpty {
        Text("Stopped recording: \(model.lost.joined(separator: ", ")). The other sources go on.")
          .font(.system(size: 11, weight: .medium))
          .foregroundColor(Color(red: 1, green: 0.55, blue: 0.5))
          .lineLimit(1)
          .truncationMode(.tail)
      }
      hintLine
    }
    .padding(.horizontal, 14)
    .padding(.vertical, 9)
    .frame(width: Self.width)
    .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color(white: 0.09, opacity: 0.95)))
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
      Circle().fill(model.phase == "live" ? Color.red : Color.gray).frame(width: 10, height: 10)
      switch model.phase {
      case "countdown":
        Text("Live in \(model.countdown)").font(.system(size: 15, weight: .semibold).monospacedDigit())
      case "stopping":
        Text("Building the edit\u{2026}").font(.system(size: 15, weight: .semibold))
      default:
        Text(model.elapsedText).font(.system(size: 17, weight: .semibold, design: .monospaced))
        Text(model.phase == "paused" ? "PAUSED" : "LIVE")
          .font(.system(size: 10, weight: .heavy))
          .foregroundColor(model.phase == "paused" ? .orange : .red)
      }
    }
    .foregroundColor(.white)
    .fixedSize()
  }

  private var meter: some View {
    HStack(spacing: 4) {
      Image(systemName: model.level == nil ? "mic.slash" : "mic").font(.system(size: 9)).frame(width: 12)
      LevelMeter(level: model.level ?? 0, enabled: model.level != nil)
    }
    .foregroundColor(.white.opacity(0.7))
    .help(model.level == nil ? "No microphone in this show" : "Microphone level")
  }

  private var dropped: some View {
    Text(model.dropped == 0 ? "0 dropped" : "\(model.dropped) dropped")
      .font(.system(size: 11, weight: model.dropped == 0 ? .regular : .bold).monospacedDigit())
      .foregroundColor(model.dropped == 0 ? .white.opacity(0.45) : .orange)
      .fixedSize()
      .help("Frames dropped across the live sources")
  }

  private var scenesRow: some View {
    ScrollViewReader { proxy in
      ScrollView(.horizontal, showsIndicators: false) {
        HStack(spacing: 6) {
          ForEach(model.scenes) { scene in
            chip(scene).id(scene.id)
          }
        }
        .padding(.vertical, 1)
      }
      .onChange(of: model.current) { _, current in
        if let current { proxy.scrollTo(current, anchor: .center) }
      }
    }
  }

  private func chip(_ scene: ShowHUDScene) -> some View {
    let lit = scene.id == model.current
    return Button(action: { model.actions.switchTo(scene.id) }) {
      HStack(spacing: 5) {
        Text(scene.key.map { "\($0)" } ?? "\u{00B7}")
          .font(.system(size: 11, weight: .bold, design: .monospaced))
          .foregroundColor(lit ? .black : .white)
          .frame(width: 16, height: 16)
          .background(RoundedRectangle(cornerRadius: 4).fill(lit ? Color.white : Color.white.opacity(0.15)))
        Image(systemName: Self.symbol(scene.kind)).font(.system(size: 10))
        Text(scene.label).font(.system(size: 11, weight: lit ? .semibold : .regular)).lineLimit(1)
      }
      .foregroundColor(.white)
      .padding(.horizontal, 6)
      .padding(.vertical, 3)
      .background(RoundedRectangle(cornerRadius: 6).fill(lit ? Color.red.opacity(0.85) : Color.white.opacity(0.07)))
      .frame(maxWidth: 180)
    }
    .buttonStyle(.plain)
    .help(scene.key.map { "Switch to \(scene.label) (\(model.modsLabel)\($0))" } ?? "Switch to \(scene.label)")
  }

  static func symbol(_ kind: String) -> String {
    switch kind {
    case "slide": return "photo"
    case "clip": return "film"
    case "display": return "display"
    case "window": return "macwindow"
    case "region": return "rectangle.dashed"
    default: return "square"
    }
  }

  @ViewBuilder private var hintLine: some View {
    if let message = model.message {
      Text(message)
        .font(.system(size: 11, weight: .medium))
        .foregroundColor(model.messageIsError ? Color(red: 1, green: 0.55, blue: 0.5) : .white)
        .lineLimit(1)
        .truncationMode(.tail)
        .frame(maxWidth: .infinity)
    } else if model.keyMode {
      keyHints(
        [
          ("1\u{2013}9", "scene"), ("\u{2192} \u{2190}", "next / previous"), ("P", "pause"), ("S", "stop"),
          ("M", "marker"), ("Esc", "close"),
        ], prefix: "Keys: ", colour: .yellow)
    } else if model.next != nil || model.notes != nil {
      Text([model.next.map { "Next: \($0)" }, model.notes].compactMap { $0 }.joined(separator: "   \u{2014}   "))
        .font(.system(size: 11))
        .foregroundColor(.white.opacity(0.75))
        .lineLimit(2)
        .frame(maxWidth: .infinity, alignment: .leading)
    } else {
      let mods = model.modsLabel
      keyHints(
        [
          ("\(mods)1\u{2013}9", "scene"), ("\(mods)\u{2192} \u{2190}", "next / previous"), ("\(mods)P", "pause"),
          ("\(mods)S", "stop"), ("\(model.shortcutLabel)", "key mode"),
        ], prefix: "", colour: Color.white.opacity(0.45))
    }
  }

  private func keyHints(_ keys: [(String, String)], prefix: String, colour: Color) -> some View {
    var text = AttributedString(prefix)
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
