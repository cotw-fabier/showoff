import AppKit
import Combine
import Carbon.HIToolbox
import QuartzCore
import SwiftUI

/// A confirmed still, with the capture bar's choices (wave 20261202082141).
struct CaptureChoice {
  let target: CaptureTarget
  /// `E` on the bar; nil follows `open_editor_after_still`.
  var edit: Bool?
  /// `P` on the bar.
  var cursor: Bool?
  /// The bar's timer (`still_delay_s`): count down before the still.
  var delayS: UInt32 = 0
  /// The area, in AppKit global points, for the delay's outline.
  var area: CGRect?
  /// The Text kind: copy the text (`capture.text`), keep no picture (wave
  /// 20261203081857).
  var text = false
  /// Copy text on a screenshot (`Y`); nil follows `still_copy_text`.
  var copyText: Bool?
}

/// The capture overlay: one pre-created, prewarmed, ordered-out panel per
/// display, shown on the primary shortcut and on `ui.requested overlay.open`.
///
/// View state only. What is on screen (displays, windows) is asked of the
/// core when the overlay opens. The capture bar (`CaptureBar.swift`) sits in
/// each panel, made and prewarmed with it. A confirmed still is handed to
/// `onCapture`; a video selection arms first (the Record button) and is
/// handed to `onRecord` on Record (wave 20261202082141, decision 3).
@MainActor
final class OverlayController {
  private struct Slot {
    let screen: NSScreen
    let displayID: CGDirectDisplayID
    let panel: OverlayPanel
    let view: OverlayView
    let bar: FloatTipHostingView<CaptureBarView>
    let tips: CaptureBarTips
    let tipController: FloatTipController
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
    /// Option: the anchor is the centre.
    var fromCentre = false
  }

  /// What the mouse is doing.
  private enum Gesture {
    case select(Drag)
    case resize(slot: Int, handle: SelectionHandle, start: CGRect)
    case move(slot: Int, last: CGPoint)
  }

  /// The armed selection: video waits for Record (decision 3).
  private struct Held {
    let slot: Int
    var target: CaptureTarget
    /// In the slot's view coordinates.
    var rect: CGRect
  }

  private let client: CoreClient
  private let keys: TemporaryHotkeys
  private var slots: [Slot] = []
  private(set) var isOpen = false
  private let bar = CaptureBarModel()
  private let memory = CaptureBarMemory()
  /// The slot whose bar shows.
  private var barSlot = 0
  private var gesture: Gesture?
  private var held: Held?
  private var content: CaptureContent?
  private var contentProblem: String?
  private var hovered: CoreWindow?
  private var session = 0
  /// `record.meter` is on (decision 11), and the timer that asks again.
  private var meterOn = false
  private var meterTimer: Timer?
  /// The core refused the meter this time the overlay is open (permission).
  private var meterRefused = false
  /// Pick mode (wave 20261201054417): the selection is returned for a show
  /// scene instead of captured. Called once, with nil when cancelled.
  private var pick: ((CaptureTarget?, CoreWindow?) -> Void)?
  var isPicking: Bool { pick != nil }

  /// The bar's options and the last region come from here.
  var settings = CoreSettings.fallback {
    didSet {
      guard isOpen else { return }
      var state = bar.state
      state.options = CaptureBarOptions(settings)
      state.hasLastRegion = settings.lastRegion != nil
      if state != bar.state { bar.state = state }
    }
  }

  private var mode: OverlayMode { bar.state.mode }
  private var video: Bool { bar.state.isVideo }

  /// A confirmed still. The panels are already ordered out and flushed.
  var onCapture: ((CaptureChoice) -> Void)?
  /// Record pressed on an armed video selection.
  var onRecord: ((RecordStartRequest) -> Void)?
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

  /// The overlay's key map and the keys it swallows (`OverlayKeys`).
  static let keyMap = OverlayKeys.keyMap
  static let swallowedKeys = OverlayKeys.swallowedKeys

  /// Also used by the recording HUD's key mode.
  static func swallowed(except mapped: Set<String>) -> [(name: String, accelerator: String)] {
    OverlayKeys.swallowed(except: mapped)
  }

  init(client: CoreClient) {
    self.client = client
    keys = TemporaryHotkeys(client: client, prefix: "overlay.key.", keys: Self.keyMap + Self.swallowedKeys)
    bar.perform = { [weak self] action in self?.perform(action) }
    bar.openDevices = { [weak self] in self?.toggleDevices() }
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
  /// The capture bar is made here too, so opening builds nothing.
  func rebuildPanels() {
    if isOpen { close() }
    for slot in slots {
      slot.panel.orderOut(nil)
      slot.panel.close()
    }
    slots = NSScreen.screens.enumerated().map { index, screen in
      let panel = OverlayPanel(screen: screen)
      let size = screen.frame.size
      let container = OverlayContainerView(frame: NSRect(origin: .zero, size: size))
      let view = OverlayView(
        frame: NSRect(origin: .zero, size: size), scale: screen.backingScaleFactor, benchPatch: benchPatch)
      view.controller = self
      view.autoresizingMask = [.width, .height]
      container.addSubview(view)
      let tips = CaptureBarTips()
      let host = FloatTipHostingView(rootView: CaptureBarView(model: bar, tips: tips))
      host.frame = NSRect(origin: .zero, size: host.fittingSize)
      container.addSubview(host)
      panel.contentView = container
      let tipController = FloatTipController(window: panel, hosting: host, model: tips)
      // SwiftUI reports a new size or new control frames from inside its
      // update, before that update is drawn: the host takes the size there
      // and then, so a control is never drawn outside it (the click would
      // fall through to the selection underneath).
      tips.resized = { [weak self, weak host] _ in
        guard let host else { return }
        self?.fitBar(host, reason: "size")
      }
      tips.anchorsChanged = { [weak self, weak host] in
        guard let host else { return }
        self?.fitBar(host, reason: "layout")
      }
      let slot = Slot(
        screen: screen, displayID: screen.displayID, panel: panel, view: view, bar: host, tips: tips,
        tipController: tipController)
      return slot
    }
    for index in slots.indices { placeBar(index, size: barSize(index)) }
    barChanges = bar.objectWillChange.sink { [weak self] _ in self?.refitBars() }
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

  /// One bar takes its content's size now. Called from SwiftUI's update
  /// (the frame preferences), so the frame change goes out in the same
  /// transaction as the content: there is no frame in which a control that
  /// just appeared (Record, the video options, the microphone's level) is
  /// drawn outside its host. The size is the larger of `fittingSize` and the
  /// laid-out content's frame: `fittingSize` alone can lag a change made
  /// inside the bar (the level appearing kept it 7 pt short), and the size a
  /// bar reports through `floatSize` can be capped at its host's old width.
  private func fitBar(_ host: NSView, reason: String) {
    guard let index = slots.firstIndex(where: { $0.bar === host }) else { return }
    placeBar(index, size: barSize(index))
    if index == barSlot, isOpen, Self.tracing { trace("frames@\(reason) \(frameLine(index))") }
  }

  private func barSize(_ index: Int) -> CGSize {
    let fitting = slots[index].bar.fittingSize
    let content = slots[index].tips.anchors["content"]?.size ?? .zero
    return CGSize(width: max(fitting.width, content.width), height: max(fitting.height, content.height))
  }

  /// Every bar takes its content's size again, one runloop turn on. A
  /// backstop for a model change that moves no preference; `fitBar` has
  /// normally done it already.
  private func refitBars() {
    guard !refitPending else { return }
    refitPending = true
    DispatchQueue.main.async { [weak self] in
      MainActor.assumeIsolated {
        guard let self else { return }
        self.refitPending = false
        for index in self.slots.indices { self.placeBar(index, size: self.barSize(index)) }
      }
    }
  }
  private var refitPending = false
  private var barChanges: AnyCancellable?

  /// The bar at the bottom centre of its display, above the Dock.
  private func placeBar(_ index: Int, size: CGSize) {
    guard slots.indices.contains(index), size.width >= 10, size.height >= 10 else { return }
    let slot = slots[index]
    let bounds = slot.view.bounds
    let floor = slot.screen.visibleFrame.minY - slot.screen.frame.minY + Tok.Spacing.xl
    let frame = NSRect(
      x: (bounds.midX - ceil(size.width) / 2).rounded(), y: floor, width: ceil(size.width), height: ceil(size.height))
    if slot.bar.frame != frame { slot.bar.frame = frame }
  }

  /// A named part of a slot's bar (`panel`, `record`) in its view's
  /// coordinates.
  private func barRect(_ name: String, in index: Int) -> CGRect? {
    guard slots.indices.contains(index), let r = slots[index].tips.anchors[name] else { return nil }
    let host = slots[index].bar.frame
    return CGRect(x: host.minX + r.minX, y: host.minY + host.height - r.maxY, width: r.width, height: r.height)
  }

  // MARK: Open and close

  func toggle() {
    if isOpen { close() } else { open(mode: nil) }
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

  /// `mode` nil opens in the target used last; `kind` says Screenshot or
  /// Video (decision 11: the last one used unless a shortcut says which).
  func open(mode requested: OverlayMode?, kind: CaptureOpenKind = .remembered) {
    guard !slots.isEmpty else { return }
    let started = CFAbsoluteTimeGetCurrent()
    if isOpen {
      if pick != nil { close() }  // A capture request ends a pick (nil).
    }
    if isOpen {
      if let requested { perform(.setMode(requested)) }
      if kind != .remembered { perform(.setKind(kind.resolve(remembered: .screenshot))) }
      return
    }
    isOpen = true
    onOpenChanged?(true)
    session += 1
    var state = CaptureBarState()
    state.pick = pick != nil
    state.kind = state.pick ? .screenshot : kind.resolve(remembered: memory.kind)
    state.mode = requested ?? memory.mode
    state.size = memory.size
    state.options = CaptureBarOptions(settings)
    state.hasLastRegion = settings.lastRegion != nil
    bar.state = state
    bar.devicesOpen = false
    bar.flash = false
    bar.meter.level = nil
    bar.meter.blocked = false
    meterRefused = false
    if state.isVideo { onVideoChosen?() }
    gesture = nil
    held = nil
    content = nil
    contentProblem = nil
    hovered = nil
    let mouse = NSEvent.mouseLocation
    barSlot = slots.firstIndex { NSMouseInRect(mouse, $0.screen.frame, false) } ?? 0
    for (index, slot) in slots.enumerated() {
      slot.bar.isHidden = index != barSlot
      // The bar follows the first frame (decision 10); its controls take
      // clicks already.
      slot.bar.alphaValue = 0
    }
    render()
    for slot in slots {
      slot.panel.alphaValue = 1
      slot.panel.ignoresMouseEvents = false
      slot.panel.orderFrontRegardless()
    }
    CATransaction.flush()
    onShown?()
    trace(String(format: "open->flush %.2f ms, %@", (CFAbsoluteTimeGetCurrent() - started) * 1000, describe(state)))
    // Everything below happens after the first frame is on its way.
    if registersKeys { keys.activate() }
    loadContent()
    loadSnapshots()
    syncMeter()
    let current = session
    DispatchQueue.main.async { [weak self] in
      MainActor.assumeIsolated { self?.revealBar(current) }
    }
  }

  /// The arrival pulse (decision 10), one runloop turn after the first frame.
  private func revealBar(_ current: Int) {
    guard isOpen, current == session, slots.indices.contains(barSlot) else { return }
    let slot = slots[barSlot]
    placeBar(barSlot, size: barSize(barSlot))
    slot.bar.alphaValue = 1
    if FloatAppearance.shared.reduceMotion {
      flashBorder()
      return
    }
    traceFrames()
    if let layer = slot.bar.layer { CaptureBarPulse.arrive(layer) }
    if let rect = barRect("panel", in: barSlot) {
      CaptureBarPulse.ring(slot.view.ring, around: rect, radius: Tok.Floats.radius, delay: Tok.Motion.arrival)
    }
  }

  /// Reduce Motion: the border shows the accent for 600 ms.
  private func flashBorder() {
    bar.flash = true
    let current = session
    DispatchQueue.main.asyncAfter(deadline: .now() + Tok.Motion.reducedArrival) { [weak self] in
      MainActor.assumeIsolated {
        guard let self, self.session == current else { return }
        self.bar.flash = false
      }
    }
  }

  /// The ring once more around Record when the bar arms.
  private func pulseRecord() {
    let current = session
    DispatchQueue.main.async { [weak self] in
      MainActor.assumeIsolated {
        guard let self, self.isOpen, self.session == current, self.held != nil else { return }
        self.trace("record at \(self.barRect("record", in: self.barSlot) ?? .zero) in bar \(self.slots[self.barSlot].bar.frame)")
        if FloatAppearance.shared.reduceMotion {
          self.flashBorder()
        } else if let rect = self.barRect("record", in: self.barSlot) {
          CaptureBarPulse.ring(self.slots[self.barSlot].view.ring, around: rect, radius: Tok.Floats.toolRadius, delay: 0)
        }
      }
    }
  }

  func close() {
    guard isOpen else { return }
    isOpen = false
    session += 1
    gesture = nil
    held = nil
    for slot in slots {
      slot.panel.orderOut(nil)
      slot.tipController.hide()
      slot.view.ring.removeAllAnimations()
      // The stills are display-sized; do not hold them while hidden.
      slot.view.magnifier.setSurface(nil, widthPx: 0, heightPx: 0)
    }
    CATransaction.flush()
    keys.deactivate()
    syncMeter()
    onOpenChanged?(false)
    if let pending = pick {
      pick = nil
      pending(nil, nil)
    }
  }

  // MARK: The bar

  /// A key or a click on the bar.
  private func perform(_ action: CaptureBarAction) {
    guard isOpen else { return }
    var state = bar.state
    if action == .toggleMic, bar.meter.blocked {
      // The microphone is not allowed: a second press turns it off, as
      // asked, and the next turn on asks the core again.
      bar.meter.blocked = false
      meterRefused = false
    }
    let effects = state.apply(action)
    if state != bar.state { bar.state = state }
    trace("\(action) -> \(describe(state))")
    if !state.isVideo, bar.devicesOpen { bar.devicesOpen = false }
    for effect in effects {
      switch effect {
      case .render: render()
      case .persistMode:
        memory.mode = state.mode
        gesture = nil
      case .persistSize: memory.size = state.size
      case .setting(let value): write(value)
      case .disarm:
        held = nil
        gesture = nil
      case .confirmHighlighted: confirmHighlighted()
      case .confirmLastRegion: chooseLastRegion()
      case .record:
        if let held { finish(held.target) }
      case .close: close()
      case .nudge(let dx, let dy): nudge(dx: dx, dy: dy)
      case .videoChosen: onVideoChosen?()
      }
    }
    syncMeter()
    traceFrames()
  }

  /// `SHOWOFF_TRACE` only: every control's frame on the shown bar against
  /// its host's bounds, a moment after a change (once SwiftUI has laid it
  /// out). `fitBar` also logs it at the moment SwiftUI lays a change out
  /// (`frames@layout`). A control outside the host would let clicks through
  /// to the selection view (wave 20261202082141's bug).
  private func traceFrames() {
    guard Self.tracing else { return }
    let current = session
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [weak self] in
      MainActor.assumeIsolated {
        guard let self, self.isOpen, self.session == current, self.slots.indices.contains(self.barSlot) else { return }
        self.trace("frames \(self.frameLine(self.barSlot))")
      }
    }
  }

  private func frameLine(_ index: Int) -> String {
    let slot = slots[index]
    let bounds = CGRect(origin: .zero, size: slot.bar.frame.size)
    let shown = bar.state.controls.map(\.rawValue) + ["panel"]
    var outside: [String] = []
    var parts: [String] = []
    for name in shown {
      let key = name == CaptureBarControl.mic.rawValue ? "mic" : name
      guard let r = slot.tips.anchors[key] else {
        parts.append("\(name)=?")
        continue
      }
      let inside = bounds.insetBy(dx: -0.5, dy: -0.5).contains(r)
      if !inside { outside.append(name) }
      parts.append(String(format: "%@=%.0f,%.0f,%.0fx%.0f", name, r.minX, r.minY, r.width, r.height))
    }
    return "host=\(Int(bounds.width))x\(Int(bounds.height)) kind=\(bar.state.kind.rawValue) "
      + "armed=\(bar.state.armed) outside=[\(outside.joined(separator: ","))] \(parts.joined(separator: " "))"
  }

  // MARK: The microphone's level (decision 11)

  /// On while the overlay is open in Video with the microphone on (not in
  /// pick mode), asked again every 30 s (the core stops after 60 s by
  /// itself); off otherwise. A refusal shows "Not allowed" and is not asked
  /// again until the overlay opens next.
  private func syncMeter() {
    let state = bar.state
    let wanted = isOpen && state.isVideo && state.options.mic && !meterRefused
    if !wanted, !(isOpen && state.isVideo && state.options.mic) { bar.meter.level = nil }
    guard wanted != meterOn else { return }
    meterOn = wanted
    meterTimer?.invalidate()
    meterTimer = nil
    sendMeter(wanted)
    guard wanted else { return }
    meterTimer = Timer.scheduledTimer(withTimeInterval: 30, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self, self.meterOn else { return }
        self.sendMeter(true)
      }
    }
  }

  private func sendMeter(_ on: Bool) {
    let current = session
    Task {
      do {
        try await client.send(.recordMeter, RecordMeterRequest(on: on))
      } catch {
        let core = (error as? CoreError) ?? CoreError(code: "internal", message: String(describing: error))
        guard on, current == session, isOpen else { return }
        meterOn = false
        meterTimer?.invalidate()
        meterTimer = nil
        meterRefused = true
        // Not allowed: the control says so. An older core: just no meter.
        if core.isPermissionDenied { bar.meter.blocked = true }
        if !core.isUnsupported { NSLog("showoff: record.meter: %@", core.description) }
      }
    }
  }

  /// `record.levels` while no recording runs: the meter's.
  func levels(mic dbfs: Float?) {
    guard isOpen, meterOn else { return }
    // dBFS to 0...1 over 60 dB, falling back gently, as the recording HUD.
    let new = dbfs.map { min(max((Double($0) + 60) / 60, 0), 1) } ?? 0
    bar.meter.level = max(new, (bar.meter.level ?? 0) - 0.12)
  }

  private func write(_ value: CaptureBarSetting) {
    Task {
      do {
        try await client.send(.settingsSet, SettingsPatch(values: [value]))
      } catch {
        // An older core does not know the key: the bar keeps the choice for
        // this capture (it is sent with the request) but not the next.
        NSLog("showoff: settings.set %@: %@", value.key, String(describing: error))
      }
    }
  }

  private func toggleDevices() {
    bar.devicesOpen.toggle()
    guard bar.devicesOpen else { return }
    Task {
      if let reply: AudioDevicesReply = try? await client.call(.audioDevices) { bar.devices = reply.inputs }
    }
  }

  /// `audio.devices`: the inputs changed.
  func devices(_ inputs: [AudioDevice]) { bar.devices = inputs }

  // MARK: Choosing

  /// A selection was made: a pick returns it, a still is taken, a video
  /// selection arms.
  private func chosen(_ target: CaptureTarget, slot: Int?, rect: CGRect?) {
    if let pending = pick {
      var window: CoreWindow?
      if case .window(let id) = target { window = content?.windows.first { $0.id == id } }
      pick = nil
      close()
      pending(target, window)
      return
    }
    guard video else { return finish(target) }
    guard let slot, let rect else { return finish(target) }
    let wasArmed = held != nil
    held = Held(slot: slot, target: target, rect: rect)
    gesture = nil
    var state = bar.state
    state.armed = true
    if state != bar.state { bar.state = state }
    render()
    if !wasArmed { pulseRecord() }
    trace("armed \(target)")
    traceFrames()
  }

  /// Hand the target over, with the bar's choices, and close.
  private func finish(_ target: CaptureTarget) {
    let state = bar.state
    trace("finish \(target) \(describe(state))")
    // Text is never remembered (decision 5).
    memory.kind = state.kind.remembered(previous: memory.kind)
    if state.isVideo {
      let request = RecordStartRequest(
        target: target, mic: state.options.mic, systemAudio: state.options.systemAudio,
        countdownS: state.options.countdownS, cursor: state.options.recordCursor, edit: state.editOverride)
      close()
      onRecord?(request)
      return
    }
    let choice = CaptureChoice(
      target: target, edit: state.isText ? nil : state.editOverride, cursor: state.isText ? nil : state.options.stillCursor,
      delayS: state.options.stillDelayS, area: area(of: target), text: state.isText,
      copyText: state.isText ? nil : state.options.copyText)
    if ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_KEEP_OVERLAY"] != nil {
      // DEBUG: capture with the overlay still on screen, to prove the core's
      // content filter leaves ShowOff's windows out.
      onCapture?(choice)
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { [weak self] in
        MainActor.assumeIsolated { self?.close() }
      }
      return
    }
    close()
    onCapture?(choice)
  }

  /// A target's area in AppKit global points, for the delay's outline.
  private func area(of target: CaptureTarget) -> CGRect? {
    switch target {
    case .display(let id):
      return slots.first { $0.displayID == id }?.screen.frame
    case .region(let display, let rect):
      guard let screen = slots.first(where: { $0.displayID == display })?.screen else { return nil }
      let r = rect.cgRect
      return CGRect(x: screen.frame.minX + r.minX, y: screen.frame.maxY - r.maxY, width: r.width, height: r.height)
    case .window(let id):
      return content?.windows.first { $0.id == id }.map { ScreenSpace.appKit(fromCG: $0.frame.cgRect) }
    case .lastRegion:
      guard let last = settings.lastRegion else { return nil }
      return area(of: .region(display: last.display, rect: last.rect))
    }
  }

  /// `L`: the last region again. Video arms it (so it can be adjusted).
  private func chooseLastRegion() {
    guard video, pick == nil, let last = settings.lastRegion,
      let index = slots.firstIndex(where: { $0.displayID == last.display })
    else { return chosen(.lastRegion, slot: nil, rect: nil) }
    let view = slots[index].view
    let r = last.rect.cgRect
    let rect = CGRect(x: r.minX, y: view.bounds.height - r.maxY, width: r.width, height: r.height)
      .intersection(view.bounds)
    guard !rect.isNull, rect.width >= 2, rect.height >= 2 else { return chosen(.lastRegion, slot: nil, rect: nil) }
    if mode != .region {
      var state = bar.state
      state.mode = .region
      bar.state = state
    }
    chosen(regionTarget(rect, slot: index), slot: index, rect: rect)
  }

  private func regionTarget(_ rect: CGRect, slot index: Int) -> CaptureTarget {
    let view = slots[index].view
    // Display-local points, origin top-left.
    let local = CGRect(x: rect.minX, y: view.bounds.height - rect.maxY, width: rect.width, height: rect.height)
    return .region(display: slots[index].displayID, rect: CoreRect(local))
  }

  private func nudge(dx: Int, dy: Int) {
    guard var h = held, case .region = h.target else { return }
    let view = slots[h.slot].view
    h.rect = SelectionGeometry.nudge(h.rect, dx: dx, dy: dy, scale: view.scale, in: view.bounds)
    h.target = regionTarget(h.rect, slot: h.slot)
    held = h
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
    // While dragging, Space held moves the selection (read in mouseDragged).
    if name == "space", gesture != nil { return true }
    if let action = bar.state.action(forKey: name) { perform(action) }
    return true
  }

  private func confirmHighlighted() {
    switch mode {
    case .region: break  // A region is chosen when the drag is released.
    case .window:
      if let window = hovered { chooseWindow(window) }
    case .display:
      if let index = slotIndexUnderMouse() { chooseDisplay(index) }
    }
  }

  private func chooseWindow(_ window: CoreWindow) {
    let rect = ScreenSpace.appKit(fromCG: window.frame.cgRect)
    let index = slots.firstIndex { $0.screen.frame.intersects(rect) }
    let local = index.map { rect.offsetBy(dx: -slots[$0].screen.frame.minX, dy: -slots[$0].screen.frame.minY) }
    chosen(.window(window.id), slot: index, rect: local)
  }

  private func chooseDisplay(_ index: Int) {
    chosen(.display(slots[index].displayID), slot: index, rect: slots[index].view.bounds.insetBy(dx: 2, dy: 2))
  }

  // MARK: Mouse

  func mouseMoved() {
    guard isOpen else { return }
    render()
  }

  private var ratio: CGFloat? { bar.state.pick ? nil : bar.state.size.ratio }
  private var fixedPixels: CGSize? { bar.state.pick ? nil : bar.state.size.pixels }

  func mouseDown(in view: OverlayView, at point: CGPoint) {
    guard isOpen, let index = slots.firstIndex(where: { $0.view === view }) else { return }
    if bar.devicesOpen { bar.devicesOpen = false }
    switch mode {
    case .region:
      if let h = held, h.slot == index {
        if let handle = SelectionGeometry.handle(
          at: point, of: h.rect, side: OverlayView.handleSide, slop: OverlayView.handleSlop)
        {
          gesture = .resize(slot: index, handle: handle, start: h.rect)
          return
        }
        if h.rect.contains(point) {
          gesture = .move(slot: index, last: point)
          return
        }
      }
      if let pixels = fixedPixels {
        // A fixed size: the click places the frame.
        let rect = SelectionGeometry.fixed(pixels: pixels, scale: view.scale, centre: point, in: view.bounds)
        chosen(regionTarget(rect, slot: index), slot: index, rect: rect)
        return
      }
      // A new drag replaces an armed selection.
      if held != nil {
        held = nil
        var state = bar.state
        state.armed = false
        bar.state = state
      }
      gesture = .select(Drag(slot: index, anchor: point, current: point, last: point))
      render()
    case .window, .display:
      render()
      confirmHighlighted()
    }
  }

  func mouseDragged(in view: OverlayView, at raw: CGPoint, shift: Bool, option: Bool) {
    guard isOpen, let g = gesture else { return }
    switch g {
    case .select(var d):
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
      d.fromCentre = option
      d.last = point
      gesture = .select(d)
    case .resize(let slot, let handle, let start):
      guard var h = held, h.slot == slot else { return }
      let v = slots[slot].view
      let rect = SelectionGeometry.resize(start, handle: handle, to: raw, ratio: ratio, fromCentre: option)
      let snapped = SelectionGeometry.snap(rect, scale: v.scale).intersection(v.bounds)
      guard !snapped.isNull, snapped.width >= 2, snapped.height >= 2 else { return }
      h.rect = snapped
      h.target = regionTarget(snapped, slot: slot)
      held = h
    case .move(let slot, let last):
      guard var h = held, h.slot == slot else { return }
      let v = slots[slot].view
      let moved = SelectionGeometry.clampMove(h.rect.offsetBy(dx: raw.x - last.x, dy: raw.y - last.y), in: v.bounds)
      h.rect = SelectionGeometry.snap(moved, scale: v.scale)
      h.target = regionTarget(h.rect, slot: slot)
      held = h
      gesture = .move(slot: slot, last: raw)
    }
    render()
  }

  func mouseUp(in view: OverlayView, at point: CGPoint) {
    guard isOpen, let g = gesture else { return }
    gesture = nil
    guard case .select(let d) = g else { return render() }
    let slot = slots[d.slot]
    let selection = selection(d, in: slot.view)
    guard selection.width >= 2, selection.height >= 2 else {
      render()  // A click without a drag selects nothing.
      return
    }
    chosen(regionTarget(selection, slot: d.slot), slot: d.slot, rect: selection)
  }

  /// The dragged rectangle (ratio-locked when a ratio is chosen), snapped to
  /// whole pixels and kept on its display.
  private func selection(_ drag: Drag, in view: OverlayView) -> CGRect {
    let rect = SelectionGeometry.drag(
      anchor: drag.anchor, current: drag.current, ratio: ratio, fromCentre: drag.fromCentre)
    let out = SelectionGeometry.snap(rect, scale: view.scale).intersection(view.bounds)
    return out.isNull ? .zero : out
  }

  // MARK: Rendering

  private func slotIndexUnderMouse() -> Int? {
    let mouse = NSEvent.mouseLocation
    return slots.firstIndex { NSMouseInRect(mouse, $0.screen.frame, false) }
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
    let state = bar.state
    let hint = state.hint(problem: contentProblem)
    if bar.hint != hint { bar.hint = hint }
    let overBar = isOpen && slots.indices.contains(barSlot)
      && slots[barSlot].bar.frame.offsetBy(dx: slots[barSlot].screen.frame.minX, dy: slots[barSlot].screen.frame.minY)
        .contains(mouse)
    if isOpen, mode == .window, !overBar { hovered = window(atGlobal: mouse) } else if mode != .window { hovered = nil }

    CATransaction.begin()
    CATransaction.setDisableActions(true)
    for (index, slot) in slots.enumerated() {
      let frame = slot.screen.frame
      let local = CGPoint(x: mouse.x - frame.minX, y: mouse.y - frame.minY)
      let inside = NSMouseInRect(mouse, frame, false) && !overBar
      var view = OverlayViewState(video: video, pick: pick != nil)
      var magnifierAt: CGPoint?
      let heldHere = held.flatMap { $0.slot == index ? $0 : nil }

      switch mode {
      case .region:
        if let h = heldHere {
          view.hole = h.rect
          view.readout = Self.pixels(h.rect.size, scale: slot.view.scale)
          view.handles = gesture == nil || { if case .resize = gesture { return true } else { return false } }()
        }
        if case .select(let d) = gesture, d.slot == index {
          let selection = selection(d, in: slot.view)
          view.hole = selection
          view.readout = Self.pixels(selection.size, scale: slot.view.scale)
          view.crosshair = d.current
          magnifierAt = d.current
        } else if gesture == nil, inside {
          if let pixels = fixedPixels, heldHere == nil {
            let rect = SelectionGeometry.fixed(pixels: pixels, scale: slot.view.scale, centre: local, in: slot.view.bounds)
            view.hole = rect
            view.readout = Self.pixels(rect.size, scale: slot.view.scale)
          }
          view.crosshair = local
          magnifierAt = local
        }
      case .window:
        let window: CoreWindow? = {
          if let h = held, case .window(let id) = h.target { return content?.windows.first { $0.id == id } }
          return hovered
        }()
        if let window {
          let rect = ScreenSpace.appKit(fromCG: window.frame.cgRect)
            .offsetBy(dx: -frame.minX, dy: -frame.minY)
            .intersection(slot.view.bounds)
          if !rect.isNull, !rect.isEmpty {
            view.hole = rect
            let name = [window.app, window.title].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " \u{2014} ")
            let size = Self.pixels(window.frame.cgRect.size, scale: slot.view.scale)
            view.tag = name.isEmpty ? size : "\(name)   \(size)"
          }
        }
      case .display:
        let lit = held.map { $0.slot == index } ?? inside
        if lit {
          view.hole = slot.view.bounds.insetBy(dx: 2, dy: 2)
          view.tag = "\(slot.screen.localizedName)   \(Self.pixels(frame.size, scale: slot.view.scale))"
        }
      }
      slot.view.apply(view)
      slot.view.setMagnifier(at: magnifierAt)
    }
    CATransaction.commit()
  }

  private static func pixels(_ size: CGSize, scale: CGFloat) -> String {
    "\(Int((size.width * scale).rounded())) \u{00D7} \(Int((size.height * scale).rounded()))"
  }

  // MARK: Debug

  private static let tracing = ProcessInfo.processInfo.environment["SHOWOFF_TRACE"] != nil

  /// `SHOWOFF_TRACE` only: the bar's state changes, for scripted runs.
  private func trace(_ text: @autoclosure () -> String) {
    guard Self.tracing else { return }
    FileHandle.standardError.write(Data("showoff[swift] overlay \(text())\n".utf8))
  }

  private func describe(_ s: CaptureBarState) -> String {
    "kind=\(s.kind.rawValue) mode=\(s.mode.rawValue) armed=\(s.armed) pick=\(s.pick) size=\(s.size.rawValue) "
      + "timer=\(s.timerS) pointer=\(s.pointer) edit=\(s.edit) copyText=\(s.options.copyText) mic=\(s.options.mic) "
      + "controls=\(s.controls.map(\.rawValue).joined(separator: "+")) bar=\(slots[safe: barSlot]?.bar.frame.size ?? .zero)"
  }

  // MARK: Debug snapshots

  /// DEBUG HOOK (wave 20261202082141): the capture bar in each state
  /// (screenshot, video, armed, pick, and a delayed still with a ratio)
  /// drawn into PNGs (see `FloatSnapshot`), with no overlay opened.
  static func debugSnapshotBar() {
    var cases: [(String, CaptureBarState)] = []
    var s = CaptureBarState()
    s.hasLastRegion = true
    cases.append(("bar-screenshot", s))
    var v = s
    v.kind = .video
    v.options.mic = true
    v.options.countdownS = 3
    cases.append(("bar-video", v))
    var a = v
    a.armed = true
    cases.append(("bar-armed", a))
    var p = CaptureBarState()
    p.pick = true
    p.mode = .window
    cases.append(("bar-pick", p))
    var d = s
    d.size = .wide
    d.options.stillDelayS = 5
    d.options.stillCursor = true
    d.editOverride = true
    cases.append(("bar-screenshot-options", d))
    // Wave 20261203081857: the Text kind, and Copy text on a screenshot.
    var t = s
    t.kind = .text
    t.options.stillDelayS = 3
    cases.append(("bar-text", t))
    var c = s
    c.options.copyText = true
    cases.append(("bar-copy-text", c))
    // Wave 20261203081857-5: every option on, so each selected control can
    // be compared with the chosen kind and target in one picture.
    var on = d
    on.options.copyText = true
    cases.append(("bar-screenshot-all-on", on))
    var von = a
    von.options.systemAudio = true
    von.options.recordCursor = true
    cases.append(("bar-armed-all-on", von))
    for (name, state) in cases {
      let model = CaptureBarModel()
      model.state = state
      model.hint = state.hint()
      if state.isVideo { model.meter.level = 0.6 }
      FloatSnapshot.write(CaptureBarView(model: model, tips: CaptureBarTips()), name: name)
    }
    // Hover on a selected control (Region) and on one that is not (Window),
    // in one picture each: the hover is drawn from the tip's id.
    for (name, control, label) in [
      ("bar-hover-selected", CaptureBarControl.region, "Region"), ("bar-hover", .window, "Window"),
    ] {
      let model = CaptureBarModel()
      model.state = on
      model.hint = on.hint()
      let tips = CaptureBarTips()
      tips.hover.id = FloatTipText(label, keys: [CaptureBarState.key(control)]).id
      FloatSnapshot.write(CaptureBarView(model: model, tips: tips), name: name)
    }
    let blocked = CaptureBarModel()
    blocked.state = v
    blocked.meter.blocked = true
    blocked.hint = v.hint()
    FloatSnapshot.write(CaptureBarView(model: blocked, tips: CaptureBarTips()), name: "bar-mic-blocked")
    let model = CaptureBarModel()
    model.state = v
    model.devicesOpen = true
    model.devices = [
      AudioDevice(id: "a", name: "MacBook Pro Microphone", default: true, channels: 1),
      AudioDevice(id: "b", name: "USB Headset", default: false, channels: 1),
    ]
    model.hint = v.hint()
    FloatSnapshot.write(CaptureBarView(model: model, tips: CaptureBarTips()), name: "bar-devices")
    FloatSnapshot.write(FloatTipView(text: FloatTipText("Countdown: 3 s", keys: ["T"])), name: "tip-bar")
  }
}

/// The panel's content: the overlay's drawing, with the capture bar over it.
/// Clicks on the bar go to the bar (it is the topmost view there), so they
/// never start a selection.
final class OverlayContainerView: NSView {
  override init(frame: NSRect) {
    super.init(frame: frame)
    wantsLayer = true
  }

  required init?(coder: NSCoder) { fatalError("not used") }

  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

/// What the bar remembers between opens (decisions 4 and 11): the kind used
/// last, the target and the size. UserDefaults, or a file in
/// `SHOWOFF_DATA_DIR` when that is set (test runs, so they do not touch the
/// installed app's defaults).
@MainActor
final class CaptureBarMemory {
  private let file: URL?
  private var values: [String: String] = [:]

  init() {
    if let dir = ProcessInfo.processInfo.environment["SHOWOFF_DATA_DIR"], !dir.isEmpty {
      let url = URL(fileURLWithPath: dir).appendingPathComponent("capture-bar.json")
      file = url
      if let data = try? Data(contentsOf: url), let read = try? JSONDecoder().decode([String: String].self, from: data) {
        values = read
      }
    } else {
      file = nil
    }
  }

  private func get(_ key: String) -> String? {
    file == nil ? UserDefaults.standard.string(forKey: "captureBar.\(key)") : values[key]
  }

  private func set(_ key: String, _ value: String) {
    if let file {
      values[key] = value
      try? JSONEncoder().encode(values).write(to: file)
    } else {
      UserDefaults.standard.set(value, forKey: "captureBar.\(key)")
    }
  }

  var kind: CaptureKind {
    get { get("kind").flatMap(CaptureKind.init(rawValue:)) ?? .screenshot }
    set { set("kind", newValue.rawValue) }
  }

  var mode: OverlayMode {
    get { get("mode").flatMap(OverlayMode.init(rawValue:)) ?? .region }
    set { set("mode", newValue.rawValue) }
  }

  var size: CaptureSize {
    get { get("size").flatMap(CaptureSize.init(rawValue:)) ?? .free }
    set { set("size", newValue.rawValue) }
  }
}

extension Array {
  fileprivate subscript(safe index: Int) -> Element? { indices.contains(index) ? self[index] : nil }
}
