import AppKit
import Carbon.HIToolbox
import ScreenCaptureKit

// ============================================================================
// MEASUREMENT ONLY. Not product code.
//
// Active only when SHOWOFF_BENCH is set. It measures the first row of spec
// section 6 in the real app, by the method of the M0 overlay spike
// (docs/notes/20261130141126-4.md): the primary shortcut is posted as a real
// key event with CGEventPost, each overlay panel draws an opaque magenta
// patch in its bottom-left corner, and a 32x32 pt ScreenCaptureKit stream per
// display reports the display time of the first composited frame that
// contains the patch. Each cycle then waits for the overlay's temporary
// hotkeys to be registered, closes the overlay by posting a real Esc, and
// times how long the overlay stays on screen after the close.
//
//   SHOWOFF_BENCH=1               run and exit
//   SHOWOFF_BENCH_CYCLES=50       measured cycles (one more is run first)
//   SHOWOFF_BENCH_GAP=0.06,0.22   idle gap between cycles, seconds, min,max
//   SHOWOFF_BENCH_KEYS=0          do not register the temporary hotkeys
//   SHOWOFF_BENCH_SETTLE=4        seconds between launch and the first press
//
// Needs Screen Recording (for the probe) and permission to post events, both
// for the process that launched the app (the terminal).
// ============================================================================

private let timebase: mach_timebase_info_data_t = {
  var info = mach_timebase_info_data_t()
  mach_timebase_info(&info)
  return info
}()

private func machSeconds(_ ticks: UInt64) -> Double {
  Double(ticks) * Double(timebase.numer) / Double(timebase.denom) / 1e9
}

private func now() -> Double { machSeconds(mach_absolute_time()) }

/// Watches one display's bottom-left corner for the patch.
private final class CornerProbe: NSObject, SCStreamOutput, SCStreamDelegate {
  private var stream: SCStream?
  private let queue = DispatchQueue(label: "showoff.bench.probe", qos: .userInteractive)
  /// (display time, patch present), on the main queue.
  var onFrame: ((Double, Bool) -> Void)?

  func start(display: SCDisplay, heightPoints: CGFloat) async throws {
    let config = SCStreamConfiguration()
    config.sourceRect = CGRect(x: 0, y: heightPoints - 32, width: 32, height: 32)
    config.width = 32
    config.height = 32
    config.pixelFormat = kCVPixelFormatType_32BGRA
    config.colorSpaceName = CGColorSpace.sRGB
    config.minimumFrameInterval = CMTime(value: 1, timescale: 240)
    config.queueDepth = 8
    config.showsCursor = false
    let created = SCStream(
      filter: SCContentFilter(display: display, excludingWindows: []), configuration: config, delegate: self)
    try created.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
    try await created.startCapture()
    stream = created
  }

  func stop() { stream?.stopCapture { _ in } }

  func stream(_ stream: SCStream, didOutputSampleBuffer buffer: CMSampleBuffer, of type: SCStreamOutputType) {
    guard type == .screen,
      let attachments = CMSampleBufferGetSampleAttachmentsArray(buffer, createIfNecessary: false)
        as? [[SCStreamFrameInfo: Any]],
      let first = attachments.first, let raw = first[.status] as? Int,
      SCFrameStatus(rawValue: raw) == .complete, let pixels = buffer.imageBuffer
    else { return }
    let displayTime = (first[.displayTime] as? UInt64).map(machSeconds) ?? 0
    var present = false
    CVPixelBufferLockBaseAddress(pixels, .readOnly)
    if let base = CVPixelBufferGetBaseAddress(pixels) {
      let width = CVPixelBufferGetWidth(pixels)
      let height = CVPixelBufferGetHeight(pixels)
      let stride = CVPixelBufferGetBytesPerRow(pixels)
      let pixel = base.advanced(by: (height * 20 / 32) * stride + (width * 12 / 32) * 4)
        .assumingMemoryBound(to: UInt8.self)
      present = pixel[2] > 170 && pixel[1] < 90 && pixel[0] > 170  // BGRA magenta
    }
    CVPixelBufferUnlockBaseAddress(pixels, .readOnly)
    DispatchQueue.main.async { self.onFrame?(displayTime, present) }
  }

  func stream(_ stream: SCStream, didStopWithError error: Error) {
    FileHandle.standardError.write(Data("bench: probe stopped: \(error)\n".utf8))
  }
}

@MainActor
final class OverlayBench {
  private struct Cycle {
    var post = 0.0
    var core: Double?
    var arrive: Double?
    var flush: Double?
    var presented: [Double?] = []
    var keys: Double?
    var close: Double?
    var gone: [Double?] = []
  }

  private let client: CoreClient
  private let overlay: OverlayController
  private let cycles: Int
  private let gap: ClosedRange<Double>
  private let useKeys: Bool
  private let settle: Double
  private var probes: [CornerProbe] = []
  private var current = Cycle()
  private var done: [Cycle] = []
  private var wallToMach = 0.0
  private var keysWaiter: CheckedContinuation<Bool, Never>?
  private let source = CGEventSource(stateID: .hidSystemState)

  init(client: CoreClient, overlay: OverlayController) {
    self.client = client
    self.overlay = overlay
    let env = ProcessInfo.processInfo.environment
    cycles = env["SHOWOFF_BENCH_CYCLES"].flatMap(Int.init) ?? 50
    let parts = (env["SHOWOFF_BENCH_GAP"] ?? "0.06,0.22").split(separator: ",").compactMap { Double($0) }
    gap = parts.count == 2 && parts[0] <= parts[1] ? parts[0]...parts[1] : 0.06...0.22
    useKeys = env["SHOWOFF_BENCH_KEYS"] != "0"
    settle = env["SHOWOFF_BENCH_SETTLE"].flatMap(Double.init) ?? 4
    overlay.benchPatch = true
    overlay.registersKeys = useKeys
    // A hung run must never leave the screen covered.
    let limit = settle + Double(cycles + 1) * (gap.upperBound + 2.5) + 20
    DispatchQueue.global().asyncAfter(deadline: .now() + limit) {
      FileHandle.standardError.write(Data("bench: HARD TIMEOUT, exiting\n".utf8))
      exit(3)
    }
  }

  private func say(_ text: String) {
    print(text)
    fflush(stdout)
  }

  private func loadAverage() -> String {
    var load = [Double](repeating: 0, count: 3)
    getloadavg(&load, 3)
    return String(format: "%.2f %.2f %.2f", load[0], load[1], load[2])
  }

  func start() {
    Task { await run() }
  }

  private func run() async {
    wallToMach = now() - Date().timeIntervalSince1970
    client.onHotkeyArrival = { [weak self] id, atUnixUs in
      guard let self else { return }
      if id == NativeApp.overlayHotkeyId, self.current.arrive == nil {
        self.current.arrive = now()
        self.current.core = Double(atUnixUs) / 1e6 + self.wallToMach
      } else if id == "overlay.key.escape" {
        self.current.close = now()
      }
    }
    overlay.onShown = { [weak self] in self?.current.flush = now() }
    overlay.onKeysSettled = { [weak self] registered in
      guard let self else { return }
      if registered { self.current.keys = now() }
      self.keysWaiter?.resume(returning: registered)
      self.keysWaiter = nil
    }

    try? await Task.sleep(nanoseconds: UInt64(settle * 1e9))
    let probing = await startProbes()
    say(
      "== showoff bench: displays=\(overlay.displayCount) probe=\(probing) temp_keys=\(useKeys) cycles=\(cycles) (+1 first) "
        + "gap=\(gap.lowerBound)...\(gap.upperBound)s load \(loadAverage())")
    guard probing else {
      say("bench: no capture probe (Screen Recording missing for the launching process?); nothing measured")
      exit(2)
    }

    for index in 0...cycles {
      await cycle(index)
      try? await Task.sleep(nanoseconds: UInt64(Double.random(in: gap) * 1e9))
    }
    report()
    for probe in probes { probe.stop() }
    exit(0)
  }

  private func startProbes() async -> Bool {
    guard CGPreflightScreenCaptureAccess(),
      let content = try? await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
    else { return false }
    for (index, screen) in NSScreen.screens.enumerated() {
      guard let display = content.displays.first(where: { $0.displayID == screen.displayID }) else { return false }
      let probe = CornerProbe()
      probe.onFrame = { [weak self] displayTime, present in
        MainActor.assumeIsolated { self?.frame(index, displayTime, present) }
      }
      do {
        try await probe.start(display: display, heightPoints: screen.frame.height)
      } catch {
        return false
      }
      probes.append(probe)
    }
    try? await Task.sleep(nanoseconds: 500_000_000)
    return !probes.isEmpty
  }

  private func frame(_ display: Int, _ displayTime: Double, _ present: Bool) {
    guard display < current.presented.count else { return }
    if present, current.presented[display] == nil, displayTime > current.post {
      current.presented[display] = displayTime
    }
    if !present, let close = current.close, current.gone[display] == nil, displayTime > close {
      current.gone[display] = displayTime
    }
  }

  private func post(_ key: Int, _ flags: CGEventFlags) {
    for down in [true, false] {
      guard let event = CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(key), keyDown: down) else { continue }
      event.flags = flags
      event.post(tap: .cghidEventTap)
    }
  }

  private func wait(upTo seconds: Double, until condition: () -> Bool) async {
    let deadline = now() + seconds
    while !condition(), now() < deadline {
      try? await Task.sleep(nanoseconds: 2_000_000)
    }
  }

  private func cycle(_ index: Int) async {
    let count = overlay.displayCount
    current = Cycle()
    current.presented = Array(repeating: nil, count: count)
    current.gone = Array(repeating: nil, count: count)
    current.post = now()
    post(kVK_ANSI_2, [.maskCommand, .maskShift])
    await wait(upTo: 1.5) { self.current.presented.allSatisfy { $0 != nil } }
    if !overlay.isOpen {
      say("cycle \(index): the overlay did not open (shortcut not delivered)")
      done.append(current)
      return
    }
    if useKeys {
      // Close with a real Esc, which only works once the temporary hotkeys
      // are registered. Never post it otherwise: it would go to another app.
      if current.keys == nil {
        _ = await withCheckedContinuation { (continuation: CheckedContinuation<Bool, Never>) in
          keysWaiter = continuation
          DispatchQueue.main.asyncAfter(deadline: .now() + 3) {
            MainActor.assumeIsolated {
              self.keysWaiter?.resume(returning: false)
              self.keysWaiter = nil
            }
          }
        }
      }
      if current.keys != nil {
        post(kVK_Escape, [])
        await wait(upTo: 1.5) { !self.overlay.isOpen }
      }
    }
    if overlay.isOpen {
      if useKeys { say("cycle \(index): Esc did not close the overlay; closing directly") }
      current.close = now()
      overlay.close()
    }
    await wait(upTo: 1.0) { self.current.gone.allSatisfy { $0 != nil } }
    // Let the unregistrations finish before the next press.
    try? await Task.sleep(nanoseconds: 40_000_000)
    done.append(current)
  }

  private func line(_ name: String, _ values: [Double?]) {
    let first = values.first.flatMap { $0 }
    let rest = values.dropFirst().compactMap { $0 }.sorted()
    guard !rest.isEmpty else {
      say(String(format: "   %-22@ no samples", name as NSString))
      return
    }
    let n = rest.count
    let median = n % 2 == 1 ? rest[n / 2] : (rest[n / 2 - 1] + rest[n / 2]) / 2
    let p95 = rest[max(0, Int((0.95 * Double(n)).rounded(.up)) - 1)]
    say(
      String(
        format: "   %-22@ n=%-3d min=%6.2f median=%6.2f p95=%6.2f max=%6.2f  first=%@", name as NSString, n,
        rest[0], median, p95, rest[n - 1], first.map { String(format: "%6.2f", $0) } ?? "   n/a"))
  }

  private func report() {
    func ms(_ a: Double?, _ b: Double?) -> Double? {
      guard let a, let b else { return nil }
      return (a - b) * 1000
    }
    let names = NSScreen.screens.map {
      "\($0.localizedName) \(Int($0.frame.width * $0.backingScaleFactor))x\(Int($0.frame.height * $0.backingScaleFactor))px \($0.maximumFramesPerSecond)Hz"
    }
    say("-- times in ms; stats over cycles 2..\(done.count), first cycle apart; load now \(loadAverage())")
    for (display, name) in names.enumerated() {
      say("-- display \(display): \(name)")
      line("post_to_presented", done.map { ms($0.presented.count > display ? $0.presented[display] : nil, $0.post) })
      line("close_to_gone", done.map { ms($0.gone.count > display ? $0.gone[display] : nil, $0.close) })
    }
    say("-- ALL DISPLAYS (worst per cycle)")
    line("post_to_core", done.map { ms($0.core, $0.post) })
    line("core_to_swift", done.map { ms($0.arrive, $0.core) })
    line("swift_to_flush", done.map { ms($0.flush, $0.arrive) })
    line(
      "post_to_presented",
      done.map { c in c.presented.contains { $0 == nil } ? nil : ms(c.presented.compactMap { $0 }.max(), c.post) })
    line("flush_to_keys_ready", done.map { ms($0.keys, $0.flush) })
    line(
      "close_to_gone",
      done.map { c in c.gone.contains { $0 == nil } ? nil : ms(c.gone.compactMap { $0 }.max(), c.close) })
    let missed = done.filter { c in c.presented.contains { $0 == nil } }.count
    say("-- cycles with a display never seen presented: \(missed) of \(done.count)")
  }
}
