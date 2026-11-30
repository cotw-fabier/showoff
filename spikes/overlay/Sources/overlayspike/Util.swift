import AppKit
import Darwin

private let tbInfo: mach_timebase_info_data_t = {
    var i = mach_timebase_info_data_t()
    mach_timebase_info(&i)
    return i
}()

/// Seconds on the mach_absolute_time clock (same base as CACurrentMediaTime,
/// CADisplayLink timestamps and MTLDrawable.presentedTime).
@inline(__always) func nowS() -> Double {
    Double(mach_absolute_time()) * Double(tbInfo.numer) / Double(tbInfo.denom) / 1e9
}

func machToSeconds(_ t: UInt64) -> Double {
    Double(t) * Double(tbInfo.numer) / Double(tbInfo.denom) / 1e9
}

let processStart = nowS()

func log(_ s: String) {
    print(String(format: "[%8.3f] %@", nowS() - processStart, s))
}

struct Args {
    let cmd: String
    private let rest: [String]
    init() {
        let a = CommandLine.arguments
        cmd = a.count > 1 ? a[1] : "help"
        rest = Array(a.dropFirst(2))
    }
    func opt(_ name: String) -> String? {
        guard let i = rest.firstIndex(of: "--" + name), i + 1 < rest.count else { return nil }
        return rest[i + 1]
    }
    func flag(_ name: String) -> Bool { rest.contains("--" + name) }
    func double(_ name: String, _ d: Double) -> Double { opt(name).flatMap(Double.init) ?? d }
    func int(_ name: String, _ d: Int) -> Int { opt(name).flatMap(Int.init) ?? d }
}

struct Stat {
    let n: Int, min: Double, median: Double, p95: Double, max: Double
    var text: String { String(format: "n=%-3d min=%6.2f median=%6.2f p95=%6.2f max=%6.2f", n, min, median, p95, max) }
    var json: [String: Any] { ["n": n, "min": r(min), "median": r(median), "p95": r(p95), "max": r(max)] }
    private func r(_ x: Double) -> Double { (x * 100).rounded() / 100 }
}

func stat(_ xs: [Double]) -> Stat? {
    guard !xs.isEmpty else { return nil }
    let s = xs.sorted()
    let n = s.count
    let med = n % 2 == 1 ? s[n / 2] : (s[n / 2 - 1] + s[n / 2]) / 2
    let p95 = s[max(0, Int((0.95 * Double(n)).rounded(.up)) - 1)]
    return Stat(n: n, min: s[0], median: med, p95: p95, max: s[n - 1])
}

func loadAvg() -> String {
    var l = [Double](repeating: 0, count: 3)
    getloadavg(&l, 3)
    return String(format: "%.2f %.2f %.2f", l[0], l[1], l[2])
}

func physFootprint() -> UInt64 {
    var info = task_vm_info_data_t()
    var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
    _ = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
            task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
        }
    }
    return info.phys_footprint
}

func cpuSeconds() -> Double {
    var u = rusage()
    getrusage(RUSAGE_SELF, &u)
    return Double(u.ru_utime.tv_sec) + Double(u.ru_utime.tv_usec) / 1e6
        + Double(u.ru_stime.tv_sec) + Double(u.ru_stime.tv_usec) / 1e6
}

/// Hard self-exit so a hung run never leaves the screen covered. Runs off the
/// main thread, so it fires even if the main run loop is stuck.
var hardExitTimer: DispatchSourceTimer?
func armHardExit(after seconds: Double) {
    let t = DispatchSource.makeTimerSource(queue: DispatchQueue.global(qos: .userInteractive))
    t.schedule(deadline: .now() + seconds)
    t.setEventHandler {
        fputs("HARD TIMEOUT after \(seconds)s: exiting\n", stderr)
        exit(3)
    }
    t.resume()
    hardExitTimer = t
}

func screenName(_ s: NSScreen) -> String {
    let px = s.convertRectToBacking(s.frame).size
    return "\(s.localizedName) \(Int(px.width))x\(Int(px.height))px@\(Int(s.backingScaleFactor))x \(s.maximumFramesPerSecond)Hz"
}

func jsonString(_ o: Any) -> String {
    switch o {
    case let d as [String: Any]:
        return "{" + d.keys.sorted().map { "\"\($0)\":" + jsonString(d[$0]!) }.joined(separator: ",") + "}"
    case let b as Bool: return b ? "true" : "false"
    case let i as Int: return String(i)
    case let x as Double: return String(format: "%.2f", x)
    default: return "\"\(o)\""
    }
}
