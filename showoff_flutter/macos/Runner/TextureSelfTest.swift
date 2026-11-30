import AppKit
import CoreVideo
import IOSurface

// ============================================================================
// DEBUG SELF-TEST. Not product code.
//
// Active only when SHOWOFF_DEBUG_TEXTURE is set in the environment. It proves
// the `showoff/texture` plugin (TextureChannel.swift) without Dart: no Flutter
// window shows these textures, so this side plays the engine's raster thread
// itself and calls `copyPixelBuffer` as the engine would. The engine's real
// texture registry is used for register, `textureFrameAvailable` and
// unregister.
//
//   SHOWOFF_DEBUG_TEXTURE=1     Swift-made IOSurfaces of several sizes and
//                               colours, handed in through the same C entry
//                               point the core calls (`editorSurfacePresenter`);
//                               retention; three threads at once with a
//                               dispose in the middle.
//   SHOWOFF_DEBUG_TEXTURE=core  all of the above, then the real core: a
//                               400x300 pt region capture of the main display
//                               (not copied, not saved; it lands in the
//                               library under SHOWOFF_DATA_DIR), `edit.open`,
//                               `edit.attach_texture`, a `set_crop`,
//                               `edit.close`. Needs Screen Recording.
//
// Prints `showoff[texture-selftest] …` lines on stderr, ends with a PASS or
// FAIL line and quits the app. Always run with SHOWOFF_DATA_DIR on a temp
// directory.
// ============================================================================
@MainActor
final class TextureSelfTest {
  private let channel: TextureChannel
  private let client: CoreClient?
  private let withCore: Bool
  private var failures: [String] = []

  init(channel: TextureChannel, client: CoreClient?, mode: String) {
    self.channel = channel
    self.client = client
    withCore = mode == "core"
  }

  func start() {
    Task {
      // Let the engine and the core settle.
      try? await Task.sleep(nanoseconds: 1_000_000_000)
      await sizesAndColours()
      await retention()
      await threeThreads()
      if withCore { await realCore() }
      log(failures.isEmpty ? "PASS" : "FAIL: \(failures.joined(separator: "; "))")
      NSApp.terminate(nil)
    }
  }

  // MARK: Local

  private struct Colour {
    let name: String
    /// BGRA in memory, read as a little-endian UInt32: 0xAARRGGBB.
    let pixel: UInt32
  }

  /// One frame at a time: present on a "render" queue, pull on a "raster"
  /// queue, check size, identity (no copy) and the centre pixel.
  private func sizesAndColours() async {
    log("-- 1. sizes and colours, one frame at a time")
    let texture = channel.create()
    let frames: [(Int, Int, Colour)] = [
      (640, 400, Colour(name: "red", pixel: 0xFFFF_0000)),
      (320, 200, Colour(name: "green", pixel: 0xFF00_FF00)),
      (1201, 803, Colour(name: "blue", pixel: 0xFF00_00FF)),
      (64, 64, Colour(name: "white", pixel: 0xFFFF_FFFF)),
      (3024, 1964, Colour(name: "grey", pixel: 0xFF80_8080)),
    ]
    let id = texture.id
    for (width, height, colour) in frames {
      guard let surface = Self.makeSurface(width: width, height: height, fill: colour.pixel) else {
        fail("IOSurfaceCreate \(width)x\(height)")
        continue
      }
      await Self.on(Self.render) { Self.presentThroughEntryPoint(id, surface) }
      let pulled = await Self.on(Self.raster) { () -> (Int, Int, Bool, UInt32)? in
        guard let buffer = texture.copyPixelBuffer()?.takeRetainedValue() else { return nil }
        let same = CVPixelBufferGetIOSurface(buffer)?.takeUnretainedValue() === surface
        return (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer), same, Self.centrePixel(buffer))
      }
      guard let (w, h, same, centre) = pulled else {
        fail("no frame pulled after presenting \(width)x\(height)")
        continue
      }
      let ok = w == width && h == height && same && centre == colour.pixel
      log(
        "present \(width)x\(height) \(colour.name) -> pulled \(w)x\(h) same_surface=\(same) "
          + "centre=0x\(String(centre, radix: 16)) \(ok ? "ok" : "WRONG")")
      if !ok { fail("frame \(width)x\(height) \(colour.name)") }
    }
    let stats = texture.stats
    log("texture \(id): presented=\(stats.presented) pulled=\(stats.pulled) wrap_failures=\(stats.wrapFailures)")
    channel.dispose(id)
    channel.dispose(id)  // a second dispose is a no-op
    channel.dispose(987_654)  // so is an unknown id
  }

  /// Only the newest frame is held: after three presents the first two
  /// surfaces are back at their own retain count; after dispose, all three.
  private func retention() async {
    log("-- 2. only the newest frame is held")
    let texture = channel.create()
    let id = texture.id
    let surfaces = (0..<3).compactMap { _ in Self.makeSurface(width: 256, height: 128, fill: 0xFF20_4060) }
    guard surfaces.count == 3 else { return fail("IOSurfaceCreate for retention") }
    let baseline = surfaces.map { CFGetRetainCount($0) }
    for surface in surfaces {
      await Self.on(Self.render) { Self.presentThroughEntryPoint(id, surface) }
    }
    let afterPresents = surfaces.map { CFGetRetainCount($0) }
    // A pull and its release, as the engine would do.
    _ = await Self.on(Self.raster) { texture.copyPixelBuffer()?.takeRetainedValue() != nil }
    let afterPull = surfaces.map { CFGetRetainCount($0) }
    channel.dispose(id)
    let afterDispose = surfaces.map { CFGetRetainCount($0) }
    log("retain counts: baseline=\(baseline) after_3_presents=\(afterPresents) after_pull=\(afterPull) after_dispose=\(afterDispose)")
    let olderReleased = afterPresents[0] == baseline[0] && afterPresents[1] == baseline[1]
    let newestHeld = afterPresents[2] > baseline[2]
    let allReleased = afterDispose == baseline
    log("older two released=\(olderReleased) newest held=\(newestHeld) all released after dispose=\(allReleased)")
    if !(olderReleased && newestHeld && allReleased) { fail("retention") }
  }

  /// A "core" thread presenting at about 240 Hz from a three-surface pool
  /// that is replaced with a new size every 60 frames, a "raster" thread
  /// pulling at about 120 Hz and holding each buffer a moment, and the main
  /// thread disposing the texture while both run.
  private func threeThreads() async {
    log("-- 3. three threads, size changes, dispose while presenting")
    let texture = channel.create()
    let id = texture.id
    let sizes = [(800, 600), (400, 300), (1024, 256), (1920, 1080)]
    let validSizes = Set(sizes.map { "\($0.0)x\($0.1)" })
    let state = StressState()
    let ignoredBefore = EditorTextureTable.ignoredCount

    let renderThread = Thread {
      var frame = 0
      var pool: [IOSurfaceRef] = []
      while !state.stop {
        if frame % 60 == 0 {
          let (w, h) = sizes[(frame / 60) % sizes.count]
          pool = (0..<3).compactMap { _ in Self.makeSurface(width: w, height: h, fill: 0xFF00_0000 | UInt32(frame & 0xFF)) }
        }
        if pool.count == 3 { Self.presentThroughEntryPoint(id, pool[frame % 3]) }
        state.add(presents: 1)
        frame += 1
        usleep(4_000)
      }
      state.renderDone()
    }
    let rasterThread = Thread {
      while !state.stop {
        if let buffer = texture.copyPixelBuffer()?.takeRetainedValue() {
          let size = "\(CVPixelBufferGetWidth(buffer))x\(CVPixelBufferGetHeight(buffer))"
          let backed = CVPixelBufferGetIOSurface(buffer) != nil
          state.add(pulls: 1, bad: validSizes.contains(size) && backed ? 0 : 1, size: size)
          usleep(2_000)  // "drawing" with it
        } else {
          state.add(empty: 1)
        }
        usleep(6_000)
      }
      state.rasterDone()
    }
    renderThread.name = "selftest.core-render"
    rasterThread.name = "selftest.raster"
    renderThread.start()
    rasterThread.start()

    try? await Task.sleep(nanoseconds: 1_500_000_000)
    let beforeDispose = texture.stats
    channel.dispose(id)
    try? await Task.sleep(nanoseconds: 500_000_000)
    state.stop = true
    while !state.finished { try? await Task.sleep(nanoseconds: 10_000_000) }

    let after = texture.stats
    let counts = state.snapshot()
    let ignored = EditorTextureTable.ignoredCount - ignoredBefore
    log(
      "before dispose: presented=\(beforeDispose.presented) pulled=\(beforeDispose.pulled) "
        + "replaced_unpulled=\(beforeDispose.replacedUnpulled) pulled_empty=\(beforeDispose.pulledEmpty)")
    log(
      "after: presents_sent=\(counts.presents) pulls_with_frame=\(counts.pulls) pulls_empty=\(counts.empty) "
        + "bad_frames=\(counts.bad) sizes_seen=\(counts.sizes.sorted()) "
        + "presents_ignored_after_dispose=\(ignored) dropped_in_flight=\(after.droppedAfterDispose) "
        + "pulled_after_dispose=\(after.pulled - beforeDispose.pulled)")
    let ok =
      counts.bad == 0 && counts.sizes.count == sizes.count && ignored > 0 && counts.empty > 0
      && texture.copyPixelBuffer() == nil
    if !ok { fail("three threads") }
    log(ok ? "three threads ok" : "three threads WRONG")
  }

  // MARK: Real core

  private struct TakeRequest: Encodable {
    let target: CaptureTarget
    let copy: Bool
    let save: Bool
  }
  private struct EditStateReply: Decodable {
    let session: UInt64
    let revision: UInt64
    let outputWidthPx: Int
    let outputHeightPx: Int
  }
  private struct AttachRequest: Encodable {
    let session: UInt64
    let texture: Int64
  }
  private struct PixelRect: Encodable {
    let x: Double
    let y: Double
    let w: Double
    let h: Double
  }
  private struct SetCrop: Encodable {
    let kind = "set_crop"
    let crop: PixelRect
  }
  private struct ApplyRequest: Encodable {
    let session: UInt64
    let command: SetCrop
  }
  private struct SessionRef: Encodable {
    let session: UInt64
  }

  private func realCore() async {
    log("-- 4. real core: capture, edit.open, edit.attach_texture, set_crop, edit.close")
    guard let client else { return fail("no core client") }
    guard client.library.setSurfacePresenter != nil else { return fail("so_set_surface_presenter absent") }
    do {
      let rect = CoreRect(CGRect(x: 100, y: 100, width: 400, height: 300))
      let item: CaptureItem = try await client.call(
        .captureTake,
        TakeRequest(target: .region(display: CGMainDisplayID(), rect: rect), copy: false, save: false))
      log("captured \(item.id) \(item.widthPx)x\(item.heightPx)")
      let opened = Date()
      let state: EditStateReply = try await client.call(.editOpen, ItemId(id: item.id))
      log(
        "edit.open: session=\(state.session) output=\(state.outputWidthPx)x\(state.outputHeightPx) "
          + "in \(Self.ms(since: opened)) ms")
      let texture = channel.create()
      let attached = Date()
      try await client.send(.editAttachTexture, AttachRequest(session: state.session, texture: texture.id))
      log("edit.attach_texture texture=\(texture.id) replied in \(Self.ms(since: attached)) ms")
      if await waitForPresents(texture, atLeast: 1, seconds: 20) {
        log("first present \(Self.ms(since: attached)) ms after attach")
        await checkPulled(texture, width: state.outputWidthPx, height: state.outputHeightPx, label: "attach")
      } else {
        fail("no present within 20 s of edit.attach_texture")
      }

      let before = texture.stats.presented
      let crop = PixelRect(x: 10, y: 20, w: Double(state.outputWidthPx / 2), h: Double(state.outputHeightPx / 3))
      let applied = Date()
      let cropped: EditStateReply = try await client.call(
        .editApply, ApplyRequest(session: state.session, command: SetCrop(crop: crop)))
      log("set_crop: output=\(cropped.outputWidthPx)x\(cropped.outputHeightPx) revision=\(cropped.revision)")
      if await waitForPresents(texture, atLeast: before + 1, seconds: 10) {
        log("present after set_crop \(Self.ms(since: applied)) ms after the call")
        await checkPulled(texture, width: cropped.outputWidthPx, height: cropped.outputHeightPx, label: "crop")
      } else {
        fail("no present within 10 s of set_crop")
      }

      let closed: CaptureItem = try await client.call(.editClose, SessionRef(session: state.session))
      channel.dispose(texture.id)
      let stats = texture.stats
      log(
        "edit.close: edited=\(closed.edited ?? false) media=\((closed.mediaPath as NSString).lastPathComponent); "
          + "texture presented=\(stats.presented) pulled=\(stats.pulled) wrap_failures=\(stats.wrapFailures)")
    } catch {
      fail("core: \(error)")
    }
  }

  private func waitForPresents(_ texture: EditorTexture, atLeast count: Int64, seconds: Double) async -> Bool {
    let deadline = Date().addingTimeInterval(seconds)
    while Date() < deadline {
      if texture.stats.presented >= count { return true }
      try? await Task.sleep(nanoseconds: 5_000_000)
    }
    return false
  }

  private func checkPulled(_ texture: EditorTexture, width: Int, height: Int, label: String) async {
    let pulled = await Self.on(Self.raster) { () -> (Int, Int, OSType, UInt32)? in
      guard let buffer = texture.copyPixelBuffer()?.takeRetainedValue() else { return nil }
      return (
        CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer), CVPixelBufferGetPixelFormatType(buffer),
        Self.centrePixel(buffer)
      )
    }
    guard let (w, h, format, centre) = pulled else { return fail("\(label): nothing pulled") }
    let ok = w == width && h == height
    log(
      "\(label): pulled \(w)x\(h) format=\(Self.fourCC(format)) centre=0x\(String(centre, radix: 16)) "
        + "expected \(width)x\(height) \(ok ? "ok" : "WRONG")")
    if !ok { fail("\(label) size") }
  }

  // MARK: Helpers

  private static let render = DispatchQueue(label: "selftest.render", qos: .userInteractive)
  private static let raster = DispatchQueue(label: "selftest.raster", qos: .userInteractive)

  private static func on<T>(_ queue: DispatchQueue, _ work: @escaping () -> T) async -> T {
    await withCheckedContinuation { continuation in
      queue.async { continuation.resume(returning: work()) }
    }
  }

  /// Exactly what the core does: the registered C function, a +0 surface.
  nonisolated private static func presentThroughEntryPoint(_ texture: Int64, _ surface: IOSurfaceRef) {
    let presenter: CoreLibrary.SurfacePresenter = editorSurfacePresenter
    withExtendedLifetime(surface) {
      presenter(nil, texture, Unmanaged.passUnretained(surface).toOpaque())
    }
  }

  nonisolated private static func makeSurface(width: Int, height: Int, fill: UInt32) -> IOSurfaceRef? {
    let properties: [CFString: Any] = [
      kIOSurfaceWidth: width, kIOSurfaceHeight: height, kIOSurfaceBytesPerElement: 4,
      kIOSurfacePixelFormat: kCVPixelFormatType_32BGRA,
    ]
    guard let surface = IOSurfaceCreate(properties as CFDictionary) else { return nil }
    IOSurfaceLock(surface, [], nil)
    let base = IOSurfaceGetBaseAddress(surface)
    let stride = IOSurfaceGetBytesPerRow(surface)
    for y in 0..<height {
      let row = (base + y * stride).assumingMemoryBound(to: UInt32.self)
      for x in 0..<width { row[x] = fill }
    }
    IOSurfaceUnlock(surface, [], nil)
    return surface
  }

  nonisolated private static func centrePixel(_ buffer: CVPixelBuffer) -> UInt32 {
    CVPixelBufferLockBaseAddress(buffer, .readOnly)
    defer { CVPixelBufferUnlockBaseAddress(buffer, .readOnly) }
    guard let base = CVPixelBufferGetBaseAddress(buffer) else { return 0 }
    let x = CVPixelBufferGetWidth(buffer) / 2
    let y = CVPixelBufferGetHeight(buffer) / 2
    return (base + y * CVPixelBufferGetBytesPerRow(buffer)).assumingMemoryBound(to: UInt32.self)[x]
  }

  private static func fourCC(_ code: OSType) -> String {
    String(bytes: [24, 16, 8, 0].map { UInt8((code >> $0) & 0xFF) }, encoding: .ascii) ?? "\(code)"
  }

  private static func ms(since start: Date) -> String {
    String(format: "%.1f", Date().timeIntervalSince(start) * 1000)
  }

  private func fail(_ what: String) {
    failures.append(what)
    log("FAILED: \(what)")
  }

  private func log(_ line: String) {
    FileHandle.standardError.write(Data("showoff[texture-selftest] \(line)\n".utf8))
  }
}

/// Counters shared by the stress threads.
private final class StressState: @unchecked Sendable {
  private let lock = NSLock()
  private var presents = 0
  private var pulls = 0
  private var empty = 0
  private var bad = 0
  private var sizes = Set<String>()
  private var done = 0
  private var stopFlag = false

  var stop: Bool {
    get { lock.withLock { stopFlag } }
    set { lock.withLock { stopFlag = newValue } }
  }
  var finished: Bool { lock.withLock { done == 2 } }

  func add(presents p: Int = 0, pulls q: Int = 0, empty e: Int = 0, bad b: Int = 0, size: String? = nil) {
    lock.withLock {
      presents += p
      pulls += q
      empty += e
      bad += b
      if let size { sizes.insert(size) }
    }
  }
  func renderDone() { lock.withLock { done += 1 } }
  func rasterDone() { lock.withLock { done += 1 } }

  func snapshot() -> (presents: Int, pulls: Int, empty: Int, bad: Int, sizes: Set<String>) {
    lock.withLock { (presents, pulls, empty, bad, sizes) }
  }
}
