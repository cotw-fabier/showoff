import AppKit
import IOSurface
import QuartzCore

/// Live annotation's overlay (wave 20261201065826, decisions 1 to 5, 10 to
/// 12): one click-through panel per display that paints the core's
/// `LiveScene`, takes the pointer in drawing mode, follows owner windows
/// (`live.geometry`), and shows the pointer tools (laser, spotlight, lens).
///
/// View state only. The document, the tools and undo are the core's
/// (`live.*`); `⌃⌥A` and the session keys are registered by the core. Swift
/// paints primitives and never interprets shapes, except for the prediction
/// it draws while the pointer is down (decision 1). Not the capture
/// overlay's panels: those sit one level higher and still open over this.
@MainActor
final class LiveOverlayController {
  /// The panels' level: just below the capture overlay (`.screenSaver`),
  /// above the show HUD and the stage (status bar + 1).
  static let level = NSWindow.Level(rawValue: NSWindow.Level.screenSaver.rawValue - 1)
  /// Hotkey ids of the drawing-mode keys. Not `live.*`: the core routes
  /// those to the live session and they would never come back here.
  static let keyPrefix = "drawing.key."

  @MainActor final class Slot {
    let screen: NSScreen
    let displayID: CGDirectDisplayID
    /// Global points.
    let frame: CGRect
    let panel: LiveOverlayPanel
    let view: LiveCanvasView
    /// Bounds = the desktop, so its own coordinates are global points.
    let world = CALayer()
    let base = CALayer()
    var groups: [UInt32: CALayer] = [:]
    var objects: [UInt64: LiveObjectLayer] = [:]
    let selection = CAShapeLayer()
    let prediction = CAShapeLayer()
    let spotlight = CAShapeLayer()
    let laserTrail = CAShapeLayer()
    let laserDot = CAShapeLayer()
    let lens = CALayer()

    init(screen: NSScreen, frame: CGRect, desktop: CGRect, controller: LiveOverlayController) {
      self.screen = screen
      displayID = screen.displayID
      self.frame = frame
      panel = LiveOverlayPanel(screen: screen)
      view = LiveCanvasView(frame: NSRect(origin: .zero, size: screen.frame.size))
      view.controller = controller
      panel.contentView = view
      let root = view.root
      root.contentsScale = screen.backingScaleFactor
      world.anchorPoint = .zero
      world.bounds = desktop
      world.position = LiveLogic.worldPosition(desktop: desktop, display: frame)
      root.addSublayer(world)
      LiveObjectLayer.span(base, desktop)
      selection.fillColor = nil
      // The selection outline is chrome: the Mac's accent (on dark).
      selection.strokeColor = FloatAppearance.shared.accent.cgColor
      selection.lineWidth = 1.5
      selection.lineDashPattern = [5, 3]
      prediction.lineCap = .round
      prediction.lineJoin = .round
      spotlight.fillRule = .evenOdd
      spotlight.isHidden = true
      laserTrail.isHidden = true
      laserDot.isHidden = true
      lens.isHidden = true
      lens.masksToBounds = true
      lens.borderWidth = 3
      lens.borderColor = CGColor(gray: 1, alpha: 0.9)
      lens.backgroundColor = CGColor(gray: 0.1, alpha: 1)
      lens.contentsGravity = .resize
      for layer in [selection, prediction, spotlight, laserTrail, laserDot, lens] as [CALayer] {
        layer.contentsScale = screen.backingScaleFactor
        layer.anchorPoint = .zero
      }
      LiveObjectLayer.span(spotlight, frame)
    }
  }

  private let client: CoreClient
  private let keys: TemporaryHotkeys
  private let toolbar: LiveToolbarController
  /// DEBUG HOOK (wave 20261201183521).
  func debugSnapshotToolbar() { toolbar.debugSnapshot() }
  private var slots: [Slot] = []
  private var desktop = CGRect.zero

  private(set) var state: LiveState?
  private var scene = LiveScene.empty
  private var geometry: [UInt32: LiveWindowGeometry] = [:]

  var settings = CoreSettings.fallback {
    didSet {
      toolbar.shortcut = settings.liveDrawShortcut ?? "ctrl+alt+a"
      toolbar.mods = settings.showHotkeyMods ?? "ctrl+alt"
    }
  }

  /// Every change of the state (nil when live annotation ends), for the
  /// status menu and the HUD chips.
  var onState: ((LiveState?) -> Void)?
  /// A short message (a failed call), shown in the corner.
  var onNotice: ((String) -> Void)?

  // Drawing.
  private struct Gesture {
    var tool: String
    var slot: Int
    var points: [CGPoint] = []
    /// Points the core has answered for and a scene has shown.
    var confirmed = 0
    /// Points answered with `scene_changed`, waiting for the next scene.
    var answered = 0
    var ended = false
  }
  private var gesture: Gesture?
  private var predictionClear: Timer?
  /// The select tool's drag: the object, the last point, the undo group.
  private var dragging: (id: UInt64, last: CGPoint, group: UInt64)?
  private var nextGroup: UInt64 = 1
  /// The selection: the select tool's (Swift's, from `live.hit_test`) and
  /// whatever the core reports in the scene.
  private var localSelection: [UInt64] = []
  private var selection: [UInt64] {
    var out = localSelection
    for id in scene.selection ?? [] where !out.contains(id) { out.append(id) }
    return out.filter { id in scene.objects.contains { $0.id == id } }
  }
  /// The smallest (receipt - start) of the core's fade clock (`fadeOffset`).
  private var fadeOffset: Double?

  // Keys.
  private var keysSuspended = false
  private var suspendTimer: Timer?

  // Pointer tools.
  private var link: CADisplayLink?
  private var lastPointer: CGPoint?
  private var laserSamples: [(point: CGPoint, ms: Double)] = []
  private var lastPointerSentNs: UInt64?
  private var lensDisplay: UInt32?
  private var lensToken: Int64 = -6_000_001
  private var lensOn = false
  private var lensSize = CGSize.zero
  private var lensGeneration: UInt64 = 0

  // Text editing (decision 5).
  private var editor: LiveTextEditor?
  /// The text committed last, not opened again while the core still names it.
  private var committedText: UInt64?

  init(client: CoreClient) {
    self.client = client
    let mapped = LiveLogic.keyMap.map { (name: $0.name, accelerator: $0.accelerator) }
    keys = TemporaryHotkeys(
      client: client, prefix: Self.keyPrefix,
      keys: mapped + LiveLogic.withoutMapped(OverlayController.swallowed(except: Set(mapped.map(\.accelerator)))))
    toolbar = LiveToolbarController()
    toolbar.actions = LiveToolbarActions(
      tool: { [weak self] tool in self?.setTool(LiveToolRequest(tool: tool)) },
      color: { [weak self] hex in self?.setTool(LiveToolRequest(color: hex)) },
      width: { [weak self] step in self?.stepWidth(step) },
      fade: { [weak self] in self?.toggleFade() },
      pointer: { [weak self] pointer in self?.togglePointer(pointer) },
      undo: { [weak self] in self?.perform(.liveUndo, "undo") },
      redo: { [weak self] in self?.perform(.liveRedo, "redo") },
      clear: { [weak self] in self?.clear() },
      close: { [weak self] in self?.setMode("pointing") })
    NotificationCenter.default.addObserver(
      forName: NSApplication.didChangeScreenParametersNotification, object: nil, queue: .main
    ) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self, !self.slots.isEmpty else { return }
        self.rebuildPanels()
        if self.state != nil { self.loadScene() }
      }
    }
  }

  var isActive: Bool { state != nil }
  var isDrawing: Bool { state?.isDrawing ?? false }
  var objectCount: Int { Int(state?.objects ?? UInt32(scene.objects.count)) }
  var panelWindowNumbers: [Int] { slots.filter { $0.panel.isVisible }.map(\.panel.windowNumber) }
  var toolbarWindowNumber: Int? { toolbar.windowNumber }

  // MARK: Commands from the status menu, the debug hook and the toolbar

  /// At quit: the drawing keys and the lens let go.
  func shutdown() {
    keys.deactivate()
    if lensOn {
      lensOn = false
      LiveLensSink.shared.stop()
      let request = LiveLensRequest(on: false, token: lensToken)
      Task { [client] in _ = try? await client.call(.liveLens, request, as: LiveLensReply.self) }
    }
  }

  /// "Annotate screen": start in drawing mode, or flip the mode.
  func toggleDrawing() {
    guard let state else { return start(mode: "drawing") }
    setMode(state.isDrawing ? "pointing" : "drawing")
  }

  func start(mode: String) {
    perform("start drawing") { [weak self, client] in
      let new: LiveState = try await client.call(.liveStart, LiveStartRequest(mode: mode))
      self?.apply(new)
    }
  }

  func clear() {
    perform(.liveClear, "clear the drawings")
  }

  func stop() {
    perform("end live annotation") { [weak self, client] in
      try await client.send(.liveStop, EmptyReply())
      self?.apply(nil)
    }
  }

  private func setMode(_ mode: String) {
    perform("switch mode") { [weak self, client] in
      let new: LiveState = try await client.call(.liveMode, LiveModeRequest(mode: mode))
      self?.apply(new)
    }
  }

  private func setTool(_ request: LiveToolRequest) {
    perform("change the tool") { [weak self, client] in
      let new: LiveState = try await client.call(.liveTool, request)
      self?.apply(new)
    }
  }

  private func stepWidth(_ step: Int) {
    let current = state?.width ?? settings.liveWidth ?? 6
    setTool(LiveToolRequest(width: LiveLogic.steppedWidth(current, by: step)))
  }

  private func toggleFade() {
    setTool(LiveToolRequest(fade: !(state?.fade ?? false)))
  }

  private func togglePointer(_ pointer: String) {
    setTool(LiveToolRequest(pointer: LiveLogic.toggledPointer(current: state?.pointerTool ?? "none", pressed: pointer)))
  }

  private func perform(_ op: CoreOp, _ what: String) {
    perform(what) { [weak self, client] in
      let new: LiveState = try await client.call(op, EmptyReply())
      self?.apply(new)
    }
  }

  private func perform(_ what: String, _ work: @escaping @MainActor () async throws -> Void) {
    Task {
      do {
        try await work()
      } catch {
        let core = (error as? CoreError) ?? CoreError(code: "internal", message: String(describing: error))
        NSLog("showoff: live: could not %@: %@", what, core.description)
        onNotice?(
          core.isUnsupported
            ? "Live annotation is not available in this build yet." : "Could not \(what): \(core.message)")
      }
    }
  }

  // MARK: Core events

  func apply(_ new: LiveState?) {
    let old = state
    guard old != new else { return }
    state = new
    guard let new else {
      ended()
      onState?(nil)
      return
    }
    if old == nil { began() }
    let drawing = new.isDrawing
    if old?.isDrawing != drawing {
      for slot in slots { slot.panel.ignoresMouseEvents = !drawing }
      if !drawing { cancelGesture() }
      if drawing {
        toolbar.show(near: NSEvent.mouseLocation)
      } else {
        toolbar.hide()
      }
    }
    toolbar.update(new)
    if old?.pointerTool != new.pointerTool { pointerChanged(from: old?.pointerTool ?? "none", to: new.pointerTool) }
    if old?.editingText != new.editingText { editingChanged(new.editingText) }
    updateKeys()
    onState?(new)
  }

  func apply(_ new: LiveScene) {
    guard state != nil else { return }
    scene = new
    if var g = gesture {
      // The scene shows everything answered before it arrived.
      g.confirmed = max(g.confirmed, g.answered)
      gesture = g
      if g.ended { clearPrediction() } else { drawPrediction() }
    }
    paint()
    if let id = state?.editingText, editor == nil { editingChanged(id) }
  }

  func apply(_ new: LiveGeometry) {
    for window in new.windows { geometry[window.window] = window }
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for slot in slots {
      for (id, group) in slot.groups { applyGeometry(id, to: group) }
    }
    CATransaction.commit()
  }

  /// A `hotkey.pressed` id. Returns false if it is not live annotation's.
  func handleHotkey(id: String) -> Bool {
    if let name = keys.name(forEvent: id) {
      if isDrawing, editor == nil, let action = LiveLogic.action(forKey: name) { run(action) }
      return true  // The swallowed keys too.
    }
    // The core routes `live.*` itself; these reach Swift only from the
    // debug fake's script or a core without the live session.
    switch id {
    case "live.draw", "live.toggle": toggleDrawing()
    case "live.clear": if isActive { clear() }
    case "live.laser": if isActive { togglePointer("laser") }
    case "live.spotlight": if isActive { togglePointer("spotlight") }
    case "live.lens": if isActive { togglePointer("lens") }
    default: return false
    }
    return true
  }

  private func run(_ action: LiveKeyAction) {
    switch action {
    case .tool(let tool): setTool(LiveToolRequest(tool: tool))
    case .pointer(let pointer): togglePointer(pointer)
    case .toggleFade: toggleFade()
    case .color(let index):
      if index < LiveLogic.palette.count { setTool(LiveToolRequest(color: LiveLogic.palette[index])) }
    case .widthStep(let step): stepWidth(step)
    case .undo: perform(.liveUndo, "undo")
    case .redo: perform(.liveRedo, "redo")
    case .deleteSelection:
      let ids = selection
      guard !ids.isEmpty else { return }
      let group = newGroup()
      for id in ids { annot(.remove(id), group: group) }
      localSelection = []
    case .editSelection:
      // Return: the one selected text or callout opens for typing.
      if selection.count == 1, let id = selection.first { editText(id) }
    case .clear: clear()
    case .escape:
      switch LiveLogic.escapeAction(selection: selection) {
      case .deselect:
        localSelection = []
        paint()
      case .pointing: setMode("pointing")
      }
    }
  }

  private func newGroup() -> UInt64 {
    nextGroup += 1
    return nextGroup
  }

  private func annot(_ command: LiveCommand, group: UInt64? = nil) {
    perform("edit the drawing") { [weak self, client] in
      let reply: LiveAnnotReply = try await client.call(
        .liveAnnot, LiveAnnotRequest(command: command, gesture: group))
      if let state = reply.state { self?.apply(state) }
    }
  }

  /// The capture overlay or a HUD key mode takes the plain keys for a
  /// while; the drawing keys step aside (`for` seconds, or until resumed).
  func suspendKeys(for seconds: TimeInterval? = nil) {
    keysSuspended = true
    suspendTimer?.invalidate()
    if let seconds {
      suspendTimer = Timer.scheduledTimer(withTimeInterval: seconds, repeats: false) { [weak self] _ in
        MainActor.assumeIsolated { self?.resumeKeys() }
      }
    }
    updateKeys()
  }

  func resumeKeys() {
    suspendTimer?.invalidate()
    suspendTimer = nil
    keysSuspended = false
    updateKeys()
  }

  private func updateKeys() {
    if isDrawing, editor == nil, !keysSuspended { keys.activate() } else { keys.deactivate() }
  }

  // MARK: Session

  private func began() {
    if slots.isEmpty { rebuildPanels() }
    for slot in slots {
      slot.panel.ignoresMouseEvents = true
      slot.panel.orderFrontRegardless()
    }
    loadScene()
    trace("began on \(slots.count) displays")
  }

  private func ended() {
    cancelGesture()
    editingChanged(nil)
    toolbar.hide()
    pointerChanged(from: "any", to: "none")
    keys.deactivate()
    scene = .empty
    geometry = [:]
    localSelection = []
    dragging = nil
    committedText = nil
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for slot in slots {
      for layer in slot.objects.values { layer.container.removeFromSuperlayer() }
      slot.objects = [:]
      for group in slot.groups.values { group.removeFromSuperlayer() }
      slot.groups = [:]
      slot.selection.path = nil
      slot.panel.orderOut(nil)
    }
    CATransaction.commit()
    trace("ended")
  }

  /// `live.scene`: the full scene, for a fresh panel.
  private func loadScene() {
    Task {
      do {
        let full: LiveScene = try await client.call(.liveScene, EmptyReply())
        apply(full)
      } catch {
        NSLog("showoff: live.scene failed: %@", String(describing: error))
      }
    }
  }

  // MARK: Panels

  private func rebuildPanels() {
    for slot in slots {
      slot.panel.orderOut(nil)
      slot.panel.close()
    }
    let screens = NSScreen.screens
    let frames = screens.map { CGDisplayBounds($0.displayID) }
    desktop = LiveLogic.desktop(frames)
    slots = zip(screens, frames).map { Slot(screen: $0, frame: $1, desktop: desktop, controller: self) }
    if let state {
      for slot in slots {
        slot.panel.ignoresMouseEvents = !state.isDrawing
        slot.panel.orderFrontRegardless()
      }
      paint()
      if state.pointerTool != "none" {
        pointerChanged(from: state.pointerTool, to: state.pointerTool)
      }
    }
  }

  // MARK: Painting

  private func paint() {
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    let localMs = LiveLogic.localClockMs()
    for object in scene.objects {
      if let fade = object.fade {
        fadeOffset = LiveLogic.fadeOffset(current: fadeOffset, startMs: fade.startMs, receivedMs: localMs)
      }
    }
    let nowMs = LiveLogic.coreFadeNow(localMs: localMs, offset: fadeOffset ?? 0)
    let selected = Set(selection)
    for slot in slots {
      var seen = Set<UInt64>()
      var order: [UInt32?: [CALayer]] = [nil: []]
      var groupOrder: [UInt32] = []
      var selectionPath: CGMutablePath?
      for object in scene.objects {
        seen.insert(object.id)
        var layer = slot.objects[object.id]
        if layer == nil || layer?.prims != object.prims {
          layer?.container.removeFromSuperlayer()
          let built = LiveObjectLayer(object: object, desktop: desktop, scale: slot.screen.backingScaleFactor)
          slot.objects[object.id] = built
          layer = built
        }
        guard let layer else { continue }
        if layer.fade != object.fade || layer.fadeApplied == false { layer.applyFade(object.fade, nowMs: nowMs) }
        let key = LiveLogic.group(of: object)
        if let key, slot.groups[key] == nil {
          let group = CALayer()
          LiveObjectLayer.span(group, desktop)
          slot.groups[key] = group
          applyGeometry(key, to: group)
        }
        if let key, !groupOrder.contains(key) { groupOrder.append(key) }
        order[key, default: []].append(layer.container)
        if selected.contains(object.id), let box = LiveLogic.bounds(of: object.prims) {
          let path = selectionPath ?? CGMutablePath()
          let t = key.flatMap { geometry[$0] }.map(LiveLogic.groupTransform) ?? .identity
          path.addRect(box.insetBy(dx: -4, dy: -4), transform: t)
          selectionPath = path
        }
      }
      for (id, layer) in slot.objects where !seen.contains(id) {
        layer.container.removeFromSuperlayer()
        slot.objects[id] = nil
      }
      for (id, group) in slot.groups where !groupOrder.contains(id) {
        group.removeFromSuperlayer()
        slot.groups[id] = nil
      }
      slot.base.sublayers = order[nil] ?? []
      for id in groupOrder { slot.groups[id]?.sublayers = order[id] ?? [] }
      let overlays: [CALayer] = [
        slot.selection, slot.prediction, slot.spotlight, slot.laserTrail, slot.laserDot, slot.lens,
      ]
      slot.world.sublayers = [slot.base] + groupOrder.compactMap { slot.groups[$0] } + overlays
      Self.setPath(slot.selection, selectionPath, margin: 2)
      if tracedCount != scene.objects.count {
        trace(
          "paint display \(slot.displayID): \(slot.objects.count) objects, world \(slot.world.frame) root \(slot.view.root.frame) backing \(slot.view.layer.map { "\($0.frame) \($0.sublayers?.count ?? 0)" } ?? "none")")
      }
    }
    CATransaction.commit()
    tracedCount = scene.objects.count
  }

  /// `SHOWOFF_TRACE`: the scene size last traced.
  private var tracedCount = -1

  private func applyGeometry(_ window: UInt32, to group: CALayer) {
    guard let g = geometry[window] else { return }
    group.isHidden = !g.visible
    group.setAffineTransform(LiveLogic.groupTransform(g))
    if let rects = LiveLogic.maskRects(g) {
      let mask = (group.mask as? CAShapeLayer) ?? CAShapeLayer()
      LiveObjectLayer.span(mask, desktop)
      let path = CGMutablePath()
      path.addRects(rects)
      mask.path = path
      mask.fillColor = CGColor(gray: 0, alpha: 1)
      group.mask = mask
    } else {
      group.mask = nil
    }
  }

  /// A shape layer framed to its path (its own coordinates stay global).
  static func setPath(_ layer: CAShapeLayer, _ path: CGPath?, margin: CGFloat) {
    layer.path = path
    guard let path, !path.isEmpty else { return }
    let box = path.boundingBoxOfPath.insetBy(dx: -margin, dy: -margin)
    layer.anchorPoint = .zero
    layer.bounds = box
    layer.position = box.origin
  }

  // MARK: Drawing (mouse, in drawing mode)

  func mouseDown(in view: LiveCanvasView, event: NSEvent) {
    guard let state, state.isDrawing, editor == nil, let index = slots.firstIndex(where: { $0.view === view }) else {
      return
    }
    let point = global(event)
    if state.tool == "select" {
      // Selection is Swift's: what is under the pointer, topmost first.
      let group = newGroup()
      Task { [weak self, client] in
        guard
          let reply: LiveHitTestReply = try? await client.call(
            .liveHitTest, LiveHitTestRequest(point: LivePoint(point), tolerance: 4))
        else { return }
        guard let self else { return }
        if self.click?.start == point { self.click?.hit = .some(reply.ids.first) }
        self.clickResolved()
        if let top = reply.ids.first {
          self.localSelection = [top]
          // Still pressed: drags from here move it (one undo step).
          if self.pendingDragStart != nil { self.dragging = (top, point, group) }
        } else {
          self.localSelection = []
          self.dragging = nil
        }
        self.paint()
      }
      dragging = nil
      pendingDragStart = point
      click = (start: point, hit: nil, end: nil)
      return
    }
    cancelPredictionTimer()
    gesture = Gesture(tool: state.tool ?? "pen", slot: index, points: [point])
    send("begin", point, event)
    drawPrediction()
  }

  /// Where the select tool's press was, while the button is down.
  private var pendingDragStart: CGPoint?
  /// The select tool's last press, to tell a click from a drag: where it
  /// began, what the hit test found (once it answers) and where it was let
  /// go (once it is). A click on a text or callout opens it for typing.
  private var click: (start: CGPoint, hit: UInt64??, end: CGPoint?)?

  private func clickResolved() {
    guard let c = click, let hit = c.hit, let end = c.end else { return }
    click = nil
    guard let id = hit, hypot(end.x - c.start.x, end.y - c.start.y) < 3 else { return }
    editText(id)
  }

  /// Opens a text or callout for typing again (`edit_text`); anything else
  /// is left alone.
  private func editText(_ id: UInt64) {
    guard let object = scene.objects.first(where: { $0.id == id }), LiveLogic.textRect(of: object) != nil else {
      return
    }
    annot(.editText(id))
  }

  /// Moves the selected object by the pointer's step; nothing until the
  /// hit test has answered.
  private func dragSelection(to point: CGPoint) {
    guard var d = dragging else { return }
    let dx = point.x - d.last.x
    let dy = point.y - d.last.y
    guard dx != 0 || dy != 0 else { return }
    d.last = point
    dragging = d
    annot(.move(id: d.id, dx: dx, dy: dy), group: d.group)
  }

  func mouseDragged(in view: LiveCanvasView, event: NSEvent) {
    if state?.tool == "select" {
      dragSelection(to: global(event))
      return
    }
    guard var g = gesture, !g.ended else { return }
    let point = global(event)
    if let last = g.points.last, last == point { return }
    g.points.append(point)
    gesture = g
    send("move", point, event)
    drawPrediction()
  }

  func mouseUp(in view: LiveCanvasView, event: NSEvent) {
    if state?.tool == "select" {
      dragSelection(to: global(event))
      dragging = nil
      pendingDragStart = nil
      click?.end = global(event)
      clickResolved()
      return
    }
    guard var g = gesture, !g.ended else { return }
    let point = global(event)
    if g.points.last != point { g.points.append(point) }
    g.ended = true
    gesture = g
    send("end", point, event)
    // The core's primitives normally replace the prediction on the next
    // scene; never leave it up if none comes.
    predictionClear = Timer.scheduledTimer(withTimeInterval: 0.3, repeats: false) { [weak self] _ in
      MainActor.assumeIsolated { self?.clearPrediction() }
    }
  }

  private func cancelGesture() {
    guard let g = gesture else { return }
    if !g.ended, let last = g.points.last {
      let request = LiveGestureRequest(phase: "cancel", point: LivePoint(last), hostNs: ShowLogic.hostNowNs())
      Task { [client] in try? await client.send(.liveGesture, request) }
    }
    clearPrediction()
  }

  private func send(_ phase: String, _ point: CGPoint, _ event: NSEvent) {
    let count = gesture?.points.count ?? 0
    let flags = event.modifierFlags
    let request = LiveGestureRequest(
      phase: phase, point: LivePoint(point), hostNs: LiveLogic.hostNs(eventTimestamp: event.timestamp),
      shift: flags.contains(.shift) ? true : nil, alt: flags.contains(.option) ? true : nil)
    Task { [weak self, client] in
      do {
        let reply: LiveGestureReply = try await client.call(.liveGesture, request)
        guard let self else { return }
        if reply.sceneChanged == true, var g = self.gesture {
          g.answered = max(g.answered, count)
          self.gesture = g
        }
        if let state = reply.state { self.apply(state) }
      } catch {
        NSLog("showoff: live.gesture %@ failed: %@", phase, String(describing: error))
        if phase == "begin" { self?.onNotice?("Could not draw: \((error as? CoreError)?.message ?? "\(error)")") }
      }
    }
  }

  private func global(_ event: NSEvent) -> CGPoint {
    let screenPoint = event.window.map { $0.convertPoint(toScreen: event.locationInWindow) } ?? NSEvent.mouseLocation
    return LiveLogic.global(fromAppKit: screenPoint, primaryHeight: ScreenSpace.primaryHeight)
  }

  private func drawPrediction() {
    guard let g = gesture, let state else { return }
    let tool = g.tool
    let points: [CGPoint]
    if tool == "pen" {
      points = LiveLogic.predictionTail(g.points, confirmed: g.confirmed)
    } else {
      points = g.confirmed >= g.points.count ? [] : g.points
    }
    let path = points.isEmpty ? nil : LiveLogic.predictionPath(tool: tool, points: points)
    let style = LiveLogic.predictionStyle(tool: tool)
    let color = LiveColor(hex: state.color ?? settings.liveColor ?? "#ff3b30") ?? LiveColor(r: 1, g: 0.23, b: 0.19)
    let width = state.width ?? settings.liveWidth ?? 6
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for slot in slots {
      let layer = slot.prediction
      if style.filled {
        layer.fillColor = color.with(alpha: color.a * style.alpha).cgColor
        layer.strokeColor = nil
      } else {
        layer.fillColor = nil
        layer.strokeColor = color.with(alpha: color.a * style.alpha).cgColor
        layer.lineWidth = style.dashed ? 2 : width
        layer.lineDashPattern = style.dashed ? [6, 4] : nil
      }
      Self.setPath(layer, path, margin: width)
    }
    CATransaction.commit()
  }

  private func clearPrediction() {
    cancelPredictionTimer()
    gesture = nil
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for slot in slots { slot.prediction.path = nil }
    CATransaction.commit()
  }

  private func cancelPredictionTimer() {
    predictionClear?.invalidate()
    predictionClear = nil
  }

  // MARK: Pointer tools (laser, spotlight, lens)

  private func pointerChanged(from old: String, to new: String) {
    laserSamples = []
    lastPointer = nil
    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for slot in slots {
      slot.spotlight.isHidden = new != "spotlight"
      slot.laserTrail.isHidden = new != "laser"
      slot.laserDot.isHidden = new != "laser"
      slot.lens.isHidden = true
      slot.laserTrail.path = nil
      slot.laserDot.path = nil
    }
    CATransaction.commit()
    if new == "lens" {
      lensOn = true
      moveLens(to: currentDisplay())
    } else if lensOn {
      lensOn = false
      lensDisplay = nil
      LiveLensSink.shared.stop()
      let request = LiveLensRequest(on: false, token: lensToken)
      Task { [client] in _ = try? await client.call(.liveLens, request, as: LiveLensReply.self) }
    }
    if new == "none" {
      link?.invalidate()
      link = nil
    } else if link == nil {
      startLink()
    }
    tick(nil)
  }

  /// The display link runs only while a pointer tool is on (idle cost:
  /// nothing polled otherwise).
  private func startLink() {
    link?.invalidate()
    link = nil
    guard let view = slots.first?.view else { return }
    let ticker = LiveTicker { [weak self] link in self?.tick(link) }
    let link = view.displayLink(target: ticker, selector: #selector(LiveTicker.fire(_:)))
    link.add(to: .main, forMode: .common)
    self.link = link
  }

  private func currentDisplay() -> UInt32? {
    let point = LiveLogic.global(fromAppKit: NSEvent.mouseLocation, primaryHeight: ScreenSpace.primaryHeight)
    return LiveLogic.display(at: point, in: slots.map { ($0.displayID, $0.frame) })
  }

  private func moveLens(to display: UInt32?) {
    guard let display, display != lensDisplay else { return }
    lensDisplay = display
    lensToken -= 1
    let token = lensToken
    LiveLensSink.shared.start(token: token)
    let request = LiveLensRequest(on: true, display: display, token: token)
    perform("show the lens") { [weak self, client] in
      let reply: LiveLensReply = try await client.call(.liveLens, request)
      guard let self, self.lensOn else { return }
      if reply.token != token {
        // The core chose its own token: listen on that one.
        self.lensToken = reply.token
        LiveLensSink.shared.start(token: reply.token)
      }
      self.lensSize = CGSize(width: reply.width ?? 0, height: reply.height ?? 0)
    }
  }

  /// Display refresh while a pointer tool is on.
  private func tick(_ sender: CADisplayLink?) {
    guard let state, state.pointerTool != "none" else { return }
    let point = LiveLogic.global(fromAppKit: NSEvent.mouseLocation, primaryHeight: ScreenSpace.primaryHeight)
    let moved = point != lastPointer
    let nowMs = CACurrentMediaTime() * 1000
    let pointer = state.pointerTool
    if moved {
      lastPointer = point
      if pointer == "laser" || pointer == "spotlight" { sendPointer(point, recording: state.recording ?? false) }
    }
    switch pointer {
    case "laser":
      if moved { laserSamples.append((point, nowMs)) }
      let trailMs = 400.0
      laserSamples.removeAll { nowMs - $0.ms > trailMs }
      guard moved || !laserSamples.isEmpty || sender == nil else { return }
      let color = LiveColor(hex: state.color ?? "#ff3b30") ?? LiveColor(r: 1, g: 0.23, b: 0.19)
      let width = 12.0
      let trail = LiveLogic.laserTrail(laserSamples, nowMs: nowMs, trailMs: trailMs, width: width)
      let dot = CGPath(
        ellipseIn: CGRect(x: point.x - width / 2, y: point.y - width / 2, width: width, height: width), transform: nil)
      CATransaction.begin()
      CATransaction.setDisableActions(true)
      for slot in slots {
        slot.laserTrail.fillColor = color.with(alpha: 0.55).cgColor
        Self.setPath(slot.laserTrail, trail, margin: 1)
        slot.laserTrail.isHidden = trail == nil
        slot.laserDot.fillColor = color.cgColor
        slot.laserDot.shadowColor = color.cgColor
        slot.laserDot.shadowOpacity = 0.9
        slot.laserDot.shadowRadius = width * 0.8
        slot.laserDot.shadowOffset = .zero
        Self.setPath(slot.laserDot, dot, margin: 1)
      }
      CATransaction.commit()
    case "spotlight":
      guard moved || sender == nil else { return }
      let diameter = Double(settings.liveSpotlightSize ?? 220)
      CATransaction.begin()
      CATransaction.setDisableActions(true)
      for slot in slots {
        slot.spotlight.fillColor = CGColor(gray: 0, alpha: 0.6)
        slot.spotlight.path = LiveLogic.spotlightPath(desktop: slot.frame, center: point, diameter: diameter)
      }
      CATransaction.commit()
    case "lens":
      if moved { moveLens(to: currentDisplay()) }
      let (surface, generation) = LiveLensSink.shared.latest()
      let fresh = generation != lensGeneration
      guard moved || fresh || sender == nil else { return }
      lensGeneration = generation
      let diameter = Double(settings.liveLensSize ?? 280)
      let zoom = settings.liveLensZoom ?? 2
      CATransaction.begin()
      CATransaction.setDisableActions(true)
      for slot in slots {
        let here = slot.displayID == lensDisplay && slot.frame.contains(point)
        slot.lens.isHidden = !here || surface == nil
        guard here, let surface else { continue }
        if fresh { slot.lens.contents = surface }
        slot.lens.bounds = CGRect(x: 0, y: 0, width: diameter, height: diameter)
        slot.lens.position = CGPoint(x: point.x - diameter / 2, y: point.y - diameter / 2)
        slot.lens.cornerRadius = diameter / 2
        slot.lens.contentsRect = LiveLogic.lensContentsRect(
          pointer: point, display: slot.frame, zoom: zoom, diameter: diameter, yDown: Self.lensContentsYDown)
      }
      CATransaction.commit()
    default:
      break
    }
  }

  /// Whether `contentsRect` measures y from the picture's top edge for an
  /// IOSurface in a flipped layer tree (checked in RunnerTests' notes).
  static let lensContentsYDown = true

  private func sendPointer(_ point: CGPoint, recording: Bool) {
    guard recording else { return }
    let now = ShowLogic.hostNowNs()
    guard LiveLogic.pointerSampleDue(lastNs: lastPointerSentNs, nowNs: now) else { return }
    lastPointerSentNs = now
    let request = LivePointerRequest(point: LivePoint(point), hostNs: now)
    Task { [client] in try? await client.send(.livePointer, request) }
  }

  // MARK: Text editing (decision 5)

  private func editingChanged(_ id: UInt64?) {
    guard let id else {
      editor?.close()
      editor = nil
      committedText = nil
      updateKeys()
      return
    }
    if let editor, editor.id == id { return }
    if committedText == id { return }  // Sent; the core has not caught up yet.
    editor?.close()
    editor = nil
    // The object may arrive in a scene after the state names it.
    guard let object = scene.objects.first(where: { $0.id == id }) else { return }
    let offset = object.owner?.window.flatMap { geometry[$0] }.map { CGPoint(x: $0.dx, y: $0.dy) } ?? .zero
    let text = LiveLogic.textRect(of: object)
    var rect = text?.rect ?? LiveLogic.bounds(of: object.prims) ?? .zero
    rect = rect.offsetBy(dx: offset.x, dy: offset.y)
    let centre = CGPoint(x: rect.midX, y: rect.midY)
    guard let slot = slots.first(where: { $0.frame.contains(centre) }) ?? slots.first else { return }
    let color = text?.color ?? LiveColor(hex: state?.color ?? "#ff3b30") ?? LiveColor(r: 1, g: 0.23, b: 0.19)
    let editor = LiveTextEditor(
      id: id, panel: slot.panel, frame: LiveLogic.panelLocal(rect, displayGlobal: slot.frame), text: text?.text ?? "",
      size: text?.size ?? 24, color: color)
    editor.onDone = { [weak self] value in self?.commitText(id: id, text: value) }
    self.editor = editor
    keys.deactivate()
    editor.open()
    trace("editing text \(id)")
  }

  private func commitText(id: UInt64, text: String) {
    editor?.close()
    editor = nil
    committedText = id
    updateKeys()
    // `set_text` for a text or a callout: one undo step, blank text
    // removes the object, the core ends the typing.
    perform("change the text") { [weak self, client] in
      let reply: LiveAnnotReply = try await client.call(
        .liveAnnot, LiveAnnotRequest(command: .setText(id: id, text: text)))
      if let state = reply.state { self?.apply(state) }
    }
  }

  private func trace(_ text: String) {
    guard ProcessInfo.processInfo.environment["SHOWOFF_TRACE"] != nil else { return }
    FileHandle.standardError.write(Data("showoff[swift] live: \(text)\n".utf8))
  }
}

// MARK: - One object's layers

/// The layers of one scene object: a container (the fade runs on it) with
/// one sublayer per primitive. All in global points.
@MainActor
final class LiveObjectLayer {
  let container = CALayer()
  let prims: [LivePrim]
  private(set) var fade: LiveFade?
  private(set) var fadeApplied = false

  init(object: LiveSceneObject, desktop: CGRect, scale: CGFloat) {
    prims = object.prims
    Self.span(container, desktop)
    for prim in object.prims {
      if let layer = Self.layer(for: prim, desktop: desktop, scale: scale) { container.addSublayer(layer) }
    }
  }

  /// Gives `layer` the desktop as bounds, so its coordinates are global.
  static func span(_ layer: CALayer, _ rect: CGRect) {
    layer.anchorPoint = .zero
    layer.bounds = rect
    layer.position = rect.origin
  }

  func applyFade(_ new: LiveFade?, nowMs: UInt64) {
    fade = new
    fadeApplied = true
    container.removeAnimation(forKey: "fade")
    guard let new else {
      container.opacity = 1
      return
    }
    let timing = LiveLogic.fadeTiming(new, nowMs: nowMs)
    container.opacity = 0  // The model value at the end; the animation shows the rest.
    guard timing.opacity > 0 else { return }
    let animation = CAKeyframeAnimation(keyPath: "opacity")
    let total = timing.delay + timing.duration
    animation.values = [timing.opacity, timing.opacity, 0]
    animation.keyTimes = [0, NSNumber(value: total > 0 ? timing.delay / total : 0), 1]
    animation.duration = max(total, 0.001)
    animation.fillMode = .both
    animation.isRemovedOnCompletion = false
    container.add(animation, forKey: "fade")
  }

  private static func layer(for prim: LivePrim, desktop: CGRect, scale: CGFloat) -> CALayer? {
    switch prim {
    case .polygon(_, let fill, let translucent, let stroke):
      let shape = CAShapeLayer()
      shape.fillColor = (translucent ? LiveLogic.translucentFill(fill) : fill).cgColor
      shape.fillRule = .nonZero
      shape.strokeColor = stroke?.color.cgColor
      shape.lineWidth = stroke?.width ?? 0
      shape.lineJoin = .round
      LiveOverlayController.setPath(
        shape, LiveLogic.path(for: prim, desktop: desktop), margin: (stroke?.width ?? 0) + 1)
      shape.contentsScale = scale
      return shape
    case .rect(_, _, let fill, let stroke), .ellipse(_, let fill, let stroke):
      let shape = CAShapeLayer()
      shape.fillColor = fill?.cgColor
      shape.strokeColor = stroke?.color.cgColor
      shape.lineWidth = stroke?.width ?? 0
      LiveOverlayController.setPath(
        shape, LiveLogic.path(for: prim, desktop: desktop), margin: (stroke?.width ?? 0) + 1)
      shape.contentsScale = scale
      return shape
    case .dot(let center, let radius, let color, let glow):
      let shape = CAShapeLayer()
      shape.fillColor = color.cgColor
      LiveOverlayController.setPath(shape, LiveLogic.path(for: prim, desktop: desktop), margin: 1)
      shape.contentsScale = scale
      guard glow else { return shape }
      // The recording's glow (a disc of twice the radius at 0.3 alpha),
      // softened.
      let group = CALayer()
      span(group, desktop)
      let halo = CAShapeLayer()
      halo.fillColor = color.with(alpha: color.a * 0.3).cgColor
      halo.shadowColor = color.cgColor
      halo.shadowOpacity = 0.6
      halo.shadowRadius = radius
      halo.shadowOffset = .zero
      LiveOverlayController.setPath(
        halo, CGPath(ellipseIn: LiveLogic.glowDisc(center: center, radius: radius), transform: nil), margin: 1)
      halo.contentsScale = scale
      group.addSublayer(halo)
      group.addSublayer(shape)
      return group
    case .matte(let dim, _):
      let shape = CAShapeLayer()
      shape.fillRule = .evenOdd
      shape.fillColor = CGColor(gray: 0, alpha: min(max(dim, 0), 1))
      shape.path = LiveLogic.path(for: prim, desktop: desktop)
      span(shape, desktop)
      return shape
    case .text(let rect, let text, let font, let size, let color, let align, let wrap):
      let layer = CATextLayer()
      let frame = LiveLogic.textFrame(rect: rect, size: size, align: align, wrap: wrap)
      layer.anchorPoint = .zero
      layer.bounds = CGRect(origin: .zero, size: frame.size)
      layer.position = frame.origin
      layer.contentsScale = scale
      layer.isWrapped = wrap
      // The engine draws Inter; the system font is close. Lines 1.21 x size
      // apart, as the recording.
      let nsFont = NSFont.systemFont(ofSize: size, weight: font == "bold" ? .bold : .regular)
      let paragraph = NSMutableParagraphStyle()
      paragraph.minimumLineHeight = size * 1.21
      paragraph.maximumLineHeight = size * 1.21
      paragraph.alignment = align == "center" ? .center : align == "right" ? .right : .left
      layer.string = NSAttributedString(
        string: text,
        attributes: [
          .font: nsFont, .foregroundColor: NSColor(cgColor: color.cgColor) ?? NSColor.red, .paragraphStyle: paragraph,
        ])
      return layer
    case .unknown:
      return nil
    }
  }
}

// MARK: - Windows and views

/// One display's overlay window: borderless, non-activating, click-through
/// unless drawing, readable by screen sharing apps (the default sharing
/// type is kept). Key only while a text is being typed (decision 5).
final class LiveOverlayPanel: NSPanel {
  var allowsKey = false
  override var canBecomeKey: Bool { allowsKey }
  override var canBecomeMain: Bool { false }

  init(screen: NSScreen) {
    super.init(
      contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
    isOpaque = false
    backgroundColor = .clear
    hasShadow = false
    isFloatingPanel = true
    level = LiveOverlayController.level  // After isFloatingPanel, which resets it.
    collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
    hidesOnDeactivate = false
    isReleasedWhenClosed = false
    animationBehavior = .none
    isMovable = false
    ignoresMouseEvents = true
    setFrame(screen.frame, display: false)
  }
}

/// The canvas: a layer-backed view (not flipped, so a text field's frame is
/// in AppKit's y up) holding a flipped root layer (y down), so the world
/// layer under it paints in global points.
final class LiveCanvasView: NSView {
  weak var controller: LiveOverlayController?
  let root = CALayer()

  override init(frame: NSRect) {
    super.init(frame: frame)
    wantsLayer = true
    root.isGeometryFlipped = true
    root.frame = bounds
    root.autoresizingMask = [.layerWidthSizable, .layerHeightSizable]
    layer?.addSublayer(root)
    addTrackingArea(
      NSTrackingArea(rect: .zero, options: [.activeAlways, .mouseMoved, .inVisibleRect, .cursorUpdate], owner: self))
  }

  required init?(coder: NSCoder) { fatalError("not used") }

  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
  override func cursorUpdate(with event: NSEvent) { NSCursor.crosshair.set() }
  override func mouseMoved(with event: NSEvent) { NSCursor.crosshair.set() }

  override func mouseDown(with event: NSEvent) {
    MainActor.assumeIsolated { controller?.mouseDown(in: self, event: event) }
  }

  override func mouseDragged(with event: NSEvent) {
    MainActor.assumeIsolated { controller?.mouseDragged(in: self, event: event) }
  }

  override func mouseUp(with event: NSEvent) {
    MainActor.assumeIsolated { controller?.mouseUp(in: self, event: event) }
  }
}

/// The field over a text or callout being typed (decision 5): the panel
/// becomes key for it, `Return` or `Esc` ends it (both keep what was
/// typed; `⌥Return` adds a line).
@MainActor
final class LiveTextEditor: NSObject, NSTextFieldDelegate {
  let id: UInt64
  private weak var panel: LiveOverlayPanel?
  private let field: NSTextField
  private var done = false
  var onDone: ((String) -> Void)?

  init(id: UInt64, panel: LiveOverlayPanel, frame: CGRect, text: String, size: Double, color: LiveColor) {
    self.id = id
    self.panel = panel
    let height = max(frame.height, size * 1.4)
    let rect = CGRect(
      x: frame.minX - 4, y: frame.maxY - height - 2, width: max(frame.width, 160) + 8, height: height + 4)
    field = NSTextField(frame: rect)
    super.init()
    field.stringValue = text
    field.font = NSFont.systemFont(ofSize: size, weight: .semibold)
    field.textColor = NSColor(cgColor: color.cgColor)
    // On the float backing (the No Bare Pixels Rule), which every one of
    // the six drawing colours reads on; the text keeps the user's colour
    // and size (content).
    field.isBordered = false
    field.isBezeled = false
    field.drawsBackground = false
    field.wantsLayer = true
    if let layer = field.layer { FloatLayerStyle.apply(to: layer, radius: Tok.Radius.xs) }
    field.focusRingType = .none
    field.usesSingleLineMode = false
    field.cell?.wraps = true
    field.cell?.isScrollable = false
    field.delegate = self
  }

  func open() {
    guard let panel, let content = panel.contentView else { return }
    content.addSubview(field)
    panel.allowsKey = true
    panel.ignoresMouseEvents = false
    panel.makeKeyAndOrderFront(nil)
    panel.makeFirstResponder(field)
    field.currentEditor()?.selectAll(nil)
  }

  func close() {
    guard !done else { return }
    done = true
    field.delegate = nil
    field.removeFromSuperview()
    if let panel {
      panel.makeFirstResponder(nil)
      panel.allowsKey = false
      panel.resignKey()
      panel.orderFrontRegardless()
    }
  }

  func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
    if selector == #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)) {
      textView.insertText("\n", replacementRange: textView.selectedRange())
      return true
    }
    if selector == #selector(NSResponder.insertNewline(_:)) || selector == #selector(NSResponder.cancelOperation(_:)) {
      finish()
      return true
    }
    return false
  }

  func controlTextDidEndEditing(_ obj: Notification) {
    finish()
  }

  private func finish() {
    guard !done else { return }
    let value = field.stringValue
    let callback = onDone
    onDone = nil
    callback?(value)
  }
}

// MARK: - Lens frames

/// The lens's frames from the surface presenter (decision 10): the core
/// calls the presenter on its engine thread with the lens token; the
/// newest surface is kept here and picked up at display refresh.
final class LiveLensSink: @unchecked Sendable {
  static let shared = LiveLensSink()
  private let lock = NSLock()
  private var token: Int64?
  private var surface: IOSurfaceRef?
  private var generation: UInt64 = 0

  func start(token: Int64) {
    lock.withLock {
      self.token = token
      surface = nil
    }
  }

  func stop() {
    lock.withLock {
      token = nil
      surface = nil
    }
  }

  /// Any thread. True when `token` is the lens's (the surface is kept).
  func present(_ token: Int64, _ surface: IOSurfaceRef) -> Bool {
    lock.withLock {
      guard token == self.token else { return false }
      self.surface = surface
      generation &+= 1
      return true
    }
  }

  func latest() -> (IOSurfaceRef?, UInt64) {
    lock.withLock { (surface, generation) }
  }
}

/// The display link's target: an Objective-C object calling back.
final class LiveTicker: NSObject {
  private let action: @MainActor (CADisplayLink) -> Void

  init(_ action: @escaping @MainActor (CADisplayLink) -> Void) {
    self.action = action
  }

  @objc func fire(_ link: CADisplayLink) {
    MainActor.assumeIsolated { action(link) }
  }
}
