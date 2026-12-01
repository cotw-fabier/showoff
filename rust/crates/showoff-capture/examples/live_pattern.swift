// Test-pattern windows for showoff-capture's `live` example (compiled by it
// with swiftc into a temp dir). Commands on stdin, one per line; answers on
// stdout. Coordinates are global points, origin top-left of the main display.
//
//   open K X Y W H   -> WIN K <windowNumber> <titlebar pt> <host ns> X Y W H
//   move K X Y       -> MOVED K <host ns> X Y W H     (top-left of the frame)
//
// The answers carry the frame the window really got (the WindowServer may
// constrain it), top-left global points.
//   front K | float K | mini K | demini K | close K | quit
//
// `float K` puts the window at the floating level (layer 3), above every
// normal window, so a test does not depend on what the user clicks.
//
// Each window shows a 16-bit time code (host ms mod 2^16, black/white
// blocks of 12 pt, 8 pt from the content's top-left) and a moving bar, both
// redrawn at 120 Hz so a screen stream of it changes every refresh.
import AppKit
import QuartzCore

let BLOCK: CGFloat = 12
let INSET: CGFloat = 8
let BITS = 16

func hostNs() -> UInt64 { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
func say(_ s: String) { print(s); fflush(stdout) }

final class Pattern {
    let window: NSWindow
    var bits: [CALayer] = []
    let bar = CALayer()
    var n = 0
    init(rect: NSRect) {
        let primaryH = NSScreen.screens[0].frame.height
        let cocoa = NSRect(x: rect.minX, y: primaryH - rect.minY - rect.height,
                           width: rect.width, height: rect.height)
        window = NSWindow(contentRect: .zero,
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "showoff live test"
        window.setFrame(cocoa, display: false)
        let view = window.contentView!
        view.wantsLayer = true
        let root = view.layer!
        root.backgroundColor = NSColor(calibratedRed: 0.2, green: 0.4, blue: 0.8, alpha: 1).cgColor
        let h = view.bounds.height
        bar.backgroundColor = NSColor.orange.cgColor
        bar.frame = NSRect(x: 0, y: 0, width: 40, height: max(0, h - 40))
        root.addSublayer(bar)
        for b in 0..<BITS {
            let l = CALayer()
            l.frame = NSRect(x: INSET + CGFloat(b) * BLOCK, y: h - INSET - BLOCK,
                             width: BLOCK, height: BLOCK)
            l.backgroundColor = NSColor.black.cgColor
            root.addSublayer(l)
            bits.append(l)
        }
    }
    var titlebar: CGFloat { window.frame.height - window.contentLayoutRect.height }
    var topLeftFrame: String {
        let f = window.frame
        let primaryH = NSScreen.screens[0].frame.height
        return "\(f.minX) \(primaryH - f.maxY) \(f.width) \(f.height)"
    }
    func tick() {
        n += 1
        let code = Int((hostNs() / 1_000_000) & UInt64((1 << BITS) - 1))
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for (b, l) in bits.enumerated() {
            l.backgroundColor = (code & (1 << b)) != 0 ? NSColor.white.cgColor : NSColor.black.cgColor
        }
        let w = window.contentView!.bounds.width
        bar.frame.origin.x = CGFloat(n * 4).truncatingRemainder(dividingBy: max(1, w - 40))
        CATransaction.commit()
    }
}

let app = NSApplication.shared
app.setActivationPolicy(.accessory)
var windows: [Int: Pattern] = [:]

func handle(_ line: String) {
    let p = line.split(separator: " ").map(String.init)
    guard let cmd = p.first else { return }
    func num(_ i: Int) -> CGFloat { CGFloat(Double(p[i]) ?? 0) }
    func key() -> Int { Int(p[1]) ?? -1 }
    let primaryH = NSScreen.screens[0].frame.height
    switch cmd {
    case "open":
        let w = Pattern(rect: NSRect(x: num(2), y: num(3), width: num(4), height: num(5)))
        windows[key()] = w
        w.window.orderFrontRegardless()
        w.window.display()
        say("WIN \(key()) \(w.window.windowNumber) \(w.titlebar) \(hostNs()) \(w.topLeftFrame)")
    case "move":
        windows[key()]?.window.setFrameTopLeftPoint(NSPoint(x: num(2), y: primaryH - num(3)))
        say("MOVED \(key()) \(hostNs()) \(windows[key()]?.topLeftFrame ?? "")")
    case "front":
        windows[key()]?.window.orderFrontRegardless()
        say("FRONT \(key()) \(hostNs())")
    case "float":
        windows[key()]?.window.level = .floating
        windows[key()]?.window.orderFrontRegardless()
        say("FLOAT \(key()) \(hostNs())")
    case "mini":
        windows[key()]?.window.miniaturize(nil)
        say("MINI \(key()) \(hostNs())")
    case "demini":
        windows[key()]?.window.deminiaturize(nil)
        say("DEMINI \(key()) \(hostNs())")
    case "close":
        windows[key()]?.window.close()
        windows[key()] = nil
        say("CLOSED \(key()) \(hostNs())")
    case "quit":
        for w in windows.values { w.window.close() }
        exit(0)
    default:
        say("ERR \(line)")
    }
}

Thread {
    while let line = readLine() {
        DispatchQueue.main.async { handle(line) }
    }
    DispatchQueue.main.async { exit(0) }
}.start()

Timer.scheduledTimer(withTimeInterval: 1.0 / 120.0, repeats: true) { _ in
    for w in windows.values { w.tick() }
}
// Never outlive a test by more than two minutes.
Timer.scheduledTimer(withTimeInterval: 120, repeats: false) { _ in exit(0) }
say("READY \(hostNs())")
app.run()
