import Cocoa
import FlutterMacOS

/// ShowOff is an agent app: it launches with no window and no Dock icon, and
/// keeps running when the last window closes, because captures start from a
/// global shortcut or the status item (spec section 4.4).
///
/// There is no runner window. Flutter's multi-window API creates every window
/// from Dart (`lib/app/window/`), so the engine is started bare here.
///
/// Launch order: the core library is loaded and `so_core_init` called first,
/// then the native UI (status item, overlay panels, thumbnail) attaches to
/// the core, then the Flutter engine starts and Dart attaches to the same
/// core as a second sink.
@main
class AppDelegate: FlutterAppDelegate {
  private var engine: FlutterEngine!
  private var appChannel: AppChannel?
  private var native: NativeApp?
  private var textureChannel: TextureChannel?
  private var filesChannel: FilesChannel?
  private var pickChannel: PickChannel?
  private var textureSelfTest: TextureSelfTest?

  override func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
    return false
  }

  override func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool {
    return true
  }

  override func applicationDidFinishLaunching(_ notification: Notification) {
    MainActor.assumeIsolated {
      do {
        let library = try CoreLibrary.load()
        NSLog(
          "showoff: core ABI %d from %@ (so_core_init %@, so_surface_take %@, so_set_surface_presenter %@)",
          library.abiVersion(), library.path, library.coreInit == nil ? "absent" : "present",
          library.surfaceTake == nil ? "absent" : "present", library.setSurfacePresenter == nil ? "absent" : "present")
        // The editor's frame presenter: before or after `so_core_init` is
        // the same to the core; done first so it is in place whatever fails.
        TextureChannel.registerPresenter(with: library)
        native = try NativeApp(library: library)
      } catch {
        // Without the core there is nothing the native UI can do. Flutter
        // still starts and reports its own failure to load the library.
        NSLog("showoff: native UI not started: %@", String(describing: error))
      }
    }

    installModifierFlagRepair()
    engine = FlutterEngine(name: "showoff", project: nil)
    RegisterGeneratedPlugins(registry: engine)
    let registrar = engine.registrar(forPlugin: "ShowOffApp")
    MainActor.assumeIsolated {
      appChannel = AppChannel(messenger: registrar.messenger)
      appChannel?.show = native?.show
      appChannel?.permission = native?.permission
      // Pick mode for show scenes (wave 20261201054417).
      let pick = PickChannel(messenger: registrar.messenger)
      pick.native = native
      pickChannel = pick
      textureChannel = TextureChannel(messenger: registrar.messenger, registry: registrar.textures)
      // Drops on Flutter windows and the import panel (wave 20261201002821).
      let files = FilesChannel(messenger: registrar.messenger)
      files.client = native?.client
      native?.onImportPick = { [weak files] openIn in files?.pick(openIn: openIn) }
      filesChannel = files
    }
    engine.run(withEntrypoint: nil)
    if let spec = ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_OPEN"], !spec.isEmpty {
      // DEBUG HOOK (decision 10): once Dart listens, so the request is seen.
      MainActor.assumeIsolated {
        filesChannel?.whenDartListens(timeout: 10) { [weak self] in
          MainActor.assumeIsolated { self?.native?.sendDebugOpen(spec) }
        }
      }
    }
    if let seconds = ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_PRESENT"].flatMap(Double.init) {
      // DEBUG SELF-TEST: see AppChannel.runPresentSelfTest. Quits when done.
      MainActor.assumeIsolated { appChannel?.runPresentSelfTest(after: seconds) }
    }
    if let mode = ProcessInfo.processInfo.environment["SHOWOFF_DEBUG_TEXTURE"], !mode.isEmpty {
      // DEBUG SELF-TEST: see TextureSelfTest.swift. Quits the app when done.
      MainActor.assumeIsolated {
        if let textureChannel {
          textureSelfTest = TextureSelfTest(channel: textureChannel, client: native?.client, mode: mode)
          textureSelfTest?.start()
        }
      }
    }
  }

  /// Flutter's macOS embedder takes the state of Command, Shift, Control and
  /// Option from the device-dependent bits of an event's flags (left Command
  /// is 0x08, and so on), which a keyboard always sets. A key event posted by
  /// another program with only the generic flag (`CGEventFlags.maskCommand`,
  /// as automation and accessibility tools do) carries none of them, so
  /// Flutter saw a bare "S" for a posted ⌘S and no Dart shortcut fired, while
  /// AppKit's menus, which read the generic flag, worked. This adds the left
  /// device bit to such events before anything is dispatched. Events from a
  /// keyboard already have the bits and pass through untouched.
  /// (Added by wave 20261130153507 package -6; see its notes.)
  private func installModifierFlagRepair() {
    let pairs: [(NSEvent.ModifierFlags, UInt, UInt)] = [
      (.control, 0x01, 0x2000), (.shift, 0x02, 0x04), (.command, 0x08, 0x10), (.option, 0x20, 0x40),
    ]
    NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp, .flagsChanged]) { event in
      var raw = event.modifierFlags.rawValue
      for (generic, left, right) in pairs where event.modifierFlags.contains(generic) && raw & (left | right) == 0 {
        raw |= left
      }
      guard raw != event.modifierFlags.rawValue, let copy = event.cgEvent?.copy() else { return event }
      copy.flags = CGEventFlags(rawValue: UInt64(raw))
      return NSEvent(cgEvent: copy) ?? event
    }
  }

  override func applicationWillTerminate(_ notification: Notification) {
    MainActor.assumeIsolated { native?.stop() }
  }
}
