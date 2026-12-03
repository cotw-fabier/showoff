import CoreGraphics
import Foundation

// The capture bar's pure logic (wave 20261202082141, decisions 1 to 4, 8 and
// 11): which controls show, what each key does, how the bar's state moves
// between Screenshot, Video and armed, the timer and size steps, and the
// geometry of ratio-locked and fixed-size selections. Wave 20261203081857
// adds the Text kind (`O`) and Copy text on a screenshot (`Y`). Foundation and
// CoreGraphics only, so `RunnerTests/CaptureBarLogicTests.swift` compiles it
// outside the app. The views are in `CaptureBar.swift`; the overlay that
// drives it is `OverlayController.swift`.

/// The overlay's temporary hotkeys.
enum OverlayKeys {
  /// The targets, Space, Return and Esc (wave 20261130153507), `V`
  /// (20261130195709), the capture bar's keys and the armed selection's
  /// arrows (20261202082141), and Text `O` and Copy text `Y`
  /// (20261203081857). Names are what `CaptureBarState.action(forKey:)` reads.
  static let keyMap: [(name: String, accelerator: String)] = [
    ("r", "KeyR"), ("w", "KeyW"), ("d", "KeyD"), ("l", "KeyL"), ("v", "KeyV"),
    ("space", "Space"), ("return", "Enter"), ("escape", "Escape"),
    ("m", "KeyM"), ("a", "KeyA"), ("p", "KeyP"), ("t", "KeyT"), ("e", "KeyE"), ("x", "KeyX"),
    ("o", "KeyO"), ("y", "KeyY"),
    ("up", "ArrowUp"), ("down", "ArrowDown"), ("left", "ArrowLeft"), ("right", "ArrowRight"),
    ("shift.up", "shift+ArrowUp"), ("shift.down", "shift+ArrowDown"), ("shift.left", "shift+ArrowLeft"),
    ("shift.right", "shift+ArrowRight"),
  ]

  /// The rest of the plain keyboard, taken while the overlay is up and
  /// ignored. The panels are not key, so without this anything typed would go
  /// to the app underneath. Plain and with Shift (which is typing too); never
  /// with Command, Control or Option, so Command-Tab, Command-Q and the like
  /// keep working.
  static let swallowedKeys = swallowed(except: Set(keyMap.map(\.accelerator)))

  /// The plain keyboard and its Shift combinations, minus `mapped`, as
  /// `swallow.*` names.
  static func swallowed(except mapped: Set<String>) -> [(name: String, accelerator: String)] {
    var plain = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".map { "Key\($0)" } + (0...9).map { "Digit\($0)" }
    plain += [
      "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash", "Semicolon", "Quote", "Comma", "Period",
      "Slash", "Backquote", "Tab", "Backspace", "Delete", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
    ]
    var out: [(name: String, accelerator: String)] = []
    for key in plain where !mapped.contains(key) { out.append(("swallow.\(key)", key)) }
    for key in plain + ["Space", "Enter"] where !mapped.contains("shift+\(key)") {
      out.append(("swallow.shift.\(key)", "shift+\(key)"))
    }
    return out
  }
}

/// What the overlay selects.
enum OverlayMode: String, CaseIterable {
  case region, window, display
}

/// What a confirmed selection makes. Text copies what is written in it and
/// keeps no picture (wave 20261203081857).
enum CaptureKind: String, CaseIterable {
  case screenshot, video, text

  /// What the primary shortcut opens in next after a capture of this kind:
  /// Screenshot or Video as used, never Text, so one text grab does not
  /// change what the main shortcut does (decision 5).
  func remembered(previous: CaptureKind) -> CaptureKind {
    switch self {
    case .text: return previous == .text ? .screenshot : previous
    case .screenshot, .video: return self
    }
  }
}

/// The bar's controls, left to right.
enum CaptureBarControl: String, CaseIterable {
  case screenshot, video, text
  case region, window, display, lastRegion
  case size
  case mic, systemAudio
  case pointer, timer, copyText, edit
  case record
}

/// A region's shape (decision 11, "Aspect and size"; key `X` cycles).
enum CaptureSize: String, CaseIterable {
  case free
  case square = "1:1"
  case wide = "16:9"
  case tall = "9:16"
  case classic = "4:3"
  case hd1080 = "1920x1080"
  case hd720 = "1280x720"

  /// Width over height, for the ratios.
  var ratio: CGFloat? {
    switch self {
    case .square: return 1
    case .wide: return 16.0 / 9.0
    case .tall: return 9.0 / 16.0
    case .classic: return 4.0 / 3.0
    case .free, .hd1080, .hd720: return nil
    }
  }

  /// A fixed size, in output pixels.
  var pixels: CGSize? {
    switch self {
    case .hd1080: return CGSize(width: 1920, height: 1080)
    case .hd720: return CGSize(width: 1280, height: 720)
    default: return nil
    }
  }

  /// Shown on the control.
  var label: String {
    switch self {
    case .free: return "Free"
    case .hd1080: return "1920 \u{00D7} 1080"
    case .hd720: return "1280 \u{00D7} 720"
    default: return rawValue
    }
  }

  var next: CaptureSize {
    let all = Self.allCases
    return all[(all.firstIndex(of: self)! + 1) % all.count]
  }
}

/// The video options and the after-capture choices, as the settings hold
/// them (decision 4, amended by 11). The bar reads and writes these.
struct CaptureBarOptions: Equatable {
  var mic = false
  var micDevice: String?
  var systemAudio = true
  var recordCursor = true
  var stillCursor = false
  var countdownS: UInt32 = 0
  var stillDelayS: UInt32 = 0
  var openEditorAfterStill = false
  var openEditorAfterRecording = false
  /// `still_copy_text`: a screenshot puts its text on the clipboard.
  var copyText = false
}

/// A settings value the bar writes (`settings.set`).
enum CaptureBarSetting: Equatable {
  case bool(String, Bool)
  case uint(String, UInt32)
  /// nil is JSON null.
  case string(String, String?)

  var key: String {
    switch self {
    case .bool(let k, _), .uint(let k, _), .string(let k, _): return k
    }
  }
}

/// What a key or a click asks of the bar.
enum CaptureBarAction: Equatable {
  case setKind(CaptureKind)
  case toggleKind
  /// `O`: Text, or back to Screenshot from Text.
  case toggleText
  case setMode(OverlayMode)
  /// `Space`: region and window, back and forth (the overlay holds it while
  /// a drag moves the selection).
  case swapRegionWindow
  case lastRegion
  case cycleSize
  case toggleMic
  case chooseMic(String?)
  case toggleSystemAudio
  case togglePointer
  case cycleTimer
  case toggleEdit
  /// `Y`: Copy text on a screenshot.
  case toggleCopyText
  /// `Return`: Record when armed, else confirm what is highlighted.
  case confirm
  case record
  case cancel
  /// Arrow keys on an armed selection, in pixels.
  case nudge(dx: Int, dy: Int)
}

/// What the overlay must do after an action.
enum CaptureBarEffect: Equatable {
  case render
  case persistMode
  case persistSize
  case setting(CaptureBarSetting)
  case disarm
  case confirmHighlighted
  case confirmLastRegion
  case record
  case close
  case nudge(dx: Int, dy: Int)
  /// Video was chosen: warm the recorder.
  case videoChosen
}

/// The bar's state. View state only: the kind and target are remembered by
/// the overlay (UserDefaults), the options are the core's settings.
struct CaptureBarState: Equatable {
  var kind: CaptureKind = .screenshot
  var mode: OverlayMode = .region
  /// Choosing a show scene: only the target controls (decision 8).
  var pick = false
  /// Video with a selection made: the Record button shows (decision 3).
  var armed = false
  /// `E` for this one capture; nil follows the setting.
  var editOverride: Bool?
  var size: CaptureSize = .free
  var options = CaptureBarOptions()
  /// A last region exists to capture again.
  var hasLastRegion = false

  static let timerSteps: [UInt32] = [0, 3, 5, 10]

  var isVideo: Bool { kind == .video && !pick }
  var isText: Bool { kind == .text && !pick }
  var isScreenshot: Bool { kind == .screenshot && !pick }

  /// Whether this capture opens in the editor. Text has no picture to edit.
  var edit: Bool {
    if isText { return false }
    return editOverride ?? (isVideo ? options.openEditorAfterRecording : options.openEditorAfterStill)
  }

  /// The timer for the current kind: the countdown, or the still delay
  /// (Text waits like a screenshot).
  var timerS: UInt32 { isVideo ? options.countdownS : options.stillDelayS }

  /// The pointer for the current kind. Text never draws it.
  var pointer: Bool {
    if isText { return false }
    return isVideo ? options.recordCursor : options.stillCursor
  }

  /// The controls on the bar now. Text keeps the target, Size and Timer;
  /// Pointer, Edit and the video options are hidden. Copy text is
  /// Screenshot's alone.
  var controls: [CaptureBarControl] {
    if pick { return [.region, .window, .display, .lastRegion] }
    var out: [CaptureBarControl] = [.screenshot, .video, .text, .region, .window, .display, .lastRegion, .size]
    if isVideo { out += [.mic, .systemAudio] }
    if isText {
      out.append(.timer)
    } else {
      out += [.pointer, .timer]
      if isScreenshot { out.append(.copyText) }
      out.append(.edit)
    }
    if armed { out.append(.record) }
    return out
  }

  /// Shown but not usable.
  func isEnabled(_ control: CaptureBarControl) -> Bool {
    switch control {
    case .size: return mode == .region
    case .lastRegion: return hasLastRegion
    default: return true
    }
  }

  /// Selected (the accent fill, the one selected look on a float): the kind,
  /// the target, each option that is on, and Timer and Size when not Off or
  /// Free (wave 20261203081857-5). The view draws exactly this.
  func isSelected(_ control: CaptureBarControl) -> Bool {
    switch control {
    case .screenshot: return !isVideo && !isText
    case .video: return isVideo
    case .text: return isText
    case .copyText: return options.copyText
    case .region: return mode == .region
    case .window: return mode == .window
    case .display: return mode == .display
    case .mic: return options.mic
    case .systemAudio: return options.systemAudio
    case .pointer: return pointer
    case .edit: return edit
    case .timer: return timerS > 0
    case .size: return size != .free
    case .lastRegion, .record: return false
    }
  }

  /// The key shown on a control, as its keycap.
  static func key(_ control: CaptureBarControl) -> String {
    switch control {
    case .screenshot, .video: return "V"
    case .text: return "O"
    case .copyText: return "Y"
    case .region: return "R"
    case .window: return "W"
    case .display: return "D"
    case .lastRegion: return "L"
    case .size: return "X"
    case .mic: return "M"
    case .systemAudio: return "A"
    case .pointer: return "P"
    case .timer: return "T"
    case .edit: return "E"
    case .record: return "\u{21A9}"
    }
  }

  /// The overlay's key name (`OverlayController.keyMap`) to an action, or
  /// nil when the key does nothing in this state (it is still taken).
  func action(forKey name: String) -> CaptureBarAction? {
    switch name {
    case "escape": return .cancel
    case "return": return armed ? .record : .confirm
    case "r": return .setMode(.region)
    case "w": return .setMode(.window)
    case "d": return .setMode(.display)
    case "l": return .lastRegion
    case "space": return .swapRegionWindow
    default: break
    }
    if pick { return nil }
    switch name {
    case "v": return .toggleKind
    case "o": return .toggleText
    case "x": return mode == .region ? .cycleSize : nil
    case "p": return isText ? nil : .togglePointer
    case "t": return .cycleTimer
    case "e": return isText ? nil : .toggleEdit
    case "y": return isScreenshot ? .toggleCopyText : nil
    case "m": return isVideo ? .toggleMic : nil
    case "a": return isVideo ? .toggleSystemAudio : nil
    default: break
    }
    guard armed else { return nil }
    switch name {
    case "up": return .nudge(dx: 0, dy: -1)
    case "down": return .nudge(dx: 0, dy: 1)
    case "left": return .nudge(dx: -1, dy: 0)
    case "right": return .nudge(dx: 1, dy: 0)
    case "shift.up": return .nudge(dx: 0, dy: -10)
    case "shift.down": return .nudge(dx: 0, dy: 10)
    case "shift.left": return .nudge(dx: -10, dy: 0)
    case "shift.right": return .nudge(dx: 10, dy: 0)
    default: return nil
    }
  }

  /// A click on a control.
  func action(for control: CaptureBarControl) -> CaptureBarAction? {
    guard controls.contains(control), isEnabled(control) else { return nil }
    switch control {
    case .screenshot: return .setKind(.screenshot)
    case .video: return .setKind(.video)
    case .text: return .setKind(.text)
    case .copyText: return .toggleCopyText
    case .region: return .setMode(.region)
    case .window: return .setMode(.window)
    case .display: return .setMode(.display)
    case .lastRegion: return .lastRegion
    case .size: return .cycleSize
    case .mic: return .toggleMic
    case .systemAudio: return .toggleSystemAudio
    case .pointer: return .togglePointer
    case .timer: return .cycleTimer
    case .edit: return .toggleEdit
    case .record: return .record
    }
  }

  /// Applies an action; returns what the overlay must do.
  mutating func apply(_ action: CaptureBarAction) -> [CaptureBarEffect] {
    switch action {
    case .setKind(let new):
      guard !pick, new != kind else { return [] }
      kind = new
      // A held selection was chosen for the other kind.
      var out: [CaptureBarEffect] = armed ? [.disarm] : []
      armed = false
      if new == .video { out.append(.videoChosen) }
      return out + [.render]
    case .toggleKind:
      return apply(.setKind(kind == .video ? .screenshot : .video))
    case .toggleText:
      return apply(.setKind(kind == .text ? .screenshot : .text))
    case .toggleCopyText:
      guard isScreenshot else { return [] }
      options.copyText.toggle()
      return [.setting(.bool("still_copy_text", options.copyText)), .render]
    case .setMode(let new):
      let wasArmed = armed
      armed = false
      guard new != mode else { return wasArmed ? [.disarm, .render] : [] }
      mode = new
      return (wasArmed ? [.disarm] : []) + [.persistMode, .render]
    case .swapRegionWindow:
      return apply(.setMode(mode == .window ? .region : .window))
    case .lastRegion:
      return hasLastRegion ? [.confirmLastRegion] : []
    case .cycleSize:
      guard !pick else { return [] }
      size = size.next
      return [.persistSize, .render]
    case .toggleMic:
      guard isVideo else { return [] }
      options.mic.toggle()
      return [.setting(.bool("record_mic", options.mic)), .render]
    case .chooseMic(let device):
      options.micDevice = device
      var out: [CaptureBarEffect] = [.setting(.string("record_mic_device", device))]
      if !options.mic {
        options.mic = true
        out.append(.setting(.bool("record_mic", true)))
      }
      return out + [.render]
    case .toggleSystemAudio:
      guard isVideo else { return [] }
      options.systemAudio.toggle()
      return [.setting(.bool("record_system_audio", options.systemAudio)), .render]
    case .togglePointer:
      guard !pick, !isText else { return [] }
      if isVideo {
        options.recordCursor.toggle()
        return [.setting(.bool("record_cursor", options.recordCursor)), .render]
      }
      options.stillCursor.toggle()
      return [.setting(.bool("still_cursor", options.stillCursor)), .render]
    case .cycleTimer:
      guard !pick else { return [] }
      let next = Self.nextTimer(timerS)
      if isVideo {
        options.countdownS = next
        return [.setting(.uint("record_countdown_s", next)), .render]
      }
      options.stillDelayS = next
      return [.setting(.uint("still_delay_s", next)), .render]
    case .toggleEdit:
      guard !pick, !isText else { return [] }
      editOverride = !edit
      return [.render]
    case .confirm:
      return [.confirmHighlighted]
    case .record:
      return armed ? [.record] : []
    case .cancel:
      return [.close]
    case .nudge(let dx, let dy):
      return armed ? [.nudge(dx: dx, dy: dy)] : []
    }
  }

  static func nextTimer(_ current: UInt32) -> UInt32 {
    let steps = timerSteps
    guard let i = steps.firstIndex(of: current) else { return steps[1] }
    return steps[(i + 1) % steps.count]
  }

  static func timerLabel(_ seconds: UInt32) -> String { seconds == 0 ? "Off" : "\(seconds) s" }

  /// The line under the bar: what the mouse does now.
  func hint(problem: String? = nil) -> String {
    if armed {
      return mode == .region
        ? "Press Return to record. Drag a handle to resize, drag inside to move, or drag again to replace. Arrows nudge."
        : "Press Return to record, or click another \(mode == .window ? "window" : "display")."
    }
    switch mode {
    case .region:
      if let pixels = size.pixels, !pick {
        let what = isVideo ? "to choose it for recording" : isText ? "to copy its text" : "to capture"
        return "Click to place the \(Int(pixels.width)) \u{00D7} \(Int(pixels.height)) frame \(what)."
      }
      let lead =
        pick
        ? "Drag the area for this scene."
        : isVideo ? "Drag the area to record." : isText ? "Drag over the text to copy it." : "Drag to select."
      let lock = size.ratio != nil && !pick ? " Keeps \(size.rawValue)." : ""
      return lead + lock + " Hold Space to move, Shift to lock an axis, Option to grow from the centre."
    case .window:
      if let problem { return problem }
      return pick
        ? "Click the window for this scene, or press Return."
        : isVideo
          ? "Click the window to record, or press Return."
          : isText ? "Click a window to copy its text, or press Return." : "Click a window, or press Return."
    case .display:
      return pick
        ? "Click the display for this scene, or press Return."
        : isVideo
          ? "Click the display to record, or press Return."
          : isText ? "Click a display to copy its text, or press Return." : "Click a display, or press Return."
    }
  }
}

/// Which kind the overlay opens in (decision 11: the last one used, or what
/// the shortcut that opened it says; `shortcut_text_open` opens in Text,
/// wave 20261203081857).
enum CaptureOpenKind: Equatable {
  case remembered
  case screenshot
  case video
  case text

  func resolve(remembered last: CaptureKind) -> CaptureKind {
    switch self {
    // A stored Text (never written, but an old file could hold anything)
    // opens as Screenshot.
    case .remembered: return last == .text ? .screenshot : last
    case .screenshot: return .screenshot
    case .video: return .video
    case .text: return .text
    }
  }
}

/// The words for a text capture's result (wave 20261203081857): the Text
/// kind's confirmation float and the thumbnail's status line.
enum TextCaptureWording {
  /// "1 line" or "4 lines".
  static func lines(_ n: Int) -> String { n == 1 ? "1 line" : "\(n) lines" }

  /// The confirmation float after a Text capture or the thumbnail's Copy
  /// text: "Copied 4 lines", "No text found", or, when the clipboard could
  /// not be written, "Found 4 lines, not copied".
  static func result(lines n: Int, copied: Bool) -> String {
    if n <= 0 { return "No text found" }
    return copied ? "Copied \(lines(n))" : "Found \(lines(n)), not copied"
  }

  /// The thumbnail's status line after the picture's size: what reached the
  /// clipboard. `textLines` nil: text was not asked for; 0: none was found,
  /// so the clipboard setting applied to the picture as usual.
  static func status(copied: Bool, textLines: Int?) -> [String] {
    guard let n = textLines else { return copied ? ["copied"] : [] }
    if n == 0 { return copied ? ["no text found", "picture copied"] : ["no text found"] }
    return ["copied \(lines(n)) of text"]
  }

  /// The number of lines in a reply: its `lines`, or the non-empty lines of
  /// its text when an older reply has none.
  static func count(lines: Int?, text: String) -> Int {
    if let lines { return lines }
    return text.split(whereSeparator: \.isNewline).filter { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.count
  }

  /// A failure, short enough for the float.
  static func failure(code: String, message: String) -> String {
    switch code {
    case "unsupported", "unknown_op": return "Text recognition is not available on this Mac"
    case "permission_denied": return "Screen Recording is not allowed"
    case "not_found": return "Nothing to read: \(message)"
    default: return "Could not read text: \(message)"
    }
  }
}

// MARK: - Selection geometry

/// A resize handle of an armed region.
enum SelectionHandle: CaseIterable {
  case bottomLeft, bottom, bottomRight, right, topRight, top, topLeft, left
}

/// Selection geometry in view points (y up, as AppKit's views). Pixel sizes
/// are the display's pixels: `scale` points to pixels.
enum SelectionGeometry {
  /// The rectangle from `anchor` to `current`. With `ratio` (width over
  /// height) it keeps that ratio, growing to the larger of the two spans;
  /// with `fromCentre` the anchor is the centre (Option).
  static func drag(anchor: CGPoint, current: CGPoint, ratio: CGFloat?, fromCentre: Bool) -> CGRect {
    var w = abs(current.x - anchor.x)
    var h = abs(current.y - anchor.y)
    if let ratio, ratio > 0 {
      if h == 0 || w / max(h, 0.0001) > ratio { h = w / ratio } else { w = h * ratio }
    }
    if fromCentre {
      return CGRect(x: anchor.x - w, y: anchor.y - h, width: w * 2, height: h * 2)
    }
    let x = current.x >= anchor.x ? anchor.x : anchor.x - w
    let y = current.y >= anchor.y ? anchor.y : anchor.y - h
    return CGRect(x: x, y: y, width: w, height: h)
  }

  /// A frame of `pixels` output pixels centred on `centre`, kept inside
  /// `bounds` and snapped to whole pixels. Larger than the display: the
  /// display (it cannot be captured bigger than it is).
  static func fixed(pixels: CGSize, scale: CGFloat, centre: CGPoint, in bounds: CGRect) -> CGRect {
    let s = max(scale, 1)
    let w = min(pixels.width / s, bounds.width)
    let h = min(pixels.height / s, bounds.height)
    var x = centre.x - w / 2
    var y = centre.y - h / 2
    x = min(max(x, bounds.minX), bounds.maxX - w)
    y = min(max(y, bounds.minY), bounds.maxY - h)
    return snap(CGRect(x: x, y: y, width: w, height: h), scale: s)
  }

  /// `rect` with `handle` dragged to `point`. With a ratio, a corner keeps
  /// it from the opposite corner and an edge grows the other side about the
  /// middle; with `fromCentre` the rectangle grows about its centre.
  static func resize(
    _ rect: CGRect, handle: SelectionHandle, to point: CGPoint, ratio: CGFloat?, fromCentre: Bool
  ) -> CGRect {
    let c = CGPoint(x: rect.midX, y: rect.midY)
    switch handle {
    case .bottomLeft, .bottomRight, .topLeft, .topRight:
      if fromCentre { return drag(anchor: c, current: point, ratio: ratio, fromCentre: true) }
      let opposite: CGPoint
      switch handle {
      case .bottomLeft: opposite = CGPoint(x: rect.maxX, y: rect.maxY)
      case .bottomRight: opposite = CGPoint(x: rect.minX, y: rect.maxY)
      case .topLeft: opposite = CGPoint(x: rect.maxX, y: rect.minY)
      default: opposite = CGPoint(x: rect.minX, y: rect.minY)
      }
      return drag(anchor: opposite, current: point, ratio: ratio, fromCentre: false)
    case .left, .right:
      let fixedX = handle == .right ? rect.minX : rect.maxX
      let w = fromCentre ? abs(point.x - c.x) * 2 : abs(point.x - fixedX)
      let h = ratio.map { w / $0 } ?? rect.height
      let x = fromCentre ? c.x - w / 2 : (point.x >= fixedX ? fixedX : fixedX - w)
      return CGRect(x: x, y: c.y - h / 2, width: w, height: h)
    case .top, .bottom:
      let fixedY = handle == .top ? rect.minY : rect.maxY
      let h = max(fromCentre ? abs(point.y - c.y) * 2 : abs(point.y - fixedY), 0)
      let w = ratio.map { h * $0 } ?? rect.width
      let y = fromCentre ? c.y - h / 2 : (point.y >= fixedY ? fixedY : fixedY - h)
      return CGRect(x: c.x - w / 2, y: y, width: w, height: h)
    }
  }

  /// `rect` moved by whole pixels (`dy` down is positive, as keys read),
  /// kept inside `bounds`.
  static func nudge(_ rect: CGRect, dx: Int, dy: Int, scale: CGFloat, in bounds: CGRect) -> CGRect {
    let s = max(scale, 1)
    return clampMove(rect.offsetBy(dx: CGFloat(dx) / s, dy: -CGFloat(dy) / s), in: bounds)
  }

  /// `rect` moved back inside `bounds` without changing its size (or cut to
  /// it when larger).
  static func clampMove(_ rect: CGRect, in bounds: CGRect) -> CGRect {
    let w = min(rect.width, bounds.width)
    let h = min(rect.height, bounds.height)
    let x = min(max(rect.minX, bounds.minX), bounds.maxX - w)
    let y = min(max(rect.minY, bounds.minY), bounds.maxY - h)
    return CGRect(x: x, y: y, width: w, height: h)
  }

  static func snap(_ rect: CGRect, scale: CGFloat) -> CGRect {
    func s(_ v: CGFloat) -> CGFloat { (v * scale).rounded() / scale }
    let minX = s(rect.minX)
    let minY = s(rect.minY)
    return CGRect(x: minX, y: minY, width: s(rect.maxX) - minX, height: s(rect.maxY) - minY)
  }

  /// Where each handle is drawn: a square of `side` centred on the corner or
  /// the middle of the edge.
  static func handles(of rect: CGRect, side: CGFloat) -> [(SelectionHandle, CGRect)] {
    SelectionHandle.allCases.map { handle in
      let p: CGPoint
      switch handle {
      case .bottomLeft: p = CGPoint(x: rect.minX, y: rect.minY)
      case .bottom: p = CGPoint(x: rect.midX, y: rect.minY)
      case .bottomRight: p = CGPoint(x: rect.maxX, y: rect.minY)
      case .right: p = CGPoint(x: rect.maxX, y: rect.midY)
      case .topRight: p = CGPoint(x: rect.maxX, y: rect.maxY)
      case .top: p = CGPoint(x: rect.midX, y: rect.maxY)
      case .topLeft: p = CGPoint(x: rect.minX, y: rect.maxY)
      case .left: p = CGPoint(x: rect.minX, y: rect.midY)
      }
      return (handle, CGRect(x: p.x - side / 2, y: p.y - side / 2, width: side, height: side))
    }
  }

  /// The handle under `point`, with `slop` points of grace around each.
  static func handle(at point: CGPoint, of rect: CGRect, side: CGFloat, slop: CGFloat) -> SelectionHandle? {
    handles(of: rect, side: side).first { $0.1.insetBy(dx: -slop, dy: -slop).contains(point) }?.0
  }
}
