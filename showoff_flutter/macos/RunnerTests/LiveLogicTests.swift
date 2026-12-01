import CoreGraphics
import Foundation
import Testing

// The pure parts of live annotation (wave 20261201065826): primitive ->
// path, window transforms and clips, the key map, the fade, prediction, the
// laser trail, the lens rectangle and the wire types. `LiveLogic.swift` is
// compiled into this target too, so no app module is imported.

private let decoder: JSONDecoder = {
  let d = JSONDecoder()
  d.keyDecodingStrategy = .convertFromSnakeCase
  return d
}()

private let encoder: JSONEncoder = {
  let e = JSONEncoder()
  e.keyEncodingStrategy = .convertToSnakeCase
  e.outputFormatting = [.sortedKeys]
  return e
}()

private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
  try decoder.decode(T.self, from: Data(json.utf8))
}

private func json(_ value: some Encodable) throws -> String {
  String(decoding: try encoder.encode(value), as: UTF8.self)
}

private let desktop = CGRect(x: -1920, y: 0, width: 1920 + 3440, height: 1440)

struct LiveWireTests {
  @Test func colourParsesAndPrints() throws {
    let c = try #require(LiveColor(hex: "#ff3b30"))
    #expect(c.a == 1)
    #expect(c.hex == "#ff3b30ff")
    #expect(LiveColor(hex: "#0a84ff80")?.hex == "#0a84ff80")
    #expect(LiveColor(hex: "red") == nil)
    #expect(LiveColor(hex: "#12345") == nil)
  }

  @Test func primsDecode() throws {
    let prims = try decode(
      [LivePrim].self,
      """
      [{"kind":"polygon","points":[[0,0],[10,0],[10,10]],"fill":"#ff3b30ff"},
       {"kind":"polygon","points":[[0,0],[4,0],[4,4],[0,4]],"fill":"#ffe600ff","blend":"translucent"},
       {"kind":"ellipse","rect":{"x":1,"y":2,"w":30,"h":20},"stroke":{"color":"#0a84ffff","width":6}},
       {"kind":"text","rect":{"x":5,"y":6,"w":100,"h":30},"text":"Hi","font":"Helvetica","size":24,"color":"#000000ff","align":"center"},
       {"kind":"matte","dim":0.6,"holes":[{"rect":{"x":0,"y":0,"w":50,"h":50},"shape":"ellipse","corner_radius":0}]},
       {"kind":"dot","center":{"x":3,"y":4},"radius":6,"color":"#ff0000ff","glow":true},
       {"kind":"sparkle","whatever":1}]
      """)
    #expect(prims.count == 7)
    #expect(
      prims[0]
        == .polygon(
          points: [.zero, CGPoint(x: 10, y: 0), CGPoint(x: 10, y: 10)], fill: LiveColor(hex: "#ff3b30")!,
          translucent: false, stroke: nil))
    if case .polygon(_, _, let translucent, _) = prims[1] {
      #expect(translucent)
    } else {
      Issue.record("not a polygon")
    }
    if case .ellipse(let rect, let fill, let stroke) = prims[2] {
      #expect(rect == CGRect(x: 1, y: 2, width: 30, height: 20))
      #expect(fill == nil)
      #expect(stroke?.width == 6)
    } else {
      Issue.record("not an ellipse")
    }
    if case .text(_, let text, let font, let size, _, let align, let wrap) = prims[3] {
      #expect(text == "Hi" && font == "Helvetica" && size == 24 && align == "center" && !wrap)
    } else {
      Issue.record("not text")
    }
    if case .matte(let dim, let holes) = prims[4] {
      #expect(dim == 0.6 && holes.first?.shape == "ellipse" && holes.first?.cornerRadius == 0)
    } else {
      Issue.record("not a matte")
    }
    #expect(prims[5] == .dot(center: CGPoint(x: 3, y: 4), radius: 6, color: LiveColor(hex: "#ff0000")!, glow: true))
    #expect(prims[6] == .unknown("sparkle"))
  }

  /// `-3`'s published display lists (`outline` output for every live
  /// shape), decoded as they are.
  @Test func publishedSamplesDecode() throws {
    let here = URL(fileURLWithPath: #filePath).resolvingSymlinksInPath()
    let repo = here.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
      .deletingLastPathComponent()
    let url = repo.appendingPathComponent("rust/crates/showoff-annot/tests/samples/prims.json")
    struct Entry: Decodable { let prims: [LivePrim] }
    let entries = try decoder.decode([Entry].self, from: Data(contentsOf: url))
    #expect(entries.count >= 13)
    let all = entries.flatMap(\.prims)
    #expect(!all.contains { if case .unknown = $0 { return true } else { return false } })
    var kinds = Set<String>()
    for prim in all {
      switch prim {
      case .polygon: kinds.insert("polygon")
      case .rect: kinds.insert("rect")
      case .ellipse: kinds.insert("ellipse")
      case .text: kinds.insert("text")
      case .matte: kinds.insert("matte")
      case .dot: kinds.insert("dot")
      case .unknown: break
      }
      // Everything but text has a path; everything has bounds.
      if case .text = prim {} else { #expect(LiveLogic.path(for: prim, desktop: desktop) != nil) }
      #expect(LiveLogic.bounds(of: prim) != nil)
    }
    #expect(kinds == ["polygon", "rect", "ellipse", "text", "matte", "dot"])
    #expect(all.contains { if case .text(_, _, _, _, _, _, true) = $0 { return true } else { return false } })
    #expect(all.contains { if case .rect(_, let r, _, _) = $0 { return r > 0 } else { return false } })
  }

  @Test func sceneDecodes() throws {
    let scene = try decode(
      LiveScene.self,
      """
      {"objects":[{"id":3,"owner":{"window":77},"prims":[{"kind":"polygon","points":[[0,0],[1,0],[1,1]],"fill":"#ffffffff"}],
                   "fade":{"start_ms":1000,"hold_ms":2500,"out_ms":500}},
                  {"id":4,"owner":{"display":1},"prims":[]},
                  {"id":5,"prims":[]}],
       "selection":[4],"extra":true}
      """)
    #expect(scene.objects.map(\.id) == [3, 4, 5])
    #expect(scene.objects[0].owner?.window == 77)
    #expect(scene.objects[0].fade == LiveFade(startMs: 1000, holdMs: 2500, outMs: 500))
    #expect(scene.objects[1].owner?.display == 1)
    #expect(LiveLogic.group(of: scene.objects[0]) == 77)
    #expect(LiveLogic.group(of: scene.objects[1]) == nil)
    #expect(scene.selection == [4])
  }

  @Test func stateDecodes() throws {
    let full = try decode(
      LiveState.self,
      """
      {"state":"drawing","tool":"pen","color":"#ff3b30ff","width":6,"fade":false,"pointer":"laser","objects":2,
       "can_undo":true,"can_redo":false,"recording":true,"hotkeys_failed":["ctrl+alt+KeyQ"],"editing_text":9,"new_field":1}
      """)
    #expect(full.isDrawing && full.pointerTool == "laser" && full.canUndo == true && full.editingText == 9)
    #expect(full.hotkeysFailed == ["ctrl+alt+KeyQ"])
    let minimal = try decode(LiveState.self, #"{"state":"pointing"}"#)
    #expect(!minimal.isDrawing && minimal.pointerTool == "none")
  }

  @Test func geometryDecodes() throws {
    let g = try decode(
      LiveGeometry.self,
      #"{"windows":[{"window":5,"dx":10,"dy":-4,"visible":true,"clip":[{"x":0,"y":0,"width":100,"height":50}]}]}"#)
    #expect(g.windows.first?.clip?.first?.cg == CGRect(x: 0, y: 0, width: 100, height: 50))
  }

  @Test func requestsEncode() throws {
    #expect(
      try json(LiveGestureRequest(phase: "move", point: LivePoint(x: 1, y: 2), hostNs: 5, shift: true))
        == #"{"host_ns":5,"phase":"move","point":{"x":1,"y":2},"shift":true}"#)
    #expect(try json(LiveToolRequest(pointer: "lens")) == #"{"pointer":"lens"}"#)
    #expect(
      try json(LiveAnnotRequest(command: .setText(id: 4, text: "a")))
        == #"{"command":{"id":4,"kind":"set_text","text":"a"}}"#)
    #expect(
      try json(LiveAnnotRequest(command: .move(id: 3, dx: 4, dy: -2), gesture: 9))
        == #"{"command":{"dx":4,"dy":-2,"id":3,"kind":"move"},"gesture":9}"#)
    #expect(try json(LiveAnnotRequest(command: .remove(3))) == #"{"command":{"id":3,"kind":"remove"}}"#)
    #expect(
      try json(LiveHitTestRequest(point: LivePoint(x: 1, y: 2), tolerance: 3))
        == #"{"point":{"x":1,"y":2},"tolerance":3}"#)
    #expect(try decode(LiveHitTestReply.self, #"{"ids":[5,2]}"#).ids.first == 5)
    #expect(try decode(LiveLensReply.self, #"{"token":42,"width":3024,"height":1964}"#).width == 3024)
    #expect(try json(LiveLensRequest(on: true, display: 2, token: -7)) == #"{"display":2,"on":true,"token":-7}"#)
  }
}

struct LivePathTests {
  @Test func polygonPath() throws {
    let prim = LivePrim.polygon(
      points: [CGPoint(x: 10, y: 10), CGPoint(x: 50, y: 10), CGPoint(x: 30, y: 40)], fill: LiveColor(r: 1, g: 0, b: 0),
      translucent: false, stroke: nil)
    let path = try #require(LiveLogic.path(for: prim, desktop: desktop))
    #expect(path.boundingBoxOfPath == CGRect(x: 10, y: 10, width: 40, height: 30))
    #expect(path.contains(CGPoint(x: 30, y: 20)))
    #expect(!path.contains(CGPoint(x: 12, y: 38)))
    #expect(LiveLogic.bounds(of: prim) == CGRect(x: 10, y: 10, width: 40, height: 30))
    #expect(!LiveLogic.usesEvenOdd(prim))
    #expect(
      LiveLogic.path(
        for: .polygon(
          points: [.zero, CGPoint(x: 1, y: 1)], fill: LiveColor(r: 0, g: 0, b: 0), translucent: false, stroke: nil),
        desktop: desktop) == nil)
    let outlined = LivePrim.polygon(
      points: [.zero, CGPoint(x: 10, y: 0), CGPoint(x: 10, y: 10)], fill: LiveColor(r: 0, g: 0, b: 0),
      translucent: false, stroke: LiveStroke(color: LiveColor(r: 1, g: 1, b: 1), width: 2))
    #expect(LiveLogic.bounds(of: outlined) == CGRect(x: -1, y: -1, width: 12, height: 12))
  }

  @Test func roundedRect() throws {
    let r = LivePrim.rect(
      rect: CGRect(x: 100, y: 100, width: 200, height: 120), cornerRadius: 8, fill: nil,
      stroke: LiveStroke(color: LiveColor(r: 1, g: 0, b: 0), width: 6))
    let path = try #require(LiveLogic.path(for: r, desktop: desktop))
    #expect(path.boundingBoxOfPath == CGRect(x: 100, y: 100, width: 200, height: 120))
    #expect(!path.contains(CGPoint(x: 100.5, y: 100.5)))  // the rounded corner
    #expect(path.contains(CGPoint(x: 110, y: 110)))
    #expect(LiveLogic.bounds(of: r) == CGRect(x: 97, y: 97, width: 206, height: 126))
    // A radius larger than half the side is clamped (a stadium, not a crash).
    let pill = LivePrim.rect(
      rect: CGRect(x: 0, y: 0, width: 100, height: 20), cornerRadius: 50, fill: LiveColor(r: 0, g: 0, b: 0), stroke: nil
    )
    #expect(
      try #require(LiveLogic.path(for: pill, desktop: desktop)).boundingBoxOfPath
        == CGRect(x: 0, y: 0, width: 100, height: 20))
  }

  @Test func ellipseAndDot() throws {
    let e = LivePrim.ellipse(
      rect: CGRect(x: 0, y: 0, width: 40, height: 20), fill: nil,
      stroke: LiveStroke(color: LiveColor(r: 0, g: 0, b: 1), width: 4))
    #expect(
      try #require(LiveLogic.path(for: e, desktop: desktop)).boundingBoxOfPath
        == CGRect(x: 0, y: 0, width: 40, height: 20))
    #expect(LiveLogic.bounds(of: e) == CGRect(x: -2, y: -2, width: 44, height: 24))
    let d = LivePrim.dot(center: CGPoint(x: 100, y: 50), radius: 6, color: LiveColor(r: 1, g: 0, b: 0), glow: true)
    let box = try #require(LiveLogic.path(for: d, desktop: desktop)).boundingBoxOfPath
    #expect(abs(box.midX - 100) < 0.001 && abs(box.width - 12) < 0.001)
    #expect(
      LiveLogic.glowDisc(center: CGPoint(x: 100, y: 50), radius: 6) == CGRect(x: 88, y: 38, width: 24, height: 24))
    #expect(LiveLogic.bounds(of: d) == CGRect(x: 88, y: 38, width: 24, height: 24))
  }

  @Test func matteCutsHoles() throws {
    let m = LivePrim.matte(
      dim: 0.6,
      holes: [
        LiveHole(rect: LiveRect(CGRect(x: 100, y: 100, width: 200, height: 100)), shape: "rect", cornerRadius: 10),
        LiveHole(rect: LiveRect(CGRect(x: 500, y: 100, width: 100, height: 100)), shape: "ellipse", cornerRadius: nil),
      ])
    let path = try #require(LiveLogic.path(for: m, desktop: desktop))
    #expect(LiveLogic.usesEvenOdd(m))
    #expect(path.contains(CGPoint(x: 50, y: 50), using: .evenOdd))
    #expect(path.contains(CGPoint(x: -1000, y: 700), using: .evenOdd))  // the other display
    #expect(!path.contains(CGPoint(x: 200, y: 150), using: .evenOdd))
    #expect(!path.contains(CGPoint(x: 550, y: 150), using: .evenOdd))
    #expect(path.contains(CGPoint(x: 502, y: 102), using: .evenOdd))  // outside the circle, inside its box
    #expect(path.contains(CGPoint(x: 101, y: 101), using: .evenOdd))  // the rounded corner
    #expect(LiveLogic.bounds(of: m) == CGRect(x: 100, y: 100, width: 500, height: 100))
  }

  @Test func textHasNoPath() {
    let t = LivePrim.text(
      rect: CGRect(x: 1, y: 2, width: 3, height: 4), text: "x", font: nil, size: 12, color: LiveColor(r: 0, g: 0, b: 0),
      align: nil, wrap: false)
    #expect(LiveLogic.path(for: t, desktop: desktop) == nil)
    #expect(LiveLogic.bounds(of: t) == CGRect(x: 1, y: 2, width: 3, height: 4))
    let object = LiveSceneObject(id: 1, owner: nil, prims: [.unknown("x"), t], fade: nil)
    #expect(LiveLogic.textRect(of: object)?.rect == CGRect(x: 1, y: 2, width: 3, height: 4))
  }

  @Test func textFrames() {
    let r = CGRect(x: 100, y: 50, width: 40, height: 30)
    let wrapped = LiveLogic.textFrame(rect: r, size: 24, align: "left", wrap: true)
    #expect(wrapped.minX == 100 && wrapped.width == 40 && wrapped.minY == 50)
    let left = LiveLogic.textFrame(rect: r, size: 24, align: "left", wrap: false)
    #expect(left.minX == 100 && left.width > 40)
    let centre = LiveLogic.textFrame(rect: r, size: 24, align: "center", wrap: false)
    #expect(abs(centre.midX - r.midX) < 1e-9 && centre.width > 40)
    #expect(left.height >= 24 * 1.21)
  }

  @Test func setTextForTextAndCallout() throws {
    // The one command for both kinds; blank text is sent as is (the core
    // removes the object).
    #expect(
      try json(LiveAnnotRequest(command: .setText(id: 12, text: "Click \"here\"\nthen wait")))
        == #"{"command":{"id":12,"kind":"set_text","text":"Click \"here\"\nthen wait"}}"#)
    #expect(
      try json(LiveAnnotRequest(command: .setText(id: 3, text: ""))) == #"{"command":{"id":3,"kind":"set_text","text":""}}"#)    // Reopening a placed text or callout for typing.
    #expect(try json(LiveAnnotRequest(command: .editText(7))) == #"{"command":{"id":7,"kind":"edit_text"}}"#)
  }

  @Test func translucentFill() {
    #expect(LiveLogic.translucentFill(LiveColor(r: 1, g: 1, b: 0)).a == 0.4)
    #expect(LiveLogic.translucentFill(LiveColor(r: 1, g: 1, b: 0, a: 0.3)).a == 0.3)
  }
}

struct LiveGeometryTests {
  @Test func worldPositionMakesLayerCoordinatesGlobal() {
    let main = CGRect(x: 0, y: 0, width: 3440, height: 1440)
    let left = CGRect(x: -1920, y: 200, width: 1920, height: 1080)
    let d = LiveLogic.desktop([main, left])
    #expect(d == CGRect(x: -1920, y: 0, width: 5360, height: 1440))
    // A point at global g sits at g - display.origin in that display's panel.
    for display in [main, left] {
      let position = LiveLogic.worldPosition(desktop: d, display: display)
      let g = CGPoint(x: -100, y: 600)
      let local = CGPoint(x: position.x + (g.x - d.minX), y: position.y + (g.y - d.minY))
      #expect(local == CGPoint(x: g.x - display.minX, y: g.y - display.minY))
    }
  }

  @Test func appKitConversions() {
    #expect(LiveLogic.global(fromAppKit: CGPoint(x: 10, y: 1430), primaryHeight: 1440) == CGPoint(x: 10, y: 10))
    let display = CGRect(x: 0, y: 0, width: 3440, height: 1440)
    #expect(
      LiveLogic.panelLocal(CGRect(x: 100, y: 40, width: 200, height: 30), displayGlobal: display)
        == CGRect(x: 100, y: 1370, width: 200, height: 30))
    #expect(LiveLogic.hostNs(eventTimestamp: 1.5) == 1_500_000_000)
  }

  @Test func windowTransformAndClip() throws {
    let g = LiveWindowGeometry(
      window: 9, dx: 120, dy: -40, visible: true, clip: [LiveRect(CGRect(x: 200, y: 100, width: 300, height: 200))])
    let t = LiveLogic.groupTransform(g)
    #expect(CGPoint(x: 10, y: 10).applying(t) == CGPoint(x: 130, y: -30))
    let mask = try #require(LiveLogic.maskRects(g))
    // The mask is in the group's own space: moved by the transform it
    // lands on the window's visible region again.
    #expect(mask == [CGRect(x: 80, y: 140, width: 300, height: 200)])
    #expect(mask[0].applying(t) == CGRect(x: 200, y: 100, width: 300, height: 200))
    #expect(LiveLogic.maskRects(LiveWindowGeometry(window: 9, dx: 0, dy: 0, visible: true, clip: [])) == nil)  // see maskRects
    #expect(LiveLogic.maskRects(LiveWindowGeometry(window: 9, dx: 0, dy: 0, visible: true, clip: nil)) == nil)
  }

  @Test func displayAtPoint() {
    let displays: [(id: UInt32, frame: CGRect)] = [
      (1, CGRect(x: 0, y: 0, width: 100, height: 100)), (2, CGRect(x: -50, y: 0, width: 50, height: 100)),
    ]
    #expect(LiveLogic.display(at: CGPoint(x: 10, y: 10), in: displays) == 1)
    #expect(LiveLogic.display(at: CGPoint(x: -10, y: 10), in: displays) == 2)
    #expect(LiveLogic.display(at: CGPoint(x: 500, y: 10), in: displays) == nil)
  }

  @Test func toolbarTopCentre() {
    let o = LiveLogic.toolbarOrigin(
      size: CGSize(width: 700, height: 44), visible: CGRect(x: 0, y: 0, width: 3440, height: 1415))
    #expect(o == CGPoint(x: 1370, y: 1359))
  }
}

struct LiveKeyTests {
  @Test func keyMapIsComplete() {
    let names = LiveLogic.keyMap.map(\.name)
    let accelerators = LiveLogic.keyMap.map { $0.accelerator.lowercased() }
    #expect(Set(names).count == names.count)
    #expect(Set(accelerators).count == accelerators.count)
    #expect(LiveLogic.keyMap.count == 30)
    #expect(LiveLogic.action(forKey: "return") == .editSelection)
    #expect(LiveLogic.action(forKey: "v") == .tool("select"))
    #expect(LiveLogic.action(forKey: "shift.p") == .tool("pen"))
    #expect(LiveLogic.action(forKey: "shift.c") == .tool("callout"))
    #expect(LiveLogic.action(forKey: "c") == .clear)
    #expect(LiveLogic.action(forKey: "q") == .pointer("laser"))
    #expect(LiveLogic.action(forKey: "g") == .pointer("spotlight"))
    #expect(LiveLogic.action(forKey: "z") == .pointer("lens"))
    #expect(LiveLogic.action(forKey: "f") == .toggleFade)
    #expect(LiveLogic.action(forKey: "6") == .color(5))
    #expect(LiveLogic.action(forKey: "bracketright") == .widthStep(1))
    #expect(LiveLogic.action(forKey: "cmd.z") == .undo)
    #expect(LiveLogic.action(forKey: "shift.cmd.z") == .redo)
    #expect(LiveLogic.action(forKey: "backspace") == .deleteSelection)
    #expect(LiveLogic.action(forKey: "escape") == .escape)
    #expect(LiveLogic.action(forKey: "swallow.KeyB") == nil)
    // Every tool letter of decision 3 has a key; no crop, blur or pixelate.
    let tools = LiveLogic.keyMap.compactMap { if case .tool(let t) = $0.action { return t } else { return nil } }
    #expect(Set(tools) == Set(LiveLogic.tools.map(\.tool)))
    #expect(!tools.contains("blur") && !tools.contains("crop") && !tools.contains("pixelate"))
    #expect(LiveLogic.palette.count == 6)
  }

  @Test func swallowedKeysSkipMappedOnes() {
    let swallowed: [(name: String, accelerator: String)] = [
      ("swallow.KeyB", "KeyB"), ("swallow.shift.KeyP", "shift+KeyP"), ("swallow.shift.KeyC", "shift+KeyC"),
      ("swallow.shift.KeyB", "shift+KeyB"), ("swallow.Backspace", "Backspace"),
    ]
    #expect(LiveLogic.withoutMapped(swallowed).map(\.name) == ["swallow.KeyB", "swallow.shift.KeyB"])
  }

  @Test func escapeDeselectsFirst() {
    #expect(LiveLogic.escapeAction(selection: [3]) == .deselect)
    #expect(LiveLogic.escapeAction(selection: []) == .pointing)
  }

  @Test func pointerToggles() {
    #expect(LiveLogic.toggledPointer(current: "none", pressed: "laser") == "laser")
    #expect(LiveLogic.toggledPointer(current: "laser", pressed: "laser") == "none")
    #expect(LiveLogic.toggledPointer(current: "laser", pressed: "lens") == "lens")
  }

  @Test func widthSteps() {
    #expect(LiveLogic.steppedWidth(6, by: 1) == 10)
    #expect(LiveLogic.steppedWidth(6, by: -1) == 4)
    #expect(LiveLogic.steppedWidth(16, by: 1) == 16)
    #expect(LiveLogic.steppedWidth(2, by: -1) == 2)
    #expect(LiveLogic.steppedWidth(7, by: -1) == 6)
  }
}

struct LiveTimingTests {
  @Test func fade() {
    let f = LiveFade(startMs: 10_000, holdMs: 2500, outMs: 500)
    let hold = LiveLogic.fadeTiming(f, nowMs: 11_000)
    #expect(hold.opacity == 1 && hold.delay == 1.5 && hold.duration == 0.5)
    let mid = LiveLogic.fadeTiming(f, nowMs: 12_750)
    #expect(mid.opacity == 0.5 && mid.delay == 0 && mid.duration == 0.25)
    #expect(LiveLogic.fadeTiming(f, nowMs: 13_000).opacity == 0)
    #expect(LiveLogic.fadeTiming(f, nowMs: 99_000).opacity == 0)
  }

  @Test func fadeClockOffset() {
    // Core start 120 seen at local 5000: offset 4880. A later object seen
    // late (a fresh panel) cannot move it later; one seen earlier can.
    var offset = LiveLogic.fadeOffset(current: nil, startMs: 120, receivedMs: 5000)
    #expect(offset == 4880)
    offset = LiveLogic.fadeOffset(current: offset, startMs: 200, receivedMs: 5300)
    #expect(offset == 4880)
    offset = LiveLogic.fadeOffset(current: offset, startMs: 300, receivedMs: 5170)
    #expect(offset == 4870)
    #expect(LiveLogic.coreFadeNow(localMs: 6000, offset: 4870) == 1130)
    #expect(LiveLogic.coreFadeNow(localMs: 10, offset: 4870) == 0)
  }

  @Test func pointerSamplesAtMost60ASecond() {
    #expect(LiveLogic.pointerSampleDue(lastNs: nil, nowNs: 0))
    #expect(!LiveLogic.pointerSampleDue(lastNs: 1_000_000_000, nowNs: 1_010_000_000))
    #expect(LiveLogic.pointerSampleDue(lastNs: 1_000_000_000, nowNs: 1_016_000_000))
    // 120 events a second give 60 samples.
    var last: UInt64?
    var sent = 0
    for i in 0..<120 {
      let now = UInt64(i) * 8_333_333
      if LiveLogic.pointerSampleDue(lastNs: last, nowNs: now) {
        last = now
        sent += 1
      }
    }
    #expect(sent <= 60 && sent >= 55)
  }
}

struct LivePointerTests {
  @Test func predictionShapes() throws {
    let pts = [CGPoint(x: 10, y: 10), CGPoint(x: 20, y: 30), CGPoint(x: 50, y: 40)]
    #expect(
      try #require(LiveLogic.predictionPath(tool: "rectangle", points: pts)).boundingBoxOfPath
        == CGRect(x: 10, y: 10, width: 40, height: 30))
    #expect(
      try #require(LiveLogic.predictionPath(tool: "pen", points: pts)).boundingBoxOfPath
        == CGRect(x: 10, y: 10, width: 40, height: 30))
    #expect(
      try #require(LiveLogic.predictionPath(tool: "arrow", points: pts)).boundingBoxOfPath
        == CGRect(x: 10, y: 10, width: 40, height: 30))
    #expect(LiveLogic.predictionPath(tool: "pen", points: [pts[0]]) != nil)  // a dot
    #expect(LiveLogic.predictionPath(tool: "select", points: pts) == nil)
    #expect(LiveLogic.predictionPath(tool: "text", points: pts) == nil)
    #expect(LiveLogic.predictionPath(tool: "pen", points: []) == nil)
    #expect(LiveLogic.predictionStyle(tool: "highlight").filled)
    #expect(LiveLogic.predictionStyle(tool: "spotlight").dashed)
  }

  @Test func predictionTailKeepsTheJoin() {
    let pts = (0..<5).map { CGPoint(x: Double($0), y: 0) }
    #expect(LiveLogic.predictionTail(pts, confirmed: 0) == pts)
    #expect(LiveLogic.predictionTail(pts, confirmed: 3) == Array(pts[2...]))
    #expect(LiveLogic.predictionTail(pts, confirmed: 5) == [pts[4]])
    #expect(LiveLogic.predictionTail(pts, confirmed: 9) == [])
  }

  @Test func laserTrailTapersAndForgets() throws {
    #expect(LiveLogic.laserTrail([(CGPoint(x: 0, y: 0), 0)], nowMs: 10, trailMs: 400, width: 12) == nil)
    let samples: [(point: CGPoint, ms: Double)] = [
      (CGPoint(x: -500, y: 0), 0),  // older than the trail: dropped
      (CGPoint(x: 0, y: 0), 700), (CGPoint(x: 100, y: 0), 800), (CGPoint(x: 200, y: 0), 900),
    ]
    let path = try #require(LiveLogic.laserTrail(samples, nowMs: 900, trailMs: 400, width: 12))
    let box = path.boundingBoxOfPath
    #expect(box.minX >= -0.001 && abs(box.maxX - 200) < 0.001)
    #expect(abs(box.height - 12) < 0.001)  // full width at the newest point
    #expect(path.contains(CGPoint(x: 195, y: 4)))
    #expect(!path.contains(CGPoint(x: 5, y: 4)))  // the old end is thin
  }

  @Test func spotlightHole() {
    let display = CGRect(x: 0, y: 0, width: 1000, height: 800)
    let p = LiveLogic.spotlightPath(desktop: display, center: CGPoint(x: 500, y: 400), diameter: 200)
    #expect(!p.contains(CGPoint(x: 500, y: 400), using: .evenOdd))
    #expect(p.contains(CGPoint(x: 500, y: 290), using: .evenOdd))
  }

  @Test func lensRectangle() {
    let display = CGRect(x: 0, y: 0, width: 2000, height: 1000)
    let r = LiveLogic.lensContentsRect(pointer: CGPoint(x: 1000, y: 500), display: display, zoom: 2, diameter: 200)
    #expect(r == CGRect(x: 0.475, y: 0.45, width: 0.05, height: 0.1))
    let corner = LiveLogic.lensContentsRect(pointer: CGPoint(x: 0, y: 0), display: display, zoom: 2, diameter: 200)
    #expect(corner.origin == .zero)
    let far = LiveLogic.lensContentsRect(pointer: CGPoint(x: 2000, y: 1000), display: display, zoom: 2, diameter: 200)
    #expect(abs(far.maxX - 1) < 1e-9 && abs(far.maxY - 1) < 1e-9)
    let up = LiveLogic.lensContentsRect(
      pointer: CGPoint(x: 1000, y: 100), display: display, zoom: 2, diameter: 200, yDown: false)
    #expect(abs(up.minY - 0.85) < 1e-9)
    // A display not at the origin.
    let side = CGRect(x: -1920, y: 200, width: 1920, height: 1080)
    let s = LiveLogic.lensContentsRect(pointer: CGPoint(x: -960, y: 740), display: side, zoom: 4, diameter: 280)
    #expect(abs(s.midX - 0.5) < 1e-9 && abs(s.midY - 0.5) < 1e-9)
  }
}
