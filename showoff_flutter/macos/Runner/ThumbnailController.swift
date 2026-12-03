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
///   still or a recording alike (wave 20261130221546, decision 12). The Edit
///   button, first in the row, and `⌘E` do the same (wave 20261202082141).
/// - A finished export is shown here too (`showExport`): the drag hands over
///   the exported file and a click shows it in Finder. That is the export's
///   completion notice; it needs no notification permission.
/// - While hovered, the action keys are temporary global hotkeys with
///   Command held, so they cannot collide with the overlay's bare keys.
/// - A still has Copy text after Copy (`⇧⌘C`, wave 20261203081857): its
///   text goes to the clipboard and the status line says how many lines.
/// - A new capture replaces what is shown.
@MainActor
final class ThumbnailController: NSObject, NSDraggingSource {
  private static let lifetime: TimeInterval = 6
  private static let lifetimeAfterHover: TimeInterval = 3
  private static let margin: CGFloat = Tok.Spacing.lg + Tok.Spacing.xs

  private let client: CoreClient
  private let panel: ThumbnailPanel
  private let view: ThumbnailView
  private let keys: TemporaryHotkeys
  /// The action buttons' tooltips: the shared float tooltip, as system
  /// tooltips do not show while ShowOff is not the active app.
  private var tips: FloatTipController!
  private var item: CaptureItem?
  /// What a drag hands over for an unedited capture: the saved copy if there
  /// is one, else the media file.
  private var filePath: String?
  /// Set while a finished export is shown instead of a fresh capture.
  private var exportPath: String?
  private var timer: Timer?
  private var hovered = false
  private var dragging = false
  /// The status line before a Copy text result is added to it.
  private var baseCaption: [String] = []

  static let keyMap: [(name: String, accelerator: String)] = [
    ("edit", "cmd+KeyE"), ("copy", "cmd+KeyC"), ("copyText", "cmd+shift+KeyC"), ("save", "cmd+KeyS"), ("reveal", "cmd+KeyR"), ("delete", "cmd+Backspace"),
  ]

  init(client: CoreClient) {
    self.client = client
    panel = ThumbnailPanel()
    view = ThumbnailView(frame: NSRect(origin: .zero, size: ThumbnailView.defaultSize))
    keys = TemporaryHotkeys(client: client, prefix: "thumb.key.", keys: Self.keyMap)
    super.init()
    panel.contentView = view
    view.controller = self
    tips = FloatTipController(window: panel, view: view, model: view.tipModel)
    view.onHover = { [weak self] point in self?.tips.hovered(point) }
  }

  /// DEBUG HOOK (wave 20261201211147): the thumbnail's own view with a
  /// sample picture and its actions showing, drawn into a PNG (see
  /// `FloatSnapshot`), and one of its tooltips. Nothing is captured or shown.
  func debugSnapshot() {
    let sample = NSImage(size: NSSize(width: 320, height: 200), flipped: false) { rect in
      Tok.Colors.clipVideo.ns.setFill()
      rect.fill()
      return true
    }
    let size = ThumbnailView.fittingSize(for: sample)
    view.setFrameSize(size)
    view.showCapture(image: sample, caption: "0:42  \u{00B7}  1280 \u{00D7} 800", video: true)
    view.setActionsVisible(true)
    FloatSnapshot.write(view, name: "thumbnail")
    // Wave 20261203081857: a still, with Copy text and its result.
    let still = ThumbnailView.fittingSize(for: sample, still: true)
    view.setFrameSize(still)
    view.setCopyTextAvailable(true)
    let status = ["1280 \u{00D7} 800"] + TextCaptureWording.status(copied: true, textLines: 4)
    view.showCapture(image: sample, caption: status.joined(separator: "  \u{00B7}  "), video: false)
    view.setActionsVisible(true)
    FloatSnapshot.write(view, name: "thumbnail-still")
    view.setActionsVisible(false)
    FloatSnapshot.write(view, name: "thumbnail-still-status")
    view.setCopyTextAvailable(false)
    if let first = view.tipModel.tips.first {
      FloatSnapshot.write(FloatTipView(text: first.text), name: "tip-thumbnail")
    }
    view.clear()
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
    baseCaption = parts
    // What reached the clipboard: the picture, or its text (wave
    // 20261203081857: `text_lines` when Copy text was on).
    parts += TextCaptureWording.status(copied: finished.copied == true, textLines: finished.textLines.map(Int.init))
    let still = capture.kind == "still"
    view.setCopyTextAvailable(still)
    view.showCapture(image: image, caption: parts.joined(separator: "  \u{00B7}  "), video: capture.isVideo, note: note)
    present(size: ThumbnailView.fittingSize(for: image, still: still))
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
    tips.hide()
    view.showMessage(text)
    present(size: ThumbnailView.messageSize)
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
    tips.hide()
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
    if !inside { tips.hide() }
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
    case edit, copy, copyText, save, reveal, delete
  }

  /// A `hotkey.pressed` id. Returns false if it is not one of the thumbnail's.
  func handleHotkey(id: String) -> Bool {
    guard let name = keys.name(forEvent: id) else { return false }
    if let action = Action(rawValue: name) { perform(action) }
    return true
  }

  func perform(_ action: Action) {
    guard let capture = item, exportPath == nil else { return }
    if action == .edit { return clicked() }
    Task {
      do {
        switch action {
        case .edit: break
        case .copy:
          let _: ExportReply = try await client.call(.exportRun, ExportRequest(id: capture.id, destination: "clipboard"))
          finish("Copied")
        case .copyText:
          guard capture.kind == "still" else { return }
          // The result goes on the status line; the thumbnail stays. The
          // text itself is never shown or logged.
          let reply: CaptureTextReply = try await client.call(.captureText, CaptureTextRequest(id: capture.id))
          guard item?.id == capture.id else { return }
          let result = TextCaptureWording.result(lines: reply.lineCount, copied: reply.copied ?? true)
          view.setNote(nil)
          view.setCaption((baseCaption + [result]).joined(separator: "  \u{00B7}  "))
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
        let core = (error as? CoreError) ?? CoreError(code: "internal", message: String(describing: error))
        if action == .copyText {
          // On the picture, in Danger with words; the thumbnail stays.
          guard item?.id == capture.id else { return }
          view.setNote(TextCaptureWording.failure(code: core.code, message: core.message))
          return
        }
        showMessage("Could not \(action.rawValue): \(core.message)")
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
      contentRect: NSRect(origin: .zero, size: ThumbnailView.defaultSize), styleMask: [.borderless, .nonactivatingPanel],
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

/// The thumbnail's tooltips: the action buttons' frames, top-left origin.
@MainActor
final class ThumbnailTips: FloatTipModel {
  var tips: [FloatTip] = []
  let hover = FloatHover()
}

final class ThumbnailView: NSView {
  weak var controller: ThumbnailController?
  /// The pointer over the view, top-left origin; nil when it left or clicked.
  var onHover: (CGPoint?) -> Void = { _ in }
  let tipModel = ThumbnailTips()
  private var buttonTips: [FloatTipText] = []
  private let imageView = NSImageView()
  private let caption = NSTextField(labelWithString: "")
  private let message = NSTextField(wrappingLabelWithString: "")
  private let note = NSTextField(wrappingLabelWithString: "")
  private let play = NSImageView()
  private let actions = NSView()
  private let hint = NSTextField(labelWithString: ThumbnailView.hintText(still: false))
  private var downPoint: NSPoint?
  private var dragStarted = false

  // The picture's box: up to 260 by 170, at least 200 by 96. Sizes of the
  // user's picture, not of chrome.
  static let defaultSize = CGSize(width: 240, height: 150)
  static let maxSize = CGSize(width: 260, height: 170)
  /// Wide enough for the key hint line over five buttons.
  static let minSize = CGSize(width: 256, height: 96)
  /// A still's six buttons and longer hint line: wide enough for the hint,
  /// with 8 pt either side.
  static let minStillWidth: CGFloat = {
    let hint = NSAttributedString(
      string: hintText(still: true), attributes: [.font: MainActor.assumeIsolated { Tok.Typography.micro.nsFont() }])
    return max(minSize.width, ceil(hint.size().width) + Tok.Spacing.sm * 2)
  }()

  /// The key hint line: a still adds Copy text.
  static func hintText(still: Bool) -> String {
    var keys = ["\u{2318}E edit", "\u{2318}C copy"]
    if still { keys.append("\u{21E7}\u{2318}C text") }
    keys += ["\u{2318}S save", "\u{2318}R reveal", "\u{2318}\u{232B} delete"]
    return keys.joined(separator: "  ")
  }
  /// A message in place of a picture.
  static let messageSize = CGSize(width: 300, height: 64)

  static func fittingSize(for image: NSImage?, still: Bool = false) -> CGSize {
    let minWidth = still ? minStillWidth : minSize.width
    guard let size = image?.size, size.width > 0, size.height > 0 else {
      return CGSize(width: max(defaultSize.width, minWidth), height: defaultSize.height)
    }
    let fit = min(maxSize.width / size.width, maxSize.height / size.height, 1)
    return CGSize(width: max(size.width * fit, minWidth), height: max(size.height * fit, minSize.height))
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

    // A badge on the picture (content), not a control icon: larger than 16.
    play.image = ShowOffIcon.playBadge.image(size: Self.playBadgeSize, accessibilityDescription: "Recording")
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
    // A scrim over the picture so the buttons hold over any image.
    actions.layer?.backgroundColor = Tok.Colors.floatBg.with(alpha: Self.scrimAlpha).cgColor
    actions.autoresizingMask = [.width, .height]
    actions.frame = bounds
    actions.isHidden = true
    addSubview(actions)

    hint.font = Tok.Typography.micro.nsFont()
    hint.textColor = Tok.Colors.floatText.ns
    hint.alignment = .center
    actions.addSubview(hint)

    let specs: [(ShowOffIcon, String, ThumbnailController.Action, String)] = [
      (.drawing, "Edit", .edit, "\u{2318}E"), (.copy, "Copy", .copy, "\u{2318}C"),
      (.scanText, "Copy text", .copyText, "\u{21E7}\u{2318}C"), (.save, "Save", .save, "\u{2318}S"),
      (.reveal, "Reveal in Finder", .reveal, "\u{2318}R"), (.trash, "Delete", .delete, "\u{2318}\u{232B}"),
    ]
    for (index, spec) in specs.enumerated() {
      let image = spec.0.image(size: Tok.Floats.icon, accessibilityDescription: spec.1)
      let button = ThumbnailButton(image: image, target: self, action: #selector(buttonPressed(_:)))
      button.tag = index
      button.isBordered = false
      button.contentTintColor = Tok.Colors.floatText.ns
      // Name, then shortcut (section 5, Tooltips), on the float tooltip.
      buttonTips.append(FloatTipText(spec.1, keys: [spec.3]))
      button.setAccessibilityLabel(spec.1)
      // Shown for a still only (`setCopyTextAvailable`).
      button.isHidden = spec.2 == .copyText
      actions.addSubview(button)
    }

    addTrackingArea(
      NSTrackingArea(
        rect: .zero, options: [.mouseEnteredAndExited, .mouseMoved, .activeAlways, .inVisibleRect], owner: self,
        userInfo: nil))
  }

  required init?(coder: NSCoder) { fatalError("not used") }

  static let playBadgeSize: CGFloat = 34
  private static let scrimAlpha: CGFloat = 0.75
  /// Two lines of the note.
  private static let noteMaxHeight: CGFloat = 40

  /// The float panel's backing; again on each show, so it follows Increase
  /// Contrast and Reduce Transparency.
  private func applyBacking() {
    guard let layer else { return }
    MainActor.assumeIsolated { FloatLayerStyle.apply(to: layer) }
  }

  override func layout() {
    super.layout()
    let pad = Tok.Floats.padding
    caption.sizeToFit()
    caption.frame.origin = NSPoint(x: pad, y: pad)
    let badge = Self.playBadgeSize
    play.frame = NSRect(x: bounds.midX - badge / 2, y: bounds.midY - badge / 2, width: badge, height: badge)
    let noteHeight = min(
      note.sizeThatFits(NSSize(width: bounds.width - Tok.Spacing.md, height: 200)).height, Self.noteMaxHeight)
    note.frame = NSRect(
      x: 0, y: bounds.height - noteHeight - Tok.Spacing.xs, width: bounds.width, height: noteHeight + Tok.Spacing.xs)
    let room = bounds.insetBy(dx: Tok.Spacing.md, dy: Tok.Spacing.sm)
    let needed = min(message.sizeThatFits(NSSize(width: room.width, height: 400)).height, room.height)
    message.frame = NSRect(x: room.minX, y: room.midY - needed / 2, width: room.width, height: needed)
    hint.sizeToFit()
    hint.frame = NSRect(
      x: 0, y: bounds.height - hint.frame.height - Tok.Spacing.sm, width: bounds.width, height: hint.frame.height)
    // Float tool buttons: 28 by 28, 12 pt apart (16 when there is room).
    let buttons = actions.subviews.compactMap { $0 as? NSButton }.filter { !$0.isHidden }
    let side = Tok.Floats.toolButton
    let wide = (side + Tok.Spacing.lg) * CGFloat(buttons.count) <= bounds.width - Tok.Spacing.sm
    let step = side + (wide ? Tok.Spacing.lg : Tok.Spacing.md)
    let start = bounds.midX - step * CGFloat(buttons.count - 1) / 2
    for (index, button) in buttons.enumerated() {
      button.frame = NSRect(x: start + step * CGFloat(index) - side / 2, y: bounds.midY - side / 2, width: side, height: side)
    }
    updateTips()
  }

  /// The buttons' tooltips while they show, in a top-left origin.
  private func updateTips() {
    let all = actions.subviews.compactMap { $0 as? NSButton }
    let tips: [FloatTip] =
      actions.isHidden
      ? []
      : zip(all, buttonTips).filter { !$0.0.isHidden }.map { button, text in
        let f = button.frame
        return FloatTip(text: text, frame: CGRect(x: f.minX, y: bounds.height - f.maxY, width: f.width, height: f.height))
      }
    MainActor.assumeIsolated { tipModel.tips = tips }
  }

  private func local(_ event: NSEvent) -> CGPoint {
    let p = convert(event.locationInWindow, from: nil)
    return CGPoint(x: p.x, y: bounds.height - p.y)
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

  /// The status line alone (a Copy text result).
  func setCaption(_ text: String) {
    caption.stringValue = " \(text) "
    needsLayout = true
  }

  /// Copy text is a still's alone: its button and its key in the hint.
  func setCopyTextAvailable(_ available: Bool) {
    let all = actions.subviews.compactMap { $0 as? NSButton }
    all.first { $0.tag == Self.copyTextTag }?.isHidden = !available
    hint.stringValue = Self.hintText(still: available)
    needsLayout = true
  }

  private static let actionOrder: [ThumbnailController.Action] = [.edit, .copy, .copyText, .save, .reveal, .delete]
  private static var copyTextTag: Int { actionOrder.firstIndex(of: .copyText) ?? 2 }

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
    updateTips()
  }

  func setActionsVisible(_ visible: Bool) {
    actions.isHidden = !visible
    // The play badge would sit behind the middle buttons.
    play.alphaValue = visible ? 0 : 1
    updateTips()
  }

  func dragImage() -> NSImage {
    imageView.image ?? NSImage(size: bounds.size)
  }

  @objc private func buttonPressed(_ sender: NSButton) {
    controller?.perform(Self.actionOrder[sender.tag])
  }

  override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
  override func mouseEntered(with event: NSEvent) {
    controller?.setHovered(true)
    onHover(local(event))
  }
  override func mouseExited(with event: NSEvent) {
    onHover(nil)
    controller?.setHovered(false)
  }
  override func mouseMoved(with event: NSEvent) { onHover(local(event)) }

  override func mouseDown(with event: NSEvent) {
    onHover(nil)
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
