// Spike 2 runner: headless engine, no runner window, agent app (LSUIElement).
// Everything the Dart side needs from AppKit goes over one method channel,
// `spike/native`.

import Cocoa
import FlutterMacOS
import Metal

/// Same layout as NSWindow; only changes the answer to two questions.
final class KeyableWindow: NSWindow {
  override var canBecomeKey: Bool { true }
  override var canBecomeMain: Bool { true }
}

@main
class AppDelegate: FlutterAppDelegate {
  var engine: FlutterEngine!
  var channel: FlutterMethodChannel!
  var textures: FlutterTextureRegistry!
  var sources: [Int64: PatternSource] = [:]
  var statusItem: NSStatusItem?
  let env = ProcessInfo.processInfo.environment

  override func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool { true }

  // The question-4 switch: stay alive with no windows unless told otherwise.
  override func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
    env["SPIKE_TERMINATE_ON_LAST"] == "1"
  }

  override func applicationDidFinishLaunching(_ notification: Notification) {
    // Hard stop so a hung test never leaves a process behind.
    let hard = Double(env["SPIKE_HARD_TIMEOUT_S"] ?? "90") ?? 90
    DispatchQueue.global().asyncAfter(deadline: .now() + hard) {
      FileHandle.standardError.write("spike: hard timeout\n".data(using: .utf8)!)
      exit(3)
    }

    engine = FlutterEngine(name: "spike", project: nil)
    RegisterGeneratedPlugins(registry: engine)
    let registrar = engine.registrar(forPlugin: "SpikeNative")
    textures = registrar.textures
    channel = FlutterMethodChannel(name: "spike/native", binaryMessenger: registrar.messenger)
    channel.setMethodCallHandler { [weak self] call, result in
      self?.handle(call, result) ?? result(FlutterMethodNotImplemented)
    }
    engine.run(withEntrypoint: nil)
  }

  private func window(_ args: [String: Any]) -> NSWindow? {
    guard let addr = args["handle"] as? Int, let p = UnsafeRawPointer(bitPattern: addr) else { return nil }
    return Unmanaged<NSWindow>.fromOpaque(p).takeUnretainedValue()
  }

  private func policyName() -> String {
    switch NSApp.activationPolicy() {
    case .regular: return "regular"
    case .accessory: return "accessory"
    case .prohibited: return "prohibited"
    @unknown default: return "unknown"
    }
  }

  private func handle(_ call: FlutterMethodCall, _ result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "texture.create":
      let width = args["width"] as? Int ?? 3840
      let height = args["height"] as? Int ?? 2160
      let source = args["source"] as? String ?? "internal"
      let fps = args["fps"] as? Int ?? 60
      let tex = SurfaceTexture()
      let id = tex.register(with: textures)
      SurfaceTextureTable.add(tex)
      let presentFn = spikeTexturePresentAddress
      let presentIdFn = spikeTexturePresentIdAddress
      if source != "none" {
        sources[id] = PatternSource(
          width: width, height: height, external: source == "external", fps: fps,
          textureId: id, texture: tex, presentFn: presentFn, presentIdFn: presentIdFn)
      }
      // Proof that the symbols are also reachable by name from any image in
      // the process (what a Rust dylib would do with dlsym).
      let rtldDefault = UnsafeMutableRawPointer(bitPattern: -2)
      let viaDlsym = dlsym(rtldDefault, "spike_texture_present")
      result([
        "textureId": id, "presentFn": presentFn, "presentIdFn": presentIdFn,
        "dlsymFound": viaDlsym != nil,
        "dlsymMatches": viaDlsym.map { Int(bitPattern: $0) == presentFn } ?? false,
      ])

    case "texture.stats":
      let id = (args["textureId"] as? NSNumber)?.int64Value ?? 0
      var out = SurfaceTextureTable.get(id)?.stats(reset: args["reset"] as? Bool ?? false) ?? [:]
      if let s = sources[id] { out.merge(s.stats()) { a, _ in a } }
      result(out)

    case "texture.dispose":
      let id = (args["textureId"] as? NSNumber)?.int64Value ?? 0
      sources.removeValue(forKey: id)?.stop()
      if SurfaceTextureTable.remove(id) != nil { textures.unregisterTexture(id) }
      result(nil)

    case "app.setActivationPolicy":
      let regular = (args["policy"] as? String) == "regular"
      let ok = NSApp.setActivationPolicy(regular ? .regular : .accessory)
      if regular, args["activate"] as? Bool == true { NSApp.activate(ignoringOtherApps: true) }
      result(["ok": ok, "policy": policyName()])

    case "app.info":
      result([
        "policy": policyName(),
        "isActive": NSApp.isActive,
        "nsWindows": NSApp.windows.count,
        "visibleWindows": NSApp.windows.filter { $0.isVisible }.count,
        "pid": ProcessInfo.processInfo.processIdentifier,
      ])

    case "app.gpu":
      // Impeller on macOS renders on MTLCreateSystemDefaultDevice().
      let d = MTLCreateSystemDefaultDevice()
      result([
        "defaultDevice": d?.name ?? "nil",
        "registryID": NSNumber(value: d?.registryID ?? 0),
        "allDevices": MTLCopyAllDevices().map { $0.name },
      ])

    case "agent.statusItem":
      // A real status item; the test "clicks" it with performClick after a delay.
      if statusItem == nil {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.title = "S"
        item.button?.target = self
        item.button?.action = #selector(statusItemClicked(_:))
        statusItem = item
      }
      let delay = Double(args["clickAfterMs"] as? Int ?? 1000) / 1000.0
      DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [weak self] in
        self?.statusItem?.button?.performClick(nil)
      }
      result(nil)

    case "window.info":
      guard let w = window(args) else { return result(nil) }
      result(windowInfo(w))

    case "window.setOrigin":
      guard let w = window(args) else { return result(nil) }
      w.setFrameOrigin(NSPoint(x: args["x"] as? Double ?? 0, y: args["y"] as? Double ?? 0))
      result(nil)

    case "window.makeOverlay":
      guard let w = window(args) else { return result(nil) }
      let before = windowInfo(w)
      w.styleMask = [.borderless]
      w.isOpaque = false
      w.backgroundColor = .clear
      w.hasShadow = false
      w.level = .floating
      w.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
      if let fvc = w.contentViewController as? FlutterViewController {
        fvc.backgroundColor = .clear
      }
      if args["clickThrough"] as? Bool == true { w.ignoresMouseEvents = true }
      if args["keyable"] as? Bool == true {
        // Borderless NSWindows refuse key status and the embedder allocates a
        // plain NSWindow, so the only way in is to swap the instance's class.
        object_setClass(w, KeyableWindow.self)
      }
      result(["before": before, "after": windowInfo(w)])

    case "window.setSharingNone":
      guard let w = window(args) else { return result(nil) }
      w.sharingType = .none
      result(windowInfo(w))

    case "window.capture":
      guard let w = window(args) else { return result(nil) }
      result(capture(w, points: args["points"] as? [[Double]] ?? [], savePath: args["savePath"] as? String))

    default:
      result(FlutterMethodNotImplemented)
    }
  }

  @objc func statusItemClicked(_ sender: Any?) {
    channel.invokeMethod("statusItemClicked", arguments: nil)
  }

  private func windowInfo(_ w: NSWindow) -> [String: Any] {
    [
      "class": String(describing: type(of: w)),
      "windowNumber": w.windowNumber,
      "styleMask": w.styleMask.rawValue,
      "isOpaque": w.isOpaque,
      "level": w.level.rawValue,
      "isVisible": w.isVisible,
      "isKey": w.isKeyWindow,
      "canBecomeKey": w.canBecomeKey,
      "canBecomeMain": w.canBecomeMain,
      "hasShadow": w.hasShadow,
      "ignoresMouseEvents": w.ignoresMouseEvents,
      "sharingType": w.sharingType.rawValue,
      "collectionBehavior": w.collectionBehavior.rawValue,
      "contentVC": w.contentViewController.map { String(describing: type(of: $0)) } ?? "nil",
      "delegate": w.delegate.map { String(describing: type(of: $0)) } ?? "nil",
      "frame": [w.frame.origin.x, w.frame.origin.y, w.frame.size.width, w.frame.size.height],
      "backingScale": w.backingScaleFactor,
      "onActiveSpace": w.isOnActiveSpace,
    ]
  }

  /// Captures our own window (no Screen Recording permission needed for the
  /// app's own windows) and samples RGBA at the given fractional points.
  /// CGWindowListCreateImage is hidden from Swift in the macOS 15+ SDK, so it
  /// is looked up by name; fine for a spike, not for the product.
  private func capture(_ w: NSWindow, points: [[Double]], savePath: String?) -> [String: Any] {
    typealias Fn = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
    guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else {
      return ["error": "CGWindowListCreateImage not found"]
    }
    let fn = unsafeBitCast(sym, to: Fn.self)
    // kCGWindowListOptionIncludingWindow = 1<<3, kCGWindowImageBoundsIgnoreFraming = 1<<0
    guard let img = fn(.null, 1 << 3, UInt32(w.windowNumber), 1 << 0)?.takeRetainedValue() else {
      return ["error": "capture returned nil"]
    }
    let width = img.width, height = img.height
    var data = [UInt8](repeating: 0, count: width * height * 4)
    guard let ctx = CGContext(
      data: &data, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return ["error": "no context"] }
    ctx.draw(img, in: CGRect(x: 0, y: 0, width: width, height: height))
    var samples: [[Int]] = []
    for p in points where p.count == 2 {
      let x = min(width - 1, max(0, Int(p[0] * Double(width))))
      let y = min(height - 1, max(0, Int(p[1] * Double(height))))
      let i = (y * width + x) * 4
      samples.append([Int(data[i]), Int(data[i + 1]), Int(data[i + 2]), Int(data[i + 3])])
    }
    // Where is the white bar along the middle row? (-1 if none.)
    var barX = -1
    let row = height / 2
    for x in 0..<width {
      let i = (row * width + x) * 4
      if data[i] > 240 && data[i + 1] > 240 && data[i + 2] > 240 { barX = x; break }
    }
    if let savePath {
      let rep = NSBitmapImageRep(cgImage: img)
      try? rep.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: savePath))
    }
    return ["width": width, "height": height, "samples": samples, "barX": barX]
  }
}
