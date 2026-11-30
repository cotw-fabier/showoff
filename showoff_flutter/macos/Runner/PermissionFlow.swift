import AppKit

/// Screen Recording permission, asked for lazily (spec section 3): a plain
/// explanation, then the system prompt, then where to go if it was refused.
///
/// The state itself is the core's (`permission.status`); this holds the last
/// answer only so the hotkey path does not wait for a round trip.
@MainActor
final class PermissionFlow {
  private let client: CoreClient
  /// "granted", "denied" or "unknown"; nil until the core has answered, or
  /// when this build of the core cannot say.
  private(set) var cached: String?
  private var running = false

  init(client: CoreClient) {
    self.client = client
  }

  /// True when a capture is known not to work without asking first. Not
  /// knowing is not blocking: the capture is tried, and `capture.failed`
  /// with `permission_denied` leads back here.
  var blocksCapture: Bool { cached == "denied" || cached == "unknown" }

  func markGranted() { cached = "granted" }
  func markDenied() { cached = "denied" }

  func refresh() async {
    if let reply: PermissionReply = try? await client.call(.permissionStatus) {
      cached = reply.screenRecording
    }
  }

  /// Explain, ask, and guide. Returns true if capture may go ahead now.
  func run() async -> Bool {
    guard !running else { return false }
    running = true
    // The alerts activate ShowOff. Hand the keyboard back to the app that had
    // it, so it is active again (and draws active) when the overlay opens.
    let previous = NSWorkspace.shared.frontmostApplication
    defer {
      running = false
      if let previous, previous != NSRunningApplication.current, !NSApp.windows.contains(where: {
        $0.isVisible && !($0 is NSPanel) && $0.level == .normal
      }) {
        previous.activate()
      }
    }

    // It may have been granted since the last answer.
    await refresh()
    if cached == "granted" { return true }

    NSApp.activate(ignoringOtherApps: true)
    let explain = NSAlert()
    explain.messageText = "ShowOff needs permission to record the screen"
    explain.informativeText =
      "macOS only lets an app see what is on your screen if you allow it under Screen & System Audio Recording. "
      + "ShowOff uses it to take the screenshots and recordings you ask for, and for nothing else. "
      + "Nothing leaves this Mac.\n\nmacOS will ask you next."
    explain.addButton(withTitle: "Continue")
    explain.addButton(withTitle: "Not Now")
    guard explain.runModal() == .alertFirstButtonReturn else { return false }

    do {
      let reply: PermissionReply = try await client.call(
        .permissionRequest, PermissionRequest(kind: "screen_recording"))
      cached = reply.screenRecording
    } catch {
      NSLog("showoff: permission.request failed: %@", String(describing: error))
    }
    if cached == "granted" { return true }

    NSApp.activate(ignoringOtherApps: true)
    let guide = NSAlert()
    guide.messageText = "Screen recording is not allowed yet"
    guide.informativeText =
      "Open System Settings, go to Privacy & Security, then Screen & System Audio Recording, and turn on ShowOff. "
      + "macOS applies the change the next time ShowOff starts, so quit and reopen it afterwards."
    guide.addButton(withTitle: "Open System Settings")
    guide.addButton(withTitle: "Cancel")
    if guide.runModal() == .alertFirstButtonReturn,
      let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture")
    {
      NSWorkspace.shared.open(url)
    }
    return false
  }
}
