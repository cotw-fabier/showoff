import AppKit
import FlutterMacOS
import UniformTypeIdentifiers

/// Importing files (wave 20261201002821): drops from Finder onto any Flutter
/// window, and the open panel for `ui.request import.pick`. Swift finds the
/// files; Dart decides what they become (it calls `library.import`, with
/// `open_in` when the target is a video editor) and shows the progress.
///
/// The `showoff/files` method channel, Swift to Dart (standard codec,
/// arguments a map):
///
/// - `dropEnter {view, window, x, y, paths}`: files are dragged into a
///   window. Reply `false` to refuse them there (no copy badge), anything
///   else accepts.
/// - `dropMove {view, window, x, y}`: the drag moved (at most one in flight;
///   moves are coalesced). Reply as for `dropEnter`.
/// - `dropExit {view, window}`: the drag left the window, or ended without a
///   drop.
/// - `drop {view, window, x, y, paths}`: files were dropped. Reply anything.
///   It ends the drag: no `dropExit` follows.
/// - `importFiles {paths, open_in?}`: the user picked files in the panel
///   opened for `ui.request import.pick`; `open_in` is echoed from that
///   request's args. Not sent when the panel is cancelled.
/// - `ping {}`: reply `true`. Swift waits for it before sending the
///   `SHOWOFF_DEBUG_OPEN` request, so install the handler after the
///   `ui.requested` listener.
///
/// `view` is the window's `FlutterViewController.viewIdentifier`, the same
/// number as Dart's `FlutterView.viewId`; `window` is the `NSWindow` address
/// (Dart's `windowHandle.address`). `x`, `y` are logical pixels from the top
/// left of the Flutter view. `paths` are every file URL on the drag
/// pasteboard (folders and unsupported files included; the core reports
/// those in `ImportResult.failed`). A drag none of whose files is an image
/// or a movie is refused by Swift and sends nothing.
///
/// If Dart has no handler (`notImplemented`), Swift calls `library.import`
/// itself with the paths, so files are never silently lost.
@MainActor
final class FilesChannel {
  private let channel: FlutterMethodChannel
  /// Set once the native UI has started; nil if the core failed to load.
  weak var client: CoreClient?
  private var observers: [NSObjectProtocol] = []
  private var picking = false

  init(messenger: FlutterBinaryMessenger) {
    channel = FlutterMethodChannel(name: "showoff/files", binaryMessenger: messenger)
    let center = NotificationCenter.default
    // A Flutter window is created by Dart at any time; it changes occlusion
    // when it first goes on screen. Key and main cover the rest.
    for name in [
      NSWindow.didChangeOcclusionStateNotification, NSWindow.didBecomeKeyNotification,
      NSWindow.didBecomeMainNotification,
    ] {
      observers.append(
        center.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
          let window = note.object as? NSWindow
          MainActor.assumeIsolated {
            if let window { self?.attach(to: window) }
          }
        })
    }
  }

  /// Puts a drop target over the Flutter view of `window`, once.
  func attach(to window: NSWindow) {
    guard let controller = window.contentViewController as? FlutterViewController else { return }
    let host = controller.view
    if host.subviews.contains(where: { $0 is FileDropView }) { return }
    let target = FileDropView(frame: host.bounds, viewId: controller.viewIdentifier, owner: self)
    target.autoresizingMask = [.width, .height]
    host.addSubview(target)
  }

  // MARK: To Dart

  /// `invokeMethod` with a completion that says whether Dart handled it.
  fileprivate func send(_ method: String, _ arguments: [String: Any], reply: ((Any?) -> Void)? = nil) {
    channel.invokeMethod(method, arguments: arguments) { result in
      MainActor.assumeIsolated { reply?(result) }
    }
  }

  static func isNotImplemented(_ result: Any?) -> Bool {
    (result as AnyObject?) === FlutterMethodNotImplemented
  }

  /// Files dropped on a window: to Dart, or straight to the core if Dart
  /// does not listen.
  fileprivate func dropped(_ arguments: [String: Any], paths: [String]) {
    send("drop", arguments) { [weak self] result in
      if let error = result as? FlutterError {
        NSLog("showoff: drop: Dart failed: %@", error.message ?? error.code)
      } else if Self.isNotImplemented(result) {
        self?.importDirectly(paths, openIn: nil)
      }
    }
  }

  /// Waits until Dart's handler answers `ping` (or `timeout` passes).
  /// Messages sent before Dart sets a handler are held by the engine, so the
  /// reply comes as soon as the handler exists.
  func whenDartListens(timeout: TimeInterval, _ then: @escaping () -> Void) {
    var done = false
    let finish = {
      guard !done else { return }
      done = true
      then()
    }
    send("ping", [:]) { _ in finish() }
    DispatchQueue.main.asyncAfter(deadline: .now() + timeout) {
      MainActor.assumeIsolated {
        if !done { NSLog("showoff: showoff/files: no answer to ping in %.0f s; going on", timeout) }
        finish()
      }
    }
  }

  // MARK: The open panel

  /// `ui.requested import.pick`: the open panel, then the paths to Dart.
  func pick(openIn: UInt64?) {
    guard !picking else {
      // A second request while the panel is up brings it forward.
      NSApp.activate(ignoringOtherApps: true)
      return
    }
    picking = true
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = false
    panel.allowsMultipleSelection = true
    panel.resolvesAliases = true
    panel.allowedContentTypes = ImportTypes.allowed
    panel.prompt = "Import"
    panel.message = "Choose images or videos to add to the library."
    let done: (NSApplication.ModalResponse) -> Void = { [weak self] response in
      MainActor.assumeIsolated {
        guard let self else { return }
        self.picking = false
        guard response == .OK else { return }
        let paths = panel.urls.map(\.path)
        guard !paths.isEmpty else { return }
        var arguments: [String: Any] = ["paths": paths]
        if let openIn { arguments["open_in"] = NSNumber(value: openIn) }
        self.send("importFiles", arguments) { [weak self] result in
          if Self.isNotImplemented(result) { self?.importDirectly(paths, openIn: openIn) }
        }
      }
    }
    // A sheet on the Flutter window in front, when there is one (Dart's ⌘I);
    // a free panel from the status menu.
    NSApp.activate(ignoringOtherApps: true)
    if let window = NSApp.keyWindow ?? NSApp.mainWindow, window.isVisible, !(window is NSPanel),
      window.contentViewController is FlutterViewController, !(window is PresenterWindow)
    {
      panel.beginSheetModal(for: window, completionHandler: done)
    } else {
      panel.begin(completionHandler: done)
    }
  }

  /// No Dart handler: import without progress UI. The library window, when
  /// it opens, lists the new items (`library.changed imported`).
  private func importDirectly(_ paths: [String], openIn: UInt64?) {
    guard let client else { return NSLog("showoff: import of %d files dropped: no core", paths.count) }
    NSLog("showoff: showoff/files has no Dart handler; importing %d files directly", paths.count)
    Task {
      do {
        let result: ImportResult = try await client.call(.libraryImport, ImportRequest(paths: paths, openIn: openIn))
        for failure in result.failed {
          NSLog("showoff: import of %@ failed: %@ %@", failure.path, failure.code, failure.message)
        }
      } catch {
        NSLog("showoff: library.import failed: %@", String(describing: error))
        NSSound.beep()
      }
    }
  }
}

/// What can be imported (wave 20261201002821 goal 1): PNG, JPEG, HEIC,
/// TIFF, WebP, GIF, MP4, MOV, M4V.
enum ImportTypes {
  static let extensions = ["png", "jpg", "jpeg", "heic", "heif", "tif", "tiff", "webp", "gif", "mp4", "mov", "m4v"]

  static let allowed: [UTType] = {
    var types: [UTType] = [.png, .jpeg, .heic, .heif, .tiff, .webP, .gif, .mpeg4Movie, .quickTimeMovie]
    for ext in extensions {
      if let type = UTType(filenameExtension: ext), !types.contains(type) { types.append(type) }
    }
    return types
  }()

  /// By extension first (cheap, and what the core goes by), then by type.
  static func isImportable(_ path: String) -> Bool {
    let url = URL(fileURLWithPath: path)
    if extensions.contains(url.pathExtension.lowercased()) { return true }
    guard let type = UTType(filenameExtension: url.pathExtension) else { return false }
    return type.conforms(to: .image) || type.conforms(to: .movie)
  }
}

/// A transparent view over a Flutter view that only takes file drags. Mouse
/// events it receives go up the responder chain to the Flutter view
/// controller as they would from the Flutter view; it never becomes first
/// responder, so the keyboard is untouched.
final class FileDropView: NSView {
  private let viewId: Int64
  private weak var owner: FilesChannel?
  /// Dart's latest answer to enter or move.
  private var accepting = true
  /// The drag carries at least one importable file.
  private var importable = false
  private var moveInFlight = false
  private var pendingMove: CGPoint?
  private var lastPoint: CGPoint?

  init(frame: NSRect, viewId: Int64, owner: FilesChannel) {
    self.viewId = viewId
    self.owner = owner
    super.init(frame: frame)
    registerForDraggedTypes([.fileURL])
  }

  required init?(coder: NSCoder) { nil }

  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
  override var mouseDownCanMoveWindow: Bool { false }
  override var acceptsFirstResponder: Bool { false }

  private var windowAddress: Int {
    window.map { Int(bitPattern: Unmanaged.passUnretained($0).toOpaque()) } ?? 0
  }

  private func base() -> [String: Any] {
    ["view": NSNumber(value: viewId), "window": NSNumber(value: windowAddress)]
  }

  /// Logical pixels from the top left of the Flutter view.
  private func point(_ sender: NSDraggingInfo) -> CGPoint {
    let p = convert(sender.draggingLocation, from: nil)
    return CGPoint(x: p.x, y: isFlipped ? p.y : bounds.height - p.y)
  }

  private static func paths(_ sender: NSDraggingInfo) -> [String] {
    let urls = sender.draggingPasteboard.readObjects(
      forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    return urls.map(\.path)
  }

  private var operation: NSDragOperation { importable && accepting ? .copy : [] }

  private func with(_ arguments: [String: Any], _ point: CGPoint) -> [String: Any] {
    var all = arguments
    all["x"] = Double(point.x)
    all["y"] = Double(point.y)
    return all
  }

  private func takeAnswer(_ result: Any?) {
    // Only an explicit `false` refuses; null, notImplemented or an error accept.
    accepting = (result as? Bool) != false
  }

  override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
    let paths = Self.paths(sender)
    importable = paths.contains(where: ImportTypes.isImportable)
    accepting = true
    guard importable else { return [] }
    let at = point(sender)
    lastPoint = at
    var arguments = with(base(), at)
    arguments["paths"] = paths
    owner?.send("dropEnter", arguments) { [weak self] result in self?.takeAnswer(result) }
    return operation
  }

  override func draggingUpdated(_ sender: NSDraggingInfo) -> NSDragOperation {
    guard importable else { return [] }
    let at = point(sender)
    if at != lastPoint {
      lastPoint = at
      sendMove(at)
    }
    return operation
  }

  private func sendMove(_ at: CGPoint) {
    guard !moveInFlight else {
      pendingMove = at
      return
    }
    moveInFlight = true
    owner?.send("dropMove", with(base(), at)) { [weak self] result in
      guard let self else { return }
      self.moveInFlight = false
      self.takeAnswer(result)
      if let next = self.pendingMove {
        self.pendingMove = nil
        self.sendMove(next)
      }
    }
  }

  override func draggingExited(_ sender: NSDraggingInfo?) {
    endDrag(sendExit: importable)
  }

  override func draggingEnded(_ sender: NSDraggingInfo) {
    // After a drop `performDragOperation` has already said so; after a
    // cancelled drag inside the window Dart still needs to clear its state.
    if importable { endDrag(sendExit: true) }
  }

  private func endDrag(sendExit: Bool) {
    if sendExit { owner?.send("dropExit", base()) }
    importable = false
    pendingMove = nil
    lastPoint = nil
  }

  override func prepareForDragOperation(_ sender: NSDraggingInfo) -> Bool { importable && accepting }

  override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
    guard importable, accepting else { return false }
    let paths = Self.paths(sender)
    var arguments = with(base(), point(sender))
    arguments["paths"] = paths
    importable = false
    pendingMove = nil
    lastPoint = nil
    owner?.dropped(arguments, paths: paths)
    return true
  }
}
