import AppKit

/// The corner preview shown after a capture (spec 4.4): the thumbnail the
/// core wrote, for a few seconds, in a small floating panel that never takes
/// key status or activates the app.
///
/// - Hovering pauses the countdown and shows the actions.
/// - Dragging it out drops the capture's file into another app. For an
///   edited recording that is its latest export if it is newer than the last
///   edit, else the recording (wave 20261130221546, decision 12).
/// - A click asks Dart to open the editor (`ui.request editor.open`), for a
///   still or a recording alike (wave 20261130221546, decision 12).
/// - A finished export is shown here too (`showExport`): the drag hands over
///   the exported file and a click shows it in Finder. That is the export's
///   completion notice; it needs no notification permission.
/// - While hovered, the action keys are temporary global hotkeys with
///   Command held, so they cannot collide with the overlay's bare keys.
/// - A new capture replaces what is shown.
@MainActor
final class ThumbnailController: NSObject, NSDraggingSource {
  private static let lifetime: TimeInterval = 6
  private static let lifetimeAfterHover: TimeInterval = 3
  private static let margin: CGFloat = 20

  private let client: CoreClient
  private let panel: ThumbnailPanel
  private let view: ThumbnailView
  private let keys: TemporaryHotkeys
  private var item: CaptureItem?
  /// What a drag hands over for an unedited capture: the saved copy if there
  /// is one, else the media file.
  private var filePath: String?
  /// Set while a finished export is shown instead of a fresh capture.
  private var exportPath: String?
  private var timer: Timer?
  private var hovered = false
  private var dragging = false

  static let keyMap: [(name: String, accelerator: String)] = [
    ("copy", "cmd+KeyC"), ("save", "cmd+KeyS"), ("reveal", "cmd+KeyR"), ("delete", "cmd+Backspace"),
  ]

  init(client: CoreClient) {
    self.client = client
    panel = ThumbnailPanel()
    view = ThumbnailView(frame: NSRect(x: 0, y: 0, width: 240, height: 150))
    keys = TemporaryHotkeys(client: client, prefix: "thumb.key.", keys: Self.keyMap)
    super.init()
    panel.contentView = view
    view.controller = self
  }

  var isVisible: Bool { panel.isVisible }
  var frameOnScreen: NSRect { panel.frame }
  var windowNumber: Int { panel.windowNumber }

  // MARK: Showing

  /// `note` is a line over the picture: why a recording stopped, or what
  /// went wrong while it was saved.
  func show(_ finished: CaptureFinished, note: String? = nil) {
    let capture = finished.item
    item = capture
    exportPath = nil
    // What a drag hands over: the exported file if one was saved, else the
    // capture's media file inside its library bundle (recording.mp4 for a
    // recording). An edited recording is decided at drag time.
    filePath = finished.savedPath ?? capture.mediaPath
    let image =
      capture.thumbPath.flatMap { NSImage(contentsOfFile: $0) }
      ?? (capture.isVideo ? nil : NSImage(contentsOfFile: capture.mediaPath))
    var parts: [String] = []
    if capture.isVideo { parts.append(RecordingController.format(ms: capture.durationMs ?? 0)) }
    parts.append("\(capture.widthPx) \u{00D7} \(capture.heightPx)")
    if finished.copied == true { parts.append("copied") }
    view.showCapture(image: image, caption: parts.joined(separator: "  \u{00B7}  "), video: capture.isVideo, note: note)
    present(size: ThumbnailView.fittingSize(for: image))
    // A recording's thumbnail stays a little longer: there is more to read.
    if capture.isVideo, note != nil, !hovered { startTimer(Self.lifetime + 4) }
  }

  /// A finished export job of `capture`: its thumbnail with "Exported ·
  /// name" (or "Copied"), no action buttons; drag hands over the file, a
  /// click shows it in Finder.
  func showExport(_ job: ExportJob, capture: CaptureItem?) {
    item = capture
    filePath = nil
    exportPath = job.path
    let image = capture?.thumbPath.flatMap { NSImage(contentsOfFile: $0) }
    let name = job.path.map { ($0 as NSString).lastPathComponent }
    let copied = job.destination == "clipboard" || job.destination == "both"
    var parts: [String] = []
    if job.destination != "clipboard", let name { parts.append("Exported \(name)") }
    if copied { parts.append("copied") }
    if parts.isEmpty { parts.append("Exported") }
    view.showCapture(image: image, caption: parts.joined(separator: "  \u{00B7}  "), video: false, note: nil)
    present(size: ThumbnailView.fittingSize(for: image))
  }

  var isShowingExport: Bool { panel.isVisible && exportPath != nil }

  /// A failure for a recording that is already shown. False if it is not.
  func addNote(_ text: String, forItem id: String) -> Bool {
    guard panel.isVisible, item?.id == id else { return false }
    view.setNote(text)
    if !hovered { startTimer(Self.lifetime + 4) }
    return true
  }

  /// A short notice in the same corner: a failed capture, or an action's result.
  func showMessage(_ text: String) {
    item = nil
    filePath = nil
    exportPath = nil
    view.showMessage(text)
    present(size: CGSize(width: 300, height: 64))
  }

  private func present(size: CGSize) {
    let mouse = NSEvent.mouseLocation
    let screen = NSScreen.screens.first { NSMouseInRect(mouse, $0.frame, false) } ?? NSScreen.screens.first
    guard let area = screen?.visibleFrame else { return }
    let frame = NSRect(
      x: area.maxX - size.width - Self.margin, y: area.minY + Self.margin, width: size.width, height: size.height)
    panel.setFrame(frame, display: true)
    panel.orderFrontRegardless()
    setHovered(NSMouseInRect(mouse, frame, false))
    if !hovered { startTimer(Self.lifetime) }
  }

  func dismiss() {
    timer?.invalidate()
    timer = nil
    hovered = false
    keys.deactivate()
    panel.orderOut(nil)
    view.clear()
    item = nil
    filePath = nil
    exportPath = nil
  }

  private func startTimer(_ seconds: TimeInterval) {
    timer?.invalidate()
    timer = Timer.scheduledTimer(withTimeInterval: seconds, repeats: false) { [weak self] _ in
      MainActor.assumeIsolated { self?.dismiss() }
    }
  }

  // MARK: Hover

  func setHovered(_ inside: Bool) {
    guard panel.isVisible else { return }
    hovered = inside
    // An export notice has no actions: they would act on the capture.
    let actions = item != nil && exportPath == nil
    view.setActionsVisible(inside && actions)
    if inside {
      timer?.invalidate()
      timer = nil
      if actions { keys.activate() }
    } else {
      keys.deactivate()
      if !dragging { startTimer(Self.lifetimeAfterHover) }
    }
  }

  // MARK: Actions

  enum Action: String {
    case copy, save, reveal, delete
  }

  /// A `hotkey.pressed` id. Returns false if it is not one of the thumbnail's.
  func handleHotkey(id: String) -> Bool {
    guard let name = keys.name(forEvent: id) else { return false }
    if let action = Action(rawValue: name) { perform(action) }
    return true
  }

  func perform(_ action: Action) {
    guard let capture = item, exportPath == nil else { return }
    Task {
      do {
        switch action {
        case .copy:
          let _: ExportReply = try await client.call(.exportRun, ExportRequest(id: capture.id, destination: "clipboard"))
          finish("Copied")
        case .save:
          let reply: ExportReply = try await client.call(.exportRun, ExportRequest(id: capture.id, destination: "file"))
          finish(reply.path.map { "Saved \(($0 as NSString).lastPathComponent)" } ?? "Saved")
        case .reveal:
          try await client.send(.libraryReveal, ItemId(id: capture.id))
          dismiss()
        case .delete:
          try await client.send(.libraryDelete, ItemId(id: capture.id))
          finish("Deleted")
        }
      } catch {
        let reason = (error as? CoreError)?.message ?? String(describing: error)
        showMessage("Could not \(action.rawValue): \(reason)")
      }
    }
  }

  private func finish(_ text: String) {
    keys.deactivate()
    showMessage(text)
    startTimer(1.5)
  }

  /// A click that was not a drag: open the capture in the editor (a still or
  /// a recording), or show a finished export in Finder.
  func clicked() {
    if let path = exportPath {
      if FileManager.default.fileExists(atPath: path) {
        NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
      }
      dismiss()
      return
    }
    guard let capture = item else {
      dismiss()
      return
    }
    Task {
      try? await client.send(.uiRequest, UiRequest(action: "editor.open", args: UiArgs(id: capture.id)))
    }
    dismiss()
  }

  // MARK: Drag out

  /// The file a drag of `capture` hands over (wave 20261130221546, decision
  /// 12). An edited video: its latest export if that file exists and is newer
  /// than the last edit (`edited_unix_ms`, or failing that the mtime of the
  /// bundle's `project.json`, which every edit rewrites), else the recording. Anything else: `fallback` (the saved
  /// copy) or the media file.
  static func dragPath(for capture: CaptureItem, fallback: String?) -> String {
    guard capture.isVideo, capture.edited == true else { return fallback ?? capture.mediaPath }
    let source = capture.sourcePath ?? capture.mediaPath
    guard let exported = capture.exportedPath, FileManager.default.fileExists(atPath: exported) else { return source }
    func modified(_ path: String) -> Double? {
      ((try? FileManager.default.attributesOfItem(atPath: path))?[.modificationDate] as? Date)?.timeIntervalSince1970
    }
    let exportedAt = capture.exportedUnixMs.map { Double($0) / 1000 } ?? modified(exported) ?? 0
    let projectEditedAt = capture.bundlePath.flatMap {
      modified(($0 as NSString).appendingPathComponent("project.json"))
    }
    guard let editedAt = capture.editedUnixMs.map({ Double($0) / 1000 }) ?? projectEditedAt else { return exported }
    return exportedAt >= editedAt ? exported : source
  }

  func beginDrag(with event: NSEvent) {
    let chosen = exportPath ?? item.map { Self.dragPath(for: $0, fallback: filePath) } ?? filePath
    guard let path = chosen, FileManager.default.fileExists(atPath: path) else { return }
    let dragItem = NSDraggingItem(pasteboardWriter: NSURL(fileURLWithPath: path))
    dragItem.setDraggingFrame(view.bounds, contents: view.dragImage())
    dragging = true
    timer?.invalidate()
    view.beginDraggingSession(with: [dragItem], event: event, source: self)
  }

  nonisolated func draggingSession(
    _ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext
  ) -> NSDragOperation {
    context == .outsideApplication ? .copy : []
  }

  nonisolated func draggingSession(
    _ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation
  ) {
    MainActor.assumeIsolated {
      dragging = false
      if operation.isEmpty {
        setHovered(NSMouseInRect(NSEvent.mouseLocation, panel.frame, false))
      } else {
        dismiss()
      }
    }
  }
}

final class ThumbnailPanel: NSPanel {
  override var canBecomeKey: Bool { false }
  override var canBecomeMain: Bool { false }

  init() {
    super.init(
      contentRect: NSRect(x: 0, y: 0, width: 240, height: 150), styleMask: [.borderless, .nonactivatingPanel],
      backing: .buffered, defer: false)
    isOpaque = false
    backgroundColor = .clear
    hasShadow = true
    isFloatingPanel = true
    level = .statusBar  // After isFloatingPanel, which resets it.
    collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
    hidesOnDeactivate = false
    isReleasedWhenClosed = false
    animationBehavior = .utilityWindow
    isMovable = false
  }
}

/// A button that works in a window that is not key.
private final class ThumbnailButton: NSButton {
  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
}

final class ThumbnailView: NSView {
  weak var controller: ThumbnailController?
  private let imageView = NSImageView()
  private let caption = NSTextField(labelWithString: "")
  private let message = NSTextField(wrappingLabelWithString: "")
  private let note = NSTextField(wrappingLabelWithString: "")
  private let play = NSImageView()
  private let actions = NSView()
  private let hint = NSTextField(labelWithString: "\u{2318}C copy   \u{2318}S save   \u{2318}R reveal   \u{2318}\u{232B} delete")
  private var downPoint: NSPoint?
  private var dragStarted = false

  static func fittingSize(for image: NSImage?) -> CGSize {
    guard let size = image?.size, size.width > 0, size.height > 0 else { return CGSize(width: 240, height: 150) }
    let fit = min(260 / size.width, 170 / size.height, 1)
    return CGSize(width: max(size.width * fit, 200), height: max(size.height * fit, 96))
  }

  override init(frame: NSRect) {
    super.init(frame: frame)
    wantsLayer = true
    applyBacking()
    layer?.masksToBounds = true

    imageView.imageScaling = .scaleProportionallyUpOrDown
    imageView.autoresizingMask = [.width, .height]
    imageView.frame = bounds
    imageView.unregisterDraggedTypes()
    addSubview(imageView)

    caption.font = Tok.Typography.micro.nsDigitsFont()
    caption.textColor = Tok.Colors.floatText.ns
    caption.drawsBackground = true
    caption.backgroundColor = Tok.Colors.floatBg.ns
    addSubview(caption)

    play.image = NSImage(systemSymbolName: "play.circle.fill", accessibilityDescription: "Recording")
    // A badge on the picture (content), not a control icon: larger than 16.
    play.symbolConfiguration = .init(pointSize: Self.playBadgeSize, weight: .regular)
    play.contentTintColor = Tok.Colors.floatText.ns
    play.isHidden = true
    addSubview(play)

    // A failure: Danger, always with words.
    note.font = Tok.Typography.micro.nsFont(weight: .semibold)
    note.textColor = Tok.Colors.floatText.ns
    note.drawsBackground = true
    note.backgroundColor = Tok.Colors.dangerLight.ns
    note.maximumNumberOfLines = 2
    note.isHidden = true
    addSubview(note)

    message.font = Tok.Typography.control.nsFont()
    message.textColor = Tok.Colors.floatText.ns
    message.alignment = .center
    message.maximumNumberOfLines = 3
    message.isHidden = true
    addSubview(message)

    actions.wantsLayer = true
    actions.layer?.backgroundColor = Tok.Colors.floatBg.with(alpha: 0.75).cgColor
    actions.autoresizingMask = [.width, .height]
    actions.frame = bounds
    actions.isHidden = true
    addSubview(actions)

    hint.font = Tok.Typography.micro.nsFont()
    hint.textColor = Tok.Colors.floatText.ns
    hint.alignment = .center
    actions.addSubview(hint)

    let specs: [(String, String, ThumbnailController.Action, String)] = [
      ("doc.on.doc", "Copy", .copy, "\u{2318}C"), ("square.and.arrow.down", "Save", .save, "\u{2318}S"),
      ("folder", "Reveal in Finder", .reveal, "\u{2318}R"), ("trash", "Delete", .delete, "\u{2318}\u{232B}"),
    ]
    for (index, spec) in specs.enumerated() {
      let image = NSImage(systemSymbolName: spec.0, accessibilityDescription: spec.1) ?? NSImage()
      let button = ThumbnailButton(image: image, target: self, action: #selector(buttonPressed(_:)))
      button.tag = index
      button.isBordered = false
      button.contentTintColor = Tok.Colors.floatText.ns
      button.symbolConfiguration = .init(pointSize: Tok.Floats.icon, weight: .regular)
      // Name, then shortcut (section 5, Tooltips).
      button.toolTip = "\(spec.1)  \(spec.3)"
      button.setAccessibilityLabel(spec.1)
      actions.addSubview(button)
    }

    addTrackingArea(
      NSTrackingArea(
        rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect], owner: self, userInfo: nil))
  }

  required init?(coder: NSCoder) { fatalError("not used") }

  static let playBadgeSize: CGFloat = 34

  /// The float panel's backing; again on each show, so it follows Increase
  /// Contrast and Reduce Transparency.
  private func applyBacking() {
    guard let layer else { return }
    MainActor.assumeIsolated { FloatLayerStyle.apply(to: layer) }
  }

  override func layout() {
    super.layout()
    caption.sizeToFit()
    caption.frame.origin = NSPoint(x: 6, y: 6)
    play.frame = NSRect(x: bounds.midX - 22, y: bounds.midY - 22, width: 44, height: 44)
    let noteHeight = min(note.sizeThatFits(NSSize(width: bounds.width - 12, height: 200)).height, 40)
    note.frame = NSRect(x: 0, y: bounds.height - noteHeight - 4, width: bounds.width, height: noteHeight + 4)
    let room = bounds.insetBy(dx: 12, dy: 8)
    let needed = min(message.sizeThatFits(NSSize(width: room.width, height: 400)).height, room.height)
    message.frame = NSRect(x: room.minX, y: room.midY - needed / 2, width: room.width, height: needed)
    hint.sizeToFit()
    hint.frame = NSRect(x: 0, y: bounds.height - hint.frame.height - 8, width: bounds.width, height: hint.frame.height)
    let buttons = actions.subviews.compactMap { $0 as? NSButton }
    let spacing: CGFloat = 44
    let start = bounds.midX - spacing * CGFloat(buttons.count - 1) / 2
    for (index, button) in buttons.enumerated() {
      button.frame = NSRect(x: start + spacing * CGFloat(index) - 16, y: bounds.midY - 22, width: 32, height: 32)
    }
  }

  func showCapture(image: NSImage?, caption text: String, video: Bool = false, note noteText: String? = nil) {
    applyBacking()
    imageView.image = image
    imageView.isHidden = false
    caption.stringValue = " \(text) "
    caption.isHidden = false
    play.isHidden = !video
    message.isHidden = true
    setNote(noteText)
    needsLayout = true
  }

  func setNote(_ text: String?) {
    note.stringValue = text.map { " \($0) " } ?? ""
    note.isHidden = text == nil
    needsLayout = true
  }

  func showMessage(_ text: String) {
    applyBacking()
    imageView.image = nil
    imageView.isHidden = true
    caption.isHidden = true
    play.isHidden = true
    note.isHidden = true
    actions.isHidden = true
    message.stringValue = text
    message.isHidden = false
    needsLayout = true
  }

  func clear() {
    imageView.image = nil
    actions.isHidden = true
  }

  func setActionsVisible(_ visible: Bool) {
    actions.isHidden = !visible
  }

  func dragImage() -> NSImage {
    imageView.image ?? NSImage(size: bounds.size)
  }

  @objc private func buttonPressed(_ sender: NSButton) {
    let all: [ThumbnailController.Action] = [.copy, .save, .reveal, .delete]
    controller?.perform(all[sender.tag])
  }

  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
  override func mouseEntered(with event: NSEvent) { controller?.setHovered(true) }
  override func mouseExited(with event: NSEvent) { controller?.setHovered(false) }

  override func mouseDown(with event: NSEvent) {
    downPoint = event.locationInWindow
    dragStarted = false
  }

  override func mouseDragged(with event: NSEvent) {
    guard let down = downPoint, !dragStarted else { return }
    let here = event.locationInWindow
    if hypot(here.x - down.x, here.y - down.y) > 4 {
      dragStarted = true
      controller?.beginDrag(with: event)
    }
  }

  override func mouseUp(with event: NSEvent) {
    if downPoint != nil, !dragStarted { controller?.clicked() }
    downPoint = nil
  }

  // The image view and labels must not swallow the mouse.
  override func hitTest(_ point: NSPoint) -> NSView? {
    let hit = super.hitTest(point)
    return hit is NSButton ? hit : (hit == nil ? nil : self)
  }
}
