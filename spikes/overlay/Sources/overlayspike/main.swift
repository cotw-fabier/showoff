import AppKit
import Carbon.HIToolbox
import ScreenCaptureKit

setvbuf(stdout, nil, _IOLBF, 0)
let args = Args()
let app = NSApplication.shared

// Strong references for the life of the process.
var gCtl: OverlayController?
var gBench: BenchRunner?
var gHUD: NSPanel?
var gStatus: StatusController?
var gVictim: Victim?
var gKeep: [Any] = []

let benchKeyCode = keyCodes[args.opt("key") ?? "f13"] ?? kVK_F13
let hotKeyFlags: CGEventFlags = [.maskControl, .maskAlternate, .maskCommand]

func addExtras() {
    if args.flag("hud") {
        gHUD = makeHUD(onStop: { log("HUD stop clicked") })
        gHUD?.orderFrontRegardless()
    }
    if args.flag("status") { gStatus = StatusController() }
}

// MARK: bench

final class BenchRunner {
    let ctl: OverlayController
    let cycles: Int
    let trigger: String
    let gapMin: Double, gapMax: Double, hold: Double
    var cycle = 0 // cycle 0 is the first show after launch, reported separately
    var t0 = 0.0, tFlush = 0.0, tPost = 0.0
    var inFlight = false
    var data: [String: [Double]] = [:]
    var first: [String: Double] = [:]
    var missing: [String: Int] = [:]
    var keyStateAfterHide: [Bool] = []
    let loadStart = loadAvg()

    init(ctl: OverlayController, cycles: Int, trigger: String, gapMin: Double, gapMax: Double, hold: Double) {
        self.ctl = ctl; self.cycles = cycles; self.trigger = trigger
        self.gapMin = gapMin; self.gapMax = gapMax; self.hold = hold
        ctl.onStamp = { [weak self] in self?.checkDone() }
        ctl.onKey = { [weak self] e in
            if e.keyCode == UInt16(kVK_Escape) {
                log("Esc: aborting benchmark")
                self?.finish(aborted: true)
            }
        }
        hotKeyAction = { [weak self] t, _ in self?.onTrigger(entry: t) }
    }

    func scheduleNext() {
        if cycle > cycles { finish(aborted: false); return }
        let gap = Double.random(in: gapMin...gapMax)
        DispatchQueue.main.asyncAfter(deadline: .now() + gap) { self.fire() }
    }

    func fire() {
        switch trigger {
        case "carbon":
            tPost = nowS()
            let st = postSyntheticCarbonHotKey()
            if st != noErr { log("postSyntheticCarbonHotKey failed: \(st)"); finish(aborted: true) }
        case "cgevent":
            tPost = nowS()
            postCGKey(keyCode: benchKeyCode, flags: hotKeyFlags)
        default:
            let t = nowS()
            tPost = t
            onTrigger(entry: t)
        }
        if trigger != "timer" {
            let c = cycle
            DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) {
                if self.cycle == c && !self.inFlight {
                    log("trigger '\(self.trigger)' never reached the hotkey handler (cycle \(c))")
                    self.finish(aborted: true)
                }
            }
        }
    }

    func onTrigger(entry: Double) {
        guard !inFlight else { return }
        inFlight = true
        t0 = entry
        tFlush = ctl.show()
        let c = cycle
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) {
            if self.cycle == c && self.inFlight { self.complete() }
        }
        checkDone()
    }

    func checkDone() {
        guard inFlight else { return }
        for s in ctl.slots {
            if ctl.probesRunning && s.tPresented == nil { return }
            if ctl.mode != .alpha0 && s.tOccl == nil { return }
        }
        complete()
    }

    func put(_ k: String, _ v: Double?) {
        guard let v else { missing[k, default: 0] += 1; return }
        if cycle == 0 { first[k] = v } else { data[k, default: []].append(v) }
    }

    func complete() {
        guard inFlight else { return }
        inFlight = false
        func ms(_ t: Double?) -> Double? { t.map { ($0 - t0) * 1000 } }
        var worstPresented: Double? = 0, worstOccl: Double? = 0
        var verify: [Slot] = []
        for (i, s) in ctl.slots.enumerated() {
            put("\(i)|order", ms(s.tOrder))
            put("\(i)|occl", ms(s.tOccl))
            put("\(i)|vsync1", ms(s.nextVsync(after: tFlush)))
            if ctl.probesRunning {
                put("\(i)|presented", ms(s.tPresented))
                if s.tPresented == nil { verify.append(s) }
                if s.tPresented == nil || (s.tPresented! - t0) > 0.1 {
                    let fl = (s.probe?.frameLog ?? []).map { String(format: "recv=%.1f disp=%.1f status=%d patch=%d", ($0.0 - t0) * 1000, ($0.1 - t0) * 1000, $0.2, $0.3 ? 1 : 0) }.joined(separator: "; ")
                    log("cycle \(cycle): display \(i) SLOW/MISSING probe frame: presented=\(ms(s.tPresented).map { String(format: "%.2f", $0) } ?? "nil") occl=\(ms(s.tOccl).map { String(format: "%.2f", $0) } ?? "nil") ms; panel visible=\(s.panel?.isVisible ?? false) occlusionVisible=\(s.panel?.occlusionState.contains(.visible) ?? false); frames since show: [\(fl)]")
                }
                if let p = s.tPresented, let w = worstPresented { worstPresented = max(w, p) } else { worstPresented = nil }
            } else { worstPresented = nil }
            if let o = s.tOccl, let w = worstOccl { worstOccl = max(w, o) } else { worstOccl = nil }
        }
        put("all|flush", ms(tFlush))
        if ctl.probesRunning { put("all|presented", ms(worstPresented)) }
        if ctl.mode != .alpha0 { put("all|occl", ms(worstOccl)) }
        if trigger != "timer" {
            put("all|post_to_handler", (t0 - tPost) * 1000)
            if let w = worstPresented { put("all|presented_from_post", (w - tPost) * 1000) }
        }
        let proceed = {
            DispatchQueue.main.asyncAfter(deadline: .now() + self.hold) {
                self.ctl.hide()
                self.keyStateAfterHide.append(self.ctl.slots.contains { $0.panel?.isKeyWindow ?? false })
                self.cycle += 1
                self.scheduleNext()
            }
        }
        if let s = verify.first {
            let c = cycle
            s.verifyPatchNow { r in
                log(String(format: "cycle %d: independent screenshot of the probe corner %.0f ms after trigger: %@", c, (nowS() - self.t0) * 1000, r))
                proceed()
            }
        } else { proceed() }
    }

    func finish(aborted: Bool) {
        ctl.teardown()
        let names = ctl.slots.enumerated().map { "\($0.offset)" } + ["all"]
        var out: [String: Any] = [
            "mode": ctl.mode.rawValue, "trigger": trigger, "cycles": cycle - 1, "aborted": aborted,
            "probe": ctl.probesRunning, "load_start": loadStart, "load_end": loadAvg(),
            "level": overlayLevel.rawValue, "make_key": ctl.makeKey,
            "panel_key_after_hide_count": keyStateAfterHide.filter { $0 }.count,
        ]
        print("\n== bench mode=\(ctl.mode.rawValue) trigger=\(trigger) probe=\(ctl.probesRunning) cycles=\(max(0, cycle - 1)) (+1 first) load \(loadStart) -> \(loadAvg())")
        print("   all times ms from trigger (timer: timer callback entry; carbon/cgevent: hotkey handler entry)")
        for n in names {
            let label = n == "all" ? "ALL DISPLAYS (worst per cycle)" : "display \(n): \(ctl.slots[Int(n)!].name)"
            print("-- \(label)")
            var dj: [String: Any] = [:]
            for metric in ["order", "flush", "occl", "vsync1", "presented", "frame_recv", "post_to_handler", "presented_from_post"] {
                let k = "\(n)|\(metric)"
                guard let st = stat(data[k] ?? []) else {
                    if let m = missing[k] { print(String(format: "   %-20@ missing=%d", metric as NSString, m)) }
                    continue
                }
                let f = first[k].map { String(format: "first=%6.2f", $0) } ?? "first=   n/a"
                let m = missing[k].map { " missing=\($0)" } ?? ""
                print(String(format: "   %-20@ %@  %@%@", metric as NSString, st.text, f, m))
                var j = st.json
                if let fv = first[k] { j["first"] = (fv * 100).rounded() / 100 }
                if let mv = missing[k] { j["missing"] = mv }
                dj[metric] = j
            }
            out[n == "all" ? "all" : ctl.slots[Int(n)!].name] = dj
        }
        print("JSON " + jsonString(out))
        exit(aborted ? 1 : 0)
    }
}

var gActivity: NSObjectProtocol?
func runBench() {
    if args.flag("no-nap") {
        // Opt out of App Nap / timer coalescing while idle between triggers.
        gActivity = ProcessInfo.processInfo.beginActivity(options: [.userInitiatedAllowingIdleSystemSleep, .latencyCritical],
                                                          reason: "hotkey latency")
    }
    let mode = Mode(rawValue: args.opt("mode") ?? "orderout") ?? .orderout
    let trigger = args.opt("trigger") ?? "timer"
    armHardExit(after: args.double("timeout", 40))
    overlayLevel = parseLevel(args.opt("level"))
    let ctl = OverlayController(mode: mode, probe: !args.flag("no-probe"))
    ctl.makeKey = !args.flag("no-key")
    gCtl = ctl
    for s in ctl.slots { s.startLink() }
    ctl.precreate(prewarm: args.flag("prewarm"))
    addExtras()
    if trigger == "cgevent" { _ = cgSource }
    if trigger == "cgevent" && !CGPreflightPostEventAccess() {
        log("cgevent trigger: CGPreflightPostEventAccess() == false, not posting. Use --trigger carbon or timer.")
        exit(2)
    }
    if trigger != "timer" {
        let st = registerHotKey(keyCode: benchKeyCode)
        log("RegisterEventHotKey(ctrl+opt+cmd+\(args.opt("key") ?? "f13")) status=\(st)")
        if st != noErr { exit(2) }
        if args.flag("warm-hotkey") { warmHotKeyPath() }
    }
    let b = BenchRunner(ctl: ctl, cycles: args.int("cycles", 50), trigger: trigger,
                        gapMin: args.double("gap-min", 0.06), gapMax: args.double("gap-max", 0.22),
                        hold: args.double("hold", 0.03))
    gBench = b
    // Let the display links report a phase and the app settle before cycle 0.
    ctl.startProbes { ok in
        log("capture probe running=\(ok)")
        DispatchQueue.main.asyncAfter(deadline: .now() + args.double("settle", 0.7)) { b.scheduleNext() }
    }
}

// MARK: idle

func runIdle() {
    let seconds = args.double("seconds", 12)
    armHardExit(after: seconds + 15)
    let panels = args.opt("panels") ?? "none"
    if let mode = Mode(rawValue: panels) {
        let ctl = OverlayController(mode: mode, probe: false)
        gCtl = ctl
        ctl.precreate(prewarm: true)
        if args.flag("show-once") { // realistic: the overlay has been used at least once
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) { ctl.makeKey = false; ctl.show() }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.7) { ctl.hide() }
        }
    }
    addExtras()
    log("idle pid=\(getpid()) panels=\(panels) hud=\(args.flag("hud")) status=\(args.flag("status")) screens=\(NSScreen.screens.count)")
    DispatchQueue.main.asyncAfter(deadline: .now() + 3) {
        let c0 = cpuSeconds(), w0 = nowS()
        DispatchQueue.main.asyncAfter(deadline: .now() + seconds) {
            let cpu = (cpuSeconds() - c0) / (nowS() - w0) * 100
            let fp = Double(physFootprint()) / 1048576
            if let s = gStatus { log(s.describe) }
            print("JSON " + jsonString([
                "panels": panels, "hud": args.flag("hud"), "status": args.flag("status"),
                "phys_footprint_mb": (fp * 10).rounded() / 10, "cpu_percent_avg": (cpu * 1000).rounded() / 1000,
                "window_s": seconds, "pid": Int(getpid()),
            ]))
            gCtl?.teardown()
            exit(0)
        }
    }
}

// MARK: once (focus, spaces, z-order evidence)

func windowListReport(victimPid: Int32?) {
    guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[String: Any]] else { return }
    let me = getpid()
    for (i, w) in list.enumerated() {
        let pid = (w[kCGWindowOwnerPID as String] as? Int32) ?? -1
        guard pid == me || pid == victimPid else { continue }
        let b = w[kCGWindowBounds as String] as? [String: Any] ?? [:]
        log("  onscreen z-index \(i)/\(list.count) owner=\(w[kCGWindowOwnerName as String] ?? "?") pid=\(pid) layer=\(w[kCGWindowLayer as String] ?? "?") alpha=\(w[kCGWindowAlpha as String] ?? "?") sharing=\(w[kCGWindowSharingState as String] ?? "?") bounds=\(b["X"] ?? 0),\(b["Y"] ?? 0) \(b["Width"] ?? 0)x\(b["Height"] ?? 0)")
    }
}

func frontmost() -> String {
    let a = NSWorkspace.shared.frontmostApplication
    return "\(a?.localizedName ?? "nil")(pid \(a?.processIdentifier ?? -1))"
}

func runOnce() {
    let delay = args.double("delay", 2), hold = args.double("hold", 2)
    armHardExit(after: delay + hold + 10)
    let mode = Mode(rawValue: args.opt("mode") ?? "orderout") ?? .orderout
    overlayLevel = parseLevel(args.opt("level"))
    let victimPid = args.opt("victim-pid").flatMap(Int32.init)
    let ctl = OverlayController(mode: mode, probe: true)
    gCtl = ctl
    for s in ctl.slots { s.startLink() }
    ctl.precreate(prewarm: true)
    addExtras()
    var t0 = 0.0
    func state(_ what: String) {
        log("\(what): frontmost=\(frontmost()) NSApp.isActive=\(NSApp.isActive) keyWindow=\(NSApp.keyWindow.map { String(describing: type(of: $0)) } ?? "nil")")
        for (i, s) in ctl.slots.enumerated() {
            guard let p = s.panel else { log("  panel \(i): none"); continue }
            log("  panel \(i) [\(s.name)]: visible=\(p.isVisible) key=\(p.isKeyWindow) occlusionVisible=\(p.occlusionState.contains(.visible)) onActiveSpace=\(p.isOnActiveSpace) alpha=\(p.alphaValue) first_captured_frame_with_overlay_ms=\(s.tPresented.map { String(format: "%.2f", ($0 - t0) * 1000) } ?? "none")")
        }
        windowListReport(victimPid: victimPid)
        if let st = gStatus { log("  " + st.describe) }
        if let h = gHUD { log("  HUD frame=\(h.frame) visible=\(h.isVisible) occlusionVisible=\(h.occlusionState.contains(.visible)) level=\(h.level.rawValue)") }
    }
    ctl.onKey = { e in
        log("PANEL keyDown keyCode=\(e.keyCode) chars=\(e.charactersIgnoringModifiers ?? "") while NSApp.isActive=\(NSApp.isActive) frontmost=\(frontmost())")
        if e.keyCode == UInt16(kVK_Escape) {
            ctl.hide()
            log("Esc -> overlay hidden")
        } else {
            for s in ctl.slots { s.view?.modeLabel = "mode-\(e.charactersIgnoringModifiers ?? "?")" }
        }
    }
    ctl.startProbes { ok in log("capture probe running=\(ok)") }
    DispatchQueue.main.asyncAfter(deadline: .now() + delay) {
        state("BEFORE show")
        t0 = nowS()
        let f = ctl.show()
        log(String(format: "show(): flush returned after %.2f ms", (f - t0) * 1000))
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + delay + 0.4) {
        state("DURING show")
        log("cursor: NSCursor.currentSystem hotSpot=\(String(describing: NSCursor.currentSystem?.hotSpot)) size=\(String(describing: NSCursor.currentSystem?.image.size)); crosshair hotSpot=\(NSCursor.crosshair.hotSpot) size=\(NSCursor.crosshair.image.size)")
    }
    if args.flag("keys") {
        let ok = CGPreflightPostEventAccess()
        log("synthetic keys: CGPreflightPostEventAccess=\(ok)")
        if ok {
            // Letters are only posted when they can only land in the victim or in our panel,
            // never in whatever app the user really has in front.
            func toVictim(_ key: Int, _ name: String) {
                let f = NSWorkspace.shared.frontmostApplication?.processIdentifier
                if let v = victimPid, f == v { log("posting '\(name)' (expected to land in the victim text field)"); postCGKey(keyCode: key, flags: []) }
                else { log("not posting '\(name)': frontmost app is not the victim") }
            }
            func toPanel(_ key: Int, _ name: String) {
                if ctl.slots.contains(where: { $0.panel?.isKeyWindow ?? false }) { log("posting '\(name)' (expected to land in the overlay panel)"); postCGKey(keyCode: key, flags: []) }
                else { log("not posting '\(name)': no overlay panel is key") }
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay - 0.5) { toVictim(kVK_ANSI_A, "a") }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay + 0.6) { toPanel(kVK_ANSI_W, "w") }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay + hold - 0.6) { toPanel(kVK_Escape, "Esc") }
            DispatchQueue.main.asyncAfter(deadline: .now() + delay + hold - 0.3) { state("AFTER Esc"); toVictim(kVK_ANSI_B, "b") }
        }
    }
    if args.flag("menu") { // open the status menu while the overlay is up, then cancel it
        DispatchQueue.main.asyncAfter(deadline: .now() + delay + 0.9) {
            guard let st = gStatus else { return }
            let t = Timer(timeInterval: 0.5, repeats: false) { _ in
                log("status menu open during overlay: menu window level=\(NSApp.windows.filter { $0.isVisible && String(describing: type(of: $0)).contains("Menu") }.map { $0.level.rawValue }) -> cancelling")
                st.item.menu?.cancelTracking()
            }
            RunLoop.main.add(t, forMode: .common)
            st.item.button?.performClick(nil)
            log("status menu tracking returned")
        }
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + delay + hold) {
        ctl.hide()
        log("hide()")
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + delay + hold + 0.4) {
        state("AFTER hide")
        ctl.teardown()
        exit(0)
    }
}

// MARK: demo (manual checks)

func runDemo() {
    let seconds = args.double("seconds", 30)
    armHardExit(after: seconds + 2)
    let keyName = args.opt("key") ?? "9"
    overlayLevel = parseLevel(args.opt("level"))
    let mode = Mode(rawValue: args.opt("mode") ?? "orderout") ?? .orderout
    let ctl = OverlayController(mode: mode, probe: true)
    gCtl = ctl
    for s in ctl.slots { s.startLink() }
    ctl.precreate(prewarm: true)
    ctl.startProbes { ok in log("capture probe running=\(ok)") }
    gHUD = makeHUD(onStop: { log("HUD stop clicked: quitting"); ctl.teardown(); exit(0) })
    gHUD?.orderFrontRegardless()
    gStatus = StatusController()
    var t0 = 0.0, tEv = 0.0
    func toggle(_ entry: Double, _ ev: Double) {
        if ctl.shown { ctl.hide(); log("overlay hidden"); return }
        t0 = entry; tEv = ev
        let f = ctl.show()
        log(String(format: "hotkey: carbon event time -> handler %.2f ms, handler -> flush %.2f ms, frontmost=%@ NSApp.isActive=%d",
                   (entry - ev) * 1000, (f - entry) * 1000, frontmost(), NSApp.isActive ? 1 : 0))
    }
    ctl.onStamp = {
        if ctl.slots.allSatisfy({ $0.tPresented != nil }) {
            let worst = ctl.slots.compactMap { $0.tPresented }.max()!
            log(String(format: "  presented on every display: %.2f ms after handler, %.2f ms after key event time", (worst - t0) * 1000, (worst - tEv) * 1000))
            for s in ctl.slots { s.tPresented = nil; s.tShowStart = .infinity }
        }
    }
    ctl.onKey = { e in
        log("PANEL keyDown keyCode=\(e.keyCode) chars=\(e.charactersIgnoringModifiers ?? "") NSApp.isActive=\(NSApp.isActive) frontmost=\(frontmost())")
        if e.keyCode == UInt16(kVK_Escape) { ctl.hide(); log("Esc -> overlay hidden") }
        else { for s in ctl.slots { s.view?.modeLabel = "mode-\(e.charactersIgnoringModifiers ?? "?")" } }
    }
    hotKeyAction = toggle
    gStatus?.onCapture = { toggle(nowS(), nowS()) }
    let st = registerHotKey(keyCode: keyCodes[keyName] ?? kVK_ANSI_9)
    log("demo: press ctrl+opt+cmd+\(keyName.uppercased()) to toggle the overlay (status=\(st)). Esc hides. Exits by itself after \(Int(seconds)) s.")
    if args.flag("self-press"), CGPreflightPostEventAccess() { // smoke test of the demo path
        let code = keyCodes[keyName] ?? kVK_ANSI_9
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.0) { postCGKey(keyCode: code, flags: hotKeyFlags) }
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.8) { postCGKey(keyCode: code, flags: hotKeyFlags) }
    }
    DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { ctl.teardown(); exit(0) }
}

// MARK: capture-test

func centrePixel(_ img: CGImage) -> (Int, Int, Int) {
    var px = [UInt8](repeating: 0, count: 4)
    let ctx = CGContext(data: &px, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                        space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    ctx.interpolationQuality = .none
    ctx.draw(img, in: CGRect(x: -CGFloat(img.width) / 2, y: -CGFloat(img.height) / 2,
                             width: CGFloat(img.width), height: CGFloat(img.height)))
    return (Int(px[0]), Int(px[1]), Int(px[2]))
}

func runCaptureTest() {
    armHardExit(after: 15)
    let ok = CGPreflightScreenCaptureAccess()
    log("CGPreflightScreenCaptureAccess() = \(ok)")
    guard ok else {
        log("Screen Recording not granted to the launching process. Not requesting it. Test not run.")
        exit(2)
    }
    let ctl = OverlayController(mode: .orderout, probe: false, testPatch: true)
    gCtl = ctl
    ctl.makeKey = false
    ctl.precreate(prewarm: true)
    ctl.onKey = { _ in ctl.teardown(); exit(1) }
    Task { @MainActor in
        do {
            let hiddenContent = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: false)
            let me = getpid()
            log("hidden (ordered-out) panels listed by SCShareableContent(onScreenWindowsOnly:false): \(hiddenContent.windows.filter { $0.owningApplication?.processID == me }.count)")
            ctl.show()
            try await Task.sleep(nanoseconds: 300_000_000)
            let content = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            let ours = content.windows.filter { $0.owningApplication?.processID == me }
            let ourApp = content.applications.first { $0.processID == me }
            log("shown: our SCWindows=\(ours.count) ourApp=\(ourApp != nil)")
            func shot(_ label: String, _ d: SCDisplay, _ f: SCContentFilter) async throws {
                let cfg = SCStreamConfiguration()
                cfg.width = d.width
                cfg.height = d.height
                cfg.showsCursor = false
                let img = try await SCScreenshotManager.captureImage(contentFilter: f, configuration: cfg)
                let (r, g, b) = centrePixel(img)
                let magenta = r > 170 && g < 90 && b > 170
                log("  display \(d.displayID) \(label): centre rgb=(\(r),\(g),\(b)) overlay \(magenta ? "CAPTURED" : "not captured")")
            }
            for d in content.displays {
                try await shot("A include all (excludingWindows: [])", d, SCContentFilter(display: d, excludingWindows: []))
                try await shot("B excludingWindows: [our panels]", d, SCContentFilter(display: d, excludingWindows: ours))
                if let ourApp {
                    try await shot("C excludingApplications: [self]", d, SCContentFilter(display: d, excludingApplications: [ourApp], exceptingWindows: []))
                }
            }
            for s in ctl.slots { s.panel?.sharingType = .none }
            CATransaction.flush()
            try await Task.sleep(nanoseconds: 300_000_000)
            let c2 = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
            log("sharingType = .none: our SCWindows now listed=\(c2.windows.filter { $0.owningApplication?.processID == me }.count)")
            for d in c2.displays {
                try await shot("D sharingType=.none, include all", d, SCContentFilter(display: d, excludingWindows: []))
            }
        } catch {
            log("capture-test error: \(error)")
        }
        ctl.teardown()
        exit(0)
    }
}

// MARK: info

func runInfo() {
    for (i, s) in NSScreen.screens.enumerated() {
        print("screen \(i): \(screenName(s)) frame=\(s.frame) main=\(s == NSScreen.main)")
    }
    print("levels: mainMenu=\(NSWindow.Level.mainMenu.rawValue) statusBar=\(NSWindow.Level.statusBar.rawValue) popUpMenu=\(NSWindow.Level.popUpMenu.rawValue) screenSaver=\(NSWindow.Level.screenSaver.rawValue) shielding=\(CGShieldingWindowLevel()) cursor=\(CGWindowLevelForKey(.cursorWindow)) dock=\(CGWindowLevelForKey(.dockWindow))")
    print("AXIsProcessTrusted() = \(AXIsProcessTrusted())")
    print("CGPreflightPostEventAccess() = \(CGPreflightPostEventAccess())")
    print("CGPreflightListenEventAccess() = \(CGPreflightListenEventAccess())")
    print("CGPreflightScreenCaptureAccess() = \(CGPreflightScreenCaptureAccess())")
    print(String(format: "clock check: GetCurrentEventTime()=%.4f mach=%.4f CACurrentMediaTime=%.4f", GetCurrentEventTime(), nowS(), CACurrentMediaTime()))
    print("frontmost app: \(frontmost())  load: \(loadAvg())")
    exit(0)
}

// MARK: dispatch

switch args.cmd {
case "victim":
    app.setActivationPolicy(.regular)
    let seconds = args.double("seconds", 6)
    armHardExit(after: seconds + 5)
    let v = Victim(fullscreen: args.flag("fullscreen"), seconds: seconds)
    gVictim = v
    app.delegate = v
    app.run()
case "info":
    app.setActivationPolicy(.accessory)
    runInfo()
case "bench", "idle", "once", "demo", "capture-test":
    app.setActivationPolicy(.accessory)
    DispatchQueue.main.async {
        switch args.cmd {
        case "bench": runBench()
        case "idle": runIdle()
        case "once": runOnce()
        case "demo": runDemo()
        default: runCaptureTest()
        }
    }
    app.run()
default:
    print("""
    overlayspike <command>
      info                                   screens, window levels, permission preflights
      bench --mode orderout|alpha0|cold [--cycles 50] [--trigger timer|carbon|cgevent]
            [--no-probe] [--no-key] [--prewarm] [--hud] [--status] [--gap-min s --gap-max s] [--level L]
      idle --panels none|orderout|alpha0 [--hud] [--status] [--show-once] [--seconds 12]
      once [--delay 2 --hold 2] [--mode M] [--victim-pid P] [--keys] [--menu] [--hud] [--status]
      victim [--fullscreen] [--seconds 6]
      demo [--seconds 30] [--key 9|o|f13]    manual check: ctrl+opt+cmd+<key> toggles the overlay
      capture-test                           needs Screen Recording for the launching process
    Every command has a hard self-exit timeout. Esc dismisses the overlay.
    """)
}
