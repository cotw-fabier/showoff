import AppKit
import ScreenCaptureKit
import QuartzCore

enum Mode: String { case orderout, alpha0, cold }

var overlayLevel: NSWindow.Level = .screenSaver

func parseLevel(_ s: String?) -> NSWindow.Level {
    switch s {
    case "popup": return .popUpMenu
    case "status": return .statusBar
    case "mainmenu+1": return NSWindow.Level(rawValue: NSWindow.Level.mainMenu.rawValue + 1)
    case "shielding": return NSWindow.Level(rawValue: Int(CGShieldingWindowLevel()))
    default: return .screenSaver
    }
}

final class OverlayPanel: NSPanel {
    // A borderless window refuses key status unless this is overridden.
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
}

/// Measurement harness only. MTLDrawable.presentedTime was tried first and
/// always reports 0 for a composited (windowed) CAMetalLayer on macOS 26.3, so
/// the ground truth is the compositor's own output instead: a tiny
/// ScreenCaptureKit stream per display watching a 32x32 pt corner where the
/// overlay draws an opaque magenta patch. The first frame that contains the
/// patch carries SCStreamFrameInfo.displayTime, the mach time at which the
/// WindowServer displayed that frame.
final class CaptureProbe: NSObject, SCStreamOutput, SCStreamDelegate {
    private var stream: SCStream?
    private let q = DispatchQueue(label: "probe", qos: .userInteractive)
    /// (displayTime, frame received time, overlay patch present) on the main queue.
    var onFrame: ((Double, Double, Bool) -> Void)?
    var frames = 0

    func start(display: SCDisplay, heightPts: CGFloat) async throws {
        let cfg = SCStreamConfiguration()
        cfg.sourceRect = CGRect(x: 0, y: heightPts - 32, width: 32, height: 32)
        cfg.width = 32
        cfg.height = 32
        cfg.pixelFormat = kCVPixelFormatType_32BGRA
        cfg.colorSpaceName = CGColorSpace.sRGB
        cfg.minimumFrameInterval = CMTime(value: 1, timescale: 240)
        cfg.queueDepth = 8
        cfg.showsCursor = false
        let st = SCStream(filter: SCContentFilter(display: display, excludingWindows: []), configuration: cfg, delegate: self)
        try st.addStreamOutput(self, type: .screen, sampleHandlerQueue: q)
        try await st.startCapture()
        stream = st
    }

    func stop() { stream?.stopCapture { _ in } }

    /// Every sample buffer since the last show(), for diagnosing probe misses:
    /// (received, displayTime, SCFrameStatus raw, patch present).
    var frameLog: [(Double, Double, Int, Bool)] = []

    func stream(_ stream: SCStream, didOutputSampleBuffer sb: CMSampleBuffer, of type: SCStreamOutputType) {
        let recv = nowS()
        guard type == .screen,
              let att = CMSampleBufferGetSampleAttachmentsArray(sb, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let a = att.first, let raw = a[.status] as? Int else { return }
        let dt = (a[.displayTime] as? UInt64).map(machToSeconds) ?? 0
        var present = false
        let complete = SCFrameStatus(rawValue: raw) == .complete
        if complete, let pb = sb.imageBuffer {
            CVPixelBufferLockBaseAddress(pb, .readOnly)
            if let base = CVPixelBufferGetBaseAddress(pb) {
                let w = CVPixelBufferGetWidth(pb), h = CVPixelBufferGetHeight(pb), bpr = CVPixelBufferGetBytesPerRow(pb)
                let x = w * 12 / 32, y = h * 20 / 32
                let px = base.advanced(by: y * bpr + x * 4).assumingMemoryBound(to: UInt8.self)
                present = px[2] > 170 && px[1] < 90 && px[0] > 170 // BGRA: magenta
            }
            CVPixelBufferUnlockBaseAddress(pb, .readOnly)
        }
        DispatchQueue.main.async {
            self.frames += 1
            self.frameLog.append((recv, dt, raw, present))
            if complete { self.onFrame?(dt, recv, present) }
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        fputs("capture probe stopped: \(error)\n", stderr)
    }
}

/// Representative overlay content: dim layer with a punched-out selection,
/// crosshair, selection border, pixel-size readout, hint text.
final class OverlayView: NSView {
    private let dim = CAShapeLayer()
    private let hLine = CALayer()
    private let vLine = CALayer()
    private let border = CAShapeLayer()
    private let readout = CATextLayer()
    private let hint = CATextLayer()
    private let patch = CALayer()
    var onKey: ((NSEvent) -> Void)?
    private var dragStart: CGPoint?
    private(set) var selection: CGRect?
    private var scale: CGFloat = 2
    var modeLabel = "region" { didSet { updateHint() } }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    init(frame: NSRect, scale: CGFloat, probePatch: Bool, testPatch: Bool) {
        super.init(frame: frame)
        self.scale = scale
        let root = CALayer()
        layer = root
        wantsLayer = true
        root.contentsScale = scale

        dim.fillColor = NSColor.black.withAlphaComponent(0.35).cgColor
        dim.fillRule = .evenOdd
        dim.frame = bounds
        root.addSublayer(dim)

        for l in [hLine, vLine] {
            l.backgroundColor = NSColor.white.withAlphaComponent(0.9).cgColor
            root.addSublayer(l)
        }
        border.fillColor = nil
        border.strokeColor = NSColor.systemBlue.cgColor
        border.lineWidth = 1.5
        border.lineDashPattern = [6, 4]
        border.frame = bounds
        root.addSublayer(border)

        for t in [readout, hint] {
            t.contentsScale = scale
            t.fontSize = 12
            t.font = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .medium)
            t.foregroundColor = NSColor.white.cgColor
            t.backgroundColor = NSColor.black.withAlphaComponent(0.7).cgColor
            t.cornerRadius = 4
            t.alignmentMode = .center
            root.addSublayer(t)
        }
        hint.frame = CGRect(x: bounds.midX - 230, y: bounds.maxY - 80, width: 460, height: 18)
        updateHint()

        if testPatch {
            patch.backgroundColor = CGColor(red: 1, green: 0, blue: 1, alpha: 1)
            patch.frame = CGRect(x: bounds.midX - 100, y: bounds.midY - 100, width: 200, height: 200)
            root.addSublayer(patch)
        }
        if probePatch {
            let pp = CALayer()
            pp.backgroundColor = CGColor(red: 1, green: 0, blue: 1, alpha: 1)
            pp.frame = CGRect(x: 0, y: 0, width: 24, height: 24)
            root.addSublayer(pp)
        }
        addTrackingArea(NSTrackingArea(rect: .zero,
                                       options: [.mouseMoved, .activeAlways, .inVisibleRect, .mouseEnteredAndExited],
                                       owner: self, userInfo: nil))
        setSelection(nil)
        setCrosshair(CGPoint(x: bounds.midX, y: bounds.midY), visible: false)
    }

    required init?(coder: NSCoder) { fatalError() }

    private func updateHint() {
        hint.string = "mode: \(modeLabel)   drag to select   R/W/D switch mode   Esc cancel"
    }

    /// Called on show, before ordering in, so the first frame is correct.
    func prepare(mouseOnScreen: CGPoint) {
        guard let w = window else { return }
        let inWindow = w.convertPoint(fromScreen: mouseOnScreen)
        let p = convert(inWindow, from: nil)
        setSelection(nil)
        setCrosshair(p, visible: bounds.contains(p))
    }

    private func setCrosshair(_ p: CGPoint, visible: Bool) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        hLine.isHidden = !visible
        vLine.isHidden = !visible
        hLine.frame = CGRect(x: 0, y: p.y, width: bounds.width, height: 1)
        vLine.frame = CGRect(x: p.x, y: 0, width: 1, height: bounds.height)
        CATransaction.commit()
    }

    private func setSelection(_ r: CGRect?) {
        selection = r
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let path = CGMutablePath()
        path.addRect(bounds)
        if let r, r.width > 0, r.height > 0 {
            path.addRect(r)
            border.path = CGPath(rect: r, transform: nil)
            readout.isHidden = false
            readout.string = "\(Int((r.width * scale).rounded())) x \(Int((r.height * scale).rounded())) px"
            readout.frame = CGRect(x: r.minX, y: max(2, r.minY - 22), width: 130, height: 18)
        } else {
            border.path = nil
            readout.isHidden = true
        }
        dim.path = path
        CATransaction.commit()
    }

    override func resetCursorRects() { addCursorRect(bounds, cursor: .crosshair) }
    override func mouseMoved(with e: NSEvent) { setCrosshair(convert(e.locationInWindow, from: nil), visible: true) }
    override func mouseExited(with e: NSEvent) { setCrosshair(.zero, visible: false) }
    override func mouseDown(with e: NSEvent) {
        dragStart = convert(e.locationInWindow, from: nil)
        setSelection(nil)
    }
    override func mouseDragged(with e: NSEvent) {
        guard let s = dragStart else { return }
        let p = convert(e.locationInWindow, from: nil)
        setCrosshair(p, visible: true)
        setSelection(CGRect(x: min(s.x, p.x), y: min(s.y, p.y), width: abs(p.x - s.x), height: abs(p.y - s.y)))
    }
    override func mouseUp(with e: NSEvent) { dragStart = nil }
    override func keyDown(with e: NSEvent) {
        if let onKey { onKey(e) } else { super.keyDown(with: e) }
    }
}

func makeOverlayPanel(screen: NSScreen, probePatch: Bool, testPatch: Bool) -> (OverlayPanel, OverlayView) {
    let p = OverlayPanel(contentRect: screen.frame, styleMask: [.borderless, .nonactivatingPanel],
                         backing: .buffered, defer: false)
    p.isOpaque = false
    p.backgroundColor = .clear
    p.hasShadow = false
    // Order matters: isFloatingPanel = true resets level to .floating (3), which
    // is below the Dock (20) and the menu bar (24). Set the level after it.
    p.isFloatingPanel = true
    p.level = overlayLevel
    p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
    p.hidesOnDeactivate = false
    p.becomesKeyOnlyIfNeeded = false
    p.isReleasedWhenClosed = false
    p.animationBehavior = .none
    p.isMovable = false
    p.acceptsMouseMovedEvents = true
    let v = OverlayView(frame: NSRect(origin: .zero, size: screen.frame.size), scale: screen.backingScaleFactor,
                        probePatch: probePatch, testPatch: testPatch)
    p.contentView = v
    p.setFrame(screen.frame, display: false)
    p.initialFirstResponder = v
    return (p, v)
}

/// One per screen.
final class Slot: NSObject {
    let screen: NSScreen
    let name: String
    var panel: OverlayPanel?
    var view: OverlayView?
    var link: CADisplayLink?
    var lastVsync = 0.0
    var period = 0.0
    // per-show stamps (absolute, mach seconds)
    var tOrder: Double?
    var tOccl: Double?
    var tPresented: Double? // displayTime of the first compositor frame containing the overlay
    var tFrameRecv: Double? // when our process received that frame
    var tShowStart = 0.0
    var probe: CaptureProbe?
    var scDisplay: SCDisplay?

    /// Independent one-shot capture of the probe corner: is the patch on screen now?
    func verifyPatchNow(_ done: @escaping (String) -> Void) {
        guard let d = scDisplay else { done("no display"); return }
        let cfg = SCStreamConfiguration()
        cfg.sourceRect = CGRect(x: 0, y: screen.frame.height - 32, width: 32, height: 32)
        cfg.width = 32
        cfg.height = 32
        cfg.showsCursor = false
        SCScreenshotManager.captureImage(contentFilter: SCContentFilter(display: d, excludingWindows: []), configuration: cfg) { img, err in
            var r = "error \(String(describing: err))"
            if let img {
                var px = [UInt8](repeating: 0, count: 4)
                let ctx = CGContext(data: &px, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                                    space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
                ctx.draw(img, in: CGRect(x: -12, y: -(CGFloat(img.height) - 21), width: CGFloat(img.width), height: CGFloat(img.height)))
                r = "rgb=(\(px[0]),\(px[1]),\(px[2])) patch \(px[0] > 170 && px[1] < 90 && px[2] > 170 ? "PRESENT" : "ABSENT")"
            }
            DispatchQueue.main.async { done(r) }
        }
    }

    init(screen: NSScreen) {
        self.screen = screen
        name = screenName(screen)
    }

    func startLink() {
        let l = screen.displayLink(target: self, selector: #selector(tick(_:)))
        l.add(to: .main, forMode: .common)
        link = l
    }

    @objc func tick(_ l: CADisplayLink) {
        lastVsync = l.timestamp
        period = l.targetTimestamp - l.timestamp
    }

    /// First vsync at or after t, extrapolated from the display link phase.
    func nextVsync(after t: Double) -> Double? {
        guard period > 0 else { return nil }
        return lastVsync + ((t - lastVsync) / period).rounded(.up) * period
    }
}

final class OverlayController {
    let mode: Mode
    let slots: [Slot]
    let useProbe: Bool
    private(set) var probesRunning = false
    let testPatch: Bool
    var makeKey = true
    private(set) var shown = false
    var onKey: ((NSEvent) -> Void)?
    var onStamp: (() -> Void)?
    private var serial = 0

    init(mode: Mode, probe: Bool, testPatch: Bool = false) {
        self.mode = mode
        self.testPatch = testPatch
        useProbe = probe
        slots = NSScreen.screens.map(Slot.init)
        NotificationCenter.default.addObserver(forName: NSWindow.didChangeOcclusionStateNotification,
                                               object: nil, queue: nil) { [weak self] n in
            guard let self, let w = n.object as? NSWindow, w.occlusionState.contains(.visible) else { return }
            for s in self.slots where s.panel === w && s.tOccl == nil && self.shown {
                s.tOccl = nowS()
                self.onStamp?()
            }
        }
    }

    private func build(_ s: Slot) {
        let (p, v) = makeOverlayPanel(screen: s.screen, probePatch: useProbe, testPatch: testPatch)
        v.onKey = { [weak self] e in self?.onKey?(e) }
        s.panel = p
        s.view = v
    }

    /// Pre-create for the two warm modes. prewarm: force one layout + CA commit
    /// of the hidden panels so the first real show has nothing left to build.
    func precreate(prewarm: Bool) {
        guard mode != .cold else { return }
        for s in slots {
            build(s)
            if mode == .alpha0 {
                s.panel!.alphaValue = 0
                s.panel!.ignoresMouseEvents = true
                s.panel!.orderFrontRegardless()
            } else if prewarm {
                // Put the panel through one real order-in at alpha 0 so AppKit and the
                // WindowServer have done their first-time work before the first hotkey.
                let p = s.panel!
                p.alphaValue = 0
                p.ignoresMouseEvents = true
                p.orderFrontRegardless()
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
                    p.orderOut(nil)
                    p.alphaValue = 1
                    p.ignoresMouseEvents = false
                }
            }
        }
        CATransaction.flush()
    }

    /// Shows every panel. Returns the time CATransaction.flush() returned,
    /// i.e. the layer tree has been handed to the render server.
    @discardableResult
    func show() -> Double {
        serial += 1
        shown = true
        let mouse = NSEvent.mouseLocation
        for s in slots {
            s.tOrder = nil; s.tOccl = nil; s.tPresented = nil; s.tFrameRecv = nil
            s.tShowStart = nowS()
            s.probe?.frameLog.removeAll()
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for s in slots {
            if mode == .cold { build(s) }
            guard let p = s.panel, let v = s.view else { continue }
            v.prepare(mouseOnScreen: mouse)
            if mode == .alpha0 {
                p.alphaValue = 1
                p.ignoresMouseEvents = false
            } else {
                p.orderFrontRegardless()
            }
            s.tOrder = nowS()
        }
        CATransaction.commit()
        if makeKey {
            let target = slots.first { NSMouseInRect(mouse, $0.screen.frame, false) } ?? slots.first
            target?.panel?.makeKey()
            if let v = target?.view { target?.panel?.makeFirstResponder(v) }
        }
        CATransaction.flush()
        return nowS()
    }

    func hide() {
        shown = false
        serial += 1
        for s in slots {
            guard let p = s.panel else { continue }
            switch mode {
            case .orderout:
                p.orderOut(nil)
            case .alpha0:
                p.alphaValue = 0
                p.ignoresMouseEvents = true
            case .cold:
                p.orderOut(nil)
                p.close()
                s.panel = nil
                s.view = nil
            }
        }
        CATransaction.flush()
    }

    /// Starts one capture probe per display; `done` runs on main when all deliver frames.
    func startProbes(done: @escaping (Bool) -> Void) {
        guard useProbe, CGPreflightScreenCaptureAccess() else { done(false); return }
        Task { @MainActor in
            do {
                let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
                for s in self.slots {
                    let id = s.screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID
                    guard let d = content.displays.first(where: { $0.displayID == id }) else { continue }
                    let p = CaptureProbe()
                    p.onFrame = { [weak self, weak s] dt, recv, present in
                        guard let self, let s, self.shown, present, s.tPresented == nil, dt > s.tShowStart else { return }
                        s.tPresented = dt
                        s.tFrameRecv = recv
                        self.onStamp?()
                    }
                    s.scDisplay = d
                    try await p.start(display: d, heightPts: s.screen.frame.height)
                    s.probe = p
                }
                self.probesRunning = self.slots.allSatisfy { $0.probe != nil }
                done(self.probesRunning)
            } catch {
                fputs("capture probe failed: \(error)\n", stderr)
                done(false)
            }
        }
    }

    /// Always leaves nothing on screen and nothing key.
    func teardown() {
        for s in slots {
            s.probe?.stop()
            s.panel?.orderOut(nil)
            s.link?.invalidate()
        }
        CATransaction.flush()
    }
}
