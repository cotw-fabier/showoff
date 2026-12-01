import AppKit
import FlutterMacOS

/// Native support for the narration presenter (wave 20261201002821): turns
/// one of Dart's Flutter windows into a borderless window that fills a
/// display, above the menu bar and the Dock, takes the keyboard (Esc
/// included) and hides the mouse pointer after 2 s without movement. Called
/// from `showoff/app` (`presenterEnter`, `presenterExit`, `windowDisplay`).
///
/// Upstream creates every regular window as a plain `NSWindow`, which cannot
/// become key once borderless and keeps a titled frame below the menu bar.
/// So the window's class is switched, for the presenter's lifetime only, to
/// `PresenterWindow`, a subclass with no stored properties that answers
/// those two questions differently (the same technique KVO uses). Its
/// delegate (Flutter's window owner) is untouched, so resizes still reach
/// Dart. Everything is put back on exit or when the window closes.
@MainActor
final class PresenterController {
  private struct Saved {
    let styleMask: NSWindow.StyleMask
    let frame: NSRect
    let level: NSWindow.Level
    let collectionBehavior: NSWindow.CollectionBehavior
    let hasShadow: Bool
    let swappedClass: AnyClass?
  }

  private final class Session {
    weak var window: NSWindow?
    let saved: Saved
    var display: CGDirectDisplayID
    var lastMouse = NSEvent.mouseLocation
    var lastMove = Date()
    var hiddenForThisIdle = false
    init(window: NSWindow, saved: Saved, display: CGDirectDisplayID) {
      self.window = window
      self.saved = saved
      self.display = display
    }
  }

  static let idleBeforeHiding: TimeInterval = 2

  private var sessions: [ObjectIdentifier: Session] = [:]
  private var timer: Timer?
  private var observers: [NSObjectProtocol] = []

  init() {
    let center = NotificationCenter.default
    observers.append(
      center.addObserver(forName: NSWindow.willCloseNotification, object: nil, queue: .main) { [weak self] note in
        let window = note.object as? NSWindow
        MainActor.assumeIsolated {
          if let window { self?.exit(window) }
        }
      })
    observers.append(
      center.addObserver(forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main) {
        [weak self] _ in MainActor.assumeIsolated { self?.refit() }
      })
  }

  // MARK: Finding windows

  /// The window named by `{window: <NSWindow address>}` or
  /// `{view: <view id>}`. Only windows the app has are matched, so a stale
  /// address is never dereferenced.
  static func window(from arguments: [String: Any]) -> NSWindow? {
    if let address = (arguments["window"] as? NSNumber)?.intValue, address != 0 {
      return NSApp.windows.first { Int(bitPattern: Unmanaged.passUnretained($0).toOpaque()) == address }
    }
    if let view = (arguments["view"] as? NSNumber)?.int64Value {
      return NSApp.windows.first { ($0.contentViewController as? FlutterViewController)?.viewIdentifier == view }
    }
    return nil
  }

  static func screen(for display: CGDirectDisplayID) -> NSScreen? {
    NSScreen.screens.first { $0.displayID == display }
  }

  /// The display holding most of `window`.
  static func display(of window: NSWindow) -> CGDirectDisplayID? {
    var best: (NSScreen, CGFloat)?
    for screen in NSScreen.screens {
      let overlap = screen.frame.intersection(window.frame)
      let area = overlap.isNull ? 0 : overlap.width * overlap.height
      if area > (best?.1 ?? 0) { best = (screen, area) }
    }
    return (best?.0 ?? window.screen)?.displayID
  }

  // MARK: Enter and exit

  /// Makes `window` the presenter on `display` (a `CGDirectDisplayID`, the
  /// same numbers as `capture.content`); nil or an unknown display means the
  /// display of the window in front (the library or the editor), else the
  /// one with the mouse. Returns the display used and its size in points.
  func enter(_ window: NSWindow, display wanted: CGDirectDisplayID?) -> [String: Any] {
    let screen =
      wanted.flatMap(Self.screen(for:))
      ?? NSApp.orderedWindows.first { $0 !== window && $0.isVisible && !($0 is NSPanel) && $0.level == .normal }?.screen
      ?? NSScreen.screens.first { $0.frame.contains(NSEvent.mouseLocation) }
      ?? NSScreen.main ?? NSScreen.screens[0]
    let display = screen.displayID

    if let session = sessions[ObjectIdentifier(window)] {
      session.display = display
    } else {
      let saved = Saved(
        styleMask: window.styleMask, frame: window.frame, level: window.level,
        collectionBehavior: window.collectionBehavior, hasShadow: window.hasShadow,
        swappedClass: object_getClass(window) == NSWindow.self ? NSWindow.self : nil)
      // ORDER MATTERS (wave 20261201054417, two crashes in the app):
      // 1. The style changes while the window is still a plain NSWindow,
      //    and only then is the class swapped. Removing `.titled` takes the
      //    NSTitlebarView out, which unregisters its KVO observers; KVO
      //    looks key paths up per class, so with the class already swapped
      //    that threw NSRangeException ("observer <NSTitlebarView> ... is
      //    not registered"). `exit` does the reverse.
      // 2. While `setStyleMask` adds or removes the title bar, `title` is
      //    nil, and if the content view changes size inside that call the
      //    Flutter view resizes synchronously, Dart runs (one thread with
      //    the platform) and reads the title: strdup(NULL) in
      //    InternalFlutter_Window_GetTitle. So the content is first made
      //    full size (a resize with the title intact), and the titled to
      //    borderless change then leaves the content's size alone.
      Self.setStyle(window, window.styleMask.union(.fullSizeContentView))
      Self.setStyle(window, .borderless)
      if saved.swappedClass != nil {
        object_setClass(window, PresenterWindow.self)
      } else {
        NSLog(
          "showoff: presenter: window class %@ is not NSWindow; left as is (keys may not reach it)",
          String(describing: object_getClass(window)))
      }
      sessions[ObjectIdentifier(window)] = Session(window: window, saved: saved, display: display)
      window.hasShadow = false
      // Above the menu bar (24) and the Dock (20); the same level as the
      // HUD and the thumbnail, which never sit on a presenting display.
      window.level = .statusBar
      window.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .ignoresCycle]
    }
    window.setFrame(screen.frame, display: true)
    // Upstream orders a new window front on its first frame; one already on
    // screen is made key here.
    if window.isVisible {
      NSApp.activate(ignoringOtherApps: true)
      window.makeKeyAndOrderFront(nil)
    }
    startTimer()
    return [
      "display": NSNumber(value: display), "width": Double(screen.frame.width),
      "height": Double(screen.frame.height), "scale": Double(screen.backingScaleFactor),
    ]
  }

  /// Puts `window` back as it was. Nothing happens for a window that is not
  /// presenting.
  func exit(_ window: NSWindow) {
    guard let session = sessions.removeValue(forKey: ObjectIdentifier(window)) else { return }
    let saved = session.saved
    // The class back first, then the style (see `enter`): the title bar view
    // that comes back registers its observers against NSWindow.
    if saved.swappedClass != nil, object_getClass(window) == PresenterWindow.self {
      object_setClass(window, NSWindow.self)
    }
    window.level = saved.level
    window.collectionBehavior = saved.collectionBehavior
    // The title bar back over full-size content (no resize, see `enter`),
    // then the content as it was (AppKit keeps the content's size and grows
    // the frame), then the frame, which resizes with the title intact.
    Self.setStyle(window, saved.styleMask.union(.fullSizeContentView))
    Self.setStyle(window, saved.styleMask)
    window.setFrame(saved.frame, display: true)
    window.hasShadow = saved.hasShadow
    NSCursor.setHiddenUntilMouseMoves(false)
    if sessions.isEmpty {
      timer?.invalidate()
      timer = nil
    }
  }

  private static func setStyle(_ window: NSWindow, _ mask: NSWindow.StyleMask) {
    if window.styleMask != mask { window.styleMask = mask }
  }

  /// The displays changed: each presenter fills its display again, or the
  /// main one if its display is gone.
  private func refit() {
    for session in sessions.values {
      guard let window = session.window else { continue }
      let screen = Self.screen(for: session.display) ?? NSScreen.main ?? NSScreen.screens[0]
      session.display = screen.displayID
      window.setFrame(screen.frame, display: true)
    }
  }

  // MARK: The pointer

  private func startTimer() {
    guard timer == nil else { return }
    timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated { self?.tick() }
    }
  }

  /// Hides the pointer once it has been still over a presenter for 2 s, until
  /// it moves (AppKit shows it again on the first movement).
  private func tick() {
    let mouse = NSEvent.mouseLocation
    for (key, session) in sessions {
      guard let window = session.window else {
        sessions.removeValue(forKey: key)
        continue
      }
      if mouse != session.lastMouse {
        session.lastMouse = mouse
        session.lastMove = Date()
        session.hiddenForThisIdle = false
        continue
      }
      guard !session.hiddenForThisIdle, Date().timeIntervalSince(session.lastMove) >= Self.idleBeforeHiding,
        window.isVisible, window.frame.contains(mouse), NSApp.isActive
      else { continue }
      session.hiddenForThisIdle = true
      NSCursor.setHiddenUntilMouseMoves(true)
    }
    if sessions.isEmpty {
      timer?.invalidate()
      timer = nil
    }
  }
}

/// The class a presenting window takes (see `PresenterController`). No
/// stored properties: it must stay layout-compatible with `NSWindow`.
final class PresenterWindow: NSWindow {
  override var canBecomeKey: Bool { true }
  override var canBecomeMain: Bool { true }

  /// A borderless window may cover the menu bar; never pushed below it.
  override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
}
