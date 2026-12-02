import AppKit

/// The menu bar item (spec 4.4): capture actions, recent captures, and the
/// way into the Flutter windows. The list of recent captures is the core's
/// (`library.list`), refreshed on `library.changed`. While a recording
/// runs the item shows a red dot and the elapsed time, and the menu starts
/// with Stop, Pause / Resume and Add Marker (wave 20261130195709).
///
/// While an export runs (and nothing records) the item shows its progress,
/// then "Exported" for a few seconds, and the menu offers Cancel Export and,
/// once done, Show Export (wave 20261130221546). No notification is posted,
/// so no new permission is needed.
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
  // The live show (wave 20261201054417).
  var onStopShow: (() -> Void)?
  var onToggleShowPause: (() -> Void)?
  // Live annotation (wave 20261201065826).
  var onAnnotate: (() -> Void)?
  var onClearDrawings: (() -> Void)?
  /// `live_draw_shortcut`, shown beside "Annotate Screen".
  var liveShortcut = "ctrl+alt+a"
  /// The live annotation state, nil when it is off.
  private var live: LiveState?
  /// A short message in the corner (the thumbnail's notice).
  var onNotice: ((String) -> Void)?

  /// The recording shown in the menu bar, nil when idle.
  private var recording: RecordingState?
  private var recordingElapsedMs: UInt64 = 0
  /// The live show shown in the menu bar ("countdown" | "live" | "paused" |
  /// "stopping"), nil when none runs.
  private var showPhase: String?
  private var showElapsedMs: UInt64 = 0
  private(set) var shownTitle = ""
  /// What the button's image shows now; the image is replaced only when this
  /// changes.
  private var shownLook = ""

  /// This launch's export jobs by id, as `export.progress` reported them.
  private var jobs: [UInt64: ExportJob] = [:]
  /// The latest job that finished, shown in the menu (Show Export, Retry).
  private var lastFinished: ExportJob?
  /// Until when the button says that an export finished.
  private var finishedShownUntil: Date?
  private var finishedTimer: Timer?
  private static let finishedShownFor: TimeInterval = 6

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
    shownLook = "idle"
    item.length = NSStatusItem.squareLength
    item.button?.image = Self.mark(tint: nil)
    item.button?.title = ""
    item.button?.imagePosition = .imageOnly
    item.button?.toolTip = "ShowOff"
    shownTitle = ""
  }

  /// Called about four times a second while recording, and with nil after.
  func setRecording(_ state: RecordingState?, elapsedMs: UInt64) {
    recording = state
    recordingElapsedMs = elapsedMs
    updateButton()
  }

  /// Called about four times a second during a show, and with nil after.
  func setShow(_ state: ShowState?, elapsedMs: UInt64) {
    showPhase = state?.state
    showElapsedMs = elapsedMs
    updateButton()
  }

  /// One `export.progress` event, or a job from `export.jobs`.
  func setLive(_ state: LiveState?) {
    live = state
  }

  func updateJob(_ job: ExportJob) {
    let before = jobs[job.id]
    jobs[job.id] = job
    // A retried or new job replaces a failure shown in the menu.
    if job.isActive, lastFinished?.state == "failed" { lastFinished = nil }
    if job.isFinished, before?.isFinished != true {
      lastFinished = job
      // A cancelled job needs no "done" moment in the menu bar.
      if job.state != "cancelled" {
        finishedShownUntil = Date().addingTimeInterval(Self.finishedShownFor)
        finishedTimer?.invalidate()
        finishedTimer = Timer.scheduledTimer(withTimeInterval: Self.finishedShownFor + 0.05, repeats: false) {
          [weak self] _ in MainActor.assumeIsolated { self?.updateButton() }
        }
      }
    }
    updateButton()
  }

  /// `export.jobs` at launch: jobs Dart or the CLI queued before Swift
  /// attached. Phase A answers `unsupported`; nothing to show then.
  func syncJobs() {
    Task {
      guard let reply: ExportJobsReply = try? await client.call(.exportJobs) else { return }
      for job in reply.jobs where jobs[job.id] == nil { jobs[job.id] = job }
      updateButton()
    }
  }

  /// The running job (or the first queued one), and how many more wait.
  private var activeExport: (job: ExportJob, waiting: Int)? {
    let active = jobs.values.filter(\.isActive).sorted { $0.id < $1.id }
    guard let first = active.first(where: { $0.state == "running" }) ?? active.first else { return nil }
    return (first, active.count - 1)
  }

  /// The menu bar button: a recording first, then a running export, then a
  /// finished one for a few seconds, else the idle icon.
  private func updateButton() {
    if let state = recording {
      let paused = state.state == "paused"
      setLook(
        paused ? "paused" : "recording", symbol: paused ? "pause.circle.fill" : "record.circle.fill",
        color: paused ? nil : Tok.Colors.recordingRed.ns, label: paused ? "Paused" : "Recording",
        toolTip: paused ? "ShowOff: recording paused" : "ShowOff: recording")
      switch state.state {
      case "countdown": setTitle(" Starting")
      case "stopping": setTitle(" Saving")
      default: setTitle(" " + RecordingController.format(ms: recordingElapsedMs))
      }
    } else if let phase = showPhase {
      let paused = phase == "paused"
      setLook(
        paused ? "show-paused" : "show", symbol: paused ? "pause.circle.fill" : "dot.radiowaves.left.and.right",
        color: paused ? nil : Tok.Colors.recordingRed.ns, label: paused ? "Show paused" : "Live show",
        toolTip: paused ? "ShowOff: show paused" : "ShowOff: live show")
      switch phase {
      case "countdown": setTitle(" Starting")
      case "stopping": setTitle(" Saving")
      default: setTitle(" " + RecordingController.format(ms: showElapsedMs))
      }
    } else if let active = activeExport {
      let job = active.job, waiting = active.waiting
      setLook(
        "export", symbol: "square.and.arrow.up", color: nil, label: "Exporting",
        toolTip: "ShowOff: exporting \(Self.name(job))")
      let percent = job.state == "running" ? " \(Int(((job.progress ?? 0) * 100).rounded(.down)))%" : " Queued"
      setTitle(percent + (waiting > 0 ? " +\(waiting)" : ""))
    } else if let job = lastFinished, let until = finishedShownUntil, until > Date() {
      let failed = job.state == "failed"
      setLook(
        failed ? "export-failed" : "export-done",
        symbol: failed ? "exclamationmark.triangle" : "checkmark.circle", color: nil,
        label: failed ? "Export failed" : "Exported",
        toolTip: failed ? "ShowOff: export failed" : "ShowOff: export finished")
      setTitle(failed ? " Export failed" : job.destination == "clipboard" ? " Copied" : " Exported")
    } else if shownLook != "idle" {
      showIdle()
    }
  }

  /// The menu bar mark (DESIGN.md section 5, Logo): the butterfly template
  /// `StatusMark` from the asset catalog, so it follows the menu bar; with
  /// `tint`, a copy filled with that colour (Recording Red while recording or
  /// live). Falls back to the system viewfinder symbol when the asset is
  /// missing (it did not exist before wave 20261201211147).
  static func mark(tint: NSColor?) -> NSImage? {
    guard let template = NSImage(named: "StatusMark") else {
      let image = NSImage(systemSymbolName: "camera.viewfinder", accessibilityDescription: "ShowOff")
      image?.isTemplate = true
      return tint == nil ? image : nil
    }
    template.isTemplate = true
    template.accessibilityDescription = "ShowOff"
    guard let tint else { return template }
    let tinted = NSImage(size: template.size, flipped: false) { rect in
      template.draw(in: rect)
      tint.set()
      rect.fill(using: .sourceAtop)
      return true
    }
    tinted.isTemplate = false
    tinted.accessibilityDescription = "ShowOff"
    return tinted
  }

  /// DEBUG HOOK (wave 20261201211147): the menu bar mark, plain and in
  /// Recording Red, drawn into PNGs (see `FloatSnapshot`).
  static func debugSnapshot() {
    FloatSnapshot.write(image: mark(tint: nil), name: "status-mark", template: true)
    FloatSnapshot.write(image: mark(tint: Tok.Colors.recordingRed.ns), name: "status-mark-recording", template: false)
    FileHandle.standardError.write(
      Data("showoff[swift] status mark asset=\(NSImage(named: "StatusMark") != nil)\n".utf8))
  }

  private func setLook(_ look: String, symbol: String, color: NSColor?, label: String, toolTip: String) {
    guard look != shownLook else { return }
    shownLook = look
    item.length = NSStatusItem.variableLength
    // Recording or live: the mark in Recording Red, when there is a mark.
    if let color, let mark = Self.mark(tint: color) {
      mark.accessibilityDescription = label
      item.button?.image = mark
      item.button?.imagePosition = .imageLeading
      item.button?.toolTip = toolTip
      return
    }
    var image = NSImage(systemSymbolName: symbol, accessibilityDescription: label)
    if let color {
      // Recording Red while recording or live (Red Means Live); paused is
      // the menu bar's own colour, with the pause symbol.
      let config = NSImage.SymbolConfiguration(pointSize: Tok.Typography.body.size, weight: .regular)
        .applying(.init(paletteColors: [Tok.Colors.floatText.ns, color]))
      image = image?.withSymbolConfiguration(config)
      image?.isTemplate = false
    } else {
      image = image?.withSymbolConfiguration(.init(pointSize: Tok.Typography.body.size, weight: .regular))
      image?.isTemplate = true
    }
    item.button?.image = image
    item.button?.imagePosition = .imageLeading
    item.button?.toolTip = toolTip
  }

  private func setTitle(_ title: String) {
    guard title != shownTitle else { return }
    shownTitle = title
    item.button?.attributedTitle = NSAttributedString(
      string: title, attributes: [.font: Tok.Typography.body.nsDigitsFont()])
  }

  /// A job's name for the menu: its label, else its file name, else its id.
  private static func name(_ job: ExportJob) -> String {
    if let label = job.label, !label.isEmpty { return label }
    if let path = job.path { return (path as NSString).lastPathComponent }
    return "export \(job.id)"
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
    } else if let phase = showPhase {
      add(menu, phase == "countdown" ? "Cancel Show" : "Stop Show", #selector(stopShow)).isEnabled =
        phase != "stopping"
      add(menu, phase == "paused" ? "Resume Show" : "Pause Show", #selector(toggleShowPause)).isEnabled =
        phase == "live" || phase == "paused"
      menu.addItem(.separator())
    }
    addExportItems(menu)
    let region = add(menu, "Capture Region", #selector(captureRegion))
    Self.applyShortcut(shortcut, to: region)
    add(menu, "Capture Window", #selector(captureWindow))
    add(menu, "Capture Display", #selector(captureDisplay))
    add(menu, "Capture Last Region", #selector(captureLastRegion))
    let record = add(menu, "Record Video\u{2026}", #selector(recordVideo))
    record.isEnabled = recording == nil && showPhase == nil
    menu.addItem(.separator())
    // Live annotation: on, or flips drawing mode and click-through.
    let annotate = add(menu, "Annotate Screen", #selector(annotate))
    Self.applyShortcut(liveShortcut, to: annotate)
    annotate.state = live?.isDrawing == true ? .on : .off
    annotate.toolTip =
      live == nil
      ? "Draw over every display. Press it again for click-through."
      : live?.isDrawing == true ? "Drawing now: switch to click-through." : "Click-through now: draw again."
    let clearDrawings = add(menu, "Clear Drawings", #selector(clearDrawings))
    clearDrawings.isEnabled = (live?.objects ?? 0) > 0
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
      // A recording opens in the video editor too (wave 20261130221546,
      // decision 12); the default player stays one item below.
      var entries: [(String, Selector)] = [("Edit", #selector(editRecent(_:)))]
      if capture.isVideo { entries.append(("Open in Default Player", #selector(openRecent(_:)))) }
      // A storyboard or a show has no single file to copy or save; it is
      // exported from the editor.
      if !capture.isStoryboard && !capture.isShow {
        entries += [("Copy", #selector(copyRecent(_:))), ("Save", #selector(saveRecent(_:)))]
      }
      entries += [("Reveal in Finder", #selector(revealRecent(_:))), ("Delete", #selector(deleteRecent(_:)))]
      for (title, selector) in entries {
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
    // Wave 20261201002821: the panel is Swift's (`ui.requested import.pick`
    // comes back here), the storyboard opens in Dart's editor.
    add(menu, "Import\u{2026}", #selector(importFiles))
    let storyboard = add(menu, "New Storyboard\u{2026}", #selector(newStoryboard))
    storyboard.toolTip =
      storyboardSources.isEmpty
      ? "Opens the library: select captures there, then New Storyboard."
      : "A storyboard of the \(storyboardSources.count) recent captures, oldest first."
    let show = add(menu, "New Show\u{2026}", #selector(newShow))
    show.isEnabled = recording == nil && showPhase == nil
    show.toolTip =
      storyboardSources.isEmpty
      ? "An empty show, opened in the planner."
      : "A show with the \(storyboardSources.count) recent captures as scenes, opened in the planner."
    add(menu, "Settings\u{2026}", #selector(openSettings))
    menu.addItem(.separator())
    let quit = add(menu, "Quit ShowOff", #selector(quit))
    quit.keyEquivalent = "q"
    quit.keyEquivalentModifierMask = [.command]
  }

  /// The render queue's lines: the running job with its progress and Cancel
  /// Export, how many wait, and the latest finished job (Show Export, or
  /// why it failed and Retry Export), then Show Exports… (the render queue
  /// window).
  private func addExportItems(_ menu: NSMenu) {
    if let active = activeExport {
      let job = active.job, waiting = active.waiting
      var text = "Exporting \(Self.name(job))"
      if job.state == "running" {
        text += " \u{2014} \(Int(((job.progress ?? 0) * 100).rounded(.down)))%"
        if let eta = job.etaS, eta.isFinite, eta >= 1 { text += ", about \(Self.duration(eta)) left" }
      } else {
        text += " \u{2014} queued"
      }
      if waiting > 0 { text += " (\(waiting) more queued)" }
      let line = NSMenuItem(title: text, action: nil, keyEquivalent: "")
      line.isEnabled = false
      menu.addItem(line)
      let cancel = add(menu, "Cancel Export", #selector(cancelExport(_:)))
      cancel.representedObject = NSNumber(value: job.id)
    }
    if let job = lastFinished {
      if job.state == "done", let path = job.path, FileManager.default.fileExists(atPath: path) {
        let show = add(menu, "Show Export \u{201C}\((path as NSString).lastPathComponent)\u{201D}", #selector(showExport(_:)))
        show.representedObject = path
      } else if job.state == "failed" {
        let line = NSMenuItem(
          title: "Export failed: \(job.error ?? Self.name(job))", action: nil, keyEquivalent: "")
        line.isEnabled = false
        menu.addItem(line)
        let retry = add(menu, "Retry Export", #selector(retryExport(_:)))
        retry.representedObject = NSNumber(value: job.id)
      }
    }
    // The render queue window is Dart's (`ui.request export.queue`).
    add(menu, "Show Exports\u{2026}", #selector(showExports))
    menu.addItem(.separator())
  }

  private static func duration(_ seconds: Double) -> String {
    let s = Int(seconds.rounded())
    return s < 60 ? "\(s) s" : "\(s / 60) min \(s % 60) s"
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
      .compactMap { $0 }.first { !$0.isEmpty }
      ?? (capture.isStoryboard ? "Storyboard" : capture.isShow ? "Show" : "Capture")
    if capture.isStoryboard {
      let slides = capture.slides ?? 0
      return "\(name)   \(slides) slide\(slides == 1 ? "" : "s")"
    }
    if capture.isShow {
      let scenes = capture.scenes ?? 0
      return "\(name)   \(scenes) scene\(scenes == 1 ? "" : "s")"
    }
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
  @objc private func annotate() { onAnnotate?() }
  @objc private func clearDrawings() { onClearDrawings?() }
  @objc private func stopRecording() { onStopRecording?() }
  @objc private func togglePause() { onTogglePause?() }
  @objc private func addMarker() { onMarker?() }

  @objc private func openLibrary() { request("library.open") }
  @objc private func openSettings() { request("settings.open") }
  @objc private func showExports() { request("export.queue") }
  @objc private func importFiles() { request("import.pick") }

  /// The recent captures a storyboard is made of: stills and recordings
  /// (not other storyboards), oldest first so the slides follow the order
  /// they were captured in.
  private var storyboardSources: [CaptureItem] {
    recents.filter { !$0.isStoryboard && !$0.isShow }.reversed()
  }

  /// "New Storyboard…": a storyboard of the recent captures, opened in the
  /// video editor. With no recent capture, the library opens instead, where
  /// captures are selected and "New storyboard" (⇧⌘N) is pressed.
  @objc private func newStoryboard() {
    let ids = storyboardSources.map(\.id)
    guard !ids.isEmpty else { return request("library.open") }
    Task {
      do {
        let board: CaptureItem = try await client.call(.storyboardCreate, StoryboardCreateRequest(ids: ids))
        try await client.send(.uiRequest, UiRequest(action: "editor.open", args: UiArgs(id: board.id)))
      } catch {
        NSLog("showoff: storyboard.create failed: %@", String(describing: error))
        let problem = error as? CoreError
        onNotice?(
          problem?.isUnsupported == true
            ? "Storyboards are not available in this build yet."
            : "The storyboard could not be made: \(problem?.message ?? String(describing: error))")
      }
    }
  }

  @objc private func stopShow() { onStopShow?() }
  @objc private func toggleShowPause() { onToggleShowPause?() }

  /// "New Show…" (wave 20261201054417): a show of the recent captures
  /// (slide and clip scenes, oldest first), or an empty one, opened in
  /// Dart's planner (`ui.request show.open`).
  @objc private func newShow() {
    let ids = storyboardSources.map(\.id)
    Task {
      do {
        let created: CaptureItem = try await client.call(.showCreate, ShowCreateRequest(ids: ids))
        try await client.send(.uiRequest, UiRequest(action: "show.open", args: UiArgs(id: created.id)))
      } catch {
        NSLog("showoff: show.create failed: %@", String(describing: error))
        let problem = error as? CoreError
        onNotice?(
          problem?.isUnsupported == true
            ? "Shows are not available in this build yet."
            : "The show could not be made: \(problem?.message ?? String(describing: error))")
      }
    }
  }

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

  // MARK: Export actions

  /// Show the exported file in Finder. NSWorkspace needs no permission.
  @objc private func showExport(_ sender: NSMenuItem) {
    guard let path = sender.representedObject as? String else { return }
    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
    finishedShownUntil = nil
    updateButton()
  }

  @objc private func cancelExport(_ sender: NSMenuItem) {
    guard let job = (sender.representedObject as? NSNumber)?.uint64Value else { return }
    Task {
      do {
        let reply: ExportJob = try await client.call(.exportCancel, ExportJobRequest(job: job))
        updateJob(reply)
      } catch {
        NSLog("showoff: export.cancel %llu failed: %@", job, String(describing: error))
        NSSound.beep()
      }
    }
  }

  @objc private func retryExport(_ sender: NSMenuItem) {
    guard let job = (sender.representedObject as? NSNumber)?.uint64Value else { return }
    Task {
      do {
        let reply: ExportJob = try await client.call(.exportRetry, ExportJobRequest(job: job))
        updateJob(reply)
      } catch {
        NSLog("showoff: export.retry %llu failed: %@", job, String(describing: error))
        NSSound.beep()
      }
    }
  }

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

  /// Ask Dart to open the capture in the editor (the still or the video
  /// editor), as a thumbnail click does.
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
