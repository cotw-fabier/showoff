import Foundation

/// The C ABI of the Rust core (`rust/crates/showoff-ffi`), resolved at run
/// time.
///
/// The core is a dynamic library that Flutter builds as a Dart native asset
/// and bundles as `Contents/Frameworks/showoff_ffi.framework`. The runner does
/// not link it: the framework does not exist when Xcode compiles the Swift
/// sources (the asset is produced by the Flutter build phase), and linking a
/// second copy statically would make two cores. Instead the same image that
/// `dart:ffi` loads is opened here with `dlopen` and its symbols looked up
/// with `dlsym`. dyld hands back the same image to both, so there is one core
/// per process with Swift and Dart attached as two sinks.
///
/// `so_core_init`, `so_surface_take` and `so_set_surface_presenter` are
/// optional so the app still starts against a core built before they existed.
struct CoreLibrary {
  typealias SinkCallback = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int) -> Void

  let abiVersion: @convention(c) () -> UInt32
  let attachCallback: @convention(c) (SinkCallback?, UnsafeMutableRawPointer?, UnsafeMutablePointer<UInt32>?) -> Int32
  let call: @convention(c) (UInt32, UInt64, UInt32, UnsafePointer<UInt8>?, Int) -> Int32
  let detach: @convention(c) (UInt32) -> Int32
  let lastError: @convention(c) () -> UnsafeMutablePointer<CChar>?
  let freeString: @convention(c) (UnsafeMutablePointer<CChar>?) -> Void
  /// `so_core_init(config_json, len)`. Nil on a core older than ABI 2.
  let coreInit: (@convention(c) (UnsafePointer<UInt8>?, Int) -> Int32)?
  /// `so_surface_take(token)`: a +1 retained `IOSurfaceRef`, or null.
  let surfaceTake: (@convention(c) (UInt64) -> UnsafeMutableRawPointer?)?
  /// `so_set_surface_presenter(callback, ctx)`. Nil on a core older than
  /// ABI 3; the editor's picture is then never shown, everything else works.
  let setSurfacePresenter: (@convention(c) (SurfacePresenter?, UnsafeMutableRawPointer?) -> Int32)?

  /// `(ctx, texture id, IOSurfaceRef at +0)`, called on the core's engine
  /// thread after each editor frame.
  typealias SurfacePresenter = @convention(c) (UnsafeMutableRawPointer?, Int64, UnsafeMutableRawPointer?) -> Void

  /// Where the image was loaded from, for the launch log.
  let path: String

  enum LoadError: Error, CustomStringConvertible {
    case notFound([String])
    case missingSymbol(String)

    var description: String {
      switch self {
      case .notFound(let tried): return "core library not found; tried \(tried)"
      case .missingSymbol(let name): return "core library has no symbol \(name)"
      }
    }
  }

  static func load() throws -> CoreLibrary {
    var candidates: [String] = []
    if let frameworks = Bundle.main.privateFrameworksPath {
      candidates.append(frameworks + "/showoff_ffi.framework/showoff_ffi")
    }
    // The install name, resolved through the runner's rpath.
    candidates.append("@rpath/showoff_ffi.framework/showoff_ffi")

    var handle: UnsafeMutableRawPointer?
    var loadedPath = ""
    for candidate in candidates {
      if let opened = dlopen(candidate, RTLD_NOW | RTLD_GLOBAL) {
        handle = opened
        loadedPath = candidate
        break
      }
    }
    guard let handle else { throw LoadError.notFound(candidates) }

    func required<T>(_ name: String, as type: T.Type) throws -> T {
      guard let symbol = dlsym(handle, name) else { throw LoadError.missingSymbol(name) }
      return unsafeBitCast(symbol, to: type)
    }
    func optional<T>(_ name: String, as type: T.Type) -> T? {
      dlsym(handle, name).map { unsafeBitCast($0, to: type) }
    }

    return CoreLibrary(
      abiVersion: try required("so_abi_version", as: (@convention(c) () -> UInt32).self),
      attachCallback: try required(
        "so_attach_callback",
        as: (@convention(c) (SinkCallback?, UnsafeMutableRawPointer?, UnsafeMutablePointer<UInt32>?) -> Int32).self),
      call: try required(
        "so_call", as: (@convention(c) (UInt32, UInt64, UInt32, UnsafePointer<UInt8>?, Int) -> Int32).self),
      detach: try required("so_detach", as: (@convention(c) (UInt32) -> Int32).self),
      lastError: try required("so_last_error", as: (@convention(c) () -> UnsafeMutablePointer<CChar>?).self),
      freeString: try required("so_free_string", as: (@convention(c) (UnsafeMutablePointer<CChar>?) -> Void).self),
      coreInit: optional("so_core_init", as: (@convention(c) (UnsafePointer<UInt8>?, Int) -> Int32).self),
      surfaceTake: optional("so_surface_take", as: (@convention(c) (UInt64) -> UnsafeMutableRawPointer?).self),
      setSurfacePresenter: optional(
        "so_set_surface_presenter",
        as: (@convention(c) (SurfacePresenter?, UnsafeMutableRawPointer?) -> Int32).self),
      path: loadedPath)
  }

  /// The message for the last failure on this thread, consumed.
  func takeLastError() -> String? {
    guard let message = lastError() else { return nil }
    defer { freeString(message) }
    return String(cString: message)
  }
}
