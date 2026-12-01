import CoreGraphics
import Foundation

// The live show's decisions that need no window (wave 20261201054417): when
// the stage window is ordered in or out, where the show HUD goes, what a key
// does in the HUD's key mode, and what a pick in the overlay returns to Dart.
// Plain values in, plain values out, so they are checked without the app
// (see docs/notes/20261201054417-5.md, Checks).

/// Who is brought to the front when the stage hides.
enum ShowActivate: Equatable {
  /// The window scene's app (`ShowState.activate_pid`).
  case pid(Int32)
  /// The last app other than ShowOff that was active (a display or region
  /// scene: the presenter goes back to the app they were working in).
  case lastApp
}

enum ShowStageAction: Equatable {
  case none
  /// Order the stage front, key, and activate ShowOff.
  case orderIn
  /// Order the stage out, show the pointer, then activate someone (or not).
  case orderOut(activate: ShowActivate?)
}

/// What was last applied to the stage window.
struct ShowStageApplied: Equatable {
  var hidden: Bool
  var scene: String?
  var pid: Int32?
}

/// One display the HUD may go on: its id and its frames in AppKit points.
struct ShowScreen: Equatable {
  let id: UInt32
  let frame: CGRect
  let visibleFrame: CGRect
}

/// The show HUD's key mode (⌘⇧2 during a show).
enum ShowKeyAction: Equatable {
  case scene(UInt8)
  case next, prev, togglePause, stop, marker
  /// Esc, and any other key: just leave key mode.
  case leave
}

enum ShowLogic {
  // MARK: The stage

  /// What to do with the stage window for `state`, given what was applied
  /// last (nil: nothing yet in this show). Only a change of `stage`, scene or
  /// `activate_pid` acts, so the once-a-second state never steals the focus
  /// back from an app the presenter clicked into.
  static func stageAction(applied: ShowStageApplied?, state: ShowState) -> (ShowStageAction, ShowStageApplied) {
    let wanted = ShowStageApplied(hidden: state.stageHidden, scene: state.scene, pid: state.activatePid)
    if let applied, applied == wanted { return (.none, wanted) }
    if !wanted.hidden {
      // Shown to shown (slide to slide): already in front; do not take the
      // keyboard from an app the presenter may have clicked into.
      if let applied, !applied.hidden { return (.none, wanted) }
      return (.orderIn, wanted)
    }
    if let pid = wanted.pid {
      if let applied, applied.hidden, applied.pid == pid { return (.orderOut(activate: nil), wanted) }
      return (.orderOut(activate: .pid(pid)), wanted)
    }
    // A display or region scene. From the stage, give the keyboard back to
    // the app the presenter was in; from another live scene, leave it alone.
    if let applied, applied.hidden { return (.orderOut(activate: nil), wanted) }
    return (.orderOut(activate: .lastApp), wanted)
  }

  // MARK: The HUD's place

  /// The displays the live scenes record. `windowDisplay` finds the display
  /// a window is on (nil when it is gone).
  static func liveDisplays(_ plan: ShowPlanView, windowDisplay: (UInt32) -> UInt32?) -> Set<UInt32> {
    var out = Set<UInt32>()
    for scene in plan.scenes {
      switch scene.source.kind {
      case "display", "region":
        if let display = scene.source.display { out.insert(display) }
      case "window":
        if let window = scene.source.window, let display = windowDisplay(window) { out.insert(display) }
      default: break
      }
    }
    return out
  }

  /// The display for the show HUD (decision: a display that is not a live
  /// source when there is one, else the stage display's corner). A display
  /// that is neither live nor the stage comes first (the presenter's own
  /// screen); then a display that is not live; then the stage display.
  /// `corner` is true when the HUD shares the stage's display.
  static func hudDisplay(screens: [ShowScreen], live: Set<UInt32>, stage: UInt32?) -> (screen: ShowScreen, corner: Bool)? {
    if let free = screens.first(where: { !live.contains($0.id) && $0.id != stage }) { return (free, false) }
    if let notLive = screens.first(where: { !live.contains($0.id) }) { return (notLive, notLive.id == stage) }
    if let stage, let screen = screens.first(where: { $0.id == stage }) { return (screen, true) }
    return screens.first.map { ($0, true) }
  }

  /// The HUD's origin: bottom centre of the display's visible area, or, on
  /// the stage's display, its bottom-right corner (the stage covers the
  /// whole display, menu bar included).
  static func hudOrigin(size: CGSize, on screen: ShowScreen, corner: Bool) -> CGPoint {
    if corner {
      let frame = screen.frame
      return CGPoint(x: frame.maxX - size.width - 20, y: frame.minY + 20)
    }
    let visible = screen.visibleFrame
    let x = min(max(visible.midX - size.width / 2, visible.minX + 8), visible.maxX - size.width - 8)
    return CGPoint(x: x, y: visible.minY + 24)
  }

  // MARK: Key mode

  /// The keys key mode holds during a show (besides the swallowed rest of
  /// the plain keyboard).
  static let keyModeMap: [(name: String, accelerator: String)] =
    (1...9).map { ("\($0)", "Digit\($0)") } + [
      ("right", "ArrowRight"), ("left", "ArrowLeft"), ("p", "KeyP"), ("s", "KeyS"), ("return", "Enter"),
      ("m", "KeyM"), ("escape", "Escape"),
    ]

  static func keyAction(_ name: String) -> ShowKeyAction {
    if name.count == 1, let digit = UInt8(name), (1...9).contains(digit) { return .scene(digit) }
    switch name {
    case "right": return .next
    case "left": return .prev
    case "p": return .togglePause
    case "s", "return": return .stop
    case "m": return .marker
    default: return .leave
    }
  }

  // MARK: Pick mode

  /// The `SceneSource` wire JSON for a target chosen in the overlay's pick
  /// mode, or nil when there is nothing to return (no last region yet).
  static func sceneSource(_ target: CaptureTarget, window: CoreWindow?, lastRegion: LastRegion?) -> [String: Any]? {
    func region(_ display: UInt32, _ rect: CoreRect) -> [String: Any] {
      ["kind": "region", "display": NSNumber(value: display), "rect": ["x": rect.x, "y": rect.y, "w": rect.w, "h": rect.h]]
    }
    switch target {
    case .display(let id):
      return ["kind": "display", "display": NSNumber(value: id)]
    case .region(let display, let rect):
      return region(display, rect)
    case .lastRegion:
      return lastRegion.map { region($0.display, $0.rect) }
    case .window(let id):
      var out: [String: Any] = ["kind": "window", "window": NSNumber(value: id)]
      if let bundle = window?.bundleId, !bundle.isEmpty { out["app_bundle_id"] = bundle }
      if let app = window?.app, !app.isEmpty { out["app_name"] = app }
      if let title = window?.title, !title.isEmpty { out["title"] = title }
      return out
    }
  }

  // MARK: Raising the exact window (Accessibility)

  /// Which of an app's Accessibility windows is the scene's window. `frame`
  /// is the window server's bounds for the scene's window id (CoreGraphics
  /// global points, top-left origin, the space AX positions use), nil when
  /// that id is gone; `title` the scene's title. A frame match within 2 pt
  /// wins (the title breaks ties); else a unique exact title match; else nil
  /// (the caller falls back to activating the app).
  static func matchWindow(frame: CGRect?, title: String?, candidates: [(frame: CGRect?, title: String?)]) -> Int? {
    let title = title.flatMap { $0.isEmpty ? nil : $0 }
    if let frame {
      let close = candidates.indices.filter { index in
        guard let f = candidates[index].frame else { return false }
        return abs(f.minX - frame.minX) <= 2 && abs(f.minY - frame.minY) <= 2 && abs(f.width - frame.width) <= 2
          && abs(f.height - frame.height) <= 2
      }
      if close.count == 1 { return close[0] }
      if close.count > 1 {
        if let title, let hit = close.first(where: { candidates[$0].title == title }) { return hit }
        return close[0]
      }
    }
    if let title {
      let named = candidates.indices.filter { candidates[$0].title == title }
      if named.count == 1 { return named[0] }
    }
    return nil
  }

  // MARK: Time

  /// Host time now: mach absolute time in nanoseconds, the clock the core
  /// stamps switches with (`showoff-record`'s `host_ns`).
  static func hostNowNs() -> UInt64 { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }

  /// The host time of an event stamped in Unix microseconds (the core's
  /// `hotkey.pressed at_unix_us`), by the distance from now on both clocks.
  static func hostNs(fromUnixUs unixUs: UInt64, nowUnixUs: UInt64? = nil, nowHostNs: UInt64? = nil) -> UInt64 {
    let unixNow = nowUnixUs ?? UInt64(max(Date().timeIntervalSince1970, 0) * 1_000_000)
    let hostNow = nowHostNs ?? hostNowNs()
    let agoNs = unixNow > unixUs ? (unixNow - unixUs) * 1000 : 0
    return hostNow > agoNs ? hostNow - agoNs : hostNow
  }

  /// `m:ss` or `h:mm:ss`.
  static func format(ms: UInt64) -> String {
    let total = Int(ms / 1000)
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60)
    return h > 0 ? String(format: "%d:%02d:%02d", h, m, s) : String(format: "%d:%02d", m, s)
  }
}
