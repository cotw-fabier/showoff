import AppKit

/// The Swift side of a recording (wave 20261130195709): starting one from
/// the overlay, the HUD, its key mode, the optional direct shortcuts, the
/// frame around a recorded region, and the elapsed time for the status item.
///
/// View state only. The recording is the core's: `RecordingState` arrives in
/// replies and in `record.state` (every change, and once a second), and the
/// elapsed time shown between two states is extrapolated from the last one.
@MainActor
final class RecordingController {
  /// Key mode (decision 7): ⌘⇧2 while recording holds these until a key is
  /// pressed or `keyModeLifetime` passes. Nothing is held otherwise.
  static let keyModeMap: [(name: String, accelerator: String)] = [
    ("s", "KeyS"), ("return", "Enter"), ("p", "KeyP"), ("m", "KeyM"), ("r", "KeyR"), ("backspace", "Backspace"),
    ("a", "KeyA"), ("escape", "Escape"),
  ]
  static let keyModeLifetime: TimeInterval = 3
  /// Discard needs a second press within this time (button or key).
  static let discardWindow: TimeInterval = 3
  /// Ids of the direct shortcuts (`shortcut_record_*`), registered only
  /// while a recording runs.
  static let directPrefix = "record.shortcut."

  private let client: CoreClient
  private let permission: PermissionFlow
  private let model = HUDModel()
  private let panel = HUDPanel()
  private let hosting: FloatTipHostingView<HUDView>
  /// The HUD's own tooltips: `.help` needs an active app.
  private var tips: FloatTipController!
  private let regionFrame = RegionFrame()
  private let keys: TemporaryHotkeys
  private var keyModeTimer: Timer?
  private var discardTimer: Timer?
  private var messageTimer: Timer?
  private var tick: Timer?

  private(set) var state: RecordingState?
  /// When `state` arrived, for extrapolating the elapsed time.
  private var stateAt = Date()
  private var placedFor: CaptureTarget??
  private var devicesLoaded = false

  private var directRegistered: [String: String] = [:]
  private var directSyncing = false
  private var directDirty = false

  /// Failures that arrived before their `record.finished`, by capture id.
  private var pendingFailures: [String: RecordFailed] = [:]
  private var lastFinishedId: String?
  private var lastFinishedReason: String?
  private var lastFailure: (code: String, at: Date)?

  var settings = CoreSettings.fallback {
    didSet {
      model.shortcutLabel = Self.symbols(settings.primaryShortcut)
      syncDirectShortcuts()
    }
  }

  /// The status item: the state (nil when idle) and the elapsed time in ms.
  var onStatus: ((RecordingState?, UInt64) -> Void)?
  /// A notice for when the HUD is not up (shown in the thumbnail's corner).
  var onNotice: ((String) -> Void)?
  /// A failure that belongs to a recording whose `record.finished` has
  /// already been shown: attach it to that thumbnail if it is still up.
  var onLateFailure: ((_ id: String, _ message: String) -> Void)?
  /// The screen recording permission was refused at start.
  var onScreenPermissionDenied: (() -> Void)?

  init(client: CoreClient, permission: PermissionFlow) {
    self.client = client
    self.permission = permission
    hosting = FloatTipHostingView(rootView: HUDView(model: model))
    keys = TemporaryHotkeys(
      client: client, prefix: "hud.key.",
      keys: Self.keyModeMap + OverlayController.swallowed(except: Set(Self.keyModeMap.map(\.accelerator))))
    panel.contentView = hosting
    tips = FloatTipController(window: panel, hosting: hosting, model: model)
    model.actions = HUDActions(
      togglePause: { [weak self] in self?.togglePause() },
      stop: { [weak self] in self?.stop() },
      restart: { [weak self] in self?.restart() },
      discard: { [weak self] in self?.discardPressed() },
      marker: { [weak self] in self?.marker() },
      toggleMic: { [weak self] in self?.toggleMic() },
      chooseMic: { [weak self] uid in self?.chooseMic(uid) })
  }

  var isActive: Bool { state != nil }
  var isPaused: Bool { state?.state == "paused" }
  var hudWindowNumber: Int? { panel.isVisible ? panel.windowNumber : nil }

  // MARK: Start

  /// Start recording `target`: the permissions a first recording needs,
  /// then `record.start`. The HUD appears with the reply (or the first
  /// `record.state`, whichever comes first).
  /// `request` carries the capture bar's choices (wave 20261202082141);
  /// without one the settings apply.
  func start(_ target: CaptureTarget, request: RecordStartRequest? = nil) {
    Task {
      var start = request ?? RecordStartRequest(target: target)
      var note: String?
      if start.mic ?? settings.recordMic == true {
        if !(await permission.ensureMicrophone()) {
          start.mic = false
          note = "Recording without the microphone: it is not allowed."
        }
      }
      if settings.recordClicks ?? true || settings.recordKeys == true {
        await permission.askInputMonitoringOnce()
      }
      do {
        let started: RecordingState = try await client.call(.recordStart, start)
        apply(started)
        if let note { show(note, error: true) }
      } catch {
        startFailed((error as? CoreError) ?? CoreError(code: "internal", message: String(describing: error)))
      }
    }
  }

  private func startFailed(_ error: CoreError) {
    guard !isDuplicate(error.code) else { return }
    NSLog("showoff: record.start failed: %@", error.description)
    switch error.code {
    case "busy": onNotice?("A recording is already running.")
    case "disk_full": onNotice?("Not enough free disk space to record. ShowOff needs 2 GB free.")
    case "permission_denied": onScreenPermissionDenied?()
    case "cancelled": break
    default:
      onNotice?(error.isUnsupported ? "Recording is not available in this build yet." : "Recording could not start: \(error.message)")
    }
  }

  /// The reply and `record.failed` describe the same failure.
  private func isDuplicate(_ code: String) -> Bool {
    if let last = lastFailure, last.code == code, Date().timeIntervalSince(last.at) < 1 { return true }
    lastFailure = (code, Date())
    return false
  }

  /// Ask the core once, at launch: a recording started before Swift
  /// attached (by Dart, or the CLI on the same core) gets its HUD too.
  func syncStatus() {
    Task {
      guard let reply: RecordStatusReply = try? await client.call(.recordStatus) else { return }
      if state == nil, let running = reply.state { apply(running) }
    }
  }

  // MARK: Events

  func apply(_ new: RecordingState?) {
    guard let new else {
      if state != nil { ended() }
      return
    }
    let first = state == nil
    if state?.id != new.id {
      model.markerCount = 0
      disarmDiscard()
    }
    state = new
    stateAt = Date()
    model.phase = new.state
    model.micEnabled = new.mic?.enabled ?? false
    model.micDevice = new.mic?.device
    model.micDeviceName = new.mic?.deviceName
    model.systemAudio = new.systemAudio ?? true
    if let markers = new.markers { model.markerCount = markers.count }
    updateClock()
    if first || !panel.isVisible || placedFor != .some(new.target) { place(for: new.target) }
    if !panel.isVisible { panel.orderFrontRegardless() }
    if let area = Self.area(of: new.target, lastRegion: settings.lastRegion), area.isRegion {
      regionFrame.show(around: area.rect, paused: new.state == "paused")
    } else {
      regionFrame.hide()
    }
    if first {
      syncDirectShortcuts()
      startTick()
      if !devicesLoaded { loadDevices() }
    }
  }

  private func ended() {
    state = nil
    placedFor = nil
    devicesLoaded = false
    leaveKeyMode()
    disarmDiscard()
    tick?.invalidate()
    tick = nil
    messageTimer?.invalidate()
    model.message = nil
    model.micLevel = 0
    model.systemLevel = 0
    tips.hide()
    panel.orderOut(nil)
    regionFrame.hide()
    syncDirectShortcuts()
    onStatus?(nil, 0)
  }

  func levels(mic: Float?, system: Float?) {
    guard state != nil else { return }
    // dBFS to 0...1 over a 60 dB range, falling back gently between events.
    func level(_ dbfs: Float?, _ old: Double) -> Double {
      let new = dbfs.map { min(max((Double($0) + 60) / 60, 0), 1) } ?? 0
      return max(new, old - 0.12)
    }
    model.micLevel = level(mic, model.micLevel)
    model.systemLevel = level(system, model.systemLevel)
  }

  func devices(_ inputs: [AudioDevice]) {
    model.devices = inputs
  }

  /// `record.finished`: the HUD goes, and the note for the thumbnail (why it
  /// stopped, or what failed) is returned.
  func finished(_ finished: CaptureFinished) -> String? {
    if state?.id == finished.item.id || state?.state == "stopping" { apply(nil) }
    lastFinishedId = finished.item.id
    lastFinishedReason = finished.reason
    var notes: [String] = []
    let reason = Self.reasonText(finished.reason)
    if let reason { notes.append(reason) }
    // An automatic stop also comes as `record.failed` with the reason as its
    // code; the reason's sentence says it already.
    if let failure = pendingFailures.removeValue(forKey: finished.item.id),
      reason == nil || failure.code != finished.reason
    {
      notes.append(failure.message)
    }
    return notes.isEmpty ? nil : notes.joined(separator: " ")
  }

  /// `record.failed`: could not start, or ended with an error.
  func failed(_ failure: RecordFailed) {
    NSLog("showoff: record.failed %@: %@", failure.code, failure.message)
    if let id = failure.id {
      if id == lastFinishedId {
        if failure.code != lastFinishedReason || Self.reasonText(lastFinishedReason) == nil {
          onLateFailure?(id, failure.message)
        }
      } else {
        pendingFailures[id] = failure
        if state != nil { show(failure.message, error: true) }
      }
      return
    }
    if state != nil {
      show(failure.message, error: true)
    } else {
      startFailed(CoreError(code: failure.code, message: failure.message))
    }
  }

  static func reasonText(_ reason: String?) -> String? {
    switch reason {
    case "window_closed": return "Stopped: the recorded window closed."
    case "display_removed": return "Stopped: the recorded display went away."
    case "disk_low": return "Stopped: free disk space fell under 1 GB."
    case "stream_failed": return "Stopped: the screen stream failed."
    default: return nil
    }
  }

  // MARK: Actions

  func stop() {
    guard state != nil else { return }
    model.phase = "stopping"
    perform("stop") { [client] in
      let _: CaptureItem = try await client.call(.recordStop)
    }
  }

  func togglePause() {
    guard let current = state, current.state == "recording" || current.state == "paused" else { return }
    let op: CoreOp = current.state == "paused" ? .recordResume : .recordPause
    perform(current.state == "paused" ? "resume" : "pause") { [weak self, client] in
      let new: RecordingState = try await client.call(op)
      self?.apply(new)
    }
  }

  func marker() {
    guard state != nil else { return }
    perform("add a marker") { [weak self, client] in
      let reply: MarkerReply = try await client.call(.recordMarker, MarkerRequest())
      guard let self else { return }
      if self.state?.markers == nil { self.model.markerCount += 1 }
      self.show("Marker at \(Self.format(ms: reply.atMs))", error: false, seconds: 1.5)
    }
  }

  func restart() {
    guard state != nil else { return }
    perform("restart") { [weak self, client] in
      let new: RecordingState = try await client.call(.recordRestart)
      self?.apply(new)
    }
  }

  /// The first press arms, the second within `discardWindow` discards.
  /// No alert: the HUD says what the second press will do.
  private func discardPressed() {
    guard state != nil else { return }
    if model.discardArmed {
      disarmDiscard()
      perform("discard") { [weak self, client] in
        let _: EmptyReply = try await client.call(.recordDiscard)
        guard let self else { return }
        self.apply(nil)
        self.onNotice?("Recording discarded.")
      }
    } else {
      model.discardArmed = true
      show("Press discard again to throw this recording away.", error: true, seconds: Self.discardWindow)
      discardTimer?.invalidate()
      discardTimer = Timer.scheduledTimer(withTimeInterval: Self.discardWindow, repeats: false) { [weak self] _ in
        MainActor.assumeIsolated { self?.disarmDiscard() }
      }
    }
  }

  private func disarmDiscard() {
    discardTimer?.invalidate()
    discardTimer = nil
    if model.discardArmed {
      model.discardArmed = false
      model.message = nil
    }
  }

  func toggleMic() {
    guard let current = state else { return }
    let enable = !(current.mic?.enabled ?? false)
    Task {
      if enable, !(await permission.ensureMicrophone()) {
        show("The microphone is not allowed. Turn on ShowOff under Privacy & Security, Microphone.", error: true)
        return
      }
      perform(enable ? "turn the microphone on" : "turn the microphone off") { [weak self, client] in
        let new: RecordingState = try await client.call(.recordSetMic, SetMicRequest(enabled: enable))
        self?.apply(new)
      }
    }
  }

  private func chooseMic(_ uid: String?) {
    guard state != nil else { return }
    perform("switch the microphone") { [weak self, client] in
      let new: RecordingState = try await client.call(
        .recordSetMic, SetMicRequest(device: uid.map { .uid($0) } ?? .systemDefault))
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
        if core.code == "not_recording" {
          apply(nil)
        } else if state != nil {
          if let state, model.phase == "stopping", state.state != "stopping" { model.phase = state.state }
          show(core.isUnsupported ? "Not available in this build yet." : "Could not \(what): \(core.message)", error: true)
        } else {
          onNotice?("Could not \(what): \(core.message)")
        }
      }
    }
  }

  private func loadDevices() {
    devicesLoaded = true
    Task {
      if let reply: AudioDevicesReply = try? await client.call(.audioDevices) { model.devices = reply.inputs }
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

  // MARK: Key mode and shortcuts

  var keyModeActive: Bool { model.keyMode }

  /// Live annotation runs: the HUD's "Drawing" chip.
  func setDrawing(_ on: Bool) {
    if model.drawing != on { model.drawing = on }
  }

  /// The primary shortcut while recording.
  func toggleKeyMode() {
    if model.keyMode { leaveKeyMode() } else { enterKeyMode() }
  }

  func enterKeyMode() {
    guard state != nil else { return }
    model.keyMode = true
    keys.activate()
    restartKeyModeTimer()
  }

  func leaveKeyMode() {
    keyModeTimer?.invalidate()
    keyModeTimer = nil
    guard model.keyMode else { return }
    model.keyMode = false
    keys.deactivate()
  }

  private func restartKeyModeTimer() {
    keyModeTimer?.invalidate()
    keyModeTimer = Timer.scheduledTimer(withTimeInterval: Self.keyModeLifetime, repeats: false) { [weak self] _ in
      MainActor.assumeIsolated { self?.leaveKeyMode() }
    }
  }

  /// A `hotkey.pressed` id. Returns false if it is not the HUD's.
  func handleHotkey(id: String) -> Bool {
    if id.hasPrefix(Self.directPrefix) {
      guard directRegistered[id] != nil else { return false }
      switch id.dropFirst(Self.directPrefix.count) {
      case "stop": stop()
      case "pause": togglePause()
      case "marker": marker()
      default: break
      }
      return true
    }
    guard let name = keys.name(forEvent: id) else { return false }
    guard model.keyMode else { return true }
    switch name {
    case "s", "return": stop()
    case "p": togglePause()
    case "m": marker()
    case "r": restart()
    case "a": toggleMic()
    case "backspace":
      let second = model.discardArmed
      discardPressed()
      if !second {
        // Stay in key mode for the second press.
        restartKeyModeTimer()
        return true
      }
    default: break  // Esc, and any other key: just leave key mode.
    }
    leaveKeyMode()
    return true
  }

  /// Register `shortcut_record_*` while a recording runs, unregister after.
  /// They are global shortcuts the user chose, but even so are not held
  /// when there is nothing for them to do.
  private func syncDirectShortcuts() {
    guard !directSyncing else {
      directDirty = true
      return
    }
    directSyncing = true
    Task {
      repeat {
        directDirty = false
        var wanted: [String: String] = [:]
        if state != nil {
          for (name, accelerator) in [
            ("stop", settings.shortcutRecordStop), ("pause", settings.shortcutRecordPause),
            ("marker", settings.shortcutRecordMarker),
          ] {
            if let accelerator, !accelerator.isEmpty, accelerator != settings.primaryShortcut {
              wanted[Self.directPrefix + name] = accelerator
            }
          }
        }
        for (id, accelerator) in directRegistered where wanted[id] != accelerator {
          try? await client.send(.hotkeyUnregister, HotkeyId(id: id))
          directRegistered[id] = nil
        }
        for (id, accelerator) in wanted where directRegistered[id] == nil {
          do {
            try await client.send(.hotkeyRegister, HotkeyBinding(id: id, accelerator: accelerator))
            directRegistered[id] = accelerator
          } catch let error as CoreError where error.code == "already_exists" {
            directRegistered[id] = accelerator
          } catch {
            NSLog("showoff: shortcut %@ (%@) not registered: %@", id, accelerator, String(describing: error))
          }
        }
      } while directDirty
      directSyncing = false
    }
  }

  // MARK: Clock

  private func startTick() {
    tick?.invalidate()
    tick = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated { self?.updateClock() }
    }
  }

  private func updateClock() {
    guard let state else { return }
    let since = UInt64(max(Date().timeIntervalSince(stateAt), 0) * 1000)
    var elapsed = state.elapsedMs ?? 0
    if state.state == "recording" { elapsed += since }
    let text = Self.format(ms: elapsed)
    if model.elapsedText != text { model.elapsedText = text }
    if state.state == "countdown" {
      let left = (state.countdownMs ?? 0) > since ? (state.countdownMs ?? 0) - since : 0
      let seconds = Int((Double(left) / 1000).rounded(.up))
      if model.countdown != seconds { model.countdown = seconds }
    }
    onStatus?(state, elapsed)
  }

  static func format(ms: UInt64) -> String {
    let total = Int(ms / 1000)
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60)
    return h > 0 ? String(format: "%d:%02d:%02d", h, m, s) : String(format: "%d:%02d", m, s)
  }

  /// `cmd+shift+2` as `⌘⇧2`.
  static func symbols(_ accelerator: String) -> String {
    var out = ""
    for token in accelerator.lowercased().split(separator: "+") {
      switch token {
      case "ctrl", "control": out += "\u{2303}"
      case "alt", "option": out += "\u{2325}"
      case "shift": out += "\u{21E7}"
      case "cmd", "command", "super", "meta": out += "\u{2318}"
      default:
        let name = token.hasPrefix("key") ? token.dropFirst(3) : token.hasPrefix("digit") ? token.dropFirst(5) : token
        out += name.uppercased()
      }
    }
    return out
  }

  // MARK: Placement

  /// The recorded area in AppKit global points, and its screen.
  static func area(of target: CaptureTarget?, lastRegion: LastRegion?)
    -> (rect: CGRect, screen: NSScreen, isRegion: Bool)?
  {
    func screen(_ id: UInt32) -> NSScreen? { NSScreen.screens.first { $0.displayID == id } }
    func region(_ display: UInt32, _ r: CoreRect) -> (CGRect, NSScreen, Bool)? {
      guard let s = screen(display) else { return nil }
      // Display-local points, origin top-left, to AppKit global.
      return (CGRect(x: s.frame.minX + r.x, y: s.frame.maxY - r.y - r.h, width: r.w, height: r.h), s, true)
    }
    switch target {
    case .display(let id):
      return screen(id).map { ($0.frame, $0, false) }
    case .region(let display, let rect):
      return region(display, rect)
    case .lastRegion:
      return lastRegion.flatMap { region($0.display, $0.rect) }
    case .window(let id):
      guard
        let info = (CGWindowListCopyWindowInfo([.optionIncludingWindow], CGWindowID(id)) as? [[String: Any]])?.first,
        let bounds = (info[kCGWindowBounds as String] as? NSDictionary).flatMap({
          CGRect(dictionaryRepresentation: $0)
        })
      else { return nil }
      let rect = ScreenSpace.appKit(fromCG: bounds)
      let centre = CGPoint(x: rect.midX, y: rect.midY)
      guard let s = NSScreen.screens.first(where: { NSMouseInRect(centre, $0.frame, false) }) ?? NSScreen.screens.first
      else { return nil }
      return (rect, s, false)
    case nil:
      return nil
    }
  }

  /// DEBUG HOOK (wave 20261201183521): `SHOWOFF_DEBUG_FLOATS=1` shows the
  /// HUD with sample state and no recording, so its look can be checked by
  /// a screenshot of its own window. Nothing is recorded; no key is held.
  func debugPreview(keyMode: Bool) -> Int {
    model.phase = "recording"
    model.elapsedText = "1:23"
    model.micEnabled = true
    model.micLevel = 0.55
    model.systemLevel = 0.3
    model.markerCount = 2
    model.drawing = true
    model.keyMode = keyMode
    place(for: nil)
    panel.orderFrontRegardless()
    FloatSnapshot.write(hosting, name: keyMode ? "hud-keys" : "hud")
    return panel.windowNumber
  }

  /// Below the recorded area if there is room, else above it, else inside
  /// its bottom edge; a recorded display gets the HUD at its bottom centre.
  private func place(for target: CaptureTarget?) {
    placedFor = .some(target)
    var size = hosting.fittingSize
    if size.width < 10 || size.height < 10 { size = CGSize(width: HUDView.width, height: 72) }
    let mouse = NSEvent.mouseLocation
    let fallback = NSScreen.screens.first { NSMouseInRect(mouse, $0.frame, false) } ?? NSScreen.screens.first
    let area = Self.area(of: target, lastRegion: settings.lastRegion)
    guard let screen = area?.screen ?? fallback else { return }
    let visible = screen.visibleFrame
    let gap = Tok.Spacing.md
    var origin: CGPoint
    if let area, area.rect != screen.frame {
      let rect = area.rect
      origin = CGPoint(x: rect.midX - size.width / 2, y: rect.minY - gap - size.height)
      if origin.y < visible.minY + Tok.Spacing.sm {
        origin.y = rect.maxY + gap
        if origin.y + size.height > visible.maxY - Tok.Spacing.sm { origin.y = max(rect.minY, visible.minY) + Tok.Spacing.lg }
      }
    } else {
      origin = CGPoint(x: visible.midX - size.width / 2, y: visible.minY + Tok.Spacing.xl)
    }
    origin.x = min(max(origin.x, visible.minX + Tok.Spacing.sm), visible.maxX - size.width - Tok.Spacing.sm)
    panel.setFrame(NSRect(origin: origin, size: size), display: true)
  }
}

struct MarkerRequest: Encodable {
  var label: String?
}
