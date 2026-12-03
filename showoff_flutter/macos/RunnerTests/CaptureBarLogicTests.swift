import CoreGraphics
import Foundation
import Testing

// The capture bar's pure logic (wave 20261202082141): the overlay's keys,
// which controls show, the Screenshot / Video / armed transitions, the timer
// and size steps, the settings each option writes, and the selection
// geometry (ratio lock, fixed size, handles, nudges). `CaptureBarLogic.swift`
// is compiled into this target too, so no app module is imported.

private func near(_ a: CGRect, _ b: CGRect, _ e: CGFloat = 0.001) -> Bool {
  abs(a.minX - b.minX) < e && abs(a.minY - b.minY) < e && abs(a.width - b.width) < e && abs(a.height - b.height) < e
}

struct CaptureBarKeyTests {
  @Test func barKeysAreMappedNotSwallowed() {
    let mapped = Set(OverlayKeys.keyMap.map(\.accelerator))
    for key in ["KeyM", "KeyA", "KeyP", "KeyE", "KeyT", "KeyX", "KeyO", "KeyY", "ArrowUp", "shift+ArrowLeft"] {
      #expect(mapped.contains(key), "\(key) mapped")
    }
    let swallowed = Set(OverlayKeys.swallowedKeys.map(\.accelerator))
    #expect(swallowed.isDisjoint(with: mapped))
    // Camera's key stays free for a later wave, and is still taken.
    #expect(swallowed.contains("KeyC") && !mapped.contains("KeyC"))
    #expect(swallowed.contains("shift+KeyM"))
    // Names are unique.
    let names = (OverlayKeys.keyMap + OverlayKeys.swallowedKeys).map(\.name)
    #expect(Set(names).count == names.count)
  }

  @Test func everyMappedKeyMeansSomethingSomewhere() {
    var video = CaptureBarState()
    video.kind = .video
    video.armed = true
    video.hasLastRegion = true
    var shot = CaptureBarState()
    shot.hasLastRegion = true
    for (name, _) in OverlayKeys.keyMap {
      #expect(video.action(forKey: name) != nil || shot.action(forKey: name) != nil, "\(name)")
    }
  }

  @Test func keysByState() {
    let shot = CaptureBarState()
    #expect(shot.action(forKey: "v") == .toggleKind)
    #expect(shot.action(forKey: "m") == nil)  // Video only.
    #expect(shot.action(forKey: "a") == nil)
    #expect(shot.action(forKey: "p") == .togglePointer)  // Both kinds.
    #expect(shot.action(forKey: "t") == .cycleTimer)
    #expect(shot.action(forKey: "e") == .toggleEdit)
    #expect(shot.action(forKey: "x") == .cycleSize)
    #expect(shot.action(forKey: "return") == .confirm)
    #expect(shot.action(forKey: "up") == nil)  // Only an armed selection moves.
    #expect(shot.action(forKey: "escape") == .cancel)
    #expect(shot.action(forKey: "swallow.KeyQ") == nil)

    var window = shot
    window.mode = .window
    #expect(window.action(forKey: "x") == nil)  // Size is for regions.

    var video = shot
    video.kind = .video
    #expect(video.action(forKey: "m") == .toggleMic)
    #expect(video.action(forKey: "a") == .toggleSystemAudio)
    #expect(video.action(forKey: "return") == .confirm)
    video.armed = true
    #expect(video.action(forKey: "return") == .record)
    #expect(video.action(forKey: "left") == .nudge(dx: -1, dy: 0))
    #expect(video.action(forKey: "shift.down") == .nudge(dx: 0, dy: 10))
  }

  @Test func pickTakesOnlyTargetKeys() {
    var pick = CaptureBarState()
    pick.pick = true
    pick.kind = .video  // Ignored in pick mode.
    #expect(!pick.isVideo)
    for key in ["v", "m", "a", "p", "t", "e", "x", "o", "y"] { #expect(pick.action(forKey: key) == nil, "\(key)") }
    #expect(pick.action(forKey: "w") == .setMode(.window))
    #expect(pick.action(forKey: "l") == .lastRegion)
    #expect(pick.action(forKey: "escape") == .cancel)
  }
}

struct CaptureBarControlTests {
  @Test func controlsPerState() {
    var s = CaptureBarState()
    #expect(
      s.controls == [
        .screenshot, .video, .text, .region, .window, .display, .lastRegion, .size, .pointer, .timer, .copyText, .edit,
      ])
    s.kind = .video
    #expect(s.controls.contains(.mic) && s.controls.contains(.systemAudio) && !s.controls.contains(.record))
    s.armed = true
    #expect(s.controls.last == .record)
  }

  @Test func pickShowsOnlyTargets() {
    var s = CaptureBarState()
    s.pick = true
    s.armed = true
    #expect(s.controls == [.region, .window, .display, .lastRegion])
  }

  @Test func enabledAndSelected() {
    var s = CaptureBarState()
    #expect(!s.isEnabled(.lastRegion))
    s.hasLastRegion = true
    #expect(s.isEnabled(.lastRegion))
    s.mode = .display
    #expect(!s.isEnabled(.size) && s.isSelected(.display) && !s.isSelected(.region))
    #expect(s.action(for: .size) == nil)
    #expect(s.isSelected(.screenshot) && !s.isSelected(.video))
    #expect(s.action(for: .record) == nil)  // Not shown unless armed.
  }

  @Test func everyControlHasAKey() {
    for c in CaptureBarControl.allCases { #expect(!CaptureBarState.key(c).isEmpty) }
  }
}

struct CaptureBarTransitionTests {
  @Test func screenshotToVideoToArmedAndBack() {
    var s = CaptureBarState()
    #expect(s.apply(.setKind(.video)) == [.videoChosen, .render])
    #expect(s.kind == .video)
    s.armed = true
    #expect(s.apply(.record) == [.record])
    // Back to Screenshot drops the held selection.
    #expect(s.apply(.toggleKind) == [.disarm, .render])
    #expect(s.kind == .screenshot && !s.armed)
    #expect(s.apply(.record) == [])
    #expect(s.apply(.setKind(.screenshot)) == [])
  }

  @Test func changingTargetDisarms() {
    var s = CaptureBarState()
    s.kind = .video
    s.armed = true
    #expect(s.apply(.setMode(.window)) == [.disarm, .persistMode, .render])
    #expect(!s.armed && s.mode == .window)
    #expect(s.apply(.swapRegionWindow) == [.persistMode, .render])
    #expect(s.mode == .region)
    #expect(s.apply(.setMode(.region)) == [])
  }

  @Test func pickNeverBecomesVideo() {
    var s = CaptureBarState()
    s.pick = true
    #expect(s.apply(.toggleKind) == [])
    #expect(s.kind == .screenshot)
    #expect(s.apply(.cycleTimer) == [] && s.apply(.togglePointer) == [] && s.apply(.toggleEdit) == [])
  }

  @Test func lastRegionNeedsOne() {
    var s = CaptureBarState()
    #expect(s.apply(.lastRegion) == [])
    s.hasLastRegion = true
    #expect(s.apply(.lastRegion) == [.confirmLastRegion])
  }

  @Test func optionsWriteTheirSettings() {
    var s = CaptureBarState()
    #expect(s.apply(.togglePointer) == [.setting(.bool("still_cursor", true)), .render])
    #expect(s.apply(.cycleTimer) == [.setting(.uint("still_delay_s", 3)), .render])
    #expect(s.apply(.toggleMic) == [])  // Not in Screenshot.
    s.kind = .video
    #expect(s.apply(.toggleMic) == [.setting(.bool("record_mic", true)), .render])
    #expect(s.apply(.toggleSystemAudio) == [.setting(.bool("record_system_audio", false)), .render])
    #expect(s.apply(.togglePointer) == [.setting(.bool("record_cursor", false)), .render])
    #expect(s.apply(.cycleTimer) == [.setting(.uint("record_countdown_s", 3)), .render])
    s.options.mic = false
    #expect(
      s.apply(.chooseMic("uid-1")) == [
        .setting(.string("record_mic_device", "uid-1")), .setting(.bool("record_mic", true)), .render,
      ])
    #expect(s.apply(.chooseMic(nil)) == [.setting(.string("record_mic_device", nil)), .render])
  }

  @Test func timerIsPerKind() {
    var s = CaptureBarState()
    s.options.countdownS = 5
    s.options.stillDelayS = 0
    #expect(s.timerS == 0)
    s.kind = .video
    #expect(s.timerS == 5)
    #expect(CaptureBarState.nextTimer(0) == 3 && CaptureBarState.nextTimer(5) == 10 && CaptureBarState.nextTimer(10) == 0)
    #expect(CaptureBarState.nextTimer(7) == 3)  // An odd stored value steps back on.
    #expect(CaptureBarState.timerLabel(0) == "Off" && CaptureBarState.timerLabel(10) == "10 s")
  }

  @Test func editFlipsTheSettingForThisCapture() {
    var s = CaptureBarState()
    s.options.openEditorAfterStill = true
    #expect(s.edit)
    _ = s.apply(.toggleEdit)
    #expect(s.editOverride == false && !s.edit)
    s.kind = .video
    #expect(!s.edit)  // The override holds for the kind chosen.
  }

  @Test func openKind() {
    #expect(CaptureOpenKind.remembered.resolve(remembered: .video) == .video)
    #expect(CaptureOpenKind.screenshot.resolve(remembered: .video) == .screenshot)
    #expect(CaptureOpenKind.video.resolve(remembered: .screenshot) == .video)
  }

  @Test func sizeCycles() {
    var s = CaptureBarState()
    var seen: [CaptureSize] = []
    for _ in CaptureSize.allCases {
      _ = s.apply(.cycleSize)
      seen.append(s.size)
    }
    #expect(seen.last == .free && Set(seen).count == CaptureSize.allCases.count)
    #expect(CaptureSize.hd1080.pixels == CGSize(width: 1920, height: 1080) && CaptureSize.hd1080.ratio == nil)
    #expect(CaptureSize.wide.ratio == CGFloat(16) / 9)
  }
}

struct SelectionGeometryTests {
  @Test func freeDragIsTheSpan() {
    let r = SelectionGeometry.drag(anchor: CGPoint(x: 100, y: 100), current: CGPoint(x: 40, y: 160), ratio: nil, fromCentre: false)
    #expect(near(r, CGRect(x: 40, y: 100, width: 60, height: 60)))
  }

  @Test func ratioGrowsToTheLargerSpan() {
    let a = CGPoint(x: 0, y: 0)
    let wide = SelectionGeometry.drag(anchor: a, current: CGPoint(x: 160, y: 10), ratio: 16.0 / 9.0, fromCentre: false)
    #expect(near(wide, CGRect(x: 0, y: 0, width: 160, height: 90)))
    let tall = SelectionGeometry.drag(anchor: a, current: CGPoint(x: -10, y: -100), ratio: 1, fromCentre: false)
    #expect(near(tall, CGRect(x: -100, y: -100, width: 100, height: 100)))
    #expect(abs(tall.width / tall.height - 1) < 0.0001)
  }

  @Test func optionGrowsFromTheCentre() {
    let r = SelectionGeometry.drag(anchor: CGPoint(x: 50, y: 50), current: CGPoint(x: 70, y: 60), ratio: nil, fromCentre: true)
    #expect(near(r, CGRect(x: 30, y: 40, width: 40, height: 20)))
    let k = SelectionGeometry.drag(anchor: CGPoint(x: 50, y: 50), current: CGPoint(x: 90, y: 51), ratio: 4.0 / 3.0, fromCentre: true)
    #expect(abs(k.width / k.height - 4.0 / 3.0) < 0.0001 && abs(k.midX - 50) < 0.0001 && abs(k.midY - 50) < 0.0001)
  }

  @Test func fixedSizeFollowsThePointerInPixels() {
    let bounds = CGRect(x: 0, y: 0, width: 1512, height: 982)
    let r = SelectionGeometry.fixed(pixels: CGSize(width: 1920, height: 1080), scale: 2, centre: CGPoint(x: 700, y: 500), in: bounds)
    #expect(near(r, CGRect(x: 220, y: 230, width: 960, height: 540)))
    // At an edge it stays on the display.
    let edge = SelectionGeometry.fixed(pixels: CGSize(width: 1280, height: 720), scale: 2, centre: CGPoint(x: 10, y: 975), in: bounds)
    #expect(near(edge, CGRect(x: 0, y: 982 - 360, width: 640, height: 360)))
    // Bigger than the display: the display.
    let big = SelectionGeometry.fixed(pixels: CGSize(width: 1920, height: 1080), scale: 1, centre: CGPoint(x: 600, y: 400), in: CGRect(x: 0, y: 0, width: 1280, height: 800))
    #expect(near(big, CGRect(x: 0, y: 0, width: 1280, height: 800)))
  }

  @Test func cornerResizeKeepsTheOppositeCornerAndTheRatio() {
    let start = CGRect(x: 100, y: 100, width: 160, height: 90)
    let free = SelectionGeometry.resize(start, handle: .topRight, to: CGPoint(x: 300, y: 250), ratio: nil, fromCentre: false)
    #expect(near(free, CGRect(x: 100, y: 100, width: 200, height: 150)))
    let locked = SelectionGeometry.resize(start, handle: .bottomLeft, to: CGPoint(x: 20, y: 80), ratio: 16.0 / 9.0, fromCentre: false)
    #expect(abs(locked.maxX - 260) < 0.001 && abs(locked.maxY - 190) < 0.001)
    #expect(abs(locked.width / locked.height - 16.0 / 9.0) < 0.0001)
  }

  @Test func edgeResize() {
    let start = CGRect(x: 100, y: 100, width: 100, height: 50)
    let right = SelectionGeometry.resize(start, handle: .right, to: CGPoint(x: 260, y: 0), ratio: nil, fromCentre: false)
    #expect(near(right, CGRect(x: 100, y: 100, width: 160, height: 50)))
    let top = SelectionGeometry.resize(start, handle: .top, to: CGPoint(x: 0, y: 200), ratio: 2, fromCentre: false)
    #expect(abs(top.minY - 100) < 0.001 && abs(top.height - 100) < 0.001 && abs(top.width - 200) < 0.001)
    #expect(abs(top.midX - 150) < 0.001)
    let centre = SelectionGeometry.resize(start, handle: .left, to: CGPoint(x: 120, y: 0), ratio: nil, fromCentre: true)
    #expect(near(centre, CGRect(x: 120, y: 100, width: 60, height: 50)))
  }

  @Test func nudgeMovesWholePixelsAndStaysOnTheDisplay() {
    let bounds = CGRect(x: 0, y: 0, width: 100, height: 100)
    let r = CGRect(x: 10, y: 10, width: 20, height: 20)
    // Down on screen is y down; the view is y up.
    #expect(near(SelectionGeometry.nudge(r, dx: 1, dy: 1, scale: 2, in: bounds), CGRect(x: 10.5, y: 9.5, width: 20, height: 20)))
    #expect(near(SelectionGeometry.nudge(r, dx: -100, dy: 0, scale: 1, in: bounds), CGRect(x: 0, y: 10, width: 20, height: 20)))
  }

  @Test func handlesAndHits() {
    let r = CGRect(x: 0, y: 0, width: 100, height: 50)
    #expect(SelectionGeometry.handles(of: r, side: 8).count == 8)
    #expect(SelectionGeometry.handle(at: CGPoint(x: 101, y: 51), of: r, side: 8, slop: 4) == .topRight)
    #expect(SelectionGeometry.handle(at: CGPoint(x: 50, y: -2), of: r, side: 8, slop: 4) == .bottom)
    #expect(SelectionGeometry.handle(at: CGPoint(x: 50, y: 25), of: r, side: 8, slop: 4) == nil)
  }
}

// Wave 20261203081857: the Text kind (`O`), Copy text on a screenshot (`Y`),
// what is remembered, and the words of a text result.
struct CaptureBarTextTests {
  @Test func textKeysAreMapped() {
    let map = Dictionary(uniqueKeysWithValues: OverlayKeys.keyMap.map { ($0.name, $0.accelerator) })
    #expect(map["o"] == "KeyO" && map["y"] == "KeyY")
    let swallowed = Set(OverlayKeys.swallowedKeys.map(\.accelerator))
    #expect(!swallowed.contains("KeyO") && !swallowed.contains("KeyY"))
    #expect(swallowed.contains("shift+KeyO"))
  }

  @Test func keysInText() {
    var s = CaptureBarState()
    s.kind = .text
    #expect(s.action(forKey: "o") == .toggleText)
    #expect(s.action(forKey: "v") == .toggleKind)
    #expect(s.action(forKey: "t") == .cycleTimer)  // Timer works as for a screenshot.
    #expect(s.action(forKey: "x") == .cycleSize)
    #expect(s.action(forKey: "r") == .setMode(.region) && s.action(forKey: "l") == .lastRegion)
    for key in ["p", "e", "y", "m", "a"] { #expect(s.action(forKey: key) == nil, "\(key)") }
    #expect(s.action(forKey: "return") == .confirm)
  }

  @Test func copyTextKeyIsScreenshotsAlone() {
    var s = CaptureBarState()
    #expect(s.action(forKey: "y") == .toggleCopyText)
    s.kind = .video
    #expect(s.action(forKey: "y") == nil)
    #expect(s.apply(.toggleCopyText) == [])
  }

  @Test func kindCycling() {
    var s = CaptureBarState()
    #expect(s.apply(.toggleText) == [.render])
    #expect(s.kind == .text && s.isText && !s.isScreenshot && !s.isVideo)
    #expect(s.apply(.toggleText) == [.render])  // O again: back to Screenshot.
    #expect(s.kind == .screenshot)
    _ = s.apply(.setKind(.text))
    #expect(s.apply(.toggleKind) == [.videoChosen, .render])  // V from Text: Video.
    #expect(s.kind == .video)
    #expect(s.apply(.toggleKind) == [.render] && s.kind == .screenshot)
    // Text from an armed video drops the selection.
    s.kind = .video
    s.armed = true
    #expect(s.apply(.toggleText) == [.disarm, .render])
    #expect(s.kind == .text && !s.armed)
    #expect(s.apply(.setKind(.text)) == [])
  }

  @Test func controlsInText() {
    var s = CaptureBarState()
    s.kind = .text
    #expect(s.controls == [.screenshot, .video, .text, .region, .window, .display, .lastRegion, .size, .timer])
    for hidden: CaptureBarControl in [.pointer, .edit, .copyText, .mic, .systemAudio, .record] {
      #expect(!s.controls.contains(hidden), "\(hidden)")
      #expect(s.action(for: hidden) == nil, "\(hidden)")
    }
    #expect(s.isSelected(.text) && !s.isSelected(.screenshot) && !s.isSelected(.video))
    #expect(s.action(for: .text) == .setKind(.text) && s.action(for: .timer) == .cycleTimer)
    // Size follows the target, as for a screenshot.
    s.mode = .window
    #expect(!s.isEnabled(.size) && s.action(for: .size) == nil)
  }

  @Test func controlsPerKindForCopyText() {
    var s = CaptureBarState()
    #expect(s.controls.contains(.copyText) && s.action(for: .copyText) == .toggleCopyText)
    #expect(!s.isSelected(.copyText))
    s.options.copyText = true
    #expect(s.isSelected(.copyText))
    s.kind = .video
    #expect(!s.controls.contains(.copyText) && s.action(for: .copyText) == nil)
  }

  @Test func pickShowsNoText() {
    var s = CaptureBarState()
    s.pick = true
    s.kind = .text  // Ignored in pick mode.
    #expect(!s.isText && !s.controls.contains(.text))
    #expect(s.action(forKey: "o") == nil && s.apply(.toggleText) == [] && s.apply(.toggleCopyText) == [])
  }

  @Test func textWaitsLikeAScreenshotAndHasNoPointerOrEditor() {
    var s = CaptureBarState()
    s.options.stillDelayS = 5
    s.options.countdownS = 3
    s.options.stillCursor = true
    s.options.openEditorAfterStill = true
    s.kind = .text
    #expect(s.timerS == 5)
    #expect(!s.pointer && !s.edit)
    #expect(s.apply(.cycleTimer) == [.setting(.uint("still_delay_s", 10)), .render])
    #expect(s.apply(.togglePointer) == [] && s.apply(.toggleEdit) == [])
    #expect(s.options.stillCursor && s.editOverride == nil)
  }

  @Test func copyTextWritesItsSetting() {
    var s = CaptureBarState()
    #expect(s.apply(.toggleCopyText) == [.setting(.bool("still_copy_text", true)), .render])
    #expect(s.options.copyText)
    #expect(s.apply(.toggleCopyText) == [.setting(.bool("still_copy_text", false)), .render])
  }

  @Test func textIsNeverRemembered() {
    #expect(CaptureKind.text.remembered(previous: .video) == .video)
    #expect(CaptureKind.text.remembered(previous: .screenshot) == .screenshot)
    #expect(CaptureKind.text.remembered(previous: .text) == .screenshot)
    #expect(CaptureKind.video.remembered(previous: .screenshot) == .video)
    #expect(CaptureKind.screenshot.remembered(previous: .video) == .screenshot)
    // The primary shortcut never opens in Text; the Text shortcut always does.
    #expect(CaptureOpenKind.remembered.resolve(remembered: .text) == .screenshot)
    #expect(CaptureOpenKind.text.resolve(remembered: .video) == .text)
  }

  @Test func hintsInText() {
    var s = CaptureBarState()
    s.kind = .text
    #expect(s.hint().hasPrefix("Drag over the text to copy it."))
    s.mode = .window
    #expect(s.hint() == "Click a window to copy its text, or press Return.")
    s.mode = .display
    #expect(s.hint() == "Click a display to copy its text, or press Return.")
    s.mode = .region
    s.size = .hd720
    #expect(s.hint().hasSuffix("frame to copy its text."))
  }

  @Test func lineCountWording() {
    #expect(TextCaptureWording.result(lines: 4, copied: true) == "Copied 4 lines")
    #expect(TextCaptureWording.result(lines: 1, copied: true) == "Copied 1 line")
    #expect(TextCaptureWording.result(lines: 0, copied: true) == "No text found")
    #expect(TextCaptureWording.result(lines: 0, copied: false) == "No text found")
    #expect(TextCaptureWording.result(lines: 2, copied: false) == "Found 2 lines, not copied")
    #expect(TextCaptureWording.lines(1) == "1 line" && TextCaptureWording.lines(0) == "0 lines")
  }

  @Test func thumbnailStatusWording() {
    #expect(TextCaptureWording.status(copied: true, textLines: nil) == ["copied"])
    #expect(TextCaptureWording.status(copied: false, textLines: nil) == [])
    #expect(TextCaptureWording.status(copied: false, textLines: 3) == ["copied 3 lines of text"])
    #expect(TextCaptureWording.status(copied: false, textLines: 1) == ["copied 1 line of text"])
    #expect(TextCaptureWording.status(copied: true, textLines: 0) == ["no text found", "picture copied"])
    #expect(TextCaptureWording.status(copied: false, textLines: 0) == ["no text found"])
  }

  @Test func lineCountFallsBackToTheText() {
    #expect(TextCaptureWording.count(lines: 2, text: "a\nb\nc") == 2)
    #expect(TextCaptureWording.count(lines: nil, text: "a\n\n b \n") == 2)
    #expect(TextCaptureWording.count(lines: nil, text: "") == 0)
  }

  @Test func failureWording() {
    #expect(TextCaptureWording.failure(code: "unsupported", message: "x") == "Text recognition is not available on this Mac")
    #expect(TextCaptureWording.failure(code: "internal", message: "boom") == "Could not read text: boom")
  }
}

// Wave 20261203081857-5: one selected look. Every control with an on or a
// value state reads selected exactly when it is on or not Off, in each kind,
// so the view needs no list of "choices" against "options".
struct CaptureBarSelectedTests {
  @Test func optionsReadSelectedWhenOn() {
    var s = CaptureBarState()
    for control: CaptureBarControl in [.pointer, .timer, .copyText, .edit, .size] {
      #expect(!s.isSelected(control), "\(control) off at first")
    }
    s.options.stillCursor = true
    s.options.copyText = true
    s.editOverride = true
    s.size = .square
    #expect(s.isSelected(.pointer) && s.isSelected(.copyText) && s.isSelected(.edit) && s.isSelected(.size))
    s.editOverride = false
    #expect(!s.isSelected(.edit))
  }

  @Test func timerIsSelectedWheneverNotOff() {
    var s = CaptureBarState()
    for delay: UInt32 in [0, 3, 5, 10] {
      s.options.stillDelayS = delay
      #expect(s.isSelected(.timer) == (delay != 0), "still \(delay)")
      #expect((CaptureBarState.timerLabel(delay) == "Off") == !s.isSelected(.timer))
    }
    s.kind = .video
    s.options.stillDelayS = 5
    for countdown: UInt32 in [0, 3, 5, 10] {
      s.options.countdownS = countdown
      #expect(s.isSelected(.timer) == (countdown != 0), "countdown \(countdown)")
    }
    s.kind = .text
    s.options.stillDelayS = 3
    #expect(s.isSelected(.timer))
  }

  @Test func audioReadsSelectedWhenOn() {
    var s = CaptureBarState()
    s.kind = .video
    s.armed = true
    s.options.mic = false
    s.options.systemAudio = false
    #expect(!s.isSelected(.mic) && !s.isSelected(.systemAudio))
    s.options.mic = true
    s.options.systemAudio = true
    s.options.recordCursor = true
    #expect(s.isSelected(.mic) && s.isSelected(.systemAudio) && s.isSelected(.pointer))
    // Record keeps its own (Recording Red) look; Last region is an action.
    #expect(!s.isSelected(.record) && !s.isSelected(.lastRegion))
  }
}
