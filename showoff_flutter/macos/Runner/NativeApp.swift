import AppKit

/// The native (AppKit) half of ShowOff: status item, capture overlay, corner
/// thumbnail and the permission prompt, wired to the core's events. It works
/// with no Flutter window open and never goes through Dart.
@MainActor
final class NativeApp {
  /// The id of the primary shortcut's registration. Dart used the same id in
  /// M0, so `already_exists` on register is treated as success.
  static let overlayHotkeyId = "capture.overlay"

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
  private var settings = CoreSettings.fallback
  private var registeredShortcut: String?
  private var capturesInFlight = 0
  private var lastFailure: (code: String, at: Date)?
  private var bench: OverlayBench?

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

    if environment["SHOWOFF_BENCH"] != nil {
      // MEASUREMENT ONLY: see OverlayBench.swift.
      bench = OverlayBench(client: client, overlay: overlay)
    }
    overlay.rebuildPanels()
    overlay.onCapture = { [weak self] target in self?.capture(target) }
    statusItem.onOpenOverlay = { [weak self] mode in self?.requestOverlay(mode) }
    statusItem.onCaptureLastRegion = { [weak self] in self?.capture(.lastRegion) }
    client.addListener { [weak self] event in self?.handle(event) }

    Task {
      await loadSettings()
      await permission.refresh()
      statusItem.refreshRecents()
      if environment["SHOWOFF_TRACE"] != nil {
        // Where the status item is, in CoreGraphics global points, for
        // scripted runs. The menu bar places it a moment after launch.
        try? await Task.sleep(nanoseconds: 2_000_000_000)
        if let frame = statusItem.buttonFrameOnScreen {
          let cg = ScreenSpace.cg(fromAppKit: CGPoint(x: frame.midX, y: frame.midY))
          FileHandle.standardError.write(Data("showoff[swift] status item at \(Int(cg.x)),\(Int(cg.y))\n".utf8))
        }
      }
      bench?.start()
    }
  }

  func stop() {
    overlay.close()
    thumbnail.dismiss()
    client.stop()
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

  // MARK: Events

  private func handle(_ event: CoreEvent) {
    switch event {
    case .hotkeyPressed(let id, _):
      if id == Self.overlayHotkeyId {
        if overlay.isOpen { overlay.close() } else { requestOverlay(.region) }
      } else if !overlay.handleHotkey(id: id) {
        _ = thumbnail.handleHotkey(id: id)
      }
    case .captureFinished(let finished):
      if let start = confirmedAt {
        confirmedAt = nil
        let ms = (CFAbsoluteTimeGetCurrent() - start) * 1000
        FileHandle.standardError.write(Data(String(format: "showoff[swift] timing confirmed->finished %.1f ms\n", ms).utf8))
      }
      permission.markGranted()
      if settings.showThumbnail { thumbnail.show(finished) }
    case .captureFailed(let error):
      // A failure of a capture this side started is reported from its reply.
      if capturesInFlight == 0 { report(error) }
    case .libraryChanged:
      statusItem.refreshRecents()
    case .settingsChanged(let new):
      settings = new
      Task { await applySettings() }
    case .uiRequested(let action, let args):
      if action == "overlay.open" {
        requestOverlay(args?.mode.flatMap(OverlayMode.init(rawValue:)) ?? .region)
      } else if ["library.open", "settings.open", "editor.open"].contains(action) {
        // Dart opens or re-shows the window; a window that already exists
        // makes no channel call, so the activation is done from here too.
        AppChannel.bringForward(whenAWindowIsOpen: true)
      }
    }
  }

  // MARK: Capture

  /// Open the overlay, or the permission prompt if a capture cannot work.
  /// The fast path makes no call to the core before the panels are shown.
  func requestOverlay(_ mode: OverlayMode) {
    if permission.blocksCapture {
      Task {
        if await permission.run() { openOverlay(mode) }
      }
    } else {
      openOverlay(mode)
    }
  }

  private func openOverlay(_ mode: OverlayMode) {
    thumbnail.dismiss()
    overlay.open(mode: mode)
  }

  private func capture(_ target: CaptureTarget) {
    capturesInFlight += 1
    thumbnail.dismiss()
    traceTimings()
    Task {
      let delay = ProcessInfo.processInfo.environment["SHOWOFF_OVERLAY_GONE_MS"].flatMap(UInt64.init)
        .map { $0 * 1_000_000 } ?? Self.overlayGoneDelay
      if delay > 0 { try? await Task.sleep(nanoseconds: delay) }
      do {
        // The thumbnail is shown from `capture.finished`, whoever started it.
        let _: CaptureItem = try await client.call(.captureTake, CaptureTakeRequest(target: target))
      } catch {
        report((error as? CoreError) ?? CoreError(code: "internal", message: String(describing: error)))
      }
      capturesInFlight -= 1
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
