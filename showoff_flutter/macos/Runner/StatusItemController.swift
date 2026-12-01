import AppKit

/// The menu bar item (spec 4.4): capture actions, recent captures, and the
/// way into the Flutter windows. The list of recent captures is the core's
/// (`library.list`), refreshed on `library.changed`. While a recording
/// runs the item shows a red dot and the elapsed time, and the menu starts
/// with Stop, Pause / Resume and Add Marker (wave 20261130195709).
@MainActor
final class StatusItemController: NSObject, NSMenuDelegate {
  private static let recentCount: UInt32 = 5

  private let client: CoreClient
  private let item: NSStatusItem
  private var recents: [CaptureItem] = []
  private var recentsProblem: String?
  private var thumbnails: [String: NSImage] = [:]

  /// The primary shortcut, shown beside "Capture Region".
  var shortcut = CoreSettings.fallback.primaryShortcut

  var onOpenOverlay: ((OverlayMode) -> Void)?
  var onCaptureLastRegion: (() -> Void)?
  var onRecordVideo: (() -> Void)?
  var onStopRecording: (() -> Void)?
  var onTogglePause: (() -> Void)?
  var onMarker: (() -> Void)?

  /// The recording shown in the menu bar, nil when idle.
  private var recording: RecordingState?
  private(set) var shownTitle = ""

  init(client: CoreClient) {
    self.client = client
    item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    super.init()
    showIdle()
    let menu = NSMenu()
    menu.delegate = self
    menu.autoenablesItems = false
    item.menu = menu
    rebuild(menu)
  }

  private func showIdle() {
    item.length = NSStatusItem.squareLength
    let image = NSImage(systemSymbolName: "camera.viewfinder", accessibilityDescription: "ShowOff")
    image?.isTemplate = true
    item.button?.image = image
    item.button?.title = ""
    item.button?.imagePosition = .imageOnly
    item.button?.toolTip = "ShowOff"
    shownTitle = ""
  }

  /// Called about four times a second while recording, and with nil after.
  func setRecording(_ state: RecordingState?, elapsedMs: UInt64) {
    let wasRecording = recording != nil
    let phaseChanged = recording?.state != state?.state
    recording = state
    guard let state else {
      if wasRecording { showIdle() }
      return
    }
    if !wasRecording || phaseChanged {
      item.length = NSStatusItem.variableLength
      let paused = state.state == "paused"
      let symbol = paused ? "pause.circle.fill" : "record.circle.fill"
      let config = NSImage.SymbolConfiguration(pointSize: 13, weight: .regular)
        .applying(.init(paletteColors: [.white, paused ? .systemOrange : .systemRed]))
      let image = NSImage(systemSymbolName: symbol, accessibilityDescription: paused ? "Paused" : "Recording")?
        .withSymbolConfiguration(config)
      image?.isTemplate = false
      item.button?.image = image
      item.button?.imagePosition = .imageLeading
      item.button?.toolTip = paused ? "ShowOff: recording paused" : "ShowOff: recording"
    }
    let title: String
    switch state.state {
    case "countdown": title = " Starting"
    case "stopping": title = " Saving"
    default: title = " " + RecordingController.format(ms: elapsedMs)
    }
    if title != shownTitle {
      shownTitle = title
      item.button?.attributedTitle = NSAttributedString(
        string: title, attributes: [.font: NSFont.monospacedDigitSystemFont(ofSize: 13, weight: .regular)])
    }
  }

  /// For tests and diagnostics: where the item sits.
  var buttonFrameOnScreen: NSRect? { item.button?.window?.frame }

  func refreshRecents() {
    Task {
      do {
        let reply: LibraryListReply = try await client.call(
          .libraryList, LibraryListRequest(limit: Self.recentCount, offset: 0))
        recents = reply.items
        recentsProblem = nil
        let alive = Set(recents.map(\.id))
        thumbnails = thumbnails.filter { alive.contains($0.key) }
      } catch {
        recents = []
        recentsProblem =
          (error as? CoreError)?.isUnsupported == true ? "Library not available in this build" : "Library unavailable"
      }
    }
  }

  func menuNeedsUpdate(_ menu: NSMenu) {
    rebuild(menu)
  }

  // MARK: Building

  private func rebuild(_ menu: NSMenu) {
    menu.removeAllItems()
    if let recording {
      add(menu, recording.state == "countdown" ? "Cancel Recording" : "Stop Recording", #selector(stopRecording))
      let pause = add(
        menu, recording.state == "paused" ? "Resume Recording" : "Pause Recording", #selector(togglePause))
      pause.isEnabled = recording.state == "recording" || recording.state == "paused"
      let marker = add(menu, "Add Marker", #selector(addMarker))
      marker.isEnabled = pause.isEnabled
      menu.addItem(.separator())
    }
    let region = add(menu, "Capture Region", #selector(captureRegion))
    Self.applyShortcut(shortcut, to: region)
    add(menu, "Capture Window", #selector(captureWindow))
    add(menu, "Capture Display", #selector(captureDisplay))
    add(menu, "Capture Last Region", #selector(captureLastRegion))
    let record = add(menu, "Record Video\u{2026}", #selector(recordVideo))
    record.isEnabled = recording == nil
    menu.addItem(.separator())

    let header = NSMenuItem(title: "Recent Captures", action: nil, keyEquivalent: "")
    header.isEnabled = false
    menu.addItem(header)
    if recents.isEmpty {
      let none = NSMenuItem(title: recentsProblem ?? "No captures yet", action: nil, keyEquivalent: "")
      none.isEnabled = false
      none.indentationLevel = 1
      menu.addItem(none)
    }
    for capture in recents {
      let entry = NSMenuItem(title: Self.title(capture), action: nil, keyEquivalent: "")
      entry.image = thumbnail(capture)
      let actions = NSMenu()
      for (title, selector) in [
        // No video editor before M3: a recording opens in the default player.
        capture.isVideo ? ("Open", #selector(openRecent(_:))) : ("Edit", #selector(editRecent(_:))), ("Copy", #selector(copyRecent(_:))), ("Save", #selector(saveRecent(_:))),
        ("Reveal in Finder", #selector(revealRecent(_:))), ("Delete", #selector(deleteRecent(_:))),
      ] {
        let action = NSMenuItem(title: title, action: selector, keyEquivalent: "")
        action.target = self
        action.representedObject = capture.id
        actions.addItem(action)
      }
      entry.submenu = actions
      menu.addItem(entry)
    }
    menu.addItem(.separator())
    add(menu, "Open Library", #selector(openLibrary))
    add(menu, "Settings\u{2026}", #selector(openSettings))
    menu.addItem(.separator())
    let quit = add(menu, "Quit ShowOff", #selector(quit))
    quit.keyEquivalent = "q"
    quit.keyEquivalentModifierMask = [.command]
  }

  @discardableResult
  private func add(_ menu: NSMenu, _ title: String, _ selector: Selector) -> NSMenuItem {
    let entry = NSMenuItem(title: title, action: selector, keyEquivalent: "")
    entry.target = self
    menu.addItem(entry)
    return entry
  }

  private static func title(_ capture: CaptureItem) -> String {
    let name = [capture.title, capture.source?.app, capture.source?.kind.capitalized]
      .compactMap { $0 }.first { !$0.isEmpty } ?? "Capture"
    if capture.isVideo {
      let duration = RecordingController.format(ms: capture.durationMs ?? 0)
      return "\(name)   \(duration)   \(capture.widthPx) \u{00D7} \(capture.heightPx)"
    }
    return "\(name)   \(capture.widthPx) \u{00D7} \(capture.heightPx)"
  }

  private func thumbnail(_ capture: CaptureItem) -> NSImage? {
    if let cached = thumbnails[capture.id] { return cached }
    guard let path = capture.thumbPath, let source = NSImage(contentsOfFile: path), source.size.height > 0 else {
      return nil
    }
    let height: CGFloat = 30
    let size = NSSize(width: min(source.size.width * height / source.size.height, 60), height: height)
    let small = NSImage(size: size, flipped: false) { rect in
      source.draw(in: rect)
      return true
    }
    thumbnails[capture.id] = small
    return small
  }

  /// Show an accelerator such as `cmd+shift+2` as the item's key equivalent.
  static func applyShortcut(_ accelerator: String, to item: NSMenuItem) {
    var mask: NSEvent.ModifierFlags = []
    var key = ""
    for token in accelerator.lowercased().split(separator: "+") {
      switch token {
      case "cmd", "command", "super", "meta": mask.insert(.command)
      case "shift": mask.insert(.shift)
      case "alt", "option": mask.insert(.option)
      case "ctrl", "control": mask.insert(.control)
      default:
        let name = token.hasPrefix("key") ? token.dropFirst(3) : token.hasPrefix("digit") ? token.dropFirst(5) : token
        key = name.count == 1 ? String(name) : ""
      }
    }
    guard !key.isEmpty else { return }
    item.keyEquivalent = key
    item.keyEquivalentModifierMask = mask
  }

  // MARK: Actions

  @objc private func captureRegion() { onOpenOverlay?(.region) }
  @objc private func captureWindow() { onOpenOverlay?(.window) }
  @objc private func captureDisplay() { onOpenOverlay?(.display) }
  @objc private func captureLastRegion() { onCaptureLastRegion?() }
  @objc private func recordVideo() { onRecordVideo?() }
  @objc private func stopRecording() { onStopRecording?() }
  @objc private func togglePause() { onTogglePause?() }
  @objc private func addMarker() { onMarker?() }

  @objc private func openLibrary() { request("library.open") }
  @objc private func openSettings() { request("settings.open") }

  /// Ask the Dart side to open one of its windows.
  private func request(_ action: String) {
    Task {
      do {
        try await client.send(.uiRequest, UiRequest(action: action))
      } catch {
        NSLog("showoff: ui.request %@ failed: %@", action, String(describing: error))
      }
    }
  }

  @objc private func quit() { NSApp.terminate(nil) }

  private func onRecent(_ sender: NSMenuItem, _ work: @escaping (String) async throws -> Void) {
    guard let id = sender.representedObject as? String else { return }
    Task {
      do {
        try await work(id)
      } catch {
        NSLog("showoff: %@ failed: %@", sender.title, String(describing: error))
        NSSound.beep()
      }
    }
  }

  /// Ask Dart to open the capture in the editor, as a thumbnail click does.
  @objc private func editRecent(_ sender: NSMenuItem) {
    onRecent(sender) { [client] id in
      try await client.send(.uiRequest, UiRequest(action: "editor.open", args: UiArgs(id: id)))
    }
  }

  @objc private func openRecent(_ sender: NSMenuItem) {
    onRecent(sender) { [client] id in try await client.send(.libraryOpen, ItemId(id: id)) }
  }

  @objc private func copyRecent(_ sender: NSMenuItem) {
    onRecent(sender) { [client] id in
      let _: ExportReply = try await client.call(.exportRun, ExportRequest(id: id, destination: "clipboard"))
    }
  }

  @objc private func saveRecent(_ sender: NSMenuItem) {
    onRecent(sender) { [client] id in
      let _: ExportReply = try await client.call(.exportRun, ExportRequest(id: id, destination: "file"))
    }
  }

  @objc private func revealRecent(_ sender: NSMenuItem) {
    onRecent(sender) { [client] id in try await client.send(.libraryReveal, ItemId(id: id)) }
  }

  @objc private func deleteRecent(_ sender: NSMenuItem) {
    onRecent(sender) { [client] id in try await client.send(.libraryDelete, ItemId(id: id)) }
  }
}
