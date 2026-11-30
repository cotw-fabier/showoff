import AppKit
import IOSurface

// ============================================================================
// DEBUG STAND-IN. Not product code.
//
// Active only when SHOWOFF_SWIFT_FAKE is set in the environment. It answers
// the contract's settings, permission, capture, library, export and ui ops
// (codes 20 and up) in place of the core, so the Swift UI can be exercised
// while the real ops still answer `unsupported`. Hotkey ops always go to the
// real core. Replies and events are built as wire JSON and fed through
// `CoreClient.receive`, so the real decoding path is what runs.
//
//   SHOWOFF_SWIFT_FAKE=1        permission granted
//   SHOWOFF_SWIFT_FAKE=denied   permission denied, and the request is refused
//   SHOWOFF_SWIFT_FAKE=prompt   permission unknown, granted when requested
//
// SHOWOFF_SWIFT_FAKE_SCRIPT injects events on a timer, for runs where no real
// input can be posted (a locked screen, CI). Entries are `seconds=what`,
// comma separated: `open:<mode>` is `ui.requested overlay.open`, `hot:<id>` is
// `hotkey.pressed` with that id, `screens` posts the display-change
// notification, `quit` ends the process. Example:
//   SHOWOFF_SWIFT_FAKE_SCRIPT="2=open:window,3=hot:overlay.key.d,4=hot:overlay.key.return,9=quit"
//
// Files go under SHOWOFF_DATA_DIR (or the temp directory) in `swift-fake/`.
// Nothing touches the pasteboard, Finder or the real library.
// ============================================================================
@MainActor
final class CoreFake {
  private weak var client: CoreClient?
  private let directory: URL
  private var permission: String
  private let grantsOnRequest: Bool
  private var items: [[String: Any]] = []
  private var settings: [String: Any] = [
    "primary_shortcut": "cmd+shift+2", "copy_after_capture": true, "save_after_capture": false,
    "show_thumbnail": true, "still_format": "png", "jpeg_quality": 90, "export_dir": "", "library_dir": "",
    "retention_days": NSNull(),
  ]
  private var surfaces: [UInt64: IOSurface] = [:]
  private var nextToken: UInt64 = 1
  private var counter = 0

  init(client: CoreClient, scenario: String) {
    self.client = client
    permission = scenario == "denied" ? "denied" : scenario == "prompt" ? "unknown" : "granted"
    grantsOnRequest = scenario != "denied"
    let root = ProcessInfo.processInfo.environment["SHOWOFF_DATA_DIR"] ?? NSTemporaryDirectory()
    directory = URL(fileURLWithPath: root).appendingPathComponent("swift-fake")
    try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    log("active, scenario \(scenario), files in \(directory.path)")
    runScript(ProcessInfo.processInfo.environment["SHOWOFF_SWIFT_FAKE_SCRIPT"] ?? "")
  }

  private func runScript(_ script: String) {
    for entry in script.split(separator: ",") {
      let parts = entry.split(separator: "=", maxSplits: 1)
      guard parts.count == 2, let delay = Double(parts[0]) else { continue }
      let what = String(parts[1])
      DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [self] in
        MainActor.assumeIsolated {
          log("script: \(what)")
          if what == "quit" {
            NSApp.terminate(nil)
          } else if what == "screens" {
            // As if a display had been attached or removed.
            NotificationCenter.default.post(name: NSApplication.didChangeScreenParametersNotification, object: NSApp)
          } else if what.hasPrefix("open:") {
            event("ui.requested", ["action": "overlay.open", "args": ["mode": String(what.dropFirst(5))]])
          } else if what.hasPrefix("hot:") {
            event("hotkey.pressed", ["id": String(what.dropFirst(4)), "at_unix_us": Int(Date().timeIntervalSince1970 * 1e6)])
          }
        }
      }
    }
  }

  func handles(_ op: CoreOp) -> Bool { op.rawValue >= 20 }

  func takeSurface(_ token: UInt64) -> IOSurface? { surfaces.removeValue(forKey: token) }

  func handle(_ op: CoreOp, id: UInt64, payload: Data?) {
    let request = payload.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any] ?? [:]
    log("\(op) \(payload.flatMap { String(data: $0, encoding: .utf8) } ?? "")")
    // Reply on a later turn of the run loop, as the real core does.
    DispatchQueue.main.async { [self] in
      MainActor.assumeIsolated { answer(op, id: id, request: request) }
    }
  }

  private func answer(_ op: CoreOp, id: UInt64, request: [String: Any]) {
    switch op {
    case .settingsGet:
      ok(id, settings)
    case .settingsSet:
      settings.merge(request) { _, new in new }
      ok(id, settings)
      event("settings.changed", ["settings": settings])
    case .permissionStatus:
      ok(id, ["screen_recording": permission])
    case .permissionRequest:
      if grantsOnRequest { permission = "granted" }
      ok(id, ["screen_recording": permission])
    case .captureContent:
      ok(id, ["displays": displays(), "windows": windows()])
    case .captureSnapshot:
      snapshot(id, display: (request["display"] as? NSNumber)?.uint32Value ?? 0)
    case .captureTake:
      take(id, target: request["target"] as? [String: Any] ?? [:])
    case .libraryList:
      let limit = (request["limit"] as? Int) ?? 50
      ok(id, ["items": Array(items.prefix(limit)), "total": items.count])
    case .libraryGet:
      if let item = find(request) { ok(id, item) } else { fail(id, "not_found", "no such capture") }
    case .libraryDelete:
      guard let item = find(request) else { return fail(id, "not_found", "no such capture") }
      items.removeAll { $0["id"] as? String == item["id"] as? String }
      ok(id, [:])
      event("library.changed", ["reason": "removed", "id": item["id"] ?? ""])
    case .libraryReveal:
      if find(request) != nil { ok(id, [:]) } else { fail(id, "not_found", "no such capture") }
    case .exportRun:
      guard let item = find(request) else { return fail(id, "not_found", "no such capture") }
      if request["destination"] as? String == "file" {
        let path = directory.appendingPathComponent("ShowOff export \(item["id"] ?? "").png").path
        try? FileManager.default.copyItem(atPath: item["media_path"] as? String ?? "", toPath: path)
        ok(id, ["path": path])
      } else {
        ok(id, [:])
      }
    case .uiRequest:
      ok(id, [:])
      event("ui.requested", ["action": request["action"] ?? "", "args": request["args"] ?? [:]])
    default:
      fail(id, "unsupported", "the Swift fake does not implement \(op)")
    }
  }

  // MARK: Wire

  private func log(_ text: String) {
    FileHandle.standardError.write(Data("showoff[fake]: \(text)\n".utf8))
  }

  private func send(_ object: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: object) else { return }
    client?.receive(data)
  }

  private func ok(_ id: UInt64, _ value: [String: Any]) {
    send(["k": "res", "id": id, "ok": value])
  }

  private func fail(_ id: UInt64, _ code: String, _ message: String) {
    send(["k": "res", "id": id, "err": ["code": code, "message": message]])
  }

  private func event(_ name: String, _ value: [String: Any]) {
    send(["k": "evt", "t": name, "v": value])
  }

  private func find(_ request: [String: Any]) -> [String: Any]? {
    items.first { $0["id"] as? String == request["id"] as? String }
  }

  private func rect(_ r: CGRect) -> [String: Any] {
    ["x": r.minX, "y": r.minY, "w": r.width, "h": r.height]
  }

  // MARK: Content

  private func displays() -> [[String: Any]] {
    NSScreen.screens.enumerated().map { index, screen in
      [
        "id": screen.displayID, "name": screen.localizedName,
        "frame": rect(CGDisplayBounds(screen.displayID)), "scale": screen.backingScaleFactor, "main": index == 0,
      ]
    }
  }

  /// Real on-screen window geometry, front to back, from the window server's
  /// list (bounds and owner need no permission).
  private func windows() -> [[String: Any]] {
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    guard let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else { return [] }
    let me = ProcessInfo.processInfo.processIdentifier
    var out: [[String: Any]] = []
    for info in list {
      guard (info[kCGWindowLayer as String] as? Int) == 0,
        let pid = info[kCGWindowOwnerPID as String] as? Int32, pid != me,
        let boundsDict = info[kCGWindowBounds as String] as? NSDictionary,
        let bounds = CGRect(dictionaryRepresentation: boundsDict), bounds.width > 40, bounds.height > 40
      else { continue }
      out.append([
        "id": info[kCGWindowNumber as String] as? Int ?? 0, "title": info[kCGWindowName as String] as? String ?? "",
        "app": info[kCGWindowOwnerName as String] as? String ?? "", "bundle_id": "", "pid": pid,
        "frame": rect(bounds), "layer": 0, "z": out.count, "display": 0,
      ])
    }
    return out
  }

  /// A display-sized BGRA surface with a pattern that makes the magnifier's
  /// position and orientation checkable: red rises with x, green with y (from
  /// the top), on a 4 px checker, with a white 1 px line every 100 px and, in
  /// every 16 px block, a white mark in its top-left corner whose long arm
  /// (8 px) points down and short arm (5 px) points right.
  private func snapshot(_ id: UInt64, display: UInt32) {
    guard let screen = NSScreen.screens.first(where: { $0.displayID == display }) else {
      return fail(id, "not_found", "no display \(display)")
    }
    let width = Int(screen.frame.width * screen.backingScaleFactor)
    let height = Int(screen.frame.height * screen.backingScaleFactor)
    guard
      let surface = IOSurface(properties: [
        .width: width, .height: height, .bytesPerElement: 4, .pixelFormat: kCVPixelFormatType_32BGRA,
      ])
    else { return fail(id, "internal", "IOSurface") }
    surface.lock(options: [], seed: nil)
    let base = surface.baseAddress.assumingMemoryBound(to: UInt8.self)
    let stride = surface.bytesPerRow
    for y in 0..<height {
      let row = base + y * stride
      let green = UInt8(y * 255 / max(height - 1, 1))
      for x in 0..<width {
        let bx = x % 16
        let by = y % 16
        let mark = (bx < 2 && by < 8) || (by < 2 && bx < 5)
        let line = x % 100 == 0 || y % 100 == 0 || mark
        let dark = ((x / 4) + (y / 4)) % 2 == 0
        let pixel = row + x * 4
        pixel[0] = line ? 255 : dark ? 40 : 110
        pixel[1] = line ? 255 : green
        pixel[2] = line ? 255 : UInt8(x * 255 / max(width - 1, 1))
        pixel[3] = 255
      }
    }
    surface.unlock(options: [], seed: nil)
    let token = nextToken
    nextToken += 1
    surfaces[token] = surface
    ok(id, ["surface_token": token, "width_px": width, "height_px": height])
  }

  // MARK: Capture

  private func take(_ id: UInt64, target: [String: Any]) {
    guard permission == "granted" else {
      fail(id, "permission_denied", "Screen Recording is not granted")
      event("capture.failed", ["code": "permission_denied", "message": "Screen Recording is not granted"])
      return
    }
    var kind = target["kind"] as? String ?? ""
    var size = CGSize(width: 800, height: 500)
    var scale: CGFloat = 2
    var label = kind
    var source: [String: Any] = [:]
    var region = target
    if kind == "last_region" {
      guard let last = settings["last_region"] as? [String: Any] else {
        fail(id, "not_found", "there is no last region yet")
        event("capture.failed", ["code": "not_found", "message": "there is no last region yet"])
        return
      }
      region = last
      kind = "region"
    }
    switch kind {
    case "display":
      let display = (target["display"] as? NSNumber)?.uint32Value ?? 0
      let screen = NSScreen.screens.first { $0.displayID == display } ?? NSScreen.screens[0]
      size = screen.frame.size
      scale = screen.backingScaleFactor
      label = "display \(display)"
      source = ["kind": "display", "display": display]
    case "region":
      let display = (region["display"] as? NSNumber)?.uint32Value ?? 0
      let r = region["rect"] as? [String: Any] ?? [:]
      size = CGSize(width: r["w"] as? Double ?? 100, height: r["h"] as? Double ?? 100)
      scale = NSScreen.screens.first { $0.displayID == display }?.backingScaleFactor ?? 2
      label = "region \(r["x"] ?? 0),\(r["y"] ?? 0) \(r["w"] ?? 0)x\(r["h"] ?? 0) pt on display \(display)"
      source = ["kind": "region", "display": display]
      settings["last_region"] = ["display": display, "rect": r]
    case "window":
      let number = target["window"] as? Int ?? 0
      let window = windows().first { $0["id"] as? Int == number }
      let frame = window?["frame"] as? [String: Any] ?? [:]
      size = CGSize(width: frame["w"] as? Double ?? 640, height: frame["h"] as? Double ?? 480)
      label = "window \(number) \(window?["app"] ?? "?")"
      source = ["kind": "window", "app": window?["app"] ?? "", "window_title": window?["title"] ?? ""]
    default:
      return fail(id, "invalid_argument", "unknown target kind \(kind)")
    }

    counter += 1
    let itemId = "fake-\(counter)"
    let bundle = directory.appendingPathComponent("\(itemId).showoff")
    try? FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
    let widthPx = max(Int(size.width * scale), 1)
    let heightPx = max(Int(size.height * scale), 1)
    let media = bundle.appendingPathComponent("capture.png")
    let thumb = bundle.appendingPathComponent("thumb.png")
    let thumbScale = min(1, 480 / CGFloat(max(widthPx, heightPx)))
    writePNG(width: widthPx, height: heightPx, label: label, to: media)
    writePNG(
      width: max(Int(CGFloat(widthPx) * thumbScale), 1), height: max(Int(CGFloat(heightPx) * thumbScale), 1),
      label: label, to: thumb)
    let item: [String: Any] = [
      "id": itemId, "kind": "still", "created_unix_ms": Int(Date().timeIntervalSince1970 * 1000),
      "width_px": widthPx, "height_px": heightPx, "scale": scale, "title": "Fake \(label)", "source": source,
      "bundle_path": bundle.path, "media_path": media.path, "thumb_path": thumb.path, "edited": false,
      "bytes": 0,
    ]
    items.insert(item, at: 0)
    ok(id, item)
    event("capture.finished", ["item": item, "copied": settings["copy_after_capture"] as? Bool ?? true])
    event("library.changed", ["reason": "added", "id": itemId])
  }

  private func writePNG(width: Int, height: Int, label: String, to url: URL) {
    guard
      let context = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return }
    let hue = CGFloat(counter % 7) / 7
    context.setFillColor(NSColor(hue: hue, saturation: 0.55, brightness: 0.75, alpha: 1).cgColor)
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    context.setFillColor(NSColor(white: 1, alpha: 0.25).cgColor)
    context.fill(CGRect(x: 0, y: 0, width: width / 2, height: height / 2))
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
    let fontSize = max(CGFloat(min(width, height)) / 14, 9)
    ("FAKE CAPTURE\n\(label)\n\(width) x \(height) px" as NSString).draw(
      in: CGRect(x: fontSize, y: fontSize, width: CGFloat(width) - 2 * fontSize, height: CGFloat(height) - 2 * fontSize),
      withAttributes: [.font: NSFont.boldSystemFont(ofSize: fontSize), .foregroundColor: NSColor.white])
    NSGraphicsContext.restoreGraphicsState()
    guard let image = context.makeImage() else { return }
    let rep = NSBitmapImageRep(cgImage: image)
    try? rep.representation(using: .png, properties: [:])?.write(to: url)
  }
}
