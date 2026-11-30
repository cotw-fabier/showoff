// Spike 2: IOSurface-backed Flutter external texture with a pluggable source.
//
// (This file took over MainFlutterWindow.swift's slot in the Xcode project;
// the app has no runner window at all.)
//
// The integrator contract is the two C functions at the bottom:
//
//   int32_t spike_texture_present(int64_t texture_id, IOSurfaceRef surface);
//   int32_t spike_texture_present_id(int64_t texture_id, uint32_t surface_id);
//
// Both are callable from any thread. `present` retains the surface, makes it
// the texture's current frame and tells Flutter a frame is available.

import Cocoa
import CoreVideo
import FlutterMacOS
import IOSurface

final class SurfaceTexture: NSObject, FlutterTexture {
  private var lock = os_unfair_lock()
  private var current: IOSurfaceRef?
  private var currentBuffer: CVPixelBuffer?
  // Small cache so a 2-3 surface swap chain does not re-wrap every frame.
  private var wrappers: [(IOSurfaceID, CVPixelBuffer)] = []
  private var presented: Int64 = 0
  private var copied: Int64 = 0
  private var wrapsCreated: Int64 = 0
  // Intervals between engine pulls (raster thread), i.e. the real update rate.
  private var lastCopyNanos: UInt64 = 0
  private var copyIntervalsMs: [Double] = []
  // From a frame being presented to the engine pulling it (oldest unpulled frame).
  private var pendingPresentNanos: UInt64 = 0
  private var presentToPullMs: [Double] = []

  weak var registry: FlutterTextureRegistry?
  private(set) var textureId: Int64 = 0

  func register(with registry: FlutterTextureRegistry) -> Int64 {
    self.registry = registry
    textureId = registry.register(self)
    return textureId
  }

  /// Any thread.
  func present(_ surface: IOSurfaceRef) {
    os_unfair_lock_lock(&lock)
    if current !== surface {
      current = surface
      currentBuffer = nil
    }
    presented += 1
    if pendingPresentNanos == 0 { pendingPresentNanos = DispatchTime.now().uptimeNanoseconds }
    os_unfair_lock_unlock(&lock)
    registry?.textureFrameAvailable(textureId)
  }

  /// Called by the engine on the raster thread.
  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    os_unfair_lock_lock(&lock)
    defer { os_unfair_lock_unlock(&lock) }
    copied += 1
    let now = DispatchTime.now().uptimeNanoseconds
    if lastCopyNanos != 0, copyIntervalsMs.count < 100_000 {
      copyIntervalsMs.append(Double(now - lastCopyNanos) / 1e6)
    }
    lastCopyNanos = now
    if pendingPresentNanos != 0 {
      presentToPullMs.append(Double(now - pendingPresentNanos) / 1e6)
      pendingPresentNanos = 0
    }
    if currentBuffer == nil, let surface = current {
      let sid = IOSurfaceGetID(surface)
      if let hit = wrappers.first(where: { $0.0 == sid }) {
        currentBuffer = hit.1
      } else {
        var out: Unmanaged<CVPixelBuffer>?
        let attrs = [kCVPixelBufferMetalCompatibilityKey: true] as CFDictionary
        let rc = CVPixelBufferCreateWithIOSurface(kCFAllocatorDefault, surface, attrs, &out)
        if rc == kCVReturnSuccess, let pb = out?.takeRetainedValue() {
          wrapsCreated += 1
          wrappers.append((sid, pb))
          if wrappers.count > 4 { wrappers.removeFirst() }
          currentBuffer = pb
        }
      }
    }
    guard let pb = currentBuffer else { return nil }
    return Unmanaged.passRetained(pb)
  }

  func stats(reset: Bool) -> [String: Any] {
    os_unfair_lock_lock(&lock)
    defer { os_unfair_lock_unlock(&lock) }
    let v = copyIntervalsMs.sorted()
    func q(_ p: Double) -> Double { v.isEmpty ? 0 : (v[Int(Double(v.count - 1) * p)] * 100).rounded() / 100 }
    let l = presentToPullMs.sorted()
    func ql(_ p: Double) -> Double { l.isEmpty ? 0 : (l[Int(Double(l.count - 1) * p)] * 100).rounded() / 100 }
    let out: [String: Any] = [
      "presentToPullMs": ["n": l.count, "median": ql(0.5), "p95": ql(0.95), "max": ql(1)] as [String: Any],
      "presented": presented, "copied": copied, "wrapsCreated": wrapsCreated,
      "copyIntervalMs": [
        "n": v.count, "min": q(0), "median": q(0.5), "p95": q(0.95), "p99": q(0.99), "max": q(1),
        "over25ms": v.filter { $0 > 25 }.count,
      ] as [String: Any],
    ]
    if reset {
      copyIntervalsMs.removeAll(keepingCapacity: true)
      presentToPullMs.removeAll(keepingCapacity: true)
    }
    return out
  }
}

/// Global table so the C entry points can find a texture by id from any thread.
enum SurfaceTextureTable {
  private static var lock = os_unfair_lock()
  private static var table: [Int64: SurfaceTexture] = [:]

  static func add(_ t: SurfaceTexture) {
    os_unfair_lock_lock(&lock); table[t.textureId] = t; os_unfair_lock_unlock(&lock)
  }
  static func remove(_ id: Int64) -> SurfaceTexture? {
    os_unfair_lock_lock(&lock); defer { os_unfair_lock_unlock(&lock) }
    return table.removeValue(forKey: id)
  }
  static func get(_ id: Int64) -> SurfaceTexture? {
    os_unfair_lock_lock(&lock); defer { os_unfair_lock_unlock(&lock) }
    return table[id]
  }
}

// MARK: - C ABI for the integrator (Rust compositor)

/// `surface` is an `IOSurfaceRef` (borrowed; retained here while current).
/// Returns 0 on success, -1 if the texture id is unknown.
@_cdecl("spike_texture_present")
public func spike_texture_present(_ textureId: Int64, _ surface: UnsafeRawPointer) -> Int32 {
  guard let t = SurfaceTextureTable.get(textureId) else { return -1 }
  let s = Unmanaged<IOSurfaceRef>.fromOpaque(surface).takeUnretainedValue()
  t.present(s)
  return 0
}

/// Same, with the surface named by its `IOSurfaceID` (`IOSurfaceGetID`).
/// Returns -2 if `IOSurfaceLookup` cannot find it.
@_cdecl("spike_texture_present_id")
public func spike_texture_present_id(_ textureId: Int64, _ surfaceId: UInt32) -> Int32 {
  guard let t = SurfaceTextureTable.get(textureId) else { return -1 }
  guard let s = IOSurfaceLookup(surfaceId) else { return -2 }
  t.present(s)
  return 0
}

// Addresses of the two C entry points, for handing to Dart / Rust as plain
// integers. Keep these in the same file as the @_cdecl functions: taking a
// @convention(c) reference to them from another file makes a non-WMO (debug)
// build emit the C symbol twice and the link fails with duplicate symbols.
let spikeTexturePresentAddress: Int = {
  let f: @convention(c) (Int64, UnsafeRawPointer) -> Int32 = spike_texture_present
  return unsafeBitCast(f, to: Int.self)
}()
let spikeTexturePresentIdAddress: Int = {
  let f: @convention(c) (Int64, UInt32) -> Int32 = spike_texture_present_id
  return unsafeBitCast(f, to: Int.self)
}()

// MARK: - Test pattern sources

func makeSurface(width: Int, height: Int) -> IOSurfaceRef? {
  let props: [CFString: Any] = [
    kIOSurfaceWidth: width,
    kIOSurfaceHeight: height,
    kIOSurfaceBytesPerElement: 4,
    kIOSurfacePixelFormat: kCVPixelFormatType_32BGRA,
  ]
  return IOSurfaceCreate(props as CFDictionary)
}

/// Draws a white vertical bar moving over a solid background. Only the bar
/// columns are touched per frame, so the CPU cost of the generator does not
/// drown the numbers we are after.
final class BarPainter {
  static let barWidth = 96
  // BGRA bytes: background is R=40 G=40 B=200.
  static let background: UInt32 = 0xFF28_28C8
  static let white: UInt32 = 0xFFFF_FFFF
  private var lastX: [IOSurfaceID: Int] = [:]

  func fill(_ s: IOSurfaceRef) {
    IOSurfaceLock(s, [], nil)
    let w = IOSurfaceGetWidth(s), h = IOSurfaceGetHeight(s), stride = IOSurfaceGetBytesPerRow(s)
    let base = IOSurfaceGetBaseAddress(s)
    for y in 0..<h {
      let row = (base + y * stride).assumingMemoryBound(to: UInt32.self)
      for x in 0..<w { row[x] = BarPainter.background }
    }
    IOSurfaceUnlock(s, [], nil)
  }

  func paint(_ s: IOSurfaceRef, frame: Int) {
    let w = IOSurfaceGetWidth(s), h = IOSurfaceGetHeight(s), stride = IOSurfaceGetBytesPerRow(s)
    let x = (frame * 16) % (w - BarPainter.barWidth)
    let sid = IOSurfaceGetID(s)
    IOSurfaceLock(s, [], nil)
    let base = IOSurfaceGetBaseAddress(s)
    func column(_ x0: Int, _ color: UInt32) {
      for y in 0..<h {
        let row = (base + y * stride).assumingMemoryBound(to: UInt32.self)
        for dx in 0..<BarPainter.barWidth { row[x0 + dx] = color }
      }
    }
    if let old = lastX[sid] { column(old, BarPainter.background) }
    column(x, BarPainter.white)
    lastX[sid] = x
    IOSurfaceUnlock(s, [], nil)
  }
}

/// A frame source on its own high-priority timer queue.
///
/// - `internal`: one surface updated in place, presented via the Swift object.
/// - `external`: stands in for the Rust compositor. It owns a three-surface
///   swap chain, knows nothing about `SurfaceTexture`, and hands frames over
///   through the C function pointers only (alternating by-pointer and by-id).
final class PatternSource {
  typealias PresentFn = @convention(c) (Int64, UnsafeRawPointer) -> Int32
  typealias PresentIdFn = @convention(c) (Int64, UInt32) -> Int32

  private let queue = DispatchQueue(label: "spike.pattern", qos: .userInteractive)
  private var timer: DispatchSourceTimer?
  private let painter = BarPainter()
  private var surfaces: [IOSurfaceRef] = []
  private var frame = 0
  private(set) var ticks: Int64 = 0
  private(set) var presentErrors: Int64 = 0
  private var paintNanos: UInt64 = 0

  init?(width: Int, height: Int, external: Bool, fps: Int, textureId: Int64, texture: SurfaceTexture,
        presentFn: Int, presentIdFn: Int) {
    let count = external ? 3 : 1
    for _ in 0..<count {
      guard let s = makeSurface(width: width, height: height) else { return nil }
      painter.fill(s)
      surfaces.append(s)
    }
    let byPtr = unsafeBitCast(presentFn, to: PresentFn.self)
    let byId = unsafeBitCast(presentIdFn, to: PresentIdFn.self)
    let t = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
    t.schedule(deadline: .now(), repeating: .nanoseconds(1_000_000_000 / fps), leeway: .nanoseconds(0))
    t.setEventHandler { [weak self, weak texture] in
      guard let self else { return }
      let s = self.surfaces[self.frame % self.surfaces.count]
      let t0 = DispatchTime.now().uptimeNanoseconds
      self.painter.paint(s, frame: self.frame)
      self.paintNanos += DispatchTime.now().uptimeNanoseconds - t0
      if external {
        let rc: Int32
        if self.frame % 2 == 0 {
          rc = byPtr(textureId, UnsafeRawPointer(Unmanaged.passUnretained(s).toOpaque()))
        } else {
          rc = byId(textureId, IOSurfaceGetID(s))
        }
        if rc != 0 { self.presentErrors += 1 }
      } else {
        texture?.present(s)
      }
      self.frame += 1
      self.ticks += 1
    }
    timer = t
    t.resume()
  }

  func stop() { timer?.cancel(); timer = nil }

  func stats() -> [String: Any] {
    queue.sync {
      [
        "ticks": ticks, "presentErrors": presentErrors,
        "avgPaintMicros": ticks > 0 ? Double(paintNanos) / Double(ticks) / 1000.0 : 0.0,
        "surfaces": surfaces.count,
      ]
    }
  }
}
