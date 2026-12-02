import AppKit
import SwiftUI

/// Offers back recordings that crash recovery finished (wave 20261130195709,
/// decision 9): a thumbnail-style panel in the top-right corner, one
/// recording at a time, with Open and Dismiss. Either one acknowledges it
/// (`library.ack_recovered`), so it is offered once.
///
/// Recovery runs in the background when the core starts, so recordings are
/// found both by a `library.list` at launch and by `library.changed` with
/// reason `recovered` afterwards.
@MainActor
final class RecoveredNotice {
  private let client: CoreClient
  private let panel = NoticePanel()
  private let model = RecoveredModel()
  private var queue: [CaptureItem] = []
  private var seen: Set<String> = []

  init(client: CoreClient) {
    self.client = client
    panel.contentView = FirstMouseHostingView(rootView: RecoveredView(model: model))
    model.open = { [weak self] in self?.answer(open: true) }
    model.dismiss = { [weak self] in self?.answer(open: false) }
  }

  var windowNumber: Int? { panel.isVisible ? panel.windowNumber : nil }

  /// At launch: every video the library still flags as recovered.
  func loadAtLaunch() {
    Task {
      guard
        let reply: LibraryListReply = try? await client.call(
          .libraryList, LibraryListRequest(kind: "video", limit: 50, offset: 0))
      else { return }
      for item in reply.items where item.recovered == true { enqueue(item) }
    }
  }

  /// `library.changed` with reason `recovered`.
  func recovered(id: String) {
    guard !seen.contains(id) else { return }
    Task {
      guard let item: CaptureItem = try? await client.call(.libraryGet, ItemId(id: id)), item.recovered == true
      else { return }
      enqueue(item)
    }
  }

  private func enqueue(_ item: CaptureItem) {
    guard seen.insert(item.id).inserted else { return }
    queue.append(item)
    if !panel.isVisible { showNext() }
    else { model.more = queue.count - 1 }
  }

  private func showNext() {
    guard let item = queue.first else {
      panel.orderOut(nil)
      return
    }
    model.title = item.title ?? "Recording"
    model.detail = Self.detail(item)
    model.image = item.thumbPath.flatMap { NSImage(contentsOfFile: $0) }
    model.empty = (item.durationMs ?? 0) == 0
    model.more = queue.count - 1
    let size = RecoveredView.size
    guard let area = (NSScreen.main ?? NSScreen.screens.first)?.visibleFrame else { return }
    let margin = Tok.Floats.screenMargin
    panel.setFrame(
      NSRect(
        x: area.maxX - size.width - margin - Tok.Spacing.sm, y: area.maxY - size.height - margin, width: size.width,
        height: size.height),
      display: true)
    panel.orderFrontRegardless()
  }

  private static func detail(_ item: CaptureItem) -> String {
    var parts: [String] = []
    if let ms = item.durationMs, ms > 0 { parts.append(RecordingController.format(ms: ms)) }
    if item.widthPx > 0 { parts.append("\(item.widthPx) \u{00D7} \(item.heightPx)") }
    if let created = item.createdUnixMs {
      let date = Date(timeIntervalSince1970: TimeInterval(created) / 1000)
      parts.append(date.formatted(date: .abbreviated, time: .shortened))
    }
    return parts.joined(separator: "  \u{00B7}  ")
  }

  private func answer(open: Bool) {
    guard let item = queue.first else { return }
    queue.removeFirst()
    Task {
      if open, (item.durationMs ?? 0) > 0 {
        // Open is the video editor since wave 20261130221546 (decision 12).
        do {
          try await client.send(.uiRequest, UiRequest(action: "editor.open", args: UiArgs(id: item.id)))
        } catch {
          NSLog("showoff: ui.request editor.open %@ failed: %@", item.id, String(describing: error))
        }
      }
      do {
        let _: CaptureItem = try await client.call(.libraryAckRecovered, ItemId(id: item.id))
      } catch {
        NSLog("showoff: library.ack_recovered %@ failed: %@", item.id, String(describing: error))
      }
    }
    showNext()
  }
}

@MainActor
final class RecoveredModel: ObservableObject {
  @Published var title = ""
  @Published var detail = ""
  @Published var image: NSImage?
  /// Nothing decodable was left: kept in the library, but not playable.
  @Published var empty = false
  /// How many more are waiting.
  @Published var more = 0
  var open: () -> Void = {}
  var dismiss: () -> Void = {}
}

struct RecoveredView: View {
  /// The notice and its picture: a fixed card of text and two buttons.
  static let size = CGSize(width: 340, height: 118)
  static let picture = CGSize(width: 112, height: 70)

  @ObservedObject var model: RecoveredModel

  var body: some View {
    HStack(alignment: .top, spacing: Tok.Spacing.md) {
      ZStack {
        RoundedRectangle(cornerRadius: Tok.Radius.xs).fill(Tok.Colors.floatFill.color)
        if let image = model.image {
          Image(nsImage: image).resizable().aspectRatio(contentMode: .fit)
        } else {
          IconView(.clip, size: Tok.Floats.icon).foregroundColor(Tok.Colors.floatSecondary.color)
        }
      }
      .frame(width: Self.picture.width, height: Self.picture.height)
      .clipShape(RoundedRectangle(cornerRadius: Tok.Radius.xs))
      VStack(alignment: .leading, spacing: Tok.Spacing.xs) {
        HStack {
          Text("Recording recovered").font(Tok.Typography.control.font(weight: .semibold))
          Spacer(minLength: Tok.Spacing.xs)
          if model.more > 0 {
            Text("+\(model.more) more").font(Tok.Typography.micro.font()).foregroundColor(Tok.Colors.floatSecondary.color)
          }
        }
        Text(
          model.empty
            ? "ShowOff quit before a recording was saved, and nothing in it could be played back. It is kept in the library."
            : "ShowOff quit before this recording finished. It was saved up to the last moment."
        )
        .font(Tok.Typography.caption.font()).foregroundColor(Tok.Colors.floatSecondary.color)
        .fixedSize(horizontal: false, vertical: true)
        Text(model.detail)
          .font(Tok.Typography.micro.digitsFont(weight: .regular)).foregroundColor(Tok.Colors.floatSecondary.color)
          .lineLimit(1)
        Spacer(minLength: 0)
        HStack(spacing: Tok.Spacing.sm) {
          Spacer()
          Button("Dismiss", action: model.dismiss)
          Button(model.empty ? "OK" : "Open", action: model.empty ? model.dismiss : model.open)
            .keyboardShortcut(.defaultAction)
        }
        .controlSize(.small)
      }
    }
    .padding(Tok.Spacing.md)
    .frame(width: Self.size.width, height: Self.size.height, alignment: .topLeading)
    .modifier(FloatPanelBacking())
  }
}

/// Floating, non-activating, never key: like the corner thumbnail.
final class NoticePanel: NSPanel {
  override var canBecomeKey: Bool { false }
  override var canBecomeMain: Bool { false }

  init() {
    super.init(
      contentRect: NSRect(origin: .zero, size: RecoveredView.size), styleMask: [.borderless, .nonactivatingPanel],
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
