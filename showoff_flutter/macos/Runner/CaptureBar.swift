import AppKit
import QuartzCore
import SwiftUI

// The capture bar (wave 20261202082141, decisions 1, 3, 8, 10 and 11): the
// capture overlay's controls, built from the float kit, at the bottom
// centre of the display the pointer is on, with the hint line under it.
// Every control shows its key as a keycap and has the shared float tooltip.
// One bar per overlay panel, made with the panel and prewarmed with it; only
// the one on the pointer's display shows. The logic is `CaptureBarLogic`.

/// What every bar shows. Shared by the bars of all displays.
@MainActor
final class CaptureBarModel: ObservableObject {
  @Published var state = CaptureBarState()
  @Published var hint = ""
  /// The microphones, for the row the Microphone control's arrow opens.
  @Published var devices: [AudioDevice] = []
  @Published var devicesOpen = false
  /// Reduce Motion's arrival: the border shows the accent for 600 ms.
  @Published var flash = false
  /// The microphone's level while Video is chosen (`record.meter`).
  let meter = CaptureBarMeter()
  var perform: (CaptureBarAction) -> Void = { _ in }
  /// The Microphone control's arrow: list the inputs.
  var openDevices: () -> Void = {}
}

/// The microphone's level, apart from the model so 15 updates a second
/// redraw only the meter.
@MainActor
final class CaptureBarMeter: ObservableObject {
  /// 0...1, or nil while there is none.
  @Published var level: Double?
  /// The microphone is not allowed: the control says so.
  @Published var blocked = false
}

/// A thin vertical level beside the microphone icon.
private struct CaptureBarLevel: View {
  @ObservedObject var meter: CaptureBarMeter

  var body: some View {
    if let level = meter.level, !meter.blocked {
      ZStack(alignment: .bottom) {
        Capsule().fill(Tok.Colors.floatFill.color)
        Capsule().fill(Tok.Colors.okDark.color)
          .frame(height: max(Tok.Floats.meterHeight - 3, Tok.Floats.separatorHeight * CGFloat(level)))
      }
      .frame(width: Tok.Floats.meterHeight - 2, height: Tok.Floats.separatorHeight)
      .accessibilityHidden(true)
    }
  }
}

/// One bar's tooltips, and where its panel and Record button are.
@MainActor
final class CaptureBarTips: FloatTipModel {
  var tips: [FloatTip] = []
  let hover = FloatHover()
  /// Top-left origin, in the hosting view.
  var anchors: [String: CGRect] = [:]
  /// The content's size or its controls' frames changed. Called from
  /// SwiftUI's own update, before that update is drawn, so the host can take
  /// the new size in the same frame (wave 20261203081857-3).
  var resized: (CGSize) -> Void = { _ in }
  var anchorsChanged: () -> Void = {}
}

private struct CaptureBarAnchorKey: PreferenceKey {
  static let defaultValue: [String: CGRect] = [:]
  static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
    value.merge(nextValue()) { _, new in new }
  }
}

private let captureBarSpace = "captureBar"

extension View {
  fileprivate func barAnchor(_ name: String) -> some View {
    background(
      GeometryReader { g in
        Color.clear.preference(key: CaptureBarAnchorKey.self, value: [name: g.frame(in: .named(captureBarSpace))])
      })
  }
}

/// The bar's root: the device row (when open), the panel, the hint.
struct CaptureBarView: View {
  @ObservedObject var model: CaptureBarModel
  let tips: CaptureBarTips

  var body: some View {
    VStack(spacing: Tok.Spacing.sm) {
      if model.devicesOpen, model.state.isVideo {
        CaptureBarDevices(model: model).floatPanel()
      }
      CaptureBarPanel(model: model).barAnchor("panel")
      if !model.hint.isEmpty {
        Text(model.hint)
          .font(Tok.Typography.caption.font())
          .foregroundColor(Tok.Colors.floatSecondary.color)
          .lineLimit(1)
          .padding(.vertical, Tok.Floats.tooltipPaddingV)
          .padding(.horizontal, Tok.Floats.tooltipPaddingH)
          .modifier(FloatPanelBacking(radius: Tok.Floats.tooltipRadius))
      }
    }
    .fixedSize()
    // The whole content's frame: the host is fitted to it (`fitBar`).
    .barAnchor("content")
    .coordinateSpace(name: captureBarSpace)
    .onPreferenceChange(CaptureBarAnchorKey.self) { anchors in
      MainActor.assumeIsolated {
        tips.anchors = anchors
        tips.anchorsChanged()
      }
    }
    .floatSize { size in tips.resized(size) }
    .floatTipSpace(tips)
  }
}

private struct CaptureBarPanel: View {
  @ObservedObject var model: CaptureBarModel

  private var state: CaptureBarState { model.state }

  var body: some View {
    let controls = state.controls
    HStack(spacing: 0) {
      if !state.pick {
        group {
          button(.screenshot, icon: .image, name: "Screenshot", key: false)
          button(.video, icon: .video, name: "Video", key: false)
          Keycap(key: "V")
          // Text (wave 20261203081857): its own key, so `V` stays the
          // Screenshot / Video switch it was.
          button(.text, icon: .scanText, name: "Text")
        }
        FloatSeparator()
      }
      group {
        button(.region, icon: .region, name: "Region")
        button(.window, icon: .window, name: "Window")
        button(.display, icon: .display, name: "Display")
        button(.lastRegion, icon: .restart, name: "Last region")
        if controls.contains(.size) {
          button(.size, icon: .crop, name: "Size", label: state.size.label)
        }
      }
      if controls.contains(.mic) {
        FloatSeparator()
        group {
          micControl
          button(
            .systemAudio, icon: state.options.systemAudio ? .volume : .volumeOff, name: "System audio",
            value: state.options.systemAudio ? "on" : "off")
        }
      }
      if controls.contains(.timer) {
        FloatSeparator()
        group {
          if controls.contains(.pointer) {
            button(
              .pointer, icon: state.pointer ? .select : .pointerOff,
              name: state.isVideo ? "Show the pointer" : "Include the pointer", value: state.pointer ? "on" : "off")
          }
          button(
            .timer, icon: .timer, name: state.isVideo ? "Countdown" : "Delay",
            label: CaptureBarState.timerLabel(state.timerS))
          if controls.contains(.copyText) {
            button(
              .copyText, icon: .scanText, name: "Copy text", label: "Text", value: state.options.copyText ? "on" : "off")
          }
          if controls.contains(.edit) {
            button(.edit, icon: .drawing, name: "Open in the editor", value: state.edit ? "on" : "off")
          }
        }
      }
      if controls.contains(.record) {
        FloatSeparator()
        CaptureBarRecord { model.perform(.record) }.barAnchor("record")
      }
    }
    .floatPanel(ring: model.flash)
  }

  private func group<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
    HStack(spacing: Tok.Spacing.xs) { content() }
  }

  private func button(
    _ control: CaptureBarControl, icon: ShowOffIcon, name: String, key: Bool = true, label: String? = nil,
    value: String? = nil
  ) -> some View {
    let keyText = CaptureBarState.key(control)
    // The tip says the state ("on") where there is one, else the label.
    let tipName = [name, value ?? label].compactMap { $0 }.joined(separator: ": ")
    // The kind and the target are chosen (accent); an option is on or off
    // (a quiet fill and full ink, or Secondary ink), so the bar does not
    // light up like a control wall.
    let choice = [.screenshot, .video, .text, .region, .window, .display].contains(control)
    return CaptureBarButton(
      icon: icon, label: label, key: key ? keyText : nil, tip: FloatTipText(tipName, keys: [keyText]),
      selected: choice && state.isSelected(control), on: choice ? nil : state.isSelected(control)
    ) {
      if let action = state.action(for: control) { model.perform(action) }
    }
    .disabled(!state.isEnabled(control))
    .barAnchor(control.rawValue)
  }

  /// Microphone: the control toggles it and shows the level; its arrow
  /// lists the inputs. Not allowed: it says so.
  private var micControl: some View {
    let on = state.options.mic
    return HStack(spacing: 0) {
      CaptureBarMicButton(model: model, meter: model.meter, on: on).barAnchor("mic")
      CaptureBarButton(
        icon: nil, fold: model.devicesOpen ? .open : .closed, label: nil, key: nil,
        tip: FloatTipText("Choose the microphone"), selected: false
      ) { model.openDevices() }
    }
  }
}

/// The Microphone control: on or off, the live level, or "Not allowed".
private struct CaptureBarMicButton: View {
  let model: CaptureBarModel
  @ObservedObject var meter: CaptureBarMeter
  let on: Bool

  var body: some View {
    let blocked = on && meter.blocked
    let value = blocked ? "not allowed" : on ? "on" : "off"
    CaptureBarButton(
      icon: on && !blocked ? .mic : .micOff, label: blocked ? "Not allowed" : nil, key: "M",
      tip: FloatTipText("Microphone: \(value)", keys: ["M"]), selected: false, on: on && !blocked,
      trailing: on ? AnyView(CaptureBarLevel(meter: meter)) : nil
    ) {
      model.perform(.toggleMic)
    }
  }
}

/// A bar control: a 28 pt tall tool button with its icon, an optional value
/// and its key as a keycap. Hover is the 12 % white tint, instant; selected
/// is the accent fill, the ink and the keycap on it in `onAccent`.
struct CaptureBarButton: View {
  let icon: ShowOffIcon?
  var fold: FloatFold?
  let label: String?
  let key: String?
  let tip: FloatTipText
  let selected: Bool
  /// An option: nil for a choice, else whether it is on.
  let on: Bool?
  /// Drawn after the icon (the microphone's level).
  var trailing: AnyView?
  let action: () -> Void
  @Environment(\.floatHover) private var hover

  init(
    icon: ShowOffIcon?, fold: FloatFold? = nil, label: String?, key: String?, tip: FloatTipText, selected: Bool,
    on: Bool? = nil, trailing: AnyView? = nil, action: @escaping () -> Void
  ) {
    self.trailing = trailing
    self.icon = icon
    self.fold = fold
    self.label = label
    self.key = key
    self.tip = tip
    self.selected = selected
    self.on = on
    self.action = action
  }

  var body: some View {
    Button(action: action) {
      CaptureBarButtonFace(
        icon: icon, fold: fold, label: label, key: key, id: tip.id, selected: selected, on: on, trailing: trailing,
        hover: hover ?? FloatHover())
    }
    .buttonStyle(.plain)
    .floatTip(tip)
    .accessibilityLabel(tip.spoken)
  }
}

private struct CaptureBarButtonFace: View {
  let icon: ShowOffIcon?
  let fold: FloatFold?
  let label: String?
  let key: String?
  let id: String
  let selected: Bool
  let on: Bool?
  let trailing: AnyView?
  @ObservedObject var hover: FloatHover
  @ObservedObject private var appearance = FloatAppearance.shared
  @Environment(\.isEnabled) private var enabled

  var body: some View {
    let hovered = enabled && hover.id == id
    let ink =
      selected
      ? appearance.onAccent.color : on == false ? Tok.Colors.floatSecondary.color : Tok.Colors.floatText.color
    let rest = on == true ? Tok.Colors.floatFill.color : Color.clear
    let background: Color =
      selected ? appearance.accent.color : hovered ? Tok.Colors.floatHover.color : rest
    HStack(spacing: Tok.Spacing.xs) {
      if let icon { IconView(icon, size: Tok.Floats.icon) }
      if let trailing { trailing }
      if let fold {
        IconView(.chevronDown, size: Tok.Floats.smallIcon).rotationEffect(.degrees(fold == .open ? 180 : 0))
      }
      if let label {
        Text(label).font(Tok.Typography.caption.digitsFont(weight: .medium)).lineLimit(1)
      }
      if let key {
        Text(key)
          .font(Tok.Typography.micro.font())
          .foregroundColor(selected ? ink : Tok.Colors.floatSecondary.color)
          .padding(.horizontal, Tok.Floats.keycapPaddingH)
          .padding(.vertical, Tok.Floats.keycapPaddingV)
          .overlay(
            RoundedRectangle(cornerRadius: Tok.Floats.keycapRadius, style: .continuous)
              .strokeBorder(
                selected ? ink.opacity(Tok.Floats.disabledOpacity) : appearance.floatBorder.color,
                lineWidth: Tok.Floats.borderWidth))
      }
    }
    .foregroundColor(ink)
    .padding(.horizontal, icon == nil ? Tok.Spacing.xs : Tok.Floats.separatorGap)
    .frame(minWidth: icon == nil ? Tok.Floats.chipKey : Tok.Floats.toolButton, minHeight: Tok.Floats.toolButton)
    .background(RoundedRectangle(cornerRadius: Tok.Floats.toolRadius, style: .continuous).fill(background))
    .contentShape(Rectangle())
    .opacity(enabled ? 1 : Tok.Floats.disabledOpacity)
    .fixedSize()
  }
}

/// The armed bar's Record button: Recording Red (the Red Means Live Rule:
/// it starts a recording), its label in `onFill` for 4.5:1, and `Return`.
private struct CaptureBarRecord: View {
  let action: () -> Void
  @Environment(\.floatHover) private var hover

  var body: some View {
    let tip = FloatTipText("Record", keys: ["\u{21A9}"])
    Button(action: action) {
      CaptureBarRecordFace(id: tip.id, hover: hover ?? FloatHover())
    }
    .buttonStyle(.plain)
    .floatTip(tip)
    .accessibilityLabel(tip.spoken)
  }
}

private struct CaptureBarRecordFace: View {
  let id: String
  @ObservedObject var hover: FloatHover

  var body: some View {
    let ink = Tok.onFill(Tok.Colors.recordingRed).color
    HStack(spacing: Tok.Spacing.xs) {
      IconView(.record, size: Tok.Floats.icon)
      Text("Record").font(Tok.Typography.control.font())
      Text("\u{21A9}")
        .font(Tok.Typography.micro.font())
        .padding(.horizontal, Tok.Floats.keycapPaddingH)
        .padding(.vertical, Tok.Floats.keycapPaddingV)
        .overlay(
          RoundedRectangle(cornerRadius: Tok.Floats.keycapRadius, style: .continuous)
            .strokeBorder(ink.opacity(Tok.Floats.disabledOpacity), lineWidth: Tok.Floats.borderWidth))
    }
    .foregroundColor(ink)
    .padding(.horizontal, Tok.Spacing.md - 2)
    .frame(minHeight: Tok.Floats.toolButton)
    .background(
      RoundedRectangle(cornerRadius: Tok.Floats.toolRadius, style: .continuous)
        .fill(Tok.Colors.recordingRed.color)
        .overlay(
          RoundedRectangle(cornerRadius: Tok.Floats.toolRadius, style: .continuous)
            .fill(hover.id == id ? Tok.Colors.floatHover.color : Color.clear))
    )
    .contentShape(Rectangle())
    .fixedSize()
  }
}

/// The microphones, in a row over the bar: the system default, then each
/// input. The chosen one is selected.
private struct CaptureBarDevices: View {
  @ObservedObject var model: CaptureBarModel

  var body: some View {
    let current = model.state.options.micDevice
    HStack(spacing: Tok.Spacing.xs) {
      CaptureBarButton(
        icon: nil, label: "System default", key: nil, tip: FloatTipText("System default microphone"),
        selected: current == nil
      ) { model.perform(.chooseMic(nil)) }
      ForEach(model.devices, id: \.id) { device in
        CaptureBarButton(
          icon: nil, label: device.name, key: nil, tip: FloatTipText(device.name), selected: current == device.id
        ) { model.perform(.chooseMic(device.id)) }
      }
    }
  }
}

// MARK: - Arrival pulse

/// The arrival pulse (DESIGN.md section 1, decision 10): the bar rises 8 pt
/// and fades in over 200 ms, then one accent ring grows 6 pt out from its
/// border and fades over 400 ms. Layer opacity and transform only, once.
/// With Reduce Motion the bar simply appears and its border shows the accent
/// for 600 ms.
@MainActor
enum CaptureBarPulse {
  /// The bar's entrance on its hosting view's layer.
  static func arrive(_ layer: CALayer) {
    let ease = Tok.Motion.easeOut
    let timing = CAMediaTimingFunction(controlPoints: ease.0, ease.1, ease.2, ease.3)
    let fade = CABasicAnimation(keyPath: "opacity")
    fade.fromValue = 0
    fade.toValue = 1
    let rise = CABasicAnimation(keyPath: "transform.translation.y")
    // The layer's y grows up in a layer-backed AppKit view: start lower.
    rise.fromValue = -Tok.Motion.arrivalRise
    rise.toValue = 0
    let group = CAAnimationGroup()
    group.animations = [fade, rise]
    group.duration = Tok.Motion.arrival
    group.timingFunction = timing
    layer.add(group, forKey: "arrive")
  }

  /// One ring around `rect` (in `ring`'s superlayer), after `delay`.
  static func ring(_ ring: CAShapeLayer, around rect: CGRect, radius: CGFloat, delay: TimeInterval) {
    guard rect.width > 1, rect.height > 1 else { return }
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    ring.removeAllAnimations()
    ring.frame = rect
    ring.path = CGPath(
      roundedRect: CGRect(origin: .zero, size: rect.size), cornerWidth: radius, cornerHeight: radius, transform: nil)
    ring.fillColor = nil
    ring.lineWidth = Tok.Floats.ringWidth
    ring.strokeColor = FloatAppearance.shared.accent.cgColor
    ring.opacity = 0
    CATransaction.commit()
    let grow = Tok.Motion.ringGrowth * 2
    let ease = Tok.Motion.easeOut
    let scale = CABasicAnimation(keyPath: "transform")
    scale.fromValue = CATransform3DIdentity
    scale.toValue = CATransform3DMakeScale((rect.width + grow) / rect.width, (rect.height + grow) / rect.height, 1)
    let fade = CABasicAnimation(keyPath: "opacity")
    fade.fromValue = 1
    fade.toValue = 0
    let group = CAAnimationGroup()
    group.animations = [scale, fade]
    group.duration = Tok.Motion.ring
    group.timingFunction = CAMediaTimingFunction(controlPoints: ease.0, ease.1, ease.2, ease.3)
    group.beginTime = CACurrentMediaTime() + delay
    group.isRemovedOnCompletion = true
    ring.add(group, forKey: "ring")
  }
}
