import AppKit
import SwiftUI

// MARK: Recording HUD (SwiftUI in a floating non-activating panel)

struct HUDView: View {
    let start: Date
    let onStop: () -> Void

    var body: some View {
        let content = HStack(spacing: 10) {
            Circle().fill(.red).frame(width: 9, height: 9)
            TimelineView(.periodic(from: start, by: 1)) { ctx in
                let s = Int(ctx.date.timeIntervalSince(start))
                Text(String(format: "%02d:%02d", s / 60, s % 60)).monospacedDigit()
            }
            Button(action: onStop) { Image(systemName: "stop.fill") }
                .buttonStyle(.plain)
                .help("Stop recording")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 8)
        if #available(macOS 26.0, *) {
            content.glassEffect(.regular, in: .capsule)
        } else {
            content.background(.ultraThinMaterial, in: Capsule())
        }
    }
}

final class HUDPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
}

func makeHUD(onStop: @escaping () -> Void) -> NSPanel {
    let host = NSHostingView(rootView: HUDView(start: Date(), onStop: onStop))
    let size = host.fittingSize
    let screen = NSScreen.main ?? NSScreen.screens[0]
    let origin = CGPoint(x: screen.frame.midX - size.width / 2, y: screen.visibleFrame.maxY - size.height - 12)
    let p = HUDPanel(contentRect: NSRect(origin: origin, size: size), styleMask: [.borderless, .nonactivatingPanel],
                     backing: .buffered, defer: false)
    p.isOpaque = false
    p.backgroundColor = .clear
    p.hasShadow = true
    p.isFloatingPanel = true // before level: it resets level to .floating
    p.level = NSWindow.Level(rawValue: overlayLevel.rawValue + 1) // above the overlay
    p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
    p.hidesOnDeactivate = false
    p.isReleasedWhenClosed = false
    p.isMovableByWindowBackground = true
    p.animationBehavior = .none
    p.contentView = host
    return p
}

// MARK: Status item

final class StatusController: NSObject {
    let item: NSStatusItem
    var onCapture: (() -> Void)?

    override init() {
        item = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        super.init()
        item.button?.image = NSImage(systemSymbolName: "record.circle", accessibilityDescription: "ShowOff overlay spike")
        let m = NSMenu()
        m.addItem(withTitle: "Capture region", action: #selector(capture), keyEquivalent: "").target = self
        m.addItem(withTitle: "Start recording", action: #selector(noop), keyEquivalent: "").target = self
        m.addItem(.separator())
        m.addItem(withTitle: "Quit spike", action: #selector(quit), keyEquivalent: "q").target = self
        item.menu = m
    }

    @objc func capture() { onCapture?() }
    @objc func noop() {}
    @objc func quit() { exit(0) }

    var describe: String {
        guard let w = item.button?.window else { return "no button window" }
        return "statusItem window frame=\(w.frame) visible=\(w.isVisible) occlusionVisible=\(w.occlusionState.contains(.visible)) level=\(w.level.rawValue) screen=\(w.screen?.localizedName ?? "nil")"
    }
}

// MARK: Victim: a regular app with a focused text field, to observe what the
// overlay does to the frontmost app's key window state.

final class Victim: NSObject, NSApplicationDelegate, NSWindowDelegate, NSTextFieldDelegate {
    var window: NSWindow!
    var field: NSTextField!
    let fullscreen: Bool
    let seconds: Double

    init(fullscreen: Bool, seconds: Double) {
        self.fullscreen = fullscreen
        self.seconds = seconds
    }

    func applicationDidFinishLaunching(_ n: Notification) {
        let screen = NSScreen.main ?? NSScreen.screens[0]
        let r = NSRect(x: screen.frame.midX - 260, y: screen.frame.midY - 100, width: 520, height: 200)
        window = NSWindow(contentRect: r, styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.title = "overlay spike: victim (closes itself)"
        window.collectionBehavior = [.fullScreenPrimary]
        window.delegate = self
        field = NSTextField(frame: NSRect(x: 20, y: 80, width: 480, height: 28))
        field.placeholderString = "typed keys land here if the overlay does not take them"
        field.delegate = self
        window.contentView?.addSubview(field)
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
        window.makeFirstResponder(field)
        if fullscreen {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { self.window.toggleFullScreen(nil) }
        }
        Timer.scheduledTimer(withTimeInterval: 0.5, repeats: true) { _ in self.state("tick") }
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) {
            self.state("exit")
            exit(0)
        }
        state("launched")
    }

    func state(_ what: String) {
        let fr = window.firstResponder.map { String(describing: type(of: $0)) } ?? "nil"
        log("victim \(what): appActive=\(NSApp.isActive) key=\(window.isKeyWindow) main=\(window.isMainWindow) firstResponder=\(fr) fullscreen=\(window.styleMask.contains(.fullScreen)) onActiveSpace=\(window.isOnActiveSpace) text=\"\(field.stringValue)\"")
    }

    func applicationDidBecomeActive(_ n: Notification) { log("victim EVENT appDidBecomeActive") }
    func applicationDidResignActive(_ n: Notification) { log("victim EVENT appDidResignActive") }
    func windowDidBecomeKey(_ n: Notification) { log("victim EVENT windowDidBecomeKey") }
    func windowDidResignKey(_ n: Notification) { log("victim EVENT windowDidResignKey") }
    func windowDidBecomeMain(_ n: Notification) { log("victim EVENT windowDidBecomeMain") }
    func windowDidResignMain(_ n: Notification) { log("victim EVENT windowDidResignMain") }
    func windowDidEnterFullScreen(_ n: Notification) { log("victim EVENT windowDidEnterFullScreen") }
    func controlTextDidChange(_ n: Notification) { log("victim EVENT textDidChange text=\"\(field.stringValue)\"") }
}
