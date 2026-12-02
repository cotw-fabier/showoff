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
final class ShowHUDModel: ObservableObject, FloatTipModel {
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
  var tips: [FloatTip] = []
  let hover = FloatHover()
  /// The HUD's size changed (a warning line came or went).
  var resized: (CGSize) -> Void = { _ in }
}

struct ShowHUDView: View {
  static let width: CGFloat = 640

  @ObservedObject var model: ShowHUDModel

  var body: some View {
    VStack(alignment: .leading, spacing: Tok.Spacing.xs) {
      HStack(spacing: 0) {
        time
        Spacer(minLength: Tok.Spacing.xs)
        if model.drawing { DrawingChip().padding(.trailing, Tok.Spacing.sm) }
        if model.phase != "countdown" && model.phase != "stopping" {
          Text("Scene \(model.currentIndex + 1)/\(max(model.sceneCount, model.scenes.count))  \(model.sceneElapsedText)")
            .font(Tok.Typography.caption.digitsFont(weight: .medium))
            .foregroundColor(Tok.Colors.floatSecondary.color)
            .fixedSize()
        }
        FloatSeparator()
        FloatToolButton(
          icon: model.phase == "paused" ? .play : .pause,
          tip: FloatTipText(model.phase == "paused" ? "Resume" : "Pause", keys: ["P"]), action: model.actions.togglePause
        )
        .disabled(model.phase != "live" && model.phase != "paused")
        FloatToolButton(
          icon: .stop,
          tip: model.phase == "countdown" ? FloatTipText("Cancel the show") : FloatTipText("Stop and edit", keys: ["S"]),
          tint: Tok.Colors.recordingRed.color, action: model.actions.stop
        )
        .disabled(model.phase == "stopping")
        FloatToolButton(icon: .marker, tip: FloatTipText("Add a marker", keys: ["M"]), action: model.actions.marker)
          .disabled(model.phase != "live" && model.phase != "paused")
        FloatSeparator()
        meter
        dropped
          .padding(.leading, Tok.Spacing.sm)
          .padding(.trailing, Tok.Spacing.xs)
      }
      Group {
        scenesRow
        if !model.hotkeysFailed.isEmpty {
          Label {
            Text(
              "Taken by another app: \(model.hotkeysFailed.joined(separator: ", ")). Use the stage keys or \(model.shortcutLabel) then a key."
            )
          } icon: {
            IconView(.warning, size: Tok.Typography.caption.size)
          }
          .font(Tok.Typography.caption.font(weight: .medium))
          .foregroundColor(Tok.Colors.dangerDark.color)
          .lineLimit(1)
          .truncationMode(.tail)
        }
        if !model.lost.isEmpty {
          Label {
            Text("Stopped recording: \(model.lost.joined(separator: ", ")). The other sources go on.")
          } icon: {
            IconView(.warning, size: Tok.Typography.caption.size)
          }
          .font(Tok.Typography.caption.font(weight: .medium))
          .foregroundColor(Tok.Colors.dangerDark.color)
          .lineLimit(1)
          .truncationMode(.tail)
        }
        hintLine
      }
      .padding(.horizontal, Tok.Spacing.xs)
    }
    .floatPanel(ring: model.keyMode)
    .frame(width: Self.width)
    .fixedSize(horizontal: false, vertical: true)
    .floatSize { model.resized($0) }
    .floatTipSpace(model)
  }

  @ViewBuilder private var time: some View {
    HStack(spacing: Tok.Spacing.sm) {
      RecordingDot(on: model.phase == "live")
      switch model.phase {
      case "countdown":
        Text("Live in \(model.countdown)").font(Tok.Typography.title.digitsFont())
      case "stopping":
        Text("Building the edit\u{2026}").font(Tok.Typography.title.font())
      default:
        Text(model.elapsedText)
          .font(Tok.Typography.hudTimecode.font())
          .foregroundColor(model.phase == "live" ? Tok.Colors.recordingRed.color : Tok.Colors.floatText.color)
        Text(model.phase == "paused" ? "Paused" : "Live")
          .font(Tok.Typography.micro.font(weight: .semibold))
          .foregroundColor(model.phase == "paused" ? Tok.Colors.floatSecondary.color : Tok.Colors.recordingRed.color)
      }
    }
    .foregroundColor(Tok.Colors.floatText.color)
    .padding(.leading, Tok.Spacing.xs)
    .fixedSize()
  }

  private var meter: some View {
    HStack(spacing: Tok.Spacing.xs) {
      IconView(model.level == nil ? .micOff : .mic, size: Tok.Floats.smallIcon)
      LevelMeter(level: model.level ?? 0, enabled: model.level != nil)
    }
    .foregroundColor(Tok.Colors.floatSecondary.color)
    .padding(.leading, Tok.Spacing.xs)
    .floatTip(model.level == nil ? "No microphone in this show" : "Microphone level")
  }

  private var dropped: some View {
    Text(model.dropped == 0 ? "0 dropped" : "\(model.dropped) dropped")
      .font(Tok.Typography.caption.digitsFont(weight: model.dropped == 0 ? .regular : .semibold))
      .foregroundColor(model.dropped == 0 ? Tok.Colors.floatSecondary.color : Tok.Colors.dangerDark.color)
      .fixedSize()
      .floatTip("Frames dropped across the live sources")
  }

  private var scenesRow: some View {
    ScrollViewReader { proxy in
      ScrollView(.horizontal, showsIndicators: false) {
        HStack(spacing: Tok.Floats.separatorGap) {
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
    // The scene on screen is what the audience sees: Recording Red, solid,
    // with its label from `onFill` (text-light, 4.7:1; float-text on red is
    // under AA for 11 pt text). The lit key square is filled with that
    // label colour, its digit in float-text.
    let lit = scene.id == model.current
    let ink = lit ? Tok.onFill(Tok.Colors.recordingRed) : Tok.Colors.floatText
    return Button(action: { model.actions.switchTo(scene.id) }) {
      HStack(spacing: Tok.Spacing.xs) {
        Text(scene.key.map { "\($0)" } ?? "\u{00B7}")
          .font(Tok.Typography.caption.font(weight: .semibold).monospacedDigit())
          .foregroundColor(Tok.Colors.floatText.color)
          .frame(width: Tok.Floats.chipKey, height: Tok.Floats.chipKey)
          .background(
            RoundedRectangle(cornerRadius: Tok.Radius.xs, style: .continuous)
              .fill(lit ? ink.color : Tok.Colors.floatHover.color))
        IconView(Self.icon(scene.kind), size: Tok.Typography.micro.size)
        Text(scene.label).font(Tok.Typography.caption.font(weight: lit ? .semibold : .regular)).lineLimit(1)
      }
      .foregroundColor(ink.color)
      .padding(.horizontal, Tok.Floats.separatorGap)
      .padding(.vertical, Tok.Floats.chipPaddingV)
      .background(
        RoundedRectangle(cornerRadius: Tok.Radius.sm, style: .continuous)
          .fill(lit ? Tok.Colors.recordingRed.color : Tok.Colors.floatFill.color))
      .frame(maxWidth: Tok.Floats.chipMaxWidth)
    }
    .buttonStyle(.plain)
    .floatTip(
      scene.key.map { FloatTipText("Switch to \(scene.label)", keys: ["\(model.modsLabel)\($0)"]) }
        ?? FloatTipText("Switch to \(scene.label)"))
  }

  static func icon(_ kind: String) -> ShowOffIcon {
    switch kind {
    case "slide": return .image
    case "clip": return .clip
    case "display": return .display
    case "window": return .window
    case "region": return .region
    default: return .rectangle
    }
  }

  @ViewBuilder private var hintLine: some View {
    if let message = model.message {
      Text(message)
        .font(Tok.Typography.caption.font(weight: .medium))
        .foregroundColor(model.messageIsError ? Tok.Colors.dangerDark.color : Tok.Colors.floatText.color)
        .lineLimit(1)
        .truncationMode(.tail)
        .frame(maxWidth: .infinity)
    } else if model.keyMode {
      KeyHints(
        keys: [
          ("1\u{2013}9", "scene"), ("\u{2192} \u{2190}", "next / previous"), ("P", "pause"), ("S", "stop"),
          ("M", "marker"), ("Esc", "close"),
        ], prefix: "Keys:", emphasis: true
      )
      .frame(maxWidth: .infinity)
    } else if model.next != nil || model.notes != nil {
      Text([model.next.map { "Next: \($0)" }, model.notes].compactMap { $0 }.joined(separator: "   \u{2014}   "))
        .font(Tok.Typography.caption.font())
        .foregroundColor(Tok.Colors.floatSecondary.color)
        .lineLimit(2)
        .frame(maxWidth: .infinity, alignment: .leading)
    } else {
      let mods = model.modsLabel
      KeyHints(
        keys: [
          ("\(mods)1\u{2013}9", "scene"), ("\(mods)\u{2192} \u{2190}", "next / previous"), ("\(mods)P", "pause"),
          ("\(mods)S", "stop"), ("\(model.shortcutLabel)", "key mode"),
        ]
      )
      .frame(maxWidth: .infinity)
    }
  }
}
