import AppKit
import Carbon.HIToolbox
import QuartzCore

/// The capture overlay: one pre-created, prewarmed, ordered-out panel per
/// display, shown on the primary shortcut and on `ui.requested overlay.open`.
///
/// View state only. What is on screen (displays, windows) is asked of the
/// core when the overlay opens; a confirmed selection is handed to
/// `onCapture` (still) or `onRecord` (video, toggled with `V`) as a
/// `CaptureTarget` after the panels are ordered out.
@MainActor
final class OverlayController {
  private struct Slot {
    let screen: NSScreen
    let displayID: CGDirectDisplayID
    let panel: OverlayPanel
    let view: OverlayView
  }

  private enum Axis { case horizontal, vertical }

  private struct Drag {
    let slot: Int
    var anchor: CGPoint
    var current: CGPoint
    /// The last point after the Shift constraint, for Space-to-move deltas.
    var last: CGPoint
    var shiftOrigin: CGPoint?
    var shiftAxis: Axis?
  }

  private let client: CoreClient
  private let keys: TemporaryHotkeys
  private var slots: [Slot] = []
  private(set) var isOpen = false
  private var mode: OverlayMode = .region
  /// Video mode: the selection starts a recording instead of a still.
  private(set) var video = false
  private var drag: Drag?
  private var content: CaptureContent?
  private var contentProblem: String?
  private var hovered: CoreWindow?
  private var session = 0
  /// Pick mode (wave 20261201054417): the selection is returned for a show
  /// scene instead of captured. Called once, with nil when cancelled.
  private var pick: ((CaptureTarget?, CoreWindow?) -> Void)?
  var isPicking: Bool { pick != nil }

  /// A confirmed selection. The panels are already ordered out and flushed.
  var onCapture: ((CaptureTarget) -> Void)?
  /// A confirmed selection in video mode.
  var onRecord: ((CaptureTarget) -> Void)?
  /// Video mode was chosen: warm the recorder (`record.prepare`).
  var onVideoChosen: (() -> Void)?
  /// The overlay opened (true) or closed (false). Live annotation's drawing
  /// keys step aside while it is up (wave 20261201065826).
  var onOpenChanged: ((Bool) -> Void)?

  // Hooks for the latency bench (OverlayBench.swift). Unused otherwise.
  var benchPatch = false
  var registersKeys = true
  var onShown: (() -> Void)?
  var onKeysSettled: ((Bool) -> Void)? {
    get { keys.onSettled }
    set { keys.onSettled = newValue }
  }

  /// The overlay's key map (wave plan, decision 2).
  static let keyMap: [(name: String, accelerator: String)] = [
    ("r", "KeyR"), ("w", "KeyW"), ("d", "KeyD"), ("l", "KeyL"), ("v", "KeyV"),
    ("space", "Space"), ("return", "Enter"), ("escape", "Escape"),
  ]

  /// The rest of the plain keyboard, taken while the overlay is up and
  /// ignored. The panels are not key, so without this anything typed would go
  /// to the app underneath. Plain and with Shift (which is typing too); never
  /// with Command, Control or Option, so Command-Tab, Command-Q and the like
  /// keep working.
  static let swallowedKeys = swallowed(except: Set(keyMap.map(\.accelerator)))

  /// The plain keyboard and its Shift combinations, minus `mapped`, as
  /// `swallow.*` names. Also used by the recording HUD's key mode.
  static func swallowed(except mapped: Set<String>) -> [(name: String, accelerator: String)] {
    var plain = "ABCDEFGHIJKLMNOPQRSTUVWXYZ".map { "Key\($0)" } + (0...9).map { "Digit\($0)" }
    plain += [
      "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash", "Semicolon", "Quote", "Comma", "Period",
      "Slash", "Backquote", "Tab", "Backspace", "Delete", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
    ]
    var out: [(name: String, accelerator: String)] = []
    for key in plain where !mapped.contains(key) { out.append(("swallow.\(key)", key)) }
    for key in plain + ["Space", "Enter"] { out.append(("swallow.shift.\(key)", "shift+\(key)")) }
    return out
  }

  init(client: CoreClient) {
    self.client = client
    keys = TemporaryHotkeys(client: client, prefix: "overlay.key.", keys: Self.keyMap + Self.swallowedKeys)
    NotificationCenter.default.addObserver(
      forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
    ) { [weak self] _ in
      MainActor.assumeIsolated { self?.rebuildPanels() }
    }
  }

  var displayCount: Int { slots.count }

  // MARK: Panels

  /// Create one panel per display, ordered out, and prewarm each with one
  /// order-in at alpha 0 so the first real show has no first-time work left.
  func rebuildPanels() {
    if isOpen { close() }
    for slot in slots {
      slot.panel.orderOut(nil)
      slot.panel.close()
    }
    slots = NSScreen.screens.map { screen in
      let panel = OverlayPanel(screen: screen)
      let view = OverlayView(
        frame: NSRect(origin: .zero, size: screen.frame.size), scale: screen.backingScaleFactor,
        benchPatch: benchPatch)
      view.controller = self
      panel.contentView = view
      return Slot(screen: screen, displayID: screen.displayID, panel: panel, view: view)
    }
    render()
    for slot in slots {
      slot.panel.alphaValue = 0
      slot.panel.ignoresMouseEvents = true
      slot.panel.orderFrontRegardless()
    }
    CATransaction.flush()
    let warmed = slots.map(\.panel)
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { [weak self] in
      MainActor.assumeIsolated {
        guard let self, !self.isOpen else { return }
        for panel in warmed {
          panel.orderOut(nil)
          panel.alphaValue = 1
          panel.ignoresMouseEvents = false
        }
      }
    }
  }

  // MARK: Open and close

  func toggle() {
    if isOpen { close() } else { open(mode: .region) }
  }

  /// Pick mode: the overlay opens in `mode` and `completion` gets the
  /// confirmed target (with the window's details for a window), or nil on
  /// Esc. Nothing is captured. An overlay already open is closed first (a
  /// pick in progress gets nil).
  func openPick(mode requested: OverlayMode, completion: @escaping (CaptureTarget?, CoreWindow?) -> Void) {
    guard !slots.isEmpty else { return completion(nil, nil) }
    if isOpen { close() }
    pick = completion
    open(mode: requested)
  }

  /// `video` opens straight in video mode (the status menu's Record item).
  func open(mode requested: OverlayMode, video startInVideo: Bool = false) {
    guard !slots.isEmpty else { return }
    if isOpen {
      if pick != nil { close() }  // A capture request ends a pick (nil).
    }
    if isOpen {
      setMode(requested)
      if startInVideo, !video { toggleVideo() }
      return
    }
    isOpen = true
    onOpenChanged?(true)
    session += 1
    mode = requested
    video = startInVideo && pick == nil
    if video { onVideoChosen?() }
    drag = nil
    content = nil
    contentProblem = nil
    hovered = nil
    render()
    for slot in slots {
      slot.panel.alphaValue = 1
      slot.panel.ignoresMouseEvents = false
      slot.panel.orderFrontRegardless()
    }
    CATransaction.flush()
    onShown?()
    // Everything below happens after the first frame is on its way.
    if registersKeys { keys.activate() }
    loadContent()
    loadSnapshots()
  }

  func close() {
    guard isOpen else { return }
    isOpen = false
    session += 1
    drag = nil
    for slot in slots {
      slot.panel.orderOut(nil)
      // The stills are display-sized; do not hold them while hidden.
      slot.view.magnifier.setSurface(nil, widthPx: 0, heightPx: 0)
    }
    CATransaction.flush()
    keys.deactivate()
    onOpenChanged?(false)
    if let pending = pick {
      pick = nil
      pending(nil, nil)
    }
  }

  private func confirm(_ target: CaptureTarget) {
    if let pending = pick {
      var window: CoreWindow?
      if case .window(let id) = target { window = content?.windows.first { $0.id == id } }
      pick = nil
      close()
      pending(target, window)
      return
    }
    if ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_KEEP_OVERLAY"] != nil {
      // DEBUG: capture with the overlay still on screen, to prove the core's
      // content filter leaves ShowOff's windows out.
      onCapture?(target)
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { [weak self] in
        MainActor.assumeIsolated { self?.close() }
      }
      return
    }
    let recording = video
    close()
    if recording { onRecord?(target) } else { onCapture?(target) }
  }

  private func toggleVideo() {
    guard pick == nil else { return }  // A scene is picked, not recorded.
    video.toggle()
    if video { onVideoChosen?() }
    render()
  }

  // MARK: What is on screen

  private func loadContent() {
    let current = session
    Task {
      do {
        let reply: CaptureContent = try await client.call(.captureContent)
        guard current == session else { return }
        content = reply
        contentProblem = nil
      } catch {
        guard current == session else { return }
        contentProblem = "Window list unavailable (\(Self.short(error)))"
      }
      render()
    }
  }

  private func loadSnapshots() {
    let current = session
    for slot in slots {
      let view = slot.view
      let request = SnapshotRequest(display: slot.displayID)
      Task {
        guard let reply: SnapshotReply = try? await client.call(.captureSnapshot, request) else { return }
        // Take the surface even if the overlay has closed, so the token does
        // not sit in the core holding a display-sized buffer until it expires.
        let surface = client.takeSurface(reply.surfaceToken)
        guard current == session, let surface else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        view.magnifier.setSurface(surface, widthPx: reply.widthPx, heightPx: reply.heightPx)
        CATransaction.commit()
        render()
      }
    }
  }

  private static func short(_ error: Error) -> String {
    (error as? CoreError)?.code ?? "error"
  }

  // MARK: Keys

  /// A `hotkey.pressed` id. Returns false if it is not one of the overlay's.
  func handleHotkey(id: String) -> Bool {
    guard let name = keys.name(forEvent: id) else { return false }
    guard isOpen else { return true }
    switch name {
    case "escape": close()
    case "r": setMode(.region)
    case "w": setMode(.window)
    case "d": setMode(.display)
    case "l": confirm(.lastRegion)
    case "space":
      // While dragging, Space held moves the selection (read in mouseDragged).
      if drag == nil { setMode(mode == .window ? .region : .window) }
    case "return": confirmHighlighted()
    case "v": toggleVideo()
    default: break  // The swallowed keys.
    }
    return true
  }

  private func setMode(_ new: OverlayMode) {
    guard new != mode || drag != nil else { return }
    mode = new
    drag = nil
    render()
  }

  private func confirmHighlighted() {
    switch mode {
    case .region: break  // A region is captured when the drag is released.
    case .window:
      if let window = hovered { confirm(.window(window.id)) }
    case .display:
      if let slot = slotUnderMouse() { confirm(.display(slot.displayID)) }
    }
  }

  // MARK: Mouse

  func mouseMoved() {
    guard isOpen else { return }
    render()
  }

  func mouseDown(in view: OverlayView, at point: CGPoint) {
    guard isOpen, let index = slots.firstIndex(where: { $0.view === view }) else { return }
    switch mode {
    case .region:
      drag = Drag(slot: index, anchor: point, current: point, last: point)
      render()
    case .window, .display:
      render()
      confirmHighlighted()
    }
  }

  func mouseDragged(in view: OverlayView, at raw: CGPoint, shift: Bool) {
    guard isOpen, var d = drag else { return }
    var point = raw
    if shift {
      // Shift locks an axis: the one the mouse moves along after it goes down.
      let origin = d.shiftOrigin ?? d.last
      d.shiftOrigin = origin
      if d.shiftAxis == nil, hypot(point.x - origin.x, point.y - origin.y) > 3 {
        d.shiftAxis = abs(point.x - origin.x) >= abs(point.y - origin.y) ? .horizontal : .vertical
      }
      switch d.shiftAxis {
      case .horizontal: point.y = origin.y
      case .vertical: point.x = origin.x
      case nil: point = origin
      }
    } else {
      d.shiftOrigin = nil
      d.shiftAxis = nil
    }
    if CGEventSource.keyState(.combinedSessionState, key: CGKeyCode(kVK_Space)) {
      // Space held: move the whole selection.
      d.anchor.x += point.x - d.last.x
      d.anchor.y += point.y - d.last.y
      d.current.x += point.x - d.last.x
      d.current.y += point.y - d.last.y
    } else {
      d.current = point
    }
    d.last = point
    drag = d
    render()
  }

  func mouseUp(in view: OverlayView, at point: CGPoint) {
    guard isOpen, let d = drag else { return }
    drag = nil
    let slot = slots[d.slot]
    let selection = Self.selection(d, in: slot.view)
    guard selection.width >= 2, selection.height >= 2 else {
      render()  // A click without a drag selects nothing.
      return
    }
    // Display-local points, origin top-left.
    let local = CGRect(
      x: selection.minX, y: slot.view.bounds.height - selection.maxY, width: selection.width,
      height: selection.height)
    confirm(.region(display: slot.displayID, rect: CoreRect(local)))
  }

  /// The dragged rectangle, snapped to whole pixels and kept on its display.
  private static func selection(_ drag: Drag, in view: OverlayView) -> CGRect {
    let scale = view.scale
    func snap(_ value: CGFloat) -> CGFloat { (value * scale).rounded() / scale }
    let minX = snap(min(drag.anchor.x, drag.current.x))
    let maxX = snap(max(drag.anchor.x, drag.current.x))
    let minY = snap(min(drag.anchor.y, drag.current.y))
    let maxY = snap(max(drag.anchor.y, drag.current.y))
    return CGRect(x: minX, y: minY, width: maxX - minX, height: maxY - minY).intersection(view.bounds)
  }

  // MARK: Rendering

  private func slotUnderMouse() -> Slot? {
    let mouse = NSEvent.mouseLocation
    return slots.first { NSMouseInRect(mouse, $0.screen.frame, false) }
  }

  /// The frontmost window under a point, by the z-order `capture.content` gave.
  private func window(atGlobal point: CGPoint) -> CoreWindow? {
    let cg = ScreenSpace.cg(fromAppKit: point)
    // A show scene is never one of ShowOff's own windows (the planner): the
    // window behind it is offered instead.
    let own = ProcessInfo.processInfo.processIdentifier
    return content?.windows.first { $0.frame.cgRect.contains(cg) && !(pick != nil && $0.pid == own) }
  }

  private func render() {
    let mouse = NSEvent.mouseLocation
    if isOpen, mode == .window { hovered = window(atGlobal: mouse) } else { hovered = nil }

    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for (index, slot) in slots.enumerated() {
      let frame = slot.screen.frame
      let local = CGPoint(x: mouse.x - frame.minX, y: mouse.y - frame.minY)
      let inside = NSMouseInRect(mouse, frame, false)
      var state = OverlayViewState(mode: mode, video: video, pick: pick != nil)
      var magnifierAt: CGPoint?

      switch mode {
      case .region:
        state.hint =
          pick != nil
          ? "Drag the area for this scene. Hold Space to move, Shift to lock an axis."
          : video
          ? "Drag the area to record. Hold Space to move, Shift to lock an axis."
          : "Drag to select. Hold Space to move, Shift to lock an axis."
        if let d = drag {
          if d.slot == index {
            let selection = Self.selection(d, in: slot.view)
            state.hole = selection
            state.readout = Self.pixels(selection.size, scale: slot.view.scale)
            state.crosshair = d.current
            magnifierAt = d.current
          }
        } else if inside {
          state.crosshair = local
          magnifierAt = local
        }
      case .window:
        state.hint =
          contentProblem
          ?? (pick != nil
            ? "Click the window for this scene, or press Return."
            : video ? "Click the window to record, or press Return." : "Click a window, or press Return.")
        if let window = hovered {
          let rect = ScreenSpace.appKit(fromCG: window.frame.cgRect)
            .offsetBy(dx: -frame.minX, dy: -frame.minY)
            .intersection(slot.view.bounds)
          if !rect.isNull, !rect.isEmpty {
            state.hole = rect
            let name = [window.app, window.title].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " \u{2014} ")
            let size = Self.pixels(window.frame.cgRect.size, scale: slot.view.scale)
            state.tag = name.isEmpty ? size : "\(name)   \(size)"
          }
        }
      case .display:
        state.hint =
          pick != nil
          ? "Click the display for this scene, or press Return."
          : video ? "Click the display to record, or press Return." : "Click a display, or press Return."
        if inside {
          state.hole = slot.view.bounds.insetBy(dx: 2, dy: 2)
          state.tag = "\(slot.screen.localizedName)   \(Self.pixels(frame.size, scale: slot.view.scale))"
        }
      }
      slot.view.apply(state)
      slot.view.setMagnifier(at: magnifierAt)
    }
    CATransaction.commit()
  }

  private static func pixels(_ size: CGSize, scale: CGFloat) -> String {
    "\(Int((size.width * scale).rounded())) \u{00D7} \(Int((size.height * scale).rounded()))"
  }
}
