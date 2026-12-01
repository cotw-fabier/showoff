import AppKit

/// Permissions, asked for lazily (spec section 3): a plain explanation, then
/// the system prompt, then where to go if it was refused.
///
/// - Screen Recording: before the first capture (M1).
/// - Microphone: the first time the microphone is turned on (wave
///   20261130195709, decision 5).
/// - Input Monitoring: before the first recording with clicks or keys in its
///   input track (decision 6). Refusing it is not an error: the recording
///   goes on with the cursor only, and ShowOff does not ask again.
///
/// The state itself is the core's (`permission.status`); this holds the last
/// answer only so the hotkey path does not wait for a round trip.
@MainActor
final class PermissionFlow {
  enum Kind: String {
    case screenRecording = "screen_recording"
    case microphone
    case inputMonitoring = "input_monitoring"
  }

  private let client: CoreClient
  /// "granted", "denied" or "unknown" per kind; absent until the core has
  /// answered, or when this build of the core cannot say.
  private var cache: [Kind: String] = [:]
  private var running = false
  private var askedInputMonitoring = false

  init(client: CoreClient) {
    self.client = client
  }

  /// Screen Recording's last answer.
  var cached: String? { cache[.screenRecording] }

  func status(_ kind: Kind) -> String? { cache[kind] }

  /// True when a capture is known not to work without asking first. Not
  /// knowing is not blocking: the capture is tried, and `capture.failed`
  /// with `permission_denied` leads back here.
  var blocksCapture: Bool { cached == "denied" || cached == "unknown" }

  func markGranted() { cache[.screenRecording] = "granted" }
  func markDenied() { cache[.screenRecording] = "denied" }

  func refresh() async {
    if let reply: PermissionReply = try? await client.call(.permissionStatus) {
      store(reply)
    }
  }

  private func store(_ reply: PermissionReply) {
    cache[.screenRecording] = reply.screenRecording
    if let mic = reply.microphone { cache[.microphone] = mic }
    if let input = reply.inputMonitoring { cache[.inputMonitoring] = input }
  }

  /// Screen Recording: explain, ask, and guide. Returns true if capture may
  /// go ahead now.
  func run() async -> Bool {
    await ask(.screenRecording, guideWhenDenied: true)
  }

  /// Microphone, before turning it on. Returns true if it may be used.
  /// Asks when the answer is unknown, and shows where to allow it when it
  /// was refused before (the user asked for the microphone just now).
  func ensureMicrophone() async -> Bool {
    await ask(.microphone, guideWhenDenied: true)
  }

  /// Input Monitoring, before a recording with clicks or keys. Asks only
  /// when macOS has never been asked, and once per launch; a refusal is
  /// final until the user changes it in System Settings. The recording goes
  /// ahead either way.
  func askInputMonitoringOnce() async {
    // Once per launch at most: "Not Now" is an answer too, and a core that
    // cannot ask yet keeps reporting "unknown".
    guard !askedInputMonitoring else { return }
    await refresh()
    guard cache[.inputMonitoring] == "unknown" else { return }
    askedInputMonitoring = true
    _ = await ask(.inputMonitoring, guideWhenDenied: false)
  }

  private struct Texts {
    let title: String
    let explanation: String
    let deniedTitle: String
    let guide: String
    let settingsAnchor: String
  }

  private static func texts(_ kind: Kind) -> Texts {
    switch kind {
    case .screenRecording:
      return Texts(
        title: "ShowOff needs permission to record the screen",
        explanation:
          "macOS only lets an app see what is on your screen if you allow it under Screen & System Audio Recording. "
          + "ShowOff uses it to take the screenshots and recordings you ask for, and for nothing else. "
          + "Nothing leaves this Mac.\n\nmacOS will ask you next.",
        deniedTitle: "Screen recording is not allowed yet",
        guide:
          "Open System Settings, go to Privacy & Security, then Screen & System Audio Recording, and turn on ShowOff. "
          + "macOS applies the change the next time ShowOff starts, so quit and reopen it afterwards.",
        settingsAnchor: "Privacy_ScreenCapture")
    case .microphone:
      return Texts(
        title: "ShowOff needs permission to use the microphone",
        explanation:
          "To record your voice with the screen, macOS asks you to allow ShowOff to use the microphone. "
          + "ShowOff listens only while a recording with the microphone turned on is running, and the sound stays "
          + "in the recording on this Mac.\n\nmacOS will ask you next.",
        deniedTitle: "The microphone is not allowed",
        guide:
          "Open System Settings, go to Privacy & Security, then Microphone, and turn on ShowOff. "
          + "Until then recordings are made without the microphone.",
        settingsAnchor: "Privacy_Microphone")
    case .inputMonitoring:
      return Texts(
        title: "Record clicks with the screen?",
        explanation:
          "ShowOff can note where you click and scroll while recording, so the editor can add click effects and "
          + "zoom in on them later. macOS calls this Input Monitoring and asks you to allow it. "
          + "Key presses are recorded only if you turn on keystroke display in Settings. "
          + "Nothing leaves this Mac.\n\nIf you choose not to allow it, recordings still work and keep the cursor.",
        deniedTitle: "Input Monitoring is not allowed",
        guide:
          "Open System Settings, go to Privacy & Security, then Input Monitoring, and turn on ShowOff. "
          + "macOS may apply the change the next time ShowOff starts.",
        settingsAnchor: "Privacy_ListenEvent")
    }
  }

  /// Explain, ask, and (optionally) guide. Returns true if `kind` is granted.
  private func ask(_ kind: Kind, guideWhenDenied: Bool) async -> Bool {
    guard !running else { return false }
    running = true
    // The alerts activate ShowOff. Hand the keyboard back to the app that had
    // it, so it is active again (and draws active) when the overlay opens or
    // the recording starts.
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
    if cache[kind] == "granted" { return true }
    // A core that cannot say (no such key in `permission.status`) decides
    // for itself; asking here would only guess.
    if cache[kind] == nil, kind != .screenRecording { return true }
    let text = Self.texts(kind)

    // A refused microphone or Input Monitoring cannot be asked again (macOS
    // shows no prompt), so it goes straight to the guide. Screen Recording
    // keeps M1's order: the core may report "denied" for never asked.
    if cache[kind] != "denied" || kind == .screenRecording {
      NSApp.activate(ignoringOtherApps: true)
      let explain = NSAlert()
      explain.messageText = text.title
      explain.informativeText = text.explanation
      explain.addButton(withTitle: "Continue")
      explain.addButton(withTitle: "Not Now")
      guard explain.runModal() == .alertFirstButtonReturn else { return false }

      do {
        let reply: PermissionReply = try await client.call(.permissionRequest, PermissionRequest(kind: kind.rawValue))
        store(reply)
      } catch let error as CoreError where error.isUnsupported && kind != .screenRecording {
        // This build of the core cannot ask (wave 20261130195709 phase A).
        // Not a refusal: let the recording go ahead and the core decide.
        NSLog("showoff: permission.request %@: %@", kind.rawValue, error.description)
        return true
      } catch {
        NSLog("showoff: permission.request %@ failed: %@", kind.rawValue, String(describing: error))
      }
      if cache[kind] == "granted" { return true }
    }
    guard guideWhenDenied else { return false }

    NSApp.activate(ignoringOtherApps: true)
    let guide = NSAlert()
    guide.messageText = text.deniedTitle
    guide.informativeText = text.guide
    guide.addButton(withTitle: "Open System Settings")
    guide.addButton(withTitle: "Cancel")
    if guide.runModal() == .alertFirstButtonReturn,
      let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(text.settingsAnchor)")
    {
      NSWorkspace.shared.open(url)
    }
    return false
  }
}
