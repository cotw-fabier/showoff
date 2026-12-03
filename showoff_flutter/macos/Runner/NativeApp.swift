import AppKit

/// The native (AppKit) half of ShowOff: status item, capture overlay, corner
/// thumbnail, recording HUD, recovered-recording notice and the permission
/// prompts, wired to the core's events. It works
/// with no Flutter window open and never goes through Dart.
@MainActor
final class NativeApp {
  /// The id of the primary shortcut's registration. Dart used the same id in
  /// M0, so `already_exists` on register is treated as success.
  static let overlayHotkeyId = "capture.overlay"
  /// The optional shortcuts that open the overlay in one kind (wave
  /// 20261202082141, decision 11): `shortcut_screenshot_open` and
  /// `shortcut_record_open`.
  static let screenshotHotkeyId = "capture.overlay.screenshot"
  static let videoHotkeyId = "capture.overlay.video"
  /// `shortcut_text_open`: opens in Text (wave 20261203081857, decision 5).
  static let textHotkeyId = "capture.overlay.text"

  /// Time between ordering the overlay out and asking for the capture: none.
  /// The overlay stays on glass for up to 48 ms after it is ordered out, but
  /// the core's content filter leaves ShowOff's windows out of every capture
  /// (checked with the overlay deliberately left up: notes 20261130153507-5,
  /// Integration). `SHOWOFF_OVERLAY_GONE_MS` overrides, for experiments.
  static let overlayGoneDelay: UInt64 = 0

  let client: CoreClient
  let overlay: OverlayController
  let thumbnail: ThumbnailController
  let statusItem: StatusItemController
  let permission: PermissionFlow
  let recording: RecordingController
  let recovered: RecoveredNotice
  /// The live show's stage, HUD and key mode (wave 20261201054417).
  let show: ShowController
  /// Live annotation's overlay, toolbar and pointer tools (wave 20261201065826).
  let live: LiveOverlayController
  private var settings = CoreSettings.fallback
  private var registeredShortcut: String?
  /// The optional open shortcuts registered now, by id.
  private var registeredOpen: [String: String] = [:]
  private var openSyncing = false
  private var openDirty = false
  /// A delayed still's outline and countdown (decision 11).
  let stillDelay: StillDelayController
  /// The Text kind's confirmation float (wave 20261203081857).
  let textResult = TextResultController()
  private var capturesInFlight = 0
  private var lastFailure: (code: String, at: Date)?
  private var bench: OverlayBench?
  /// Export jobs whose completion was already shown in the corner.
  private var exportsShown: Set<UInt64> = []
  /// `ui.requested import.pick` (wave 20261201002821): the open panel, in
  /// `FilesChannel`, with the args' `open_in`.
  var onImportPick: ((UInt64?) -> Void)?

  init(library: CoreLibrary) throws {
    client = CoreClient(library: library)
    let environment = ProcessInfo.processInfo.environment
    if let scenario = environment["SHOWOFF_SWIFT_FAKE"], !scenario.isEmpty {
      // DEBUG STAND-IN: see CoreFake.swift.
      client.fake = CoreFake(client: client, scenario: scenario)
    }
    try client.start()
    overlay = OverlayController(client: client)
    thumbnail = ThumbnailController(client: client)
    statusItem = StatusItemController(client: client)
    permission = PermissionFlow(client: client)
    recording = RecordingController(client: client, permission: permission)
    recovered = RecoveredNotice(client: client)
    show = ShowController(client: client)
    live = LiveOverlayController(client: client)
    stillDelay = StillDelayController(client: client)
    show.accessibilityGranted = { [weak permission] in permission?.accessibilityGranted ?? false }

    if environment["SHOWOFF_BENCH"] != nil {
      // MEASUREMENT ONLY: see OverlayBench.swift.
      bench = OverlayBench(client: client, overlay: overlay)
    }
    overlay.rebuildPanels()
    if environment["SHOWOFF_DEBUG_FLOATS"] != nil {
      // DEBUG HOOK (wave 20261201183521): both HUDs with sample state, no
      // recording, window numbers logged for a screenshot by window id.
      DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self] in
        MainActor.assumeIsolated {
          guard let self else { return }
          let hud = self.recording.debugPreview(keyMode: environment["SHOWOFF_DEBUG_FLOATS"] == "keys")
          let showHUD = self.show.debugPreview()
          FileHandle.standardError.write(Data("showoff[swift] floats hud=\(hud) show=\(showHUD)\n".utf8))
          self.live.debugSnapshotToolbar()
          // Wave 20261201211147: the capture legend, the corner thumbnail
          // and the menu bar mark, drawn the same way.
          // Wave 20261202082141: the capture bar in each state, instead.
          OverlayController.debugSnapshotBar()
          StillDelayController.debugSnapshot()
          TextResultController.debugSnapshot()
          self.thumbnail.debugSnapshot()
          StatusItemController.debugSnapshot()
        }
      }
    }
    overlay.onCapture = { [weak self] choice in self?.capture(choice) }
    overlay.onRecord = { [weak self] request in self?.record(request) }
    stillDelay.onFire = { [weak self] choice in self?.take(choice) }
    overlay.onVideoChosen = { [weak self] in self?.prepareRecorder() }
    // The capture overlay opens over a live annotation (decision 11) and
    // takes the plain keys while it is up.
    overlay.onOpenChanged = { [weak self] open in
      if open { self?.live.suspendKeys() } else { self?.live.resumeKeys() }
    }
    live.onState = { [weak self] state in
      guard let self else { return }
      self.statusItem.setLive(state)
      self.recording.setDrawing(state != nil)
      self.show.setDrawing(state != nil)
    }
    live.onNotice = { [weak self] text in self?.thumbnail.showMessage(text) }
    statusItem.onAnnotate = { [weak self] in self?.live.toggleDrawing() }
    statusItem.onClearDrawings = { [weak self] in self?.live.clear() }
    statusItem.onOpenOverlay = { [weak self] mode in self?.requestOverlay(mode, kind: .screenshot) }
    statusItem.onCaptureLastRegion = { [weak self] in self?.capture(CaptureChoice(target: .lastRegion)) }
    statusItem.onRecordVideo = { [weak self] in self?.requestOverlay(nil, kind: .video) }
    statusItem.onStopRecording = { [weak self] in self?.recording.stop() }
    statusItem.onTogglePause = { [weak self] in self?.recording.togglePause() }
    statusItem.onMarker = { [weak self] in self?.recording.marker() }
    statusItem.onNotice = { [weak self] text in self?.thumbnail.showMessage(text) }
    statusItem.onStopShow = { [weak self] in self?.show.stop() }
    statusItem.onToggleShowPause = { [weak self] in self?.show.togglePause() }
    show.onStatus = { [weak self] state, elapsed in self?.statusItem.setShow(state, elapsedMs: elapsed) }
    show.onNotice = { [weak self] text in self?.thumbnail.showMessage(text) }
    recording.onStatus = { [weak self] state, elapsed in self?.statusItem.setRecording(state, elapsedMs: elapsed) }
    recording.onNotice = { [weak self] text in self?.thumbnail.showMessage(text) }
    recording.onLateFailure = { [weak self] id, message in
      guard let self else { return }
      if !self.thumbnail.addNote(message, forItem: id) { self.thumbnail.showMessage("Recording: \(message)") }
    }
    recording.onScreenPermissionDenied = { [weak self] in
      guard let self else { return }
      self.permission.markDenied()
      Task { _ = await self.permission.run() }
    }
    client.addListener { [weak self] event in self?.handle(event) }

    Task {
      await loadSettings()
      await permission.refresh()
      statusItem.refreshRecents()
      statusItem.syncJobs()
      recording.syncStatus()
      recovered.loadAtLaunch()
      if environment["SHOWOFF_TRACE"] != nil {
        // Where the status item is, in CoreGraphics global points, for
        // scripted runs. The menu bar places it a moment after launch.
        try? await Task.sleep(nanoseconds: 2_000_000_000)
        if let frame = statusItem.buttonFrameOnScreen {
          let cg = ScreenSpace.cg(fromAppKit: CGPoint(x: frame.midX, y: frame.midY))
          FileHandle.standardError.write(Data("showoff[swift] status item at \(Int(cg.x)),\(Int(cg.y))\n".utf8))
        }
        traceWindows()
      }
      bench?.start()
    }
  }

  func stop() {
    overlay.close()
    textResult.dismiss()
    stillDelay.cancel()
    thumbnail.dismiss()
    recording.leaveKeyMode()
    show.leaveKeyMode()
    live.shutdown()
    client.stop()
  }

  /// `SHOWOFF_TRACE` only: the window numbers of the HUD and the notice,
  /// every 2 s while either is up, for `screencapture -l` in scripted runs.
  private func traceWindows() {
    Timer.scheduledTimer(withTimeInterval: 2, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self else { return }
        let parts = [
          self.recording.hudWindowNumber.map { "hud=\($0)" }, self.recovered.windowNumber.map { "notice=\($0)" },
          self.show.hudWindowNumber.map { "showhud=\($0)" }, self.show.stageWindowNumber.map { "stage=\($0)" },
          self.live.panelWindowNumbers.isEmpty
            ? nil : "live=\(self.live.panelWindowNumbers.map(String.init).joined(separator: "+"))",
          self.live.toolbarWindowNumber.map { "livebar=\($0)" },
          self.thumbnail.isVisible ? "thumbnail=\(self.thumbnail.windowNumber)" : nil,
          self.statusItem.shownTitle.isEmpty ? nil : "status=\"\(self.statusItem.shownTitle)\"",
          self.statusItem.shownTitle.isEmpty
            ? nil
            : self.statusItem.buttonFrameOnScreen.map {
              let cg = ScreenSpace.cg(fromAppKit: CGPoint(x: $0.midX, y: $0.midY))
              return "status_at=\(Int(cg.x)),\(Int(cg.y))"
            },
        ].compactMap { $0 }
        if !parts.isEmpty {
          FileHandle.standardError.write(Data("showoff[swift] windows \(parts.joined(separator: " "))\n".utf8))
        }
      }
    }
  }

  /// DEBUG HOOK (wave 20261201002821, decision 10): `SHOWOFF_DEBUG_OPEN`
  /// sends its `ui.request`s once at launch, for scripted runs that cannot
  /// open a window by posted clicks. Comma-separated entries:
  /// `<action>:<id>` sends `{action, args:{id}}` (`editor.open:01J…`,
  /// `narrate.open:01J…`, `library.open:01J…`, and from wave 20261201054417
  /// `show.open:01J…`, the show planner); `<action>` with a dot sends it
  /// with no args; a bare name is `<name>.open` (`library`, `settings`,
  /// `show`, as Dart's M3 hook read it). Called once Dart answers on
  /// `showoff/files`.
  func sendDebugOpen(_ spec: String) {
    for entry in spec.split(separator: ",").map({ $0.trimmingCharacters(in: .whitespaces) }) where !entry.isEmpty {
      // Wave 20261201065826: `live` starts live annotation in drawing mode,
      // `live:pointing` in click-through, for scripted runs.
      if entry == "live" || entry.hasPrefix("live:") {
        let mode = entry.hasPrefix("live:") ? String(entry.dropFirst(5)) : "drawing"
        FileHandle.standardError.write(Data("showoff[swift] SHOWOFF_DEBUG_OPEN -> live.start \(mode)\n".utf8))
        live.start(mode: mode)
        continue
      }
      var request: UiRequest
      if let colon = entry.firstIndex(of: ":") {
        let action = String(entry[..<colon])
        let id = String(entry[entry.index(after: colon)...])
        request = UiRequest(action: action, args: id.isEmpty ? nil : UiArgs(id: id))
      } else {
        request = UiRequest(action: entry.contains(".") ? entry : "\(entry).open")
      }
      FileHandle.standardError.write(Data("showoff[swift] SHOWOFF_DEBUG_OPEN -> \(request.action) \(request.args?.id ?? "")\n".utf8))
      Task {
        do {
          try await client.send(.uiRequest, request)
        } catch {
          NSLog("showoff: SHOWOFF_DEBUG_OPEN %@ failed: %@", request.action, String(describing: error))
        }
      }
    }
  }

  // MARK: Settings and the primary shortcut

  private func loadSettings() async {
    do {
      settings = try await client.call(.settingsGet)
    } catch {
      NSLog("showoff: settings.get failed (%@); using defaults", String(describing: error))
    }
    await applySettings()
  }

  private func applySettings() async {
    statusItem.shortcut = settings.primaryShortcut
    statusItem.liveShortcut = settings.liveDrawShortcut ?? "ctrl+alt+a"
    live.settings = settings
    recording.settings = settings
    show.settings = settings
    overlay.settings = settings
    syncOpenShortcuts()
    let wanted = settings.primaryShortcut
    guard wanted != registeredShortcut else { return }
    if registeredShortcut != nil {
      try? await client.send(.hotkeyUnregister, HotkeyId(id: Self.overlayHotkeyId))
      registeredShortcut = nil
    }
    do {
      try await client.send(.hotkeyRegister, HotkeyBinding(id: Self.overlayHotkeyId, accelerator: wanted))
      registeredShortcut = wanted
    } catch let error as CoreError where error.code == "already_exists" {
      registeredShortcut = wanted
    } catch {
      NSLog("showoff: shortcut %@ not registered: %@", wanted, String(describing: error))
      thumbnail.showMessage("The shortcut \(wanted) could not be registered. Another app may hold it.")
    }
  }

  /// Registers `shortcut_screenshot_open`, `shortcut_record_open` and
  /// `shortcut_text_open` as the settings say (unbound by default), and
  /// drops ones that went away.
  private func syncOpenShortcuts() {
    guard !openSyncing else {
      openDirty = true
      return
    }
    openSyncing = true
    Task {
      repeat {
        openDirty = false
        var wanted: [String: String] = [:]
        for (id, accelerator) in [
          (Self.screenshotHotkeyId, settings.shortcutScreenshotOpen), (Self.videoHotkeyId, settings.shortcutRecordOpen),
          (Self.textHotkeyId, settings.shortcutTextOpen),
        ] {
          if let accelerator, !accelerator.isEmpty, accelerator != settings.primaryShortcut { wanted[id] = accelerator }
        }
        for (id, accelerator) in registeredOpen where wanted[id] != accelerator {
          try? await client.send(.hotkeyUnregister, HotkeyId(id: id))
          registeredOpen[id] = nil
        }
        for (id, accelerator) in wanted where registeredOpen[id] == nil {
          do {
            try await client.send(.hotkeyRegister, HotkeyBinding(id: id, accelerator: accelerator))
            registeredOpen[id] = accelerator
          } catch let error as CoreError where error.code == "already_exists" {
            registeredOpen[id] = accelerator
          } catch {
            NSLog("showoff: shortcut %@ (%@) not registered: %@", id, accelerator, String(describing: error))
            thumbnail.showMessage("The shortcut \(accelerator) could not be registered. Another app may hold it.")
          }
        }
      } while openDirty
      openSyncing = false
    }
  }

  // MARK: Events

  private func handle(_ event: CoreEvent) {
    switch event {
    case .hotkeyPressed(let id, let at):
      if [Self.overlayHotkeyId, Self.screenshotHotkeyId, Self.videoHotkeyId, Self.textHotkeyId].contains(id) {
        let kind: CaptureOpenKind =
          id == Self.screenshotHotkeyId
          ? .screenshot : id == Self.videoHotkeyId ? .video : id == Self.textHotkeyId ? .text : .remembered
        // While recording the primary shortcut is the HUD's key mode
        // (wave 20261130195709, decision 7), not a second capture; the same
        // during a show (wave 20261201054417, decision 9).
        if overlay.isOpen {
          overlay.close()
        } else if stillDelay.isActive {
          stillDelay.cancel()
        } else if show.isActive {
          show.toggleKeyMode()
          if show.keyModeActive { live.suspendKeys(for: ShowController.keyModeLifetime + 0.2) } else { live.resumeKeys() }
        } else if recording.isActive {
          recording.toggleKeyMode()
          if recording.keyModeActive { live.suspendKeys(for: 3.2) } else { live.resumeKeys() }
        } else {
          requestOverlay(nil, kind: kind)
        }
      } else if stillDelay.handleHotkey(id: id) {
        // The delay's Esc.
      } else if !overlay.handleHotkey(id: id), !live.handleHotkey(id: id), !show.handleHotkey(id: id, atUnixUs: at),
        !recording.handleHotkey(id: id)
      {
        _ = thumbnail.handleHotkey(id: id)
      }
    case .captureFinished(let finished):
      if let start = confirmedAt {
        confirmedAt = nil
        let ms = (CFAbsoluteTimeGetCurrent() - start) * 1000
        FileHandle.standardError.write(Data(String(format: "showoff[swift] timing confirmed->finished %.1f ms\n", ms).utf8))
      }
      permission.markGranted()
      // The core opened the editor for it (decision 6): no thumbnail.
      if settings.showThumbnail, finished.openedEditor != true { thumbnail.show(finished) }
    case .captureFailed(let error):
      // A failure of a capture this side started is reported from its reply.
      if capturesInFlight == 0 { report(error) }
    case .libraryChanged(let reason, let id):
      statusItem.refreshRecents()
      if reason == "recovered", let id { recovered.recovered(id: id) }
    case .settingsChanged(let new):
      settings = new
      Task { await applySettings() }
    case .uiRequested(let action, let args):
      if action == "overlay.open" {
        requestOverlay(args?.mode.flatMap(OverlayMode.init(rawValue:)))
      } else if action == "import.pick" {
        // Dart's ⌘I and the status menu's Import… both come here; Swift
        // owns the panel and hands the paths to Dart (`FilesChannel`).
        onImportPick?(args?.openIn)
      } else if ["library.open", "settings.open", "editor.open", "export.queue", "narrate.open", "show.open"].contains(
        action)
      {
        // Dart opens or re-shows the window; a window that already exists
        // makes no channel call, so the activation is done from here too.
        AppChannel.bringForward(whenAWindowIsOpen: true)
      }
    case .recordState(let state):
      recording.apply(state)
    case .recordLevels(let mic, let system):
      recording.levels(mic: mic, system: system)
      if !recording.isActive { overlay.levels(mic: mic) }
    case .recordFinished(let finished):
      let note = recording.finished(finished)
      if finished.openedEditor == true {
        if let note { thumbnail.showMessage(note) }
      } else if settings.showThumbnail {
        thumbnail.show(finished, note: note)
      } else if let note {
        thumbnail.showMessage(note)
      }
    case .recordFailed(let failure):
      recording.failed(failure)
    case .audioDevices(let inputs):
      recording.devices(inputs)
      overlay.devices(inputs)
    case .exportProgress(let job):
      statusItem.updateJob(job)
      if job.state == "done" { showExportDone(job) }
    case .showState(let state):
      // Straight from the core, not through Dart (decision 8): the stage
      // window is ordered in or out here.
      if state != nil, !show.isActive {
        // A show starting: a pick or capture overlay left up goes.
        overlay.close()
        thumbnail.dismiss()
        recording.leaveKeyMode()
      }
      show.apply(state)
    case .liveState(let state):
      live.apply(state)
    case .liveScene(let scene):
      live.apply(scene)
    case .liveGeometry(let geometry):
      live.apply(geometry)
    }
  }

  /// A finished export, once per job, in the thumbnail's corner: drag the
  /// file out, or click to see it in Finder. Not while the overlay or a
  /// recording is up, not over a fresh capture's thumbnail, and not when
  /// thumbnails are turned off; the status item says it either way.
  private func showExportDone(_ job: ExportJob) {
    guard exportsShown.insert(job.id).inserted, settings.showThumbnail, !overlay.isOpen, !recording.isActive,
      !show.isActive,
      !thumbnail.isVisible || thumbnail.isShowingExport
    else { return }
    Task {
      let capture: CaptureItem? = try? await client.call(.libraryGet, ItemId(id: job.itemId))
      guard !overlay.isOpen, !recording.isActive else { return }
      thumbnail.showExport(job, capture: capture)
    }
  }

  // MARK: Capture

  /// Open the overlay, or the permission prompt if a capture cannot work.
  /// The fast path makes no call to the core before the panels are shown.
  /// `mode` nil is the target used last; `kind` as the shortcut says.
  func requestOverlay(_ mode: OverlayMode?, kind: CaptureOpenKind = .remembered) {
    if permission.blocksCapture {
      Task {
        if await permission.run() { openOverlay(mode, kind: kind) }
      }
    } else {
      openOverlay(mode, kind: kind)
    }
  }

  private func openOverlay(_ mode: OverlayMode?, kind: CaptureOpenKind) {
    thumbnail.dismiss()
    textResult.dismiss()
    stillDelay.cancel()
    // The overlay's keys and the HUD's key mode overlap; one at a time.
    recording.leaveKeyMode()
    show.leaveKeyMode()
    overlay.open(mode: mode, kind: kind)
  }

  // MARK: Pick mode (wave 20261201054417)

  /// `showoff/pick pickTarget`: the overlay in pick mode; the chosen target
  /// as `SceneSource` JSON, nil when cancelled.
  func pickTarget(_ mode: OverlayMode, completion: @escaping (Result<[String: Any]?, CoreError>) -> Void) {
    if recording.isActive || show.isActive {
      return completion(.failure(CoreError(code: "busy", message: "a recording or a show is running")))
    }
    let open = { [weak self] in
      guard let self else { return completion(.success(nil)) }
      self.thumbnail.dismiss()
      self.recording.leaveKeyMode()
      self.overlay.openPick(mode: mode) { [weak self] target, window in
        guard let target else { return completion(.success(nil)) }
        completion(.success(ShowLogic.sceneSource(target, window: window, lastRegion: self?.settings.lastRegion)))
      }
    }
    if permission.blocksCapture {
      Task {
        if await permission.run() {
          open()
        } else {
          completion(.failure(CoreError(code: "permission_denied", message: "Screen Recording is not allowed")))
        }
      }
    } else {
      open()
    }
  }

  // MARK: Recording

  /// Video mode was chosen in the overlay: warm the recorder (shareable
  /// content, the writer) before the selection is confirmed (decision 2).
  private func prepareRecorder() {
    Task {
      do {
        try await client.send(.recordPrepare, RecordPrepareRequest())
      } catch {
        NSLog("showoff: record.prepare: %@", String(describing: error))
      }
    }
  }

  private func record(_ request: RecordStartRequest) {
    thumbnail.dismiss()
    recording.start(request.target, request: request)
  }

  /// A confirmed still: now, or after the bar's delay (decision 11).
  private func capture(_ choice: CaptureChoice) {
    if choice.delayS > 0 {
      thumbnail.dismiss()
      stillDelay.start(choice)
    } else {
      take(choice)
    }
  }

  private func take(_ choice: CaptureChoice) {
    if choice.text { return takeText(choice) }
    capturesInFlight += 1
    thumbnail.dismiss()
    traceTimings()
    Task {
      let delay = ProcessInfo.processInfo.environment["SHOWOFF_OVERLAY_GONE_MS"].flatMap(UInt64.init)
        .map { $0 * 1_000_000 } ?? Self.overlayGoneDelay
      if delay > 0 { try? await Task.sleep(nanoseconds: delay) }
      do {
        // The thumbnail is shown from `capture.finished`, whoever started it.
        let request = CaptureTakeRequest(
          target: choice.target, edit: choice.edit, cursor: choice.cursor, copyText: choice.copyText)
        let _: CaptureItem = try await client.call(.captureTake, request)
      } catch {
        report((error as? CoreError) ?? CoreError(code: "internal", message: String(describing: error)))
      }
      capturesInFlight -= 1
    }
  }

  /// The Text kind (decision 2): `capture.text` for the target, copied to
  /// the clipboard, nothing kept, and the confirmation float. The text
  /// itself is never logged or shown.
  private func takeText(_ choice: CaptureChoice) {
    thumbnail.dismiss()
    Task {
      do {
        let reply: CaptureTextReply = try await client.call(
          .captureText, CaptureTextRequest(target: choice.target, copy: true))
        permission.markGranted()
        textResult.show(lines: reply.lineCount, copied: reply.copied ?? true, near: choice.area)
      } catch {
        let core = (error as? CoreError) ?? CoreError(code: "internal", message: String(describing: error))
        NSLog("showoff: capture.text failed: %@", core.code)
        if core.code == "cancelled" { return }
        textResult.showFailure(core, near: choice.area)
        if core.isPermissionDenied {
          permission.markDenied()
          Task { _ = await permission.run() }
        }
      }
    }
  }

  /// `SHOWOFF_TRACE` only: time from a confirmed selection to the general
  /// pasteboard changing and to `capture.finished`.
  private var confirmedAt: CFAbsoluteTime?
  private func traceTimings() {
    guard ProcessInfo.processInfo.environment["SHOWOFF_TRACE"] != nil else { return }
    let start = CFAbsoluteTimeGetCurrent()
    confirmedAt = start
    let before = NSPasteboard.general.changeCount
    Thread.detachNewThread {
      while CFAbsoluteTimeGetCurrent() - start < 2 {
        if NSPasteboard.general.changeCount != before {
          let ms = (CFAbsoluteTimeGetCurrent() - start) * 1000
          FileHandle.standardError.write(Data(String(format: "showoff[swift] timing confirmed->clipboard %.1f ms\n", ms).utf8))
          return
        }
        usleep(500)
      }
    }
  }

  private func report(_ error: CoreError) {
    // The reply and the `capture.failed` event describe the same failure.
    if let last = lastFailure, last.code == error.code, Date().timeIntervalSince(last.at) < 1 { return }
    lastFailure = (error.code, Date())
    NSLog("showoff: capture failed: %@", error.description)
    if error.isPermissionDenied {
      permission.markDenied()
      Task { _ = await permission.run() }
    } else if error.isUnsupported {
      thumbnail.showMessage("Capture is not available in this build yet.")
    } else if error.code == "not_found" {
      thumbnail.showMessage("Nothing to capture: \(error.message)")
    } else if error.code != "cancelled" {
      thumbnail.showMessage("Capture failed: \(error.message)")
    }
  }
}
