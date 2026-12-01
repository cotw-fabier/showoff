import Cocoa
import FlutterMacOS

/// The `showoff/app` method channel: AppKit services the Dart side asks for.
/// Arguments are a map. Nothing here holds state.
///
/// - `setDockIconVisible` `Bool`: Dock icon and app menu while a window is open.
/// - `chooseSavePath` `{suggestedName, directory?}` -> `String?`
/// - `chooseDirectory` `{directory?}` -> `String?`
/// - `startFileDrag` `{paths: [String]}` -> null
/// - `revealPath` `{path}` -> null
///
/// The presenter (wave 20261201002821; `Presenter.swift`). A window is named
/// by `window` (the `NSWindow` address, Dart's `windowHandle.address`) or by
/// `view` (its view id); an unknown window is `FlutterError not_found`.
/// - `presenterEnter` `{window | view, display?: int}` ->
///   `{display: int, width: double, height: double, scale: double}`:
///   borderless, fills `display` (a `CGDirectDisplayID`, as in
///   `capture.content`; null or unknown: the display of the window in
///   front), above the menu bar and the Dock, key, pointer hidden after 2 s
///   still. Calling it again moves it to another display.
/// - `presenterExit` `{window | view}` -> null: the window as it was. Also
///   done by itself when the window closes.
/// - `windowDisplay` `{window | view}` -> `int?`: the display holding most of
///   the window (for "the display the library is on").
///
/// The show's stage window (wave 20261201054417; `ShowController.swift`):
/// - `registerStage` `{window | view, display?: int}` -> as `presenterEnter`:
///   the window becomes the presenter on the stage display, and Swift orders
///   it in and out on `show.state` from then on (Dart must not).
/// - `unregisterStage` `{window | view}` -> null: as `presenterExit`, and
///   Swift lets go of it. Closing the window does the same.
/// - `accessibilityStatus` -> "granted" | "not_granted" (never prompts).
/// - `requestAccessibility` -> "granted" | "not_granted": an explanation,
///   then macOS's prompt leading to System Settings. Only on a user action
///   (the planner's or settings' "Raise the exact window" row).
///
/// The appearance contract (wave 20261201183521; `FloatKit.swift`):
/// - `appearance` -> `{accent_light, accent_dark: "#RRGGBB", reduce_motion,
///   reduce_transparency, increase_contrast: bool}`: `controlAccentColor`
///   resolved in aqua and dark aqua, in sRGB, and the accessibility display
///   options.
/// - Swift -> Dart `appearanceChanged` with the same map, on every engine's
///   channel, whenever the system colours or those options change.
@MainActor
final class AppChannel: NSObject, NSDraggingSource {
  private let channel: FlutterMethodChannel
  private let presenter = PresenterController()
  /// The live show's controller, for the stage window.
  weak var show: ShowController?
  /// For the optional Accessibility permission (exact-window raise).
  weak var permission: PermissionFlow?

  init(messenger: FlutterBinaryMessenger) {
    channel = FlutterMethodChannel(name: "showoff/app", binaryMessenger: messenger)
    super.init()
    channel.setMethodCallHandler { [weak self] call, result in
      MainActor.assumeIsolated {
        guard let self else { return result(FlutterMethodNotImplemented) }
        self.handle(call, result)
      }
    }
    // One listener per channel, so each engine that has one hears it. The
    // channel lives as long as its engine; a dead one's listener is a no-op.
    FloatAppearance.shared.addListener { [weak self] map in
      self?.channel.invokeMethod("appearanceChanged", arguments: map)
    }
  }

  /// Make ShowOff the active app so the Flutter window just opened or shown
  /// is in front and key. The cooperative `NSApp.activate()` does nothing
  /// when the request comes from the status menu or a global shortcut while
  /// another app is frontmost (seen: the library opened behind 36 windows),
  /// so this asks for activation outright, again a moment later because a
  /// switch from accessory to regular takes a turn of the run loop to apply.
  static func bringForward(whenAWindowIsOpen: Bool = false) {
    if !whenAWindowIsOpen { NSApp.activate(ignoringOtherApps: true) }
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) {
      MainActor.assumeIsolated {
        let window = NSApp.orderedWindows.first { $0.isVisible && !($0 is NSPanel) && $0.level == .normal }
        // With no window to show, activating would only take the keyboard
        // from the app the user is in.
        if whenAWindowIsOpen, window == nil { return }
        NSApp.activate(ignoringOtherApps: true)
        window?.makeKeyAndOrderFront(nil)
      }
    }
  }

  private func handle(_ call: FlutterMethodCall, _ result: @escaping FlutterResult) {
    let arguments = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "appearance":
      result(FloatAppearance.shared.map)
    case "setDockIconVisible":
      let visible = call.arguments as? Bool ?? false
      NSApp.setActivationPolicy(visible ? .regular : .accessory)
      if visible { Self.bringForward() }
      result(nil)
    case "chooseSavePath":
      let panel = NSSavePanel()
      panel.nameFieldStringValue = arguments["suggestedName"] as? String ?? ""
      panel.canCreateDirectories = true
      present(panel, directory: arguments["directory"] as? String, result)
    case "chooseDirectory":
      let panel = NSOpenPanel()
      panel.canChooseDirectories = true
      panel.canChooseFiles = false
      panel.allowsMultipleSelection = false
      panel.canCreateDirectories = true
      panel.prompt = "Choose"
      present(panel, directory: arguments["directory"] as? String, result)
    case "startFileDrag":
      startFileDrag(paths: arguments["paths"] as? [String] ?? [])
      result(nil)
    case "accessibilityStatus":
      result(permission?.accessibilityStatus() ?? "not_granted")
    case "requestAccessibility":
      // Replied after the explanation (a modal alert) and macOS's prompt.
      DispatchQueue.main.async { [weak self] in
        MainActor.assumeIsolated { result(self?.permission?.requestAccessibility() ?? "not_granted") }
      }
    case "revealPath":
      // The render queue's Reveal (wave 20261130221546): the file selected in
      // Finder. NSWorkspace needs no permission.
      guard let path = arguments["path"] as? String, !path.isEmpty else {
        result(FlutterError(code: "invalid", message: "revealPath needs a path", details: nil))
        return
      }
      NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
      result(nil)
    case "presenterEnter", "presenterExit", "windowDisplay", "registerStage", "unregisterStage":
      guard let window = PresenterController.window(from: arguments) else {
        result(FlutterError(code: "not_found", message: "\(call.method): no such window", details: nil))
        return
      }
      switch call.method {
      case "presenterEnter":
        let display = (arguments["display"] as? NSNumber).map { CGDirectDisplayID(truncatingIfNeeded: $0.int64Value) }
        result(presenter.enter(window, display: display))
      case "presenterExit":
        presenter.exit(window)
        result(nil)
      case "registerStage":
        let display = (arguments["display"] as? NSNumber).map { CGDirectDisplayID(truncatingIfNeeded: $0.int64Value) }
        let reply = presenter.enter(window, display: display)
        show?.registerStage(window)
        result(reply)
      case "unregisterStage":
        show?.unregisterStage(window)
        presenter.exit(window)
        result(nil)
      default:
        result(PresenterController.display(of: window).map { NSNumber(value: $0) })
      }
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  /// DEBUG HOOK (wave 20261201054417): `SHOWOFF_DEBUG_PRESENT=<seconds>`
  /// takes the first visible Flutter window that long after launch (open
  /// one with `SHOWOFF_DEBUG_OPEN=library`), runs `registerStage` /
  /// `presenterEnter` on it twice over (enter, move, exit), logs what it
  /// sees, and quits. Checks the presenter on a window upstream created,
  /// without posting input.
  func runPresentSelfTest(after seconds: Double) {
    func log(_ text: String) { FileHandle.standardError.write(Data("showoff[swift] present-test: \(text)\n".utf8)) }
    DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { [weak self] in
      MainActor.assumeIsolated {
        guard let self else { return }
        guard
          let window = NSApp.windows.first(where: {
            $0.isVisible && $0.contentViewController is FlutterViewController
          })
        else {
          log("no Flutter window")
          NSApp.terminate(nil)
          return
        }
        let before = window.frame
        for round in 1...2 {
          let reply = round == 1 ? self.presenter.enter(window, display: nil) : self.registerStageForTest(window)
          let screen = window.screen?.frame ?? .zero
          log(
            "round \(round) enter: class \(String(describing: object_getClass(window)!)) borderless \(window.styleMask == .borderless) canBecomeKey \(window.canBecomeKey) frame==screen \(window.frame == screen) level \(window.level.rawValue) reply \(reply)"
          )
          if let other = NSScreen.screens.first(where: { $0.frame != screen }) {
            _ = self.presenter.enter(window, display: other.displayID)
            log("round \(round) moved: frame==other \(window.frame == other.frame)")
          }
          if round == 2 { self.show?.unregisterStage(window) }
          self.presenter.exit(window)
          log(
            "round \(round) exit: class \(String(describing: object_getClass(window)!)) titled \(window.styleMask.contains(.titled)) frame==before \(window.frame == before)"
          )
        }
        log("done")
        NSApp.terminate(nil)
      }
    }
  }

  private func registerStageForTest(_ window: NSWindow) -> [String: Any] {
    let reply = presenter.enter(window, display: nil)
    show?.registerStage(window)
    return reply
  }

  private func present(_ panel: NSSavePanel, directory: String?, _ result: @escaping FlutterResult) {
    if let directory, !directory.isEmpty {
      panel.directoryURL = URL(fileURLWithPath: (directory as NSString).expandingTildeInPath)
    }
    let done: (NSApplication.ModalResponse) -> Void = { response in
      result(response == .OK ? panel.url?.path : nil)
    }
    // A sheet on the Flutter window that asked, when there is one.
    if let window = NSApp.keyWindow ?? NSApp.mainWindow {
      panel.beginSheetModal(for: window, completionHandler: done)
    } else {
      NSApp.activate(ignoringOtherApps: true)
      panel.begin(completionHandler: done)
    }
  }

  /// Begin a file drag from the Flutter window under the mouse. Dart calls
  /// this on the first drag movement over a tile, so the mouse is down; by
  /// the time the message arrives the current event may be something else,
  /// in which case an equivalent drag event is made for the session.
  private func startFileDrag(paths: [String]) {
    let existing = paths.filter { FileManager.default.fileExists(atPath: $0) }
    guard !existing.isEmpty, NSEvent.pressedMouseButtons & 1 == 1 else { return }
    let mouse = NSEvent.mouseLocation
    let candidates = NSApp.orderedWindows.filter { $0.isVisible && !($0 is NSPanel) && $0.frame.contains(mouse) }
    guard let window = candidates.first ?? NSApp.keyWindow, let view = window.contentView else { return }

    var event = NSApp.currentEvent
    if event?.window !== window || ![.leftMouseDown, .leftMouseDragged].contains(event?.type ?? .applicationDefined) {
      event = NSEvent.mouseEvent(
        with: .leftMouseDragged, location: window.convertPoint(fromScreen: mouse), modifierFlags: [],
        timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil,
        eventNumber: 0, clickCount: 1, pressure: 1)
    }
    guard let event else { return }
    let point = view.convert(event.locationInWindow, from: nil)
    let items = existing.enumerated().map { index, path -> NSDraggingItem in
      let item = NSDraggingItem(pasteboardWriter: NSURL(fileURLWithPath: path))
      let icon = NSWorkspace.shared.icon(forFile: path)
      let offset = CGFloat(index) * 6
      item.setDraggingFrame(NSRect(x: point.x - 24 + offset, y: point.y - 24 - offset, width: 48, height: 48), contents: icon)
      return item
    }
    view.beginDraggingSession(with: items, event: event, source: self)
  }

  nonisolated func draggingSession(
    _ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext
  ) -> NSDragOperation {
    context == .outsideApplication ? .copy : []
  }
}
