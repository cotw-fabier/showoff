import CoreGraphics
import Foundation

// Live annotation (wave 20261201065826, docs/notes/WAVE_20261201065826.md):
// the wire types Swift reads and sends, and every decision with no window in
// it (primitive -> path, window transforms and clips, the fade, the drawing
// keys, prediction, the laser trail, the lens rectangle, the toolbar's
// place). Foundation and CoreGraphics only, so `RunnerTests` compiles this
// file on its own.
//
// Coordinates are the contract's **global points**: CoreGraphics' global
// space, origin top-left of the main display, y down (as `CaptureTarget`
// rects). The overlay's layer trees are flipped so they paint in that space
// directly (`LiveLogic.worldPosition`).

// MARK: - Wire types

/// `#rrggbb` or `#rrggbbaa` on the wire; components 0...1 here.
struct LiveColor: Codable, Equatable, Hashable {
  var r: Double
  var g: Double
  var b: Double
  var a: Double

  init(r: Double, g: Double, b: Double, a: Double = 1) {
    self.r = r
    self.g = g
    self.b = b
    self.a = a
  }

  init?(hex: String) {
    var s = hex.trimmingCharacters(in: .whitespaces)
    if s.hasPrefix("#") { s.removeFirst() }
    guard s.count == 6 || s.count == 8, let value = UInt64(s, radix: 16) else { return nil }
    let full = s.count == 6 ? (value << 8) | 0xff : value
    r = Double((full >> 24) & 0xff) / 255
    g = Double((full >> 16) & 0xff) / 255
    b = Double((full >> 8) & 0xff) / 255
    a = Double(full & 0xff) / 255
  }

  /// `#rrggbbaa`, lower case.
  var hex: String {
    func byte(_ v: Double) -> String { String(format: "%02x", Int((min(max(v, 0), 1) * 255).rounded())) }
    return "#" + byte(r) + byte(g) + byte(b) + byte(a)
  }

  var cgColor: CGColor { CGColor(srgbRed: r, green: g, blue: b, alpha: a) }

  func with(alpha: Double) -> LiveColor { LiveColor(r: r, g: g, b: b, a: alpha) }

  init(from decoder: Decoder) throws {
    let text = try decoder.singleValueContainer().decode(String.self)
    guard let color = LiveColor(hex: text) else {
      throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "bad colour \(text)"))
    }
    self = color
  }

  func encode(to encoder: Encoder) throws {
    var c = encoder.singleValueContainer()
    try c.encode(hex)
  }
}

struct LivePoint: Codable, Equatable {
  var x: Double
  var y: Double

  init(x: Double, y: Double) {
    self.x = x
    self.y = y
  }

  init(_ p: CGPoint) {
    x = p.x
    y = p.y
  }

  var cg: CGPoint { CGPoint(x: x, y: y) }
}

/// A rectangle in global points. The annotation model writes `{x,y,w,h}`
/// (`Prim` rects), `LiveGeometry` clips write `{x,y,width,height}`; both read.
struct LiveRect: Codable, Equatable {
  var x: Double
  var y: Double
  var w: Double
  var h: Double

  init(_ r: CGRect) {
    x = r.minX
    y = r.minY
    w = r.width
    h = r.height
  }

  var cg: CGRect { CGRect(x: x, y: y, width: w, height: h) }

  private enum Key: String, CodingKey { case x, y, w, h, width, height }

  init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: Key.self)
    x = try c.decode(Double.self, forKey: .x)
    y = try c.decode(Double.self, forKey: .y)
    w = try c.decodeIfPresent(Double.self, forKey: .w) ?? c.decode(Double.self, forKey: .width)
    h = try c.decodeIfPresent(Double.self, forKey: .h) ?? c.decode(Double.self, forKey: .height)
  }

  func encode(to encoder: Encoder) throws {
    var c = encoder.container(keyedBy: Key.self)
    try c.encode(x, forKey: .x)
    try c.encode(y, forKey: .y)
    try c.encode(w, forKey: .w)
    try c.encode(h, forKey: .h)
  }
}

struct LiveStroke: Codable, Equatable {
  var color: LiveColor
  var width: Double
}

/// A spotlight matte's hole.
struct LiveHole: Codable, Equatable {
  var rect: LiveRect
  /// "rect" | "ellipse"
  var shape: String?
  var cornerRadius: Double?
}

/// One display-list primitive (`showoff-annot::outline`, samples in
/// `rust/crates/showoff-annot/tests/samples/prims.json`), in global points.
/// Colours already carry the object's opacity.
enum LivePrim: Decodable, Equatable {
  /// A filled polygon, non-zero winding, with an optional outline (the
  /// callout bubble). `translucent`: highlight, shown as a see-through fill
  /// (no multiply across windows).
  case polygon(points: [CGPoint], fill: LiveColor, translucent: Bool, stroke: LiveStroke?)
  /// A rectangle (rounded when `cornerRadius` > 0): rectangles, text plates.
  case rect(rect: CGRect, cornerRadius: Double, fill: LiveColor?, stroke: LiveStroke?)
  case ellipse(rect: CGRect, fill: LiveColor?, stroke: LiveStroke?)
  /// `font` "regular" | "bold"; `align` "left" | "center"; `wrap`: wrap
  /// between words at `rect`'s width, else break at `\n` only (the width is
  /// an estimate). The first baseline is `0.96875 x size` below the top,
  /// lines `1.21 x size` apart.
  case text(rect: CGRect, text: String, font: String?, size: Double, color: LiveColor, align: String?, wrap: Bool)
  /// Everything dimmed by `dim` except the holes.
  case matte(dim: Double, holes: [LiveHole])
  /// The laser's head.
  case dot(center: CGPoint, radius: Double, color: LiveColor, glow: Bool)
  /// A kind this build does not know; skipped.
  case unknown(String)

  private enum Key: String, CodingKey {
    case kind, points, fill, blend, rect, stroke, text, font, size, color, align, dim, holes, center, radius, glow
    case cornerRadius, wrap
  }

  init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: Key.self)
    let kind = try c.decode(String.self, forKey: .kind)
    switch kind {
    case "polygon":
      let raw = try c.decode([[Double]].self, forKey: .points)
      let points = raw.compactMap { $0.count >= 2 ? CGPoint(x: $0[0], y: $0[1]) : nil }
      let blend = try c.decodeIfPresent(String.self, forKey: .blend)
      self = .polygon(
        points: points, fill: try c.decode(LiveColor.self, forKey: .fill), translucent: blend == "translucent",
        stroke: try c.decodeIfPresent(LiveStroke.self, forKey: .stroke))
    case "rect":
      self = .rect(
        rect: try c.decode(LiveRect.self, forKey: .rect).cg,
        cornerRadius: try c.decodeIfPresent(Double.self, forKey: .cornerRadius) ?? 0,
        fill: try c.decodeIfPresent(LiveColor.self, forKey: .fill),
        stroke: try c.decodeIfPresent(LiveStroke.self, forKey: .stroke))
    case "ellipse":
      self = .ellipse(
        rect: try c.decode(LiveRect.self, forKey: .rect).cg, fill: try c.decodeIfPresent(LiveColor.self, forKey: .fill),
        stroke: try c.decodeIfPresent(LiveStroke.self, forKey: .stroke))
    case "text":
      self = .text(
        rect: try c.decode(LiveRect.self, forKey: .rect).cg, text: try c.decode(String.self, forKey: .text),
        font: try? c.decodeIfPresent(String.self, forKey: .font),
        size: try c.decodeIfPresent(Double.self, forKey: .size) ?? 24,
        color: try c.decodeIfPresent(LiveColor.self, forKey: .color) ?? LiveColor(r: 1, g: 0.23, b: 0.19),
        align: try c.decodeIfPresent(String.self, forKey: .align),
        wrap: try c.decodeIfPresent(Bool.self, forKey: .wrap) ?? false)
    case "matte":
      self = .matte(
        dim: try c.decodeIfPresent(Double.self, forKey: .dim) ?? 0.6,
        holes: try c.decodeIfPresent([LiveHole].self, forKey: .holes) ?? [])
    case "dot":
      self = .dot(
        center: try c.decode(LivePoint.self, forKey: .center).cg, radius: try c.decode(Double.self, forKey: .radius),
        color: try c.decode(LiveColor.self, forKey: .color),
        glow: try c.decodeIfPresent(Bool.self, forKey: .glow) ?? false)
    default:
      self = .unknown(kind)
    }
  }
}

/// `{window}` or `{display}`.
struct LiveOwner: Codable, Equatable {
  var window: UInt32?
  var display: UInt32?
}

/// A fading object: opaque for `holdMs` from `startMs`, then fading out
/// over `outMs`. `startMs` is on the core's monotonic clock, comparable only
/// with other `startMs` values (`LiveLogic.fadeOffset` maps it to ours).
struct LiveFade: Codable, Equatable {
  var startMs: UInt64
  var holdMs: UInt64
  var outMs: UInt64
}

struct LiveSceneObject: Decodable, Equatable {
  let id: UInt64
  var owner: LiveOwner?
  var prims: [LivePrim]
  var fade: LiveFade?
}

/// `live.scene`: the whole document as display lists, back to front.
struct LiveScene: Decodable, Equatable {
  var objects: [LiveSceneObject]
  var selection: [UInt64]?

  static let empty = LiveScene(objects: [], selection: [])
}

struct LiveWindowGeometry: Decodable, Equatable {
  let window: UInt32
  /// Offset of the window from where its objects were drawn.
  var dx: Double
  var dy: Double
  var visible: Bool
  /// The window's visible parts now, not covered by windows in front
  /// (global points). Empty: nothing of it shows.
  var clip: [LiveRect]?
}

/// `live.geometry`.
struct LiveGeometry: Decodable, Equatable {
  var windows: [LiveWindowGeometry]
}

/// `LiveState`. Only `state` is required here, so a field the core leaves
/// out degrades the toolbar instead of dropping events.
struct LiveState: Codable, Equatable {
  /// "drawing" | "pointing"
  var state: String
  var tool: String?
  var color: String?
  var width: Double?
  var fade: Bool?
  /// "none" | "laser" | "spotlight" | "lens"
  var pointer: String?
  var objects: UInt32?
  var canUndo: Bool?
  var canRedo: Bool?
  /// A recording or show keeps the strokes (and wants `live.pointer`).
  var recording: Bool?
  var hotkeysFailed: [String]?
  /// The text or callout being typed into.
  var editingText: UInt64?

  var isDrawing: Bool { state == "drawing" }
  var pointerTool: String { pointer ?? "none" }
}

// MARK: Requests

struct LiveStartRequest: Encodable {
  var mode: String?
  var pointer: String?
}

struct LiveModeRequest: Encodable {
  let mode: String
}

/// `live.tool`: any subset.
struct LiveToolRequest: Encodable {
  var tool: String?
  var color: String?
  var width: Double?
  var fade: Bool?
  var pointer: String?
}

struct LiveGestureRequest: Encodable {
  /// "begin" | "move" | "end" | "cancel"
  let phase: String
  let point: LivePoint
  let hostNs: UInt64
  var shift: Bool?
  var alt: Bool?
}

struct LiveGestureReply: Decodable {
  var state: LiveState?
  var sceneChanged: Bool?
}

/// The annot commands Swift sends through `live.annot`, in global points.
/// Selection is Swift's (with `live.hit_test`); there is no select command.
enum LiveCommand: Encodable, Equatable {
  case move(id: UInt64, dx: Double, dy: Double)
  case remove(UInt64)
  /// New text for a text or callout (`live.annot`'s live-only command: the
  /// core keeps the rest of the shape, one undo step, blank text removes
  /// the object, the typing ends).
  case setText(id: UInt64, text: String)
  /// Opens an existing text or callout for typing again (a click on it with
  /// select, or `Return` on the selection); ends with `setText`.
  case editText(UInt64)

  private enum Key: String, CodingKey { case kind, id, dx, dy, text }

  func encode(to encoder: Encoder) throws {
    var c = encoder.container(keyedBy: Key.self)
    switch self {
    case .move(let id, let dx, let dy):
      try c.encode("move", forKey: .kind)
      try c.encode(id, forKey: .id)
      try c.encode(dx, forKey: .dx)
      try c.encode(dy, forKey: .dy)
    case .remove(let id):
      try c.encode("remove", forKey: .kind)
      try c.encode(id, forKey: .id)
    case .setText(let id, let text):
      try c.encode("set_text", forKey: .kind)
      try c.encode(id, forKey: .id)
      try c.encode(text, forKey: .text)
    case .editText(let id):
      try c.encode("edit_text", forKey: .kind)
      try c.encode(id, forKey: .id)
    }
  }
}

struct LiveAnnotRequest: Encodable {
  let command: LiveCommand
  /// Calls carrying the same number, one after another, are one undo step.
  var gesture: UInt64?
}

struct LiveHitTestRequest: Encodable {
  let point: LivePoint
  let tolerance: Double
}

/// Topmost first.
struct LiveHitTestReply: Decodable {
  let ids: [UInt64]
}

struct LiveAnnotReply: Decodable {
  var state: LiveState?
  var touched: [UInt64]?
}

struct LivePointerRequest: Encodable {
  let point: LivePoint
  let hostNs: UInt64
}

struct LiveLensRequest: Encodable {
  let on: Bool
  var display: UInt32?
  var token: Int64?
}

struct LiveLensReply: Decodable {
  let token: Int64
  var width: Int?
  var height: Int?
}

// MARK: - Logic

/// What a drawing-mode key does.
enum LiveKeyAction: Equatable {
  case tool(String)
  case pointer(String)
  case toggleFade
  case color(Int)
  case widthStep(Int)
  case undo
  case redo
  case deleteSelection
  case editSelection
  case clear
  case escape
}

enum LiveLogic {
  // MARK: Keys

  /// The drawing-mode keys (decision 3): name (the hotkey id's suffix),
  /// accelerator (`showoff-hotkey`'s syntax) and action.
  static let keyMap: [(name: String, accelerator: String, action: LiveKeyAction)] = [
    ("v", "KeyV", .tool("select")),
    ("a", "KeyA", .tool("arrow")),
    ("l", "KeyL", .tool("line")),
    ("r", "KeyR", .tool("rectangle")),
    ("o", "KeyO", .tool("ellipse")),
    ("shift.p", "shift+KeyP", .tool("pen")),
    ("t", "KeyT", .tool("text")),
    ("shift.c", "shift+KeyC", .tool("callout")),
    ("n", "KeyN", .tool("step")),
    ("h", "KeyH", .tool("highlight")),
    ("s", "KeyS", .tool("spotlight")),
    ("q", "KeyQ", .pointer("laser")),
    ("g", "KeyG", .pointer("spotlight")),
    ("z", "KeyZ", .pointer("lens")),
    ("f", "KeyF", .toggleFade),
    ("1", "Digit1", .color(0)),
    ("2", "Digit2", .color(1)),
    ("3", "Digit3", .color(2)),
    ("4", "Digit4", .color(3)),
    ("5", "Digit5", .color(4)),
    ("6", "Digit6", .color(5)),
    ("bracketleft", "BracketLeft", .widthStep(-1)),
    ("bracketright", "BracketRight", .widthStep(1)),
    ("cmd.z", "cmd+KeyZ", .undo),
    ("shift.cmd.z", "shift+cmd+KeyZ", .redo),
    ("backspace", "Backspace", .deleteSelection),
    ("delete", "Delete", .deleteSelection),
    ("c", "KeyC", .clear),
    ("return", "Enter", .editSelection),
    ("escape", "Escape", .escape),
  ]

  static func action(forKey name: String) -> LiveKeyAction? {
    keyMap.first { $0.name == name }?.action
  }

  /// The swallowed keys (the rest of the plain keyboard, so typing does not
  /// reach the app underneath) minus anything the key map already holds.
  static func withoutMapped(_ swallowed: [(name: String, accelerator: String)]) -> [(name: String, accelerator: String)]
  {
    let mapped = Set(keyMap.map { $0.accelerator.lowercased() })
    return swallowed.filter { !mapped.contains($0.accelerator.lowercased()) }
  }

  /// The toolbar's tools, in order, with their key labels.
  static let tools: [(tool: String, key: String, label: String, symbol: String)] = [
    ("select", "V", "Select", "cursorarrow"),
    ("arrow", "A", "Arrow", "arrow.up.right"),
    ("line", "L", "Line", "line.diagonal"),
    ("rectangle", "R", "Rectangle", "rectangle"),
    ("ellipse", "O", "Ellipse", "circle"),
    ("pen", "\u{21E7}P", "Pen", "scribble"),
    ("text", "T", "Text", "textformat"),
    ("callout", "\u{21E7}C", "Callout", "bubble.left"),
    ("step", "N", "Step number", "1.circle"),
    ("highlight", "H", "Highlight", "highlighter"),
    ("spotlight", "S", "Spotlight", "circle.dashed.inset.filled"),
  ]

  /// Colours `1`–`6`.
  static let palette: [String] = ["#ff3b30ff", "#ff9f0aff", "#ffe600ff", "#30d158ff", "#0a84ffff", "#ffffffff"]

  /// Widths `[` / `]` step through (the editor's).
  static let widths: [Double] = [2, 4, 6, 10, 16]

  static func steppedWidth(_ current: Double, by step: Int) -> Double {
    if step > 0 { return widths.first { $0 > current + 0.01 } ?? widths.last! }
    if step < 0 { return widths.last { $0 < current - 0.01 } ?? widths.first! }
    return current
  }

  /// `Esc`: deselect first, then click-through.
  enum EscapeAction: Equatable { case deselect, pointing }

  static func escapeAction(selection: [UInt64]) -> EscapeAction {
    selection.isEmpty ? .pointing : .deselect
  }

  /// A pointer tool key toggles it.
  static func toggledPointer(current: String, pressed: String) -> String {
    current == pressed ? "none" : pressed
  }

  // MARK: Space

  /// The union of the displays' frames (global points).
  static func desktop(_ displays: [CGRect]) -> CGRect {
    displays.reduce(CGRect.null) { $0.union($1) }
  }

  /// Where a layer whose bounds are `desktop` (so its own coordinates are
  /// global points) sits in a flipped panel covering `display`.
  static func worldPosition(desktop: CGRect, display: CGRect) -> CGPoint {
    CGPoint(x: desktop.minX - display.minX, y: desktop.minY - display.minY)
  }

  /// Global points from an AppKit screen point (origin bottom-left of the
  /// primary screen, y up).
  static func global(fromAppKit point: CGPoint, primaryHeight: CGFloat) -> CGPoint {
    CGPoint(x: point.x, y: primaryHeight - point.y)
  }

  /// An AppKit rect (in a panel covering `displayAppKit`) for a global rect.
  static func panelLocal(_ rect: CGRect, displayGlobal: CGRect) -> CGRect {
    CGRect(
      x: rect.minX - displayGlobal.minX, y: displayGlobal.maxY - rect.maxY, width: rect.width, height: rect.height)
  }

  /// Host time (mach continuous-free uptime, ns) of an `NSEvent.timestamp`.
  static func hostNs(eventTimestamp seconds: TimeInterval) -> UInt64 {
    UInt64(max(seconds, 0) * 1_000_000_000)
  }

  // MARK: Window follow

  /// The transform of a window's group: its offset from where its objects
  /// were drawn.
  static func groupTransform(_ g: LiveWindowGeometry) -> CGAffineTransform {
    CGAffineTransform(translationX: g.dx, y: g.dy)
  }

  /// The group's mask in the group's own (untransformed) space: the visible
  /// region is where the window is now, so it is moved back by the offset.
  /// Nil (no mask) when no clip is reported **or the clip is empty**: the
  /// first real core reported `visible:true, clip:[]` for a frontmost window
  /// (ShowOff's own full-screen overlay counted as covering it), and hiding
  /// every drawing is worse than drawing over a covered window. A hidden
  /// window is `visible:false` anyway.
  static func maskRects(_ g: LiveWindowGeometry) -> [CGRect]? {
    guard let clip = g.clip, !clip.isEmpty else { return nil }
    return clip.map { $0.cg.offsetBy(dx: -g.dx, dy: -g.dy) }
  }

  /// The group key of an object: the window that owns it, else the base.
  static func group(of object: LiveSceneObject) -> UInt32? {
    object.owner?.window
  }

  // MARK: Primitives

  /// The path a primitive fills (polygon, ellipse, dot, matte) or strokes
  /// (an ellipse with only a stroke), in global points. Text has none.
  /// `desktop` bounds the matte.
  static func path(for prim: LivePrim, desktop: CGRect) -> CGPath? {
    switch prim {
    case .polygon(let points, _, _, _):
      guard points.count >= 3 else { return nil }
      let p = CGMutablePath()
      p.addLines(between: points)
      p.closeSubpath()
      return p
    case .rect(let rect, let cornerRadius, _, _):
      let r = rect.standardized
      let radius = min(max(cornerRadius, 0), min(r.width, r.height) / 2)
      return CGPath(roundedRect: r, cornerWidth: radius, cornerHeight: radius, transform: nil)
    case .ellipse(let rect, _, _):
      return CGPath(ellipseIn: rect, transform: nil)
    case .dot(let center, let radius, _, _):
      return CGPath(
        ellipseIn: CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2),
        transform: nil)
    case .matte(_, let holes):
      let p = CGMutablePath()
      p.addRect(desktop)
      for hole in holes {
        let r = hole.rect.cg.standardized
        if hole.shape == "ellipse" {
          p.addEllipse(in: r)
        } else {
          let radius = min(max(hole.cornerRadius ?? 0, 0), min(r.width, r.height) / 2)
          p.addPath(CGPath(roundedRect: r, cornerWidth: radius, cornerHeight: radius, transform: nil))
        }
      }
      return p
    case .text, .unknown:
      return nil
    }
  }

  /// The fill rule a primitive's path is meant for.
  static func usesEvenOdd(_ prim: LivePrim) -> Bool {
    if case .matte = prim { return true }
    return false
  }

  /// A translucent (highlight) fill: the colour's own alpha when the core
  /// set one, else 40 %.
  static func translucentFill(_ color: LiveColor) -> LiveColor {
    color.a < 0.999 ? color : color.with(alpha: 0.4)
  }

  /// The area a primitive covers (for the selection frame). Mattes cover
  /// their holes for this purpose.
  static func bounds(of prim: LivePrim) -> CGRect? {
    switch prim {
    case .polygon(let points, _, _, let stroke):
      guard let first = points.first else { return nil }
      let box = points.dropFirst().reduce(CGRect(origin: first, size: .zero)) {
        $0.union(CGRect(origin: $1, size: .zero))
      }
      let half = (stroke?.width ?? 0) / 2
      return box.insetBy(dx: -half, dy: -half)
    case .rect(let rect, _, _, let stroke), .ellipse(let rect, _, let stroke):
      let half = (stroke?.width ?? 0) / 2
      return rect.standardized.insetBy(dx: -half, dy: -half)
    case .text(let rect, _, _, _, _, _, _):
      return rect.standardized
    case .matte(_, let holes):
      return holes.reduce(CGRect.null) { $0.union($1.rect.cg.standardized) }.nilIfNull
    case .dot(let center, let radius, _, let glow):
      let r = glow ? radius * 2 : radius
      return CGRect(x: center.x - r, y: center.y - r, width: r * 2, height: r * 2)
    case .unknown:
      return nil
    }
  }

  static func bounds(of prims: [LivePrim]) -> CGRect? {
    prims.compactMap(bounds(of:)).reduce(CGRect.null) { $0.union($1) }.nilIfNull
  }

  /// The text primitive of an object (where its editing field goes).
  static func textRect(of object: LiveSceneObject) -> (rect: CGRect, text: String, size: Double, color: LiveColor)? {
    for prim in object.prims {
      if case .text(let rect, let text, _, let size, let color, _, _) = prim { return (rect, text, size, color) }
    }
    return nil
  }

  /// The layer frame of a text primitive: a wrapped text keeps its box; an
  /// unwrapped one only estimates its width, so the frame grows (to the
  /// right when left aligned, both ways when centred) and nothing is cut.
  static func textFrame(rect: CGRect, size: Double, align: String?, wrap: Bool) -> CGRect {
    let r = rect.standardized
    let height = max(r.height, size * 1.21) + size * 0.3
    guard !wrap else { return CGRect(x: r.minX, y: r.minY, width: r.width, height: height) }
    let width = r.width * 1.5 + size * 2
    let x = align == "center" ? r.midX - width / 2 : r.minX
    return CGRect(x: x, y: r.minY, width: width, height: height)
  }

  /// The laser head's glow: a disc of twice the radius at 0.3 of the
  /// colour's alpha (what the recording draws).
  static func glowDisc(center: CGPoint, radius: Double) -> CGRect {
    CGRect(x: center.x - radius * 2, y: center.y - radius * 2, width: radius * 4, height: radius * 4)
  }

  // MARK: Fade

  /// Swift's monotonic clock for fades, in ms.
  static func localClockMs() -> Double {
    ProcessInfo.processInfo.systemUptime * 1000
  }

  /// The core's fade clock is only comparable with itself, so Swift keeps
  /// the smallest (receipt - start) it has seen: an object seen at once
  /// gives the true offset, one first seen later (a fresh panel) cannot
  /// push it later.
  static func fadeOffset(current: Double?, startMs: UInt64, receivedMs: Double) -> Double {
    min(current ?? .infinity, receivedMs - Double(startMs))
  }

  /// Now on the core's fade clock.
  static func coreFadeNow(localMs: Double, offset: Double) -> UInt64 {
    UInt64(max(localMs - offset, 0))
  }

  /// The opacity now, and the animation still to run: wait `delay`
  /// seconds, then go from `opacity` to 0 over `duration` seconds.
  static func fadeTiming(_ fade: LiveFade, nowMs: UInt64) -> (opacity: Double, delay: Double, duration: Double) {
    let fadeStart = fade.startMs + fade.holdMs
    let end = fadeStart + fade.outMs
    if nowMs < fadeStart {
      return (1, Double(fadeStart - nowMs) / 1000, Double(fade.outMs) / 1000)
    }
    if nowMs >= end || fade.outMs == 0 { return (0, 0, 0) }
    let left = end - nowMs
    return (Double(left) / Double(fade.outMs), 0, Double(left) / 1000)
  }

  // MARK: Prediction

  /// What Swift draws at once while the pointer is down, before the core's
  /// primitives arrive: a stroked path in global points, or nil for tools
  /// that draw nothing while dragging (select, text, step).
  static func predictionPath(tool: String, points: [CGPoint]) -> CGPath? {
    guard let first = points.first, let last = points.last else { return nil }
    let box = CGRect(
      x: min(first.x, last.x), y: min(first.y, last.y), width: abs(last.x - first.x), height: abs(last.y - first.y))
    switch tool {
    case "pen":
      let p = CGMutablePath()
      if points.count == 1 {
        p.move(to: first)
        p.addLine(to: CGPoint(x: first.x + 0.01, y: first.y))
      } else {
        p.addLines(between: points)
      }
      return p
    case "line", "arrow":
      let p = CGMutablePath()
      p.move(to: first)
      p.addLine(to: last)
      return p
    case "rectangle", "highlight", "spotlight", "callout":
      return CGPath(rect: box, transform: nil)
    case "ellipse":
      return CGPath(ellipseIn: box, transform: nil)
    default:
      return nil
    }
  }

  /// The prediction's style: (fill instead of stroke, alpha multiplier).
  static func predictionStyle(tool: String) -> (filled: Bool, alpha: Double, dashed: Bool) {
    switch tool {
    case "highlight": return (true, 0.4, false)
    case "spotlight": return (false, 1, true)
    default: return (false, 1, false)
    }
  }

  /// The pen's prediction shows only the points the core has not answered
  /// for yet, from the last confirmed one on.
  static func predictionTail(_ points: [CGPoint], confirmed: Int) -> [CGPoint] {
    guard confirmed > 0 else { return points }
    let start = min(max(confirmed - 1, 0), points.count)
    return Array(points[start...])
  }

  // MARK: Pointer tools

  /// Pointer samples go to the core at most 60 a second.
  static let pointerSampleIntervalNs: UInt64 = 16_000_000

  static func pointerSampleDue(lastNs: UInt64?, nowNs: UInt64) -> Bool {
    guard let lastNs else { return true }
    return nowNs >= lastNs + pointerSampleIntervalNs
  }

  /// The laser trail: the samples of the last `trailMs`, as one closed
  /// polygon that tapers from `width` at the newest point to nothing at the
  /// oldest. Nil when there is nothing to draw.
  static func laserTrail(_ samples: [(point: CGPoint, ms: Double)], nowMs: Double, trailMs: Double, width: Double)
    -> CGPath?
  {
    let live = samples.filter { nowMs - $0.ms < trailMs }
    guard live.count >= 2 else { return nil }
    var left: [CGPoint] = []
    var right: [CGPoint] = []
    for (i, s) in live.enumerated() {
      let prev = live[max(i - 1, 0)].point
      let next = live[min(i + 1, live.count - 1)].point
      var dx = next.x - prev.x
      var dy = next.y - prev.y
      let len = (dx * dx + dy * dy).squareRoot()
      if len < 1e-6 {
        dx = 1
        dy = 0
      } else {
        dx /= len
        dy /= len
      }
      let age = min(max((nowMs - s.ms) / trailMs, 0), 1)
      let half = width / 2 * (1 - age)
      left.append(CGPoint(x: s.point.x - dy * half, y: s.point.y + dx * half))
      right.append(CGPoint(x: s.point.x + dy * half, y: s.point.y - dx * half))
    }
    let p = CGMutablePath()
    p.addLines(between: left + right.reversed())
    p.closeSubpath()
    return p
  }

  /// The pointer spotlight: the whole desktop with a circle cut out
  /// (even-odd).
  static func spotlightPath(desktop: CGRect, center: CGPoint, diameter: Double) -> CGPath {
    let p = CGMutablePath()
    p.addRect(desktop)
    p.addEllipse(in: CGRect(x: center.x - diameter / 2, y: center.y - diameter / 2, width: diameter, height: diameter))
    return p
  }

  /// The part of the display's picture the lens shows, as a layer's
  /// `contentsRect` (unit square of the picture, y down from its top edge
  /// when `flipped`, else up from the bottom): `diameter / zoom` points
  /// around `pointer`, kept inside the picture.
  static func lensContentsRect(pointer: CGPoint, display: CGRect, zoom: Double, diameter: Double, yDown: Bool = true)
    -> CGRect
  {
    guard display.width > 0, display.height > 0 else { return CGRect(x: 0, y: 0, width: 1, height: 1) }
    let z = min(max(zoom, 1), 8)
    let w = min(diameter / z / display.width, 1)
    let h = min(diameter / z / display.height, 1)
    var x = (pointer.x - display.minX) / display.width - w / 2
    var y = (pointer.y - display.minY) / display.height - h / 2
    x = min(max(x, 0), 1 - w)
    y = min(max(y, 0), 1 - h)
    if !yDown { y = 1 - y - h }
    return CGRect(x: x, y: y, width: w, height: h)
  }

  /// The display a global point is on (nil off every display).
  static func display(at point: CGPoint, in displays: [(id: UInt32, frame: CGRect)]) -> UInt32? {
    displays.first { $0.frame.contains(point) }?.id
  }

  // MARK: Toolbar

  /// The toolbar's origin (AppKit): top centre of `visible`, the display's
  /// area below the menu bar.
  static func toolbarOrigin(size: CGSize, visible: CGRect) -> CGPoint {
    CGPoint(x: (visible.midX - size.width / 2).rounded(), y: (visible.maxY - size.height - 12).rounded())
  }
}

extension CGRect {
  fileprivate var nilIfNull: CGRect? { isNull ? nil : self }
}
