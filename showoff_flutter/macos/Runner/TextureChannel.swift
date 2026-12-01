import Cocoa
import CoreVideo
import FlutterMacOS
import IOSurface

/// The `showoff/texture` method channel and the editor's frame presenter
/// (wave 20261130164613, "Contract additions").
///
/// Channel methods (arguments are a map):
///
/// - `create {}` -> `Int` texture id. Registers a `FlutterTexture` with the
///   engine's texture registry. One engine serves every Flutter window, so
///   the id is valid in any of them.
/// - `dispose {texture}` -> null. Unregisters it. Unknown ids are ignored, so
///   a second dispose is harmless.
///
/// Frames come from the core, not from Dart: Dart passes the id to
/// `edit.attach_texture`, and the core calls `editorSurfacePresenter` on its
/// engine thread with `(ctx, texture id, IOSurfaceRef at +0)` after every
/// frame. The surface is wrapped, not copied, in a `CVPixelBuffer` (which
/// retains it) and becomes the texture's only frame; the engine then pulls it
/// with `copyPixelBuffer` on its raster thread.
///
/// Threads: presents on the core's engine thread, pulls on the raster thread,
/// create and dispose on the main thread. Each texture's state is behind its
/// own lock; the id table behind another. Nothing blocks for longer than a
/// pointer swap.
@MainActor
final class TextureChannel {
  private let channel: FlutterMethodChannel
  private let registry: FlutterTextureRegistry

  /// The live channel, for the debug self-test.
  private(set) static weak var shared: TextureChannel?

  init(messenger: FlutterBinaryMessenger, registry: FlutterTextureRegistry) {
    self.registry = registry
    channel = FlutterMethodChannel(name: "showoff/texture", binaryMessenger: messenger)
    channel.setMethodCallHandler { [weak self] call, result in
      MainActor.assumeIsolated {
        guard let self else { return result(FlutterMethodNotImplemented) }
        self.handle(call, result)
      }
    }
    Self.shared = self
  }

  private func handle(_ call: FlutterMethodCall, _ result: @escaping FlutterResult) {
    let arguments = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "create":
      result(NSNumber(value: create().id))
    case "dispose":
      guard let id = (arguments["texture"] as? NSNumber)?.int64Value else {
        return result(FlutterError(code: "invalid_argument", message: "dispose needs {texture: int}", details: nil))
      }
      dispose(id)
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  /// Register a new texture. The path the channel's `create` takes.
  func create() -> EditorTexture {
    let texture = EditorTexture(registry: registry)
    texture.id = registry.register(texture)
    EditorTextureTable.add(texture)
    return texture
  }

  /// Unregister a texture. The path the channel's `dispose` takes. A present
  /// already in flight on the engine thread may still land on the object; it
  /// is dropped there.
  func dispose(_ id: Int64) {
    guard let texture = EditorTextureTable.remove(id) else { return }
    texture.dispose()
    registry.unregisterTexture(id)
  }

  /// Hand the presenter to the core. Called once at launch; the app works
  /// without it (the editor then shows no picture).
  static func registerPresenter(with library: CoreLibrary) {
    guard let register = library.setSurfacePresenter else {
      NSLog("showoff: so_set_surface_presenter absent; the editor's picture will not show")
      return
    }
    let status = register(editorSurfacePresenter, nil)
    if status == 0 {
      NSLog("showoff: surface presenter registered")
    } else {
      NSLog("showoff: so_set_surface_presenter failed: %@", library.takeLastError() ?? "status \(status)")
    }
  }
}

/// The function the core calls with each editor frame. `ctx` is unused (the
/// texture table is global); `surface` is a +0 `IOSurfaceRef` valid for the
/// call. Unknown texture ids (already disposed, or never created) are
/// ignored. Must return quickly and never call into the core.
let editorSurfacePresenter: CoreLibrary.SurfacePresenter = { _, texture, surface in
  guard let surface else { return }
  let borrowed = Unmanaged<IOSurfaceRef>.fromOpaque(surface).takeUnretainedValue()
  // The live annotation lens's frames share the presenter (wave
  // 20261201065826, decision 10) on its own token.
  if LiveLensSink.shared.present(texture, borrowed) { return }
  if let target = EditorTextureTable.get(texture) {
    target.present(borrowed)
  } else {
    EditorTextureTable.noteIgnored()
  }
}

/// Texture id to texture, readable from any thread.
enum EditorTextureTable {
  private static let lock = NSLock()
  nonisolated(unsafe) private static var table: [Int64: EditorTexture] = [:]
  nonisolated(unsafe) private static var ignored: Int64 = 0

  static func add(_ texture: EditorTexture) {
    lock.withLock { table[texture.id] = texture }
  }

  static func remove(_ id: Int64) -> EditorTexture? {
    lock.withLock { table.removeValue(forKey: id) }
  }

  static func get(_ id: Int64) -> EditorTexture? {
    lock.withLock { table[id] }
  }

  static func noteIgnored() {
    lock.withLock { ignored += 1 }
  }

  /// Presents for ids that were not in the table.
  static var ignoredCount: Int64 { lock.withLock { ignored } }
}

/// One editor picture: the latest frame the core presented, and nothing
/// older. The core rotates three surfaces and may reuse one two presents
/// later, so holding only the newest keeps within the contract. A new frame
/// may have another size (a crop changes the output size).
final class EditorTexture: NSObject, FlutterTexture, @unchecked Sendable {
  struct Stats {
    var presented: Int64 = 0
    /// Presents that replaced a frame the engine had not pulled yet.
    var replacedUnpulled: Int64 = 0
    var pulled: Int64 = 0
    /// Pulls that returned nothing (before the first frame, or disposed).
    var pulledEmpty: Int64 = 0
    var droppedAfterDispose: Int64 = 0
    var wrapFailures: Int64 = 0
    var lastPresented: (width: Int, height: Int) = (0, 0)
    var lastPulled: (width: Int, height: Int) = (0, 0)
  }

  private let registry: FlutterTextureRegistry
  /// Set once by `TextureChannel.create`, before the texture is in the table.
  var id: Int64 = 0

  private let lock = NSLock()
  private var buffer: CVPixelBuffer?
  private var unpulled = false
  private var disposed = false
  private var counters = Stats()

  private static let wrapAttributes = [kCVPixelBufferMetalCompatibilityKey: true] as CFDictionary

  init(registry: FlutterTextureRegistry) {
    self.registry = registry
  }

  /// Any thread (the core's engine thread). Retains `surface` through the
  /// pixel buffer that wraps it, releases the previous frame.
  func present(_ surface: IOSurfaceRef) {
    var out: Unmanaged<CVPixelBuffer>?
    let status = CVPixelBufferCreateWithIOSurface(kCFAllocatorDefault, surface, Self.wrapAttributes, &out)
    let wrapped = status == kCVReturnSuccess ? out?.takeRetainedValue() : nil
    // The previous frame is released under the lock. That is usually not
    // the last reference (the core keeps its pool); after a size change it
    // may be, and freeing an IOSurface is still quick.
    let accepted: Bool = lock.withLock {
      guard !disposed else {
        counters.droppedAfterDispose += 1
        return false
      }
      guard let wrapped else {
        counters.wrapFailures += 1
        return false
      }
      buffer = wrapped
      if unpulled { counters.replacedUnpulled += 1 }
      unpulled = true
      counters.presented += 1
      counters.lastPresented = (CVPixelBufferGetWidth(wrapped), CVPixelBufferGetHeight(wrapped))
      return true
    }
    if accepted { registry.textureFrameAvailable(id) }
  }

  /// The engine's raster thread. Always the newest frame, +1.
  func copyPixelBuffer() -> Unmanaged<CVPixelBuffer>? {
    lock.withLock {
      guard let buffer else {
        counters.pulledEmpty += 1
        return nil
      }
      unpulled = false
      counters.pulled += 1
      counters.lastPulled = (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer))
      return Unmanaged.passRetained(buffer)
    }
  }

  /// Main thread, from `TextureChannel.dispose`. Drops the frame; later
  /// presents and pulls get nothing.
  func dispose() {
    lock.withLock {
      disposed = true
      buffer = nil
    }
  }

  var stats: Stats { lock.withLock { counters } }
}
