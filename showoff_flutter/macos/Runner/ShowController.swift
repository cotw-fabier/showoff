import AppKit
import FlutterMacOS

/// The Swift side of a live show (wave 20261201054417, decisions 8 and 9):
/// the stage window's ordering, the show HUD and its key mode.
///
/// View state only. The show is the core's: `ShowState` arrives in
/// `show.state` (every change, and once a second while live) straight from
/// the C ABI, not through Dart, so a switch to a live scene orders the stage
/// out within a frame. The plan (scene labels, keys, sources) is read once
/// per show with `show.get`.
@MainActor
final class ShowController {
  static let keyModeLifetime: TimeInterval = 3

  private let client: CoreClient
  private let model = ShowHUDModel()
  private let panel = HUDPanel()
  private let hosting: FloatTipHostingView<ShowHUDView>
  /// The HUD's own tooltips: `.help` needs an active app.
  private var tips: FloatTipController!
  private let keys: TemporaryHotkeys
  private var keyModeTimer: Timer?
  private var messageTimer: Timer?
  private var tick: Timer?
  private var observers: [NSObjectProtocol] = []

  private(set) var state: ShowState?
  private var stateAt = Date()
  private var plan: ShowPlanView?
  private var planFor: String?

  // The stage window (Dart's, registered with `registerStage`).
  private weak var stage: NSWindow?
  private var applied: ShowStageApplied?
  /// The app in front when the show started, reactivated when it ends.
  private var frontBeforeShow: NSRunningApplication?
  /// The last app other than ShowOff that was active.
  private var lastOtherApp: NSRunningApplication?

  var settings = CoreSettings.fallback {
    didSet {
      model.shortcutLabel = RecordingController.symbols(settings.primaryShortcut)
      model.modsLabel = RecordingController.symbols(settings.showHotkeyMods ?? "ctrl+alt")
    }
  }

  /// The status item: the state (nil when idle) and the elapsed time in ms.
  var onStatus: ((ShowState?, UInt64) -> Void)?
  /// A notice for when the HUD is not up.
  var onNotice: ((String) -> Void)?

  init(client: CoreClient) {
    self.client = client
    hosting = FloatTipHostingView(rootView: ShowHUDView(model: model))
    keys = TemporaryHotkeys(
      client: client, prefix: "showhud.key.",
      keys: ShowLogic.keyModeMap + OverlayController.swallowed(except: Set(ShowLogic.keyModeMap.map(\.accelerator))))
    panel.contentView = hosting
    // Above the stage window, which sits at the status bar level too.
    panel.level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue + 1)
    tips = FloatTipController(window: panel, hosting: hosting, model: model)
    model.resized = { [weak self] size in self?.resized(size) }
    model.actions = ShowHUDActions(
      togglePause: { [weak self] in self?.togglePause() },
      stop: { [weak self] in self?.stop() },
      marker: { [weak self] in self?.marker() },
      switchTo: { [weak self] scene in self?.switchTo(scene: scene, hostNs: ShowLogic.hostNowNs()) })

    let workspace = NSWorkspace.shared.notificationCenter
    observers.append(
      workspace.addObserver(forName: NSWorkspace.didActivateApplicationNotification, object: nil, queue: .main) {
        [weak self] note in
        let app = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication
        MainActor.assumeIsolated {
          if let app, app.processIdentifier != ProcessInfo.processInfo.processIdentifier { self?.lastOtherApp = app }
        }
      })
    if let front = NSWorkspace.shared.frontmostApplication,
      front.processIdentifier != ProcessInfo.processInfo.processIdentifier
    {
      lastOtherApp = front
    }
    observers.append(
      NotificationCenter.default.addObserver(
        forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
      ) { [weak self] _ in MainActor.assumeIsolated { self?.place() } })
    // Closing the stage window unregisters it.
    observers.append(
      NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: nil, queue: .main) {
        [weak self] note in
        let window = note.object as? NSWindow
        MainActor.assumeIsolated {
          if let window { self?.unregisterStage(window) }
        }
      })
  }

  var isActive: Bool { state != nil }
  var hudWindowNumber: Int? { panel.isVisible ? panel.windowNumber : nil }
  var stageWindowNumber: Int? { stage?.windowNumber }

  // MARK: The stage window

  /// `registerStage` (after `presenterEnter`): Swift orders this window in
  /// and out for the show from now on.
  func registerStage(_ window: NSWindow) {
    stage = window
    applied = nil
    if let state { applyStage(state) }
  }

  func unregisterStage(_ window: NSWindow) {
    guard stage === window else { return }
    stage = nil
    applied = nil
  }

  func isStage(_ window: NSWindow) -> Bool { stage === window }

  private func applyStage(_ state: ShowState) {
    guard let stage else { return }
    let (action, now) = ShowLogic.stageAction(applied: applied, state: state)
    applied = now
    switch action {
    case .none:
      break
    case .orderIn:
      NSApp.activate(ignoringOtherApps: true)
      stage.makeKeyAndOrderFront(nil)
      stage.orderFrontRegardless()
      if panel.isVisible { panel.orderFrontRegardless() }
    case .orderOut(let who):
      NSCursor.setHiddenUntilMouseMoves(false)
      stage.orderOut(nil)
      switch who {
      case .pid(let pid):
        // With Accessibility allowed, the scene's own window first.
        if accessibilityGranted() { raiseWindow(of: state, pid: pid) }
        activate(NSRunningApplication(processIdentifier: pid))
      case .lastApp: activate(lastOtherApp)
      case nil: break
      }
    }
    trace("stage \(action) scene=\(state.scene ?? "-") visible=\(stage.isVisible)")
  }

  /// Whether Accessibility is allowed (never prompts). Set by `NativeApp`.
  var accessibilityGranted: () -> Bool = { false }

  /// Raises the window of the current window scene (Accessibility): the
  /// app's AX windows are matched to the scene's window by the window
  /// server's frame for its id, else by title (`ShowLogic.matchWindow`),
  /// then raised and made main and focused. Public AX API only. No match:
  /// nothing here, the app activation that follows is the fallback.
  private func raiseWindow(of state: ShowState, pid: Int32) {
    guard let source = plan?.scenes.first(where: { $0.id == state.scene })?.source, source.kind == "window" else {
      return
    }
    let frame = source.window.flatMap(Self.cgBounds(ofWindow:))
    let app = AXUIElementCreateApplication(pid)
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &value) == .success,
      let windows = value as? [AXUIElement]
    else { return trace("raise: no AX windows for pid \(pid)") }
    let candidates = windows.map { (frame: Self.axFrame($0), title: Self.axString($0, kAXTitleAttribute)) }
    guard let index = ShowLogic.matchWindow(frame: frame, title: source.title, candidates: candidates) else {
      return trace("raise: no match among \(windows.count) windows of pid \(pid)")
    }
    let window = windows[index]
    AXUIElementPerformAction(window, kAXRaiseAction as CFString)
    AXUIElementSetAttributeValue(window, kAXMainAttribute as CFString, kCFBooleanTrue)
    AXUIElementSetAttributeValue(window, kAXFocusedAttribute as CFString, kCFBooleanTrue)
    trace("raise: window \(index) of \(windows.count) of pid \(pid)")
  }

  /// The window server's bounds for a window id (CoreGraphics global
  /// points, top-left origin, the space AX positions are in).
  static func cgBounds(ofWindow id: UInt32) -> CGRect? {
    guard
      let info = (CGWindowListCopyWindowInfo([.optionIncludingWindow], CGWindowID(id)) as? [[String: Any]])?.first,
      let bounds = (info[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) })
    else { return nil }
    return bounds
  }

  private static func axFrame(_ element: AXUIElement) -> CGRect? {
    var position: CFTypeRef?
    var size: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, kAXPositionAttribute as CFString, &position) == .success,
      AXUIElementCopyAttributeValue(element, kAXSizeAttribute as CFString, &size) == .success,
      let position, let size, CFGetTypeID(position) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID()
    else { return nil }
    var point = CGPoint.zero
    var extent = CGSize.zero
    // SAFETY of the casts: both type ids were checked above.
    guard AXValueGetValue(position as! AXValue, .cgPoint, &point), AXValueGetValue(size as! AXValue, .cgSize, &extent)
    else { return nil }
    return CGRect(origin: point, size: extent)
  }

  private static func axString(_ element: AXUIElement, _ attribute: String) -> String? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, attribute as CFString, &value) == .success else { return nil }
    return value as? String
  }

  /// Hands the front to `app`. Cooperative activation (macOS 14 and later):
  /// ShowOff yields, then asks; it is honoured when ShowOff is the active
  /// app, which it is whenever the stage was key.
  private func activate(_ app: NSRunningApplication?) {
    guard let app, app.processIdentifier != ProcessInfo.processInfo.processIdentifier, !app.isTerminated else {
      return
    }
    NSApp.yieldActivation(to: app)
    app.activate(from: NSRunningApplication.current, options: [])
  }

  // MARK: Events

  func apply(_ new: ShowState?) {
    guard let new else {
      if state != nil { ended() }
      return
    }
    let first = state == nil || state?.show != new.show
    if first {
      frontBeforeShow = NSWorkspace.shared.frontmostApplication
      applied = nil
      model.message = nil
      loadPlan(new.id)
    }
    state = new
    stateAt = Date()
    // The stage first: it is what the audience sees.
    applyStage(new)
    updateModel(new)
    updateClock()
    if first || !panel.isVisible {
      place()
      panel.orderFrontRegardless()
      startTick()
    }
  }

  private func ended() {
    state = nil
    plan = nil
    planFor = nil
    applied = nil
    leaveKeyMode()
    tick?.invalidate()
    tick = nil
    messageTimer?.invalidate()
    model.message = nil
    model.level = nil
    tips.hide()
    panel.orderOut(nil)
    onStatus?(nil, 0)
    NSCursor.setHiddenUntilMouseMoves(false)
    // Back to the app that was in front when the show started. That is
    // ShowOff itself when Go live was pressed in the planner: its windows
    // (the editor Dart opens on stop) come forward.
    if let front = frontBeforeShow, !front.isTerminated {
      if front.processIdentifier == ProcessInfo.processInfo.processIdentifier {
        AppChannel.bringForward(whenAWindowIsOpen: true)
      } else {
        activate(front)
      }
    }
    frontBeforeShow = nil
  }

  private func updateModel(_ s: ShowState) {
    if model.phase != s.state { model.phase = s.state }
    if model.current != s.scene { model.current = s.scene }
    model.currentIndex = Int(s.sceneIndex ?? 0)
    model.sceneCount = Int(s.scenes ?? 0)
    model.level = s.levelDbfs.map { min(max((Double($0) + 60) / 60, 0), 1) }
    let sources = s.sources ?? []
    model.dropped = sources.reduce(0) { $0 + ($1.dropped ?? 0) }
    model.lost = sources.filter { $0.ok == false }.map { $0.label ?? $0.angle }
    model.hotkeysFailed = (s.hotkeysFailed ?? []).map(RecordingController.symbols)
    model.notes = s.notes.flatMap { $0.isEmpty ? nil : $0 }
    model.next = s.nextScene.flatMap { id in plan?.scenes.first { $0.id == id }?.label ?? id }
    if model.scenes.isEmpty, let plan { setScenes(plan) }
  }

  private func loadPlan(_ id: String) {
    planFor = id
    Task {
      do {
        let info: ShowInfo = try await client.call(.showGet, ItemId(id: id))
        guard planFor == id else { return }
        plan = info.plan
        setScenes(info.plan)
        if let state { updateModel(state) }
        place()
      } catch {
        NSLog("showoff: show.get %@ failed: %@", id, String(describing: error))
      }
    }
  }

  private func setScenes(_ plan: ShowPlanView) {
    model.scenes = plan.scenes.enumerated().map { index, scene in
      ShowHUDScene(
        id: scene.id, label: scene.label.flatMap { $0.isEmpty ? nil : $0 } ?? "Scene \(index + 1)", key: scene.key,
        kind: scene.source.kind)
    }
  }

  // MARK: Actions

  func stop() {
    guard let current = state else { return }
    if current.state == "countdown" {
      perform("cancel the show") { [client] in try await client.send(.showCancel, ShowRef(show: current.show)) }
      return
    }
    model.phase = "stopping"
    perform("stop the show") { [client] in
      let result: ShowResult = try await client.call(.showStop, ShowRef(show: current.show))
      // Dart opens the editor from its own stop; this stop is Swift's, so
      // ask for it here (the request is idempotent on the Dart side).
      try await client.send(.uiRequest, UiRequest(action: "editor.open", args: UiArgs(id: result.item.id)))
    }
  }

  func togglePause() {
    guard let current = state, current.state == "live" || current.state == "paused" else { return }
    let op: CoreOp = current.state == "paused" ? .showResume : .showPause
    perform(current.state == "paused" ? "resume" : "pause") { [weak self, client] in
      let new: ShowState = try await client.call(op, ShowRef(show: current.show))
      self?.apply(new)
    }
  }

  func marker() {
    guard let current = state, current.state == "live" || current.state == "paused" else { return }
    perform("add a marker") { [weak self, client] in
      let new: ShowState = try await client.call(.showMarker, ShowRef(show: current.show))
      self?.apply(new)
      self?.show("Marker at \(ShowLogic.format(ms: new.elapsedMs ?? 0))", error: false, seconds: 1.5)
    }
  }

  func switchTo(scene: String, hostNs: UInt64?) {
    guard let current = state, current.state != "stopping" else { return }
    perform("switch scenes") { [weak self, client] in
      let new: ShowState = try await client.call(
        .showSwitch, ShowSwitchRequest(show: current.show, scene: scene, hostNs: hostNs))
      self?.apply(new)
    }
  }

  func step(next: Bool, hostNs: UInt64?) {
    guard let current = state, current.state != "stopping" else { return }
    perform(next ? "go to the next scene" : "go to the previous scene") { [weak self, client] in
      let new: ShowState = try await client.call(
        next ? .showNext : .showPrev, ShowStepRequest(show: current.show, hostNs: hostNs))
      self?.apply(new)
    }
  }

  private func perform(_ what: String, _ work: @escaping @MainActor () async throws -> Void) {
    Task {
      do {
        try await work()
      } catch {
        let core = (error as? CoreError) ?? CoreError(code: "internal", message: String(describing: error))
        NSLog("showoff: could not %@: %@", what, core.description)
        if let state, model.phase == "stopping", state.state != "stopping" { model.phase = state.state }
        if state != nil {
          show(core.isUnsupported ? "Not available in this build yet." : "Could not \(what): \(core.message)", error: true)
        } else {
          onNotice?("Could not \(what): \(core.message)")
        }
      }
    }
  }

  private func show(_ text: String, error: Bool, seconds: TimeInterval = 5) {
    model.message = text
    model.messageIsError = error
    messageTimer?.invalidate()
    messageTimer = Timer.scheduledTimer(withTimeInterval: seconds, repeats: false) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self else { return }
        if self.model.message == text { self.model.message = nil }
      }
    }
  }

  // MARK: Key mode (⌘⇧2 during a show)

  var keyModeActive: Bool { model.keyMode }

  /// Live annotation runs: the HUD's "Drawing" chip.
  func setDrawing(_ on: Bool) {
    if model.drawing != on { model.drawing = on }
  }

  func toggleKeyMode() {
    if model.keyMode { leaveKeyMode() } else { enterKeyMode() }
  }

  func enterKeyMode() {
    guard state != nil else { return }
    model.keyMode = true
    keys.activate()
    keyModeTimer?.invalidate()
    keyModeTimer = Timer.scheduledTimer(withTimeInterval: Self.keyModeLifetime, repeats: false) { [weak self] _ in
      MainActor.assumeIsolated { self?.leaveKeyMode() }
    }
  }

  func leaveKeyMode() {
    keyModeTimer?.invalidate()
    keyModeTimer = nil
    guard model.keyMode else { return }
    model.keyMode = false
    keys.deactivate()
  }

  /// A `hotkey.pressed` id. Returns false if it is not the show HUD's. One
  /// key acts and leaves key mode, as in M2.
  func handleHotkey(id: String, atUnixUs: UInt64) -> Bool {
    guard let name = keys.name(forEvent: id) else { return false }
    guard model.keyMode else { return true }
    let hostNs = ShowLogic.hostNs(fromUnixUs: atUnixUs)
    switch ShowLogic.keyAction(name) {
    case .scene(let key):
      if let scene = plan?.scenes.first(where: { $0.key == key }) {
        switchTo(scene: scene.id, hostNs: hostNs)
      } else {
        show("No scene has the key \(key).", error: true, seconds: 2)
      }
    case .next: step(next: true, hostNs: hostNs)
    case .prev: step(next: false, hostNs: hostNs)
    case .togglePause: togglePause()
    case .stop: stop()
    case .marker: marker()
    case .leave: break
    }
    leaveKeyMode()
    return true
  }

  // MARK: Clock and place

  private func startTick() {
    tick?.invalidate()
    tick = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated { self?.updateClock() }
    }
  }

  private func updateClock() {
    guard let state else { return }
    let since = UInt64(max(Date().timeIntervalSince(stateAt), 0) * 1000)
    let running = state.state == "live"
    let elapsed = (state.elapsedMs ?? 0) + (running ? since : 0)
    let text = ShowLogic.format(ms: elapsed)
    if model.elapsedText != text { model.elapsedText = text }
    let sceneText = ShowLogic.format(ms: (state.sceneElapsedMs ?? 0) + (running ? since : 0))
    if model.sceneElapsedText != sceneText { model.sceneElapsedText = sceneText }
    if state.state == "countdown" {
      let left = (state.countdownMs ?? 0) > since ? (state.countdownMs ?? 0) - since : 0
      let seconds = Int((Double(left) / 1000).rounded(.up))
      if model.countdown != seconds { model.countdown = seconds }
    }
    onStatus?(state, elapsed)
  }

  /// DEBUG HOOK (wave 20261201183521): see `RecordingController.debugPreview`.
  func debugPreview() -> Int {
    model.phase = "live"
    model.elapsedText = "4:05"
    model.sceneElapsedText = "0:42"
    model.scenes = [
      ShowHUDScene(id: "a", label: "Title slide", key: 1, kind: "slide"),
      ShowHUDScene(id: "b", label: "Editor window", key: 2, kind: "window"),
      ShowHUDScene(id: "c", label: "Whole display", key: 3, kind: "display"),
    ]
    model.current = "b"
    model.currentIndex = 1
    model.sceneCount = 3
    model.level = 0.4
    model.next = "Whole display"
    panel.orderFrontRegardless()
    // A turn later, once SwiftUI has laid out the sample state.
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [self] in
      MainActor.assumeIsolated {
        let size = hosting.fittingSize
        if let v = NSScreen.main?.visibleFrame {
          panel.setFrame(
            NSRect(x: v.midX - size.width / 2, y: v.minY + 140, width: size.width, height: size.height), display: true)
        }
        FloatSnapshot.write(hosting, name: "show-hud")
        // A warning line arrives later: the panel must grow with it.
        let before = panel.frame.size
        model.hotkeysFailed = ["\u{2303}\u{2325}1"]
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [self] in
          MainActor.assumeIsolated {
            FileHandle.standardError.write(
              Data("showoff[swift] show-hud resize \(before) -> \(panel.frame.size)\n".utf8))
            FloatSnapshot.write(hosting, name: "show-hud-warning")
          }
        }
      }
    }
    return panel.windowNumber
  }

  /// After the first placing, the panel takes the HUD's new size in place
  /// (a warning line appeared or went; pass 1 sized it once).
  private func resized(_ size: CGSize) {
    guard panel.isVisible else { return }
    FloatResize.fit(panel, to: size)
  }

  /// On a display that no live scene records, else in the stage display's
  /// corner (`ShowLogic.hudDisplay`).
  private func place() {
    guard state != nil else { return }
    var size = hosting.fittingSize
    if size.width < 10 || size.height < 10 { size = CGSize(width: ShowHUDView.width, height: 96) }
    let screens = NSScreen.screens.map { ShowScreen(id: $0.displayID, frame: $0.frame, visibleFrame: $0.visibleFrame) }
    let live = plan.map { ShowLogic.liveDisplays($0, windowDisplay: Self.display(ofWindow:)) } ?? []
    let stageDisplay = stage.flatMap { PresenterController.display(of: $0) } ?? plan?.stageDisplay
      ?? settings.showStageDisplay
    guard let choice = ShowLogic.hudDisplay(screens: screens, live: live, stage: stageDisplay) else { return }
    let origin = ShowLogic.hudOrigin(size: size, on: choice.screen, corner: choice.corner)
    panel.setFrame(NSRect(origin: origin, size: size), display: true)
    trace("hud on display \(choice.screen.id) corner=\(choice.corner) live=\(live.sorted()) stage=\(stageDisplay ?? 0)")
  }

  /// The display holding a window's centre (window server geometry, no
  /// permission needed).
  static func display(ofWindow id: UInt32) -> UInt32? {
    guard
      let info = (CGWindowListCopyWindowInfo([.optionIncludingWindow], CGWindowID(id)) as? [[String: Any]])?.first,
      let bounds = (info[kCGWindowBounds as String] as? NSDictionary).flatMap({ CGRect(dictionaryRepresentation: $0) })
    else { return nil }
    let rect = ScreenSpace.appKit(fromCG: bounds)
    let centre = CGPoint(x: rect.midX, y: rect.midY)
    return NSScreen.screens.first { NSMouseInRect(centre, $0.frame, false) }?.displayID
  }

  private func trace(_ text: String) {
    guard ProcessInfo.processInfo.environment["SHOWOFF_TRACE"] != nil else { return }
    FileHandle.standardError.write(Data("showoff[swift] show: \(text)\n".utf8))
  }
}

/// The `showoff/pick` method channel (wave 20261201054417), Dart calls
/// Swift: `pickTarget {mode: "display" | "window" | "region"}` opens the
/// capture overlay in pick mode and replies with the chosen `SceneSource`
/// (a map with the wire keys) or null. See `ShowLogic.sceneSource`.
@MainActor
final class PickChannel {
  private let channel: FlutterMethodChannel
  weak var native: NativeApp?

  init(messenger: FlutterBinaryMessenger) {
    channel = FlutterMethodChannel(name: "showoff/pick", binaryMessenger: messenger)
    channel.setMethodCallHandler { [weak self] call, result in
      MainActor.assumeIsolated {
        guard let self else { return result(FlutterMethodNotImplemented) }
        self.handle(call, result)
      }
    }
  }

  private func handle(_ call: FlutterMethodCall, _ result: @escaping FlutterResult) {
    guard call.method == "pickTarget" else { return result(FlutterMethodNotImplemented) }
    let arguments = call.arguments as? [String: Any] ?? [:]
    let mode = (arguments["mode"] as? String).flatMap(OverlayMode.init(rawValue:)) ?? .window
    guard let native else {
      return result(FlutterError(code: "unavailable", message: "the native UI did not start", details: nil))
    }
    native.pickTarget(mode) { outcome in
      switch outcome {
      case .success(let source): result(source)
      case .failure(let error): result(FlutterError(code: error.code, message: error.message, details: nil))
      }
    }
  }
}
