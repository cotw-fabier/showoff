import AppKit
import CoreVideo
import IOSurface

// ============================================================================
// DEBUG STAND-IN. Not product code.
//
// Active only when SHOWOFF_SWIFT_FAKE is set in the environment. It answers
// the contract's settings, permission, capture, library, export and ui ops
// (codes 20 and up) in place of the core, so the Swift UI can be exercised
// while the real ops still answer `unsupported`. Hotkey ops always go to the
// real core. Replies and events are built as wire JSON and fed through
// `CoreClient.receive`, so the real decoding path is what runs.
//
//   SHOWOFF_SWIFT_FAKE=1        permission granted
//   SHOWOFF_SWIFT_FAKE=denied   permission denied, and the request is refused
//   SHOWOFF_SWIFT_FAKE=prompt   permission unknown, granted when requested
//
// Recording (wave 20261130195709): record.*, audio.devices, library.open
// and library.ack_recovered are faked too. A fake recording ticks like the
// real one: `record.state` on every change and once a second, made-up
// `record.levels` 15 times a second, and `record.stop` writes a poster,
// thumbnail and a placeholder `recording.mp4` (not a playable file) and
// sends `record.finished`. `library.open` only logs.
//
//   SHOWOFF_SWIFT_FAKE_MIC=granted|denied|prompt    microphone (default granted)
//   SHOWOFF_SWIFT_FAKE_INPUT=granted|denied|prompt  Input Monitoring (default granted)
//   SHOWOFF_SWIFT_FAKE_RECOVERED=<n>   n recovered recordings in the library at launch
//   SHOWOFF_SWIFT_FAKE_COUNTDOWN=3     record_countdown_s
//   SHOWOFF_SWIFT_FAKE_SETTINGS='{"record_mic":true,...}'  merged into the settings
//
// SHOWOFF_SWIFT_FAKE_SCRIPT injects events on a timer, for runs where no real
// input can be posted (a locked screen, CI). Entries are `seconds=what`,
// comma separated: `open:<mode>` is `ui.requested overlay.open`, `hot:<id>` is
// `hotkey.pressed` with that id, `screens` posts the display-change
// notification, `quit` ends the process. Recording entries: `autostop:<reason>`
// ends the running recording as the core would on its own (window_closed,
// display_removed, disk_low, stream_failed; with a `record.failed` unless the
// reason is `stopped`), `fail:<code>` sends a `record.failed` with no id,
// `recovered` adds a recovered recording (`library.changed recovered`),
// `devices` adds an input device (`audio.devices`). Example:
//   SHOWOFF_SWIFT_FAKE_SCRIPT="2=open:window,3=hot:overlay.key.d,4=hot:overlay.key.return,9=quit"
//   SHOWOFF_SWIFT_FAKE_SCRIPT="2=open:display,2.5=hot:overlay.key.v,3=hot:overlay.key.return,8=hot:capture.overlay,8.5=hot:hud.key.p,12=quit"
//
// Video editor (wave 20261130221546): the export queue is faked
// (export.presets, enqueue, jobs, cancel, retry, remove). A job runs about
// 3 s with `export.progress` four times a second, writes a placeholder file
// (not playable), sets the item's `exported_path` and sends `library.changed
// exported`. Jobs run one at a time. `export.run {clipboard}` on an edited
// video with no current export queues a job first and replies when it is done
// (decision 12). video.* is Dart's and not faked. Script entries: `edit`
// marks the newest recording edited (writes its `project.json`), `export`
// queues a job for it as Dart's export panel would, `exportfail` queues one
// that fails halfway, `exportclip` queues one with destination clipboard.
//   SHOWOFF_SWIFT_FAKE_SCRIPT="1=hot:capture.overlay,1.5=hot:overlay.key.v,2=hot:overlay.key.return,4=hot:hud.key.s,6=edit,6.5=export,7=export,14=quit"
//
// Import and storyboards (wave 20261201002821): `library.import` makes a
// still (placeholder picture of the image's size, when it decodes) or a
// placeholder video item per path, `unsupported_format` for anything else,
// with `library.import_progress` per file and `library.changed imported`.
// Nothing is read beyond the image header; the files are not copied.
// `storyboard.create` makes a storyboard item with the given ids as slides.
//
// The live show (wave 20261201054417): show.create (slide scenes from the
// ids), show.get, show.start (countdown from show_countdown_s, default 3),
// show.switch / next / prev, pause, resume, marker, stop (a show item, then
// `library.changed show_recorded`) and cancel. `show.state` on every change
// and once a second; live scenes set `stage:"hidden"` and a window scene's
// `activate_pid`. The plan, availability and recording are made up; nothing
// is captured. Script entries: `show` makes a show of four scenes (slide,
// the main display, the frontmost other app's window, slide) and starts it
// as Dart's Go live would (no stage window unless Dart registered one);
// `showkey:<n>` switches to the scene with key n, `shownext`, `showprev`;
// `showhotkeys` marks two global shortcuts as taken; `showlost` marks a
// source as failed.
//   SHOWOFF_SWIFT_FAKE_SCRIPT="1=show,6=showkey:2,9=showkey:3,12=shownext,14=hot:capture.overlay,14.3=hot:showhud.key.1,18=hot:showhud.key.s,22=quit"
//
// Live annotation (wave 20261201065826): live.* (180 to 192). A fake session
// in global points: gestures make objects whose display lists are built here
// (stroke outlines flattened to polygons, ellipses, text, mattes), one undo
// step per gesture, select / move / remove / set_text, clear, undo, redo,
// hit test, fade (objects removed after hold + out), the end of the session
// when the screen is empty, no pointer tool is on and the mode is pointing.
// `live.lens` presents a generated test-pattern IOSurface on the lens token
// 30 times a second (no screen is captured). Script entries: `live` (start,
// drawing), `livepoint` (click-through), `livedraw` (drawing), `livestroke`
// (a wave across the main display as gestures would make it), `liveshapes`
// (a rectangle, an ellipse, an arrow, a highlight, a step, a text and a
// spotlight), `livefade` (fade on, then a stroke), `livegeom:<dx>:<dy>`
// (every object so far belongs to fake window 4242, offset by dx, dy and
// clipped to the main display's left half), `livehide` (that window
// minimised), `livetext` (a text object being typed), `livelaser`,
// `livespot`, `livelens` (pointer tools), `liverec` (as if a recording
// kept the strokes), `liveclear`, `liveundo`, `livestop`.
//   SHOWOFF_SWIFT_FAKE_SCRIPT="1=live,2=liveshapes,3=livestroke,5=livegeom:120:40,7=livehide,8=livegeom:0:0,9=livepoint,10=livelaser,12=liveclear,13=livestop,14=quit"
//
// The capture bar (wave 20261202082141): the new settings with their
// defaults; `capture.take {edit}` and `record.start {edit}` (absent: the
// `open_editor_after_*` settings) send `capture.finished` / `record.finished`
// with `opened_editor` and then `ui.requested editor.open`. `cursor` is
// accepted and ignored (nothing is captured). `record.meter {on}` sends
// made-up `record.levels {mic_dbfs}` 15 times a second while on, refused
// with `permission_denied` when SHOWOFF_SWIFT_FAKE_MIC is not granted.
//
// Text (wave 20261203081857): `capture.text` answers a few canned lines (no
// recognition runs; nothing is read from the screen) for a target or a still
// `{id}`, and `capture.take {copy_text}` (absent: `still_copy_text`) sends
// `capture.finished` with `text_lines`, else `text_lines: null`. When text is
// found it is on the clipboard in place of the picture and `copied` is true;
// with none, `copy_after_capture` applies as usual (notes -1, the contract).
// Nothing touches the real pasteboard.
//   SHOWOFF_SWIFT_FAKE_TEXT=<n>            n canned lines (default 4; 0 is "No text found")
//   SHOWOFF_SWIFT_FAKE_TEXT=unsupported    `capture.text` fails `unsupported`
//
// Files go under SHOWOFF_DATA_DIR (or the temp directory) in `swift-fake/`.
// Nothing touches the pasteboard, Finder or the real library.
// ============================================================================
@MainActor
final class CoreFake {
  private weak var client: CoreClient?
  private let directory: URL
  private var permission: String
  private let grantsOnRequest: Bool
  private var micGrantsOnRequest = true
  private var inputGrantsOnRequest = true
  private var items: [[String: Any]] = []
  private var settings: [String: Any] = [
    "primary_shortcut": "cmd+shift+2", "copy_after_capture": true, "save_after_capture": false,
    "show_thumbnail": true, "still_format": "png", "jpeg_quality": 90, "export_dir": "", "library_dir": "",
    "retention_days": NSNull(),
    "record_codec": "hevc", "record_fps": 60, "record_mic": false, "record_mic_device": NSNull(),
    "record_system_audio": true, "record_countdown_s": 0, "record_clicks": true, "record_keys": false,
    "shortcut_record_stop": NSNull(), "shortcut_record_pause": NSNull(), "shortcut_record_marker": NSNull(),
    "editor_cursor_size": 1.0, "editor_cursor_smoothing": 0.5, "editor_click_rings": true,
    "editor_hide_idle_cursor": false, "export_preset": "mp4-source",
    // Wave 20261202082141 (the capture bar).
    "open_editor_after_still": false, "open_editor_after_recording": false, "record_cursor": true,
    "still_delay_s": 0, "still_cursor": false, "shortcut_screenshot_open": NSNull(),
    "shortcut_record_open": NSNull(),
    // Wave 20261203081857 (text).
    "still_copy_text": false, "shortcut_text_open": NSNull(),
  ]
  private var micPermission = "granted"
  private var inputPermission = "granted"
  private var devices: [[String: Any]] = [
    ["id": "fake-builtin-mic", "name": "MacBook Pro Microphone (fake)", "default": true, "channels": 1],
    ["id": "fake-usb-mic", "name": "USB Audio Interface (fake)", "default": false, "channels": 2],
  ]
  // The fake recording.
  private var rec: [String: Any]?
  private var recPhase = ""
  private var recTarget: [String: Any] = [:]
  /// `record.meter` (wave 20261202082141).
  private var meterTicker: Timer?
  /// `record.start`'s `edit`, resolved against the setting.
  private var recEdit = false
  private var recElapsedBefore: Double = 0  // seconds recorded before the current segment
  private var recSegmentStart: Date?
  private var recCountdownEnd: Date?
  private var recMarkers: [Int] = []
  private var recTicker: Timer?
  private var recTicks = 0
  private var levelPhase = 0.0
  private var surfaces: [UInt64: IOSurface] = [:]
  private var nextToken: UInt64 = 1
  private var counter = 0
  // The fake render queue.
  private var jobs: [[String: Any]] = []
  private var nextJob = 1
  private var jobTicker: Timer?
  /// `export.run` replies waiting for a job: job id to request id.
  private var runWaiting: [Int: UInt64] = [:]
  // The fake show.
  private var plans: [String: [String: Any]] = [:]
  private var showRun: [String: Any]?
  private var showNumber: UInt64 = 0
  private var showPhase = ""
  private var showSceneIndex = 0
  private var showElapsedBefore: Double = 0
  private var showSegmentStart: Date?
  private var showSceneStart = Date()
  private var showCountdownEnd: Date?
  private var showTicker: Timer?
  private var showSwitches: [[String: Any]] = []
  private var showHotkeysFailed: [String] = []
  private var showLost = false
  // The fake live annotation (wave 20261201065826).
  private var liveFake = FakeLive()

  init(client: CoreClient, scenario: String) {
    self.client = client
    permission = scenario == "denied" ? "denied" : scenario == "prompt" ? "unknown" : "granted"
    grantsOnRequest = scenario != "denied"
    let root = ProcessInfo.processInfo.environment["SHOWOFF_DATA_DIR"] ?? NSTemporaryDirectory()
    directory = URL(fileURLWithPath: root).appendingPathComponent("swift-fake")
    try? FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    let environment = ProcessInfo.processInfo.environment
    func scenarioPermission(_ value: String?) -> String {
      switch value {
      case "denied": return "denied"
      case "prompt": return "unknown"
      default: return "granted"
      }
    }
    micPermission = scenarioPermission(environment["SHOWOFF_SWIFT_FAKE_MIC"])
    inputPermission = scenarioPermission(environment["SHOWOFF_SWIFT_FAKE_INPUT"])
    micGrantsOnRequest = environment["SHOWOFF_SWIFT_FAKE_MIC"] != "denied"
    inputGrantsOnRequest = environment["SHOWOFF_SWIFT_FAKE_INPUT"] != "denied"
    if let countdown = environment["SHOWOFF_SWIFT_FAKE_COUNTDOWN"].flatMap(Int.init) {
      settings["record_countdown_s"] = countdown
    }
    if let json = environment["SHOWOFF_SWIFT_FAKE_SETTINGS"]?.data(using: .utf8),
      let extra = (try? JSONSerialization.jsonObject(with: json)) as? [String: Any]
    {
      settings.merge(extra) { _, new in new }
    }
    log("active, scenario \(scenario), files in \(directory.path)")
    for _ in 0..<(environment["SHOWOFF_SWIFT_FAKE_RECOVERED"].flatMap(Int.init) ?? 0) { addRecovered(announce: false) }
    runScript(ProcessInfo.processInfo.environment["SHOWOFF_SWIFT_FAKE_SCRIPT"] ?? "")
  }

  private func runScript(_ script: String) {
    for entry in script.split(separator: ",") {
      let parts = entry.split(separator: "=", maxSplits: 1)
      guard parts.count == 2, let delay = Double(parts[0]) else { continue }
      let what = String(parts[1])
      DispatchQueue.main.asyncAfter(deadline: .now() + delay) { [self] in
        MainActor.assumeIsolated {
          log("script: \(what)")
          if what == "quit" {
            NSApp.terminate(nil)
          } else if what == "screens" {
            // As if a display had been attached or removed.
            NotificationCenter.default.post(name: NSApplication.didChangeScreenParametersNotification, object: NSApp)
          } else if what.hasPrefix("open:") {
            event("ui.requested", ["action": "overlay.open", "args": ["mode": String(what.dropFirst(5))]])
          } else if what.hasPrefix("autostop:") {
            autoStop(reason: String(what.dropFirst(9)))
          } else if what.hasPrefix("fail:") {
            let code = String(what.dropFirst(5))
            event("record.failed", ["code": code, "message": "fake failure (\(code))"])
          } else if what == "recovered" {
            addRecovered(announce: true)
          } else if what == "devices" {
            devices.append([
              "id": "fake-mic-\(devices.count)", "name": "Headset \(devices.count) (fake)", "default": false,
              "channels": 1,
            ])
            event("audio.devices", ["inputs": devices])
          } else if what == "edit" {
            markNewestVideoEdited()
          } else if ["export", "exportfail", "exportclip"].contains(what) {
            guard let video = items.first(where: { $0["kind"] as? String == "video" }) else {
              return log("\(what): no recording in the fake library")
            }
            _ = enqueue(
              itemId: video["id"] as? String ?? "", presetId: "mp4-source",
              destination: what == "exportclip" ? "clipboard" : "file", fails: what == "exportfail")
          } else if what == "show" {
            fakeShowFromScript()
          } else if what.hasPrefix("showkey:") {
            guard let key = Int(what.dropFirst(8)), let id = showScenes().first(where: { $0["key"] as? Int == key })?["id"] as? String
            else { return log("\(what): no such scene") }
            showSwitchTo(scene: id)
          } else if what == "shownext" || what == "showprev" {
            showStep(by: what == "shownext" ? 1 : -1)
          } else if what == "showhotkeys" {
            showHotkeysFailed = ["ctrl+alt+Digit3", "ctrl+alt+ArrowRight"]
            showEmit()
          } else if what == "showlost" {
            showLost = true
            showEmit()
          } else if what.hasPrefix("live") {
            liveScript(what)
          } else if what.hasPrefix("hot:") {
            event("hotkey.pressed", ["id": String(what.dropFirst(4)), "at_unix_us": Int(Date().timeIntervalSince1970 * 1e6)])
          }
        }
      }
    }
  }

  func handles(_ op: CoreOp) -> Bool { op.rawValue >= 20 }

  func takeSurface(_ token: UInt64) -> IOSurface? { surfaces.removeValue(forKey: token) }

  func handle(_ op: CoreOp, id: UInt64, payload: Data?) {
    let request = payload.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any] ?? [:]
    log("\(op) \(payload.flatMap { String(data: $0, encoding: .utf8) } ?? "")")
    // Reply on a later turn of the run loop, as the real core does.
    DispatchQueue.main.async { [self] in
      MainActor.assumeIsolated { answer(op, id: id, request: request) }
    }
  }

  private func answer(_ op: CoreOp, id: UInt64, request: [String: Any]) {
    switch op {
    case .settingsGet:
      ok(id, settings)
    case .settingsSet:
      settings.merge(request) { _, new in new }
      ok(id, settings)
      event("settings.changed", ["settings": settings])
    case .permissionStatus:
      ok(id, permissions())
    case .permissionRequest:
      switch request["kind"] as? String {
      case "microphone": if micGrantsOnRequest { micPermission = "granted" } else { micPermission = "denied" }
      case "input_monitoring": if inputGrantsOnRequest { inputPermission = "granted" } else { inputPermission = "denied" }
      default: if grantsOnRequest { permission = "granted" }
      }
      ok(id, permissions())
    case .captureContent:
      ok(id, ["displays": displays(), "windows": windows()])
    case .captureSnapshot:
      snapshot(id, display: (request["display"] as? NSNumber)?.uint32Value ?? 0)
    case .captureTake:
      take(
        id, target: request["target"] as? [String: Any] ?? [:],
        edit: request["edit"] as? Bool ?? settings["open_editor_after_still"] as? Bool ?? false,
        copyText: request["copy_text"] as? Bool ?? settings["still_copy_text"] as? Bool ?? false)
    case .captureText:
      captureText(id, request: request)
    case .libraryList:
      let limit = (request["limit"] as? Int) ?? 50
      ok(id, ["items": Array(items.prefix(limit)), "total": items.count])
    case .libraryGet:
      if let item = find(request) { ok(id, item) } else { fail(id, "not_found", "no such capture") }
    case .libraryDelete:
      guard let item = find(request) else { return fail(id, "not_found", "no such capture") }
      items.removeAll { $0["id"] as? String == item["id"] as? String }
      ok(id, [:])
      event("library.changed", ["reason": "removed", "id": item["id"] ?? ""])
    case .libraryReveal:
      if find(request) != nil { ok(id, [:]) } else { fail(id, "not_found", "no such capture") }
    case .exportRun:
      guard let item = find(request) else { return fail(id, "not_found", "no such capture") }
      if item["kind"] as? String == "video", item["edited"] as? Bool == true, item["exported_path"] == nil,
        request["destination"] as? String == "clipboard"
      {
        // Decision 12: render with the default preset first, then copy.
        let job = enqueue(
          itemId: item["id"] as? String ?? "", presetId: settings["export_preset"] as? String ?? "mp4-source",
          destination: "clipboard", fails: false)
        runWaiting[job] = id
      } else if request["destination"] as? String == "file" {
        let path = directory.appendingPathComponent("ShowOff export \(item["id"] ?? "").png").path
        try? FileManager.default.copyItem(atPath: item["media_path"] as? String ?? "", toPath: path)
        ok(id, ["path": path])
      } else {
        ok(id, [:])
      }
    case .uiRequest:
      ok(id, [:])
      event("ui.requested", ["action": request["action"] ?? "", "args": request["args"] ?? [:]])
    case .libraryOpen:
      // Logged only: the fake opens nothing.
      if find(request) != nil { ok(id, [:]) } else { fail(id, "not_found", "no such capture") }
    case .libraryAckRecovered:
      guard let index = items.firstIndex(where: { $0["id"] as? String == request["id"] as? String }) else {
        return fail(id, "not_found", "no such capture")
      }
      items[index]["recovered"] = false
      ok(id, items[index])
      event("library.changed", ["reason": "updated", "id": request["id"] ?? ""])
    case .recordPrepare:
      ok(id, [:])
    case .recordStart:
      recordStart(id, request: request)
    case .recordPause, .recordResume:
      guard rec != nil else { return fail(id, "not_recording", "nothing is recording") }
      if op == .recordPause, recPhase == "recording" {
        recElapsedBefore = elapsedSeconds()
        recSegmentStart = nil
        recPhase = "paused"
      } else if op == .recordResume, recPhase == "paused" {
        recSegmentStart = Date()
        recPhase = "recording"
      }
      replyState(id)
    case .recordMarker:
      guard rec != nil else { return fail(id, "not_recording", "nothing is recording") }
      let at = Int(elapsedSeconds() * 1000)
      recMarkers.append(at)
      ok(id, ["at_ms": at])
      event("record.state", ["state": recState()])
    case .recordSetMic:
      guard var current = rec else { return fail(id, "not_recording", "nothing is recording") }
      var mic = current["mic"] as? [String: Any] ?? [:]
      if let enabled = request["enabled"] as? Bool {
        if enabled, micPermission != "granted" { return fail(id, "permission_denied", "Microphone is not allowed") }
        mic["enabled"] = enabled
      }
      if request.keys.contains("device") {
        let uid = request["device"] as? String
        let device = devices.first { $0["id"] as? String == uid } ?? devices.first { $0["default"] as? Bool == true }
        mic["device"] = uid
        mic["device_name"] = device?["name"]
        if uid == nil { mic.removeValue(forKey: "device") }
      }
      current["mic"] = mic
      rec = current
      replyState(id)
    case .recordStatus:
      ok(id, ["state": rec == nil ? NSNull() : recState()])
    case .recordStop:
      guard rec != nil else { return fail(id, "not_recording", "nothing is recording") }
      finishRecording(reply: id, reason: "stopped")
    case .recordDiscard:
      guard rec != nil else { return fail(id, "not_recording", "nothing is recording") }
      endRecording()
      ok(id, [:])
      event("record.state", ["state": NSNull()])
    case .recordRestart:
      guard rec != nil else { return fail(id, "not_recording", "nothing is recording") }
      let target = recTarget
      let mic = (rec?["mic"] as? [String: Any])?["enabled"] as? Bool ?? false
      endRecording()
      recordStart(id, request: ["target": target, "mic": mic])
    case .recordMeter:
      // Wave 20261202082141: made-up `record.levels` (mic only) while on;
      // refused as the core does when the microphone is not allowed.
      meterTicker?.invalidate()
      meterTicker = nil
      guard request["on"] as? Bool == true else { return ok(id, [:]) }
      guard micPermission == "granted" else { return fail(id, "permission_denied", "record.meter: microphone") }
      ok(id, [:])
      guard rec == nil else { return }
      meterTicker = Timer.scheduledTimer(withTimeInterval: 1.0 / 15, repeats: true) { [weak self] _ in
        MainActor.assumeIsolated {
          self?.event("record.levels", ["mic_dbfs": Double.random(in: -45 ... -8)])
        }
      }
    case .audioDevices:
      ok(id, ["inputs": devices])
    case .exportPresets:
      ok(id, ["presets": Self.presets])
    case .exportEnqueue:
      guard let item = find(request) else { return fail(id, "not_found", "no such capture") }
      let job = enqueue(
        itemId: item["id"] as? String ?? "",
        presetId: request["preset_id"] as? String ?? settings["export_preset"] as? String ?? "mp4-source",
        destination: request["destination"] as? String ?? "file", fails: false)
      ok(id, jobs.first { $0["id"] as? Int == job } ?? [:])
    case .exportJobs:
      ok(id, ["jobs": jobs])
    case .exportCancel, .exportRetry, .exportRemove:
      guard let index = jobs.firstIndex(where: { $0["id"] as? Int == request["job"] as? Int }) else {
        return fail(id, "job_not_found", "no such export job")
      }
      let state = jobs[index]["state"] as? String ?? ""
      switch op {
      case .exportCancel:
        if state == "queued" || state == "running" { finishJob(at: index, state: "cancelled", error: nil) }
        ok(id, jobs[index])
      case .exportRetry:
        guard state == "failed" || state == "cancelled" else { return fail(id, "invalid", "only a failed job is retried") }
        let job = enqueue(
          itemId: jobs[index]["item_id"] as? String ?? "", presetId: jobs[index]["preset_id"] as? String ?? "",
          destination: jobs[index]["destination"] as? String ?? "file", fails: false)
        ok(id, jobs.first { $0["id"] as? Int == job } ?? [:])
      default:
        guard state != "running" else { return fail(id, "invalid", "cancel a running job first") }
        jobs.remove(at: index)
        ok(id, [:])
      }
    case .libraryImport:
      fakeImport(id, paths: request["paths"] as? [String] ?? [])
    case .storyboardCreate:
      let ids = request["ids"] as? [String] ?? []
      let slides = ids.compactMap { slide in items.first { $0["id"] as? String == slide } }
      guard !slides.isEmpty else { return fail(id, "invalid_argument", "storyboard.create needs existing ids") }
      counter += 1
      let itemId = "fake-storyboard-\(counter)"
      let bundle = directory.appendingPathComponent("\(itemId).showoff")
      try? FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
      let thumb = bundle.appendingPathComponent("thumb.png")
      writePNG(width: 480, height: 270, label: "storyboard of \(slides.count)", to: thumb)
      let item: [String: Any] = [
        "id": itemId, "kind": "storyboard", "created_unix_ms": Int(Date().timeIntervalSince1970 * 1000),
        "width_px": 1920, "height_px": 1080, "scale": 1, "title": request["title"] ?? "Fake storyboard",
        "source": ["kind": "import"], "bundle_path": bundle.path, "media_path": thumb.path,
        "thumb_path": thumb.path, "edited": false, "bytes": 0, "slides": slides.count,
        "duration_ms": slides.reduce(0) { $0 + (($1["duration_ms"] as? Int) ?? 5000) },
      ]
      items.insert(item, at: 0)
      ok(id, item)
      event("library.changed", ["reason": "added", "id": itemId])
    case .showCreate, .showGet, .showStart, .showSwitch, .showNext, .showPrev, .showPause, .showResume, .showMarker,
      .showStop, .showCancel:
      answerShow(op, id: id, request: request)
    case .liveStart, .liveMode, .liveTool, .liveGesture, .liveAnnot, .liveClear, .liveUndo, .liveRedo, .liveHitTest,
      .livePointer, .liveStop, .liveScene, .liveLens:
      answerLive(op, id: id, request: request)
    default:
      fail(id, "unsupported", "the Swift fake does not implement \(op)")
    }
  }

  // MARK: The fake show (wave 20261201054417)

  private func answerShow(_ op: CoreOp, id: UInt64, request: [String: Any]) {
    switch op {
    case .showCreate:
      let ids = request["ids"] as? [String] ?? []
      let scenes: [[String: Any]] = ids.compactMap { slide in items.first { $0["id"] as? String == slide } }
        .enumerated().map { index, item in
          var scene: [String: Any] = [
            "id": "scene-\(index + 1)", "label": item["title"] as? String ?? "Slide \(index + 1)", "fill": false,
            "source": ["kind": item["kind"] as? String == "video" ? "clip" : "slide", "media": ["id": item["id"] ?? ""]],
          ]
          if index < 9 { scene["key"] = index + 1 }
          return scene
        }
      let item = makeShowItem(title: request["title"] as? String ?? "Fake show", scenes: scenes)
      ok(id, item)
      event("library.changed", ["reason": "added", "id": item["id"] ?? ""])
    case .showGet:
      guard let itemId = request["id"] as? String, let plan = plans[itemId] else {
        return fail(id, "not_found", "no such show")
      }
      let scenes = plan["scenes"] as? [[String: Any]] ?? []
      ok(id, [
        "id": itemId, "plan": plan, "recorded": false,
        "scenes": scenes.map { ["scene": $0["id"] ?? "", "available": true] },
      ])
    case .showStart:
      guard showRun == nil, rec == nil else { return fail(id, "busy", "a recording or show is running") }
      guard let itemId = request["id"] as? String, plans[itemId] != nil else { return fail(id, "not_found", "no such show") }
      startShow(itemId: itemId, countdown: request["countdown_s"] as? Int ?? settings["show_countdown_s"] as? Int ?? 3)
      ok(id, showState())
      showEmit()
    case .showSwitch:
      guard showRun != nil else { return fail(id, "invalid_state", "no show is running") }
      guard let scene = request["scene"] as? String, showScenes().contains(where: { $0["id"] as? String == scene }) else {
        return fail(id, "not_found", "no such scene")
      }
      showSwitchTo(scene: scene)
      ok(id, showState())
    case .showNext, .showPrev:
      guard showRun != nil else { return fail(id, "invalid_state", "no show is running") }
      showStep(by: op == .showNext ? 1 : -1)
      ok(id, showState())
    case .showPause, .showResume:
      guard showRun != nil else { return fail(id, "invalid_state", "no show is running") }
      if op == .showPause, showPhase == "live" {
        showElapsedBefore = showElapsed()
        showSegmentStart = nil
        showPhase = "paused"
      } else if op == .showResume, showPhase == "paused" {
        showSegmentStart = Date()
        showPhase = "live"
      }
      ok(id, showState())
      showEmit()
    case .showMarker:
      guard showRun != nil else { return fail(id, "invalid_state", "no show is running") }
      ok(id, showState())
    case .showStop:
      guard let run = showRun else { return fail(id, "invalid_state", "no show is running") }
      showPhase = "stopping"
      showEmit()
      let duration = Int(showElapsed() * 1_000_000)
      let itemId = run["id"] as? String ?? ""
      DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [self] in
        MainActor.assumeIsolated {
          endShow()
          if let index = items.firstIndex(where: { $0["id"] as? String == itemId }) {
            items[index]["edited"] = true
            items[index]["duration_ms"] = duration / 1000
          }
          let item = items.first { $0["id"] as? String == itemId } ?? [:]
          ok(id, ["item": item, "duration_us": duration, "sources": 1])
          event("show.state", ["state": NSNull()])
          event("library.changed", ["reason": "show_recorded", "id": itemId])
        }
      }
    case .showCancel:
      guard showRun != nil else { return fail(id, "invalid_state", "no show is running") }
      endShow()
      ok(id, [:])
      event("show.state", ["state": NSNull()])
    default:
      answerLive(op, id: id, request: request)
    }
  }

  private func makeShowItem(title: String, scenes: [[String: Any]]) -> [String: Any] {
    counter += 1
    let itemId = "fake-show-\(counter)"
    let bundle = directory.appendingPathComponent("\(itemId).showoff")
    try? FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
    let thumb = bundle.appendingPathComponent("thumb.png")
    writePNG(width: 480, height: 270, label: "show of \(scenes.count)", to: thumb)
    plans[itemId] = [
      "version": 1, "title": title, "output": ["width": 1920, "height": 1080],
      "background": ["r": 0, "g": 0, "b": 0, "a": 1], "scenes": scenes,
    ]
    let item: [String: Any] = [
      "id": itemId, "kind": "show", "created_unix_ms": Int(Date().timeIntervalSince1970 * 1000), "width_px": 1920,
      "height_px": 1080, "scale": 1, "title": title, "source": ["kind": "import"], "bundle_path": bundle.path,
      "media_path": thumb.path, "thumb_path": thumb.path, "edited": false, "bytes": 0, "scenes": scenes.count,
    ]
    items.insert(item, at: 0)
    return item
  }

  /// The `show` script entry: four scenes, two of them live, started at once.
  private func fakeShowFromScript() {
    let mainDisplay = NSScreen.screens.first?.displayID ?? 0
    let front = windows().first
    var scenes: [[String: Any]] = [
      ["id": "scene-1", "label": "Title slide", "key": 1, "fill": false, "notes": "Say hello.",
       "source": ["kind": "slide", "media": ["id": "fake"]]],
      ["id": "scene-2", "label": "Main display", "key": 2, "fill": false,
       "source": ["kind": "display", "display": mainDisplay]],
    ]
    if let front {
      scenes.append([
        "id": "scene-3", "label": front["app"] as? String ?? "Window", "key": 3, "fill": false,
        "source": ["kind": "window", "window": front["id"] ?? 0, "app_name": front["app"] ?? ""],
      ])
    }
    scenes.append([
      "id": "scene-4", "label": "Thanks", "key": 4, "fill": true, "source": ["kind": "slide", "media": ["id": "fake"]],
    ])
    let item = makeShowItem(title: "Fake show", scenes: scenes)
    event("library.changed", ["reason": "added", "id": item["id"] ?? ""])
    startShow(itemId: item["id"] as? String ?? "", countdown: settings["show_countdown_s"] as? Int ?? 3)
    showEmit()
  }

  private func startShow(itemId: String, countdown: Int) {
    showNumber += 1
    showRun = ["id": itemId]
    showSceneIndex = 0
    showElapsedBefore = 0
    showSwitches = []
    showHotkeysFailed = []
    showLost = false
    if countdown > 0 {
      showPhase = "countdown"
      showCountdownEnd = Date().addingTimeInterval(TimeInterval(countdown))
      showSegmentStart = nil
    } else {
      showPhase = "live"
      showSegmentStart = Date()
    }
    showSceneStart = Date()
    showTicker?.invalidate()
    var ticks = 0
    showTicker = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self, self.showRun != nil else { return }
        ticks += 1
        if self.showPhase == "countdown", let end = self.showCountdownEnd, end.timeIntervalSinceNow <= 0 {
          self.showPhase = "live"
          self.showSegmentStart = Date()
          self.showSceneStart = Date()
          self.showCountdownEnd = nil
          self.showEmit()
        } else if ticks % 4 == 0 {
          self.showEmit()
        }
      }
    }
  }

  private func endShow() {
    showTicker?.invalidate()
    showTicker = nil
    showRun = nil
    showPhase = ""
  }

  private func showScenes() -> [[String: Any]] {
    guard let itemId = showRun?["id"] as? String else { return [] }
    return plans[itemId]?["scenes"] as? [[String: Any]] ?? []
  }

  private func showSwitchTo(scene: String) {
    guard let index = showScenes().firstIndex(where: { $0["id"] as? String == scene }) else { return }
    showSceneIndex = index
    showSceneStart = Date()
    showSwitches.append(["at_us": Int(showElapsed() * 1_000_000), "scene": scene])
    showEmit()
  }

  private func showStep(by delta: Int) {
    let scenes = showScenes()
    guard !scenes.isEmpty else { return }
    let index = min(max(showSceneIndex + delta, 0), scenes.count - 1)
    if let id = scenes[index]["id"] as? String { showSwitchTo(scene: id) }
  }

  private func showElapsed() -> Double {
    showElapsedBefore + (showSegmentStart.map { Date().timeIntervalSince($0) } ?? 0)
  }

  private func showState() -> [String: Any] {
    guard let run = showRun else { return [:] }
    let scenes = showScenes()
    let scene = scenes.indices.contains(showSceneIndex) ? scenes[showSceneIndex] : [:]
    let source = scene["source"] as? [String: Any] ?? [:]
    let kind = source["kind"] as? String ?? "slide"
    let live = ["display", "window", "region"].contains(kind)
    var state: [String: Any] = [
      "show": showNumber, "id": run["id"] ?? "", "state": showPhase, "scene": scene["id"] ?? "",
      "scene_index": showSceneIndex, "scenes": scenes.count, "scene_kind": kind,
      "stage": live ? "hidden" : "shown", "elapsed_ms": Int(showElapsed() * 1000),
      "scene_elapsed_ms": showPhase == "live" ? Int(Date().timeIntervalSince(showSceneStart) * 1000) : 0,
      "sources": [
        ["angle": "angle-1", "label": "Main display", "fps": 60, "dropped": showLost ? 3 : 0, "ok": true],
        ["angle": "angle-2", "label": "Window", "fps": showLost ? 0 : 60, "dropped": 0, "ok": !showLost],
      ],
      "annotations": 0, "level_dbfs": -24 + 10 * sin(Date().timeIntervalSince1970), "hotkeys_failed": showHotkeysFailed,
    ]
    if kind == "window", let window = source["window"] as? Int,
      let pid = windows().first(where: { $0["id"] as? Int == window })?["pid"]
    {
      state["activate_pid"] = pid
    }
    if let notes = scene["notes"] { state["notes"] = notes }
    if scenes.indices.contains(showSceneIndex + 1) { state["next_scene"] = scenes[showSceneIndex + 1]["id"] }
    if showPhase == "countdown", let end = showCountdownEnd {
      state["countdown_ms"] = max(Int(end.timeIntervalSinceNow * 1000), 0)
    }
    return state
  }

  private func showEmit() {
    guard showRun != nil else { return }
    event("show.state", ["state": showState()])
  }

  private func fakeImport(_ id: UInt64, paths: [String]) {
    var made: [[String: Any]] = []
    var failed: [[String: Any]] = []
    for (index, path) in paths.enumerated() {
      let ext = (path as NSString).pathExtension.lowercased()
      let name = (path as NSString).lastPathComponent
      counter += 1
      let itemId = "fake-import-\(counter)"
      if ["mp4", "mov", "m4v"].contains(ext) {
        var item = makeVideoItem(
          id: itemId, widthPx: 1920, heightPx: 1080, durationMs: 5000, markers: [], mic: false, recovered: false,
          kindLabel: "import")
        item["source"] = ["kind": "import", "original_name": name]
        item["title"] = name
        item["tracks"] = ["system_audio": true, "mic": false, "input": false]
        made.append(item)
      } else if let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
        let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
        let w = props[kCGImagePropertyPixelWidth] as? Int, let h = props[kCGImagePropertyPixelHeight] as? Int
      {
        let bundle = directory.appendingPathComponent("\(itemId).showoff")
        try? FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
        let media = bundle.appendingPathComponent("capture.png")
        let thumb = bundle.appendingPathComponent("thumb.png")
        let scale = min(1, 480 / CGFloat(max(w, h, 1)))
        writePNG(width: min(w, 2000), height: min(h, 2000), label: "import \(name)", to: media)
        writePNG(
          width: max(Int(CGFloat(w) * scale), 1), height: max(Int(CGFloat(h) * scale), 1), label: name, to: thumb)
        made.append([
          "id": itemId, "kind": "still", "created_unix_ms": Int(Date().timeIntervalSince1970 * 1000), "width_px": w,
          "height_px": h, "scale": 1, "title": name, "source": ["kind": "import", "original_name": name],
          "bundle_path": bundle.path, "media_path": media.path, "thumb_path": thumb.path, "edited": false,
          "bytes": 0,
        ])
      } else {
        failed.append(["path": path, "code": "unsupported_format", "message": "not an image or video the fake reads"])
      }
      event(
        "library.import_progress",
        ["done": index + 1, "total": paths.count, "path": path, "bytes_done": 0, "bytes_total": 0])
    }
    items.insert(contentsOf: made.reversed(), at: 0)
    ok(id, ["items": made, "failed": failed])
    for item in made { event("library.changed", ["reason": "imported", "id": item["id"] ?? ""]) }
  }

  private func permissions() -> [String: Any] {
    ["screen_recording": permission, "microphone": micPermission, "input_monitoring": inputPermission]
  }

  // MARK: Recording

  private func elapsedSeconds() -> Double {
    recElapsedBefore + (recSegmentStart.map { Date().timeIntervalSince($0) } ?? 0)
  }

  private func recState() -> [String: Any] {
    guard var state = rec else { return [:] }
    state["state"] = recPhase
    state["elapsed_ms"] = Int(elapsedSeconds() * 1000)
    state["markers"] = recMarkers
    state["bytes"] = Int(elapsedSeconds() * 1_500_000)
    if recPhase == "countdown", let end = recCountdownEnd {
      state["countdown_ms"] = max(Int(end.timeIntervalSinceNow * 1000), 0)
    }
    return state
  }

  private func replyState(_ id: UInt64) {
    let state = recState()
    ok(id, state)
    event("record.state", ["state": state])
  }

  private func recordStart(_ id: UInt64, request: [String: Any]) {
    guard rec == nil else { return fail(id, "busy", "a recording is already running") }
    meterTicker?.invalidate()  // record.start turns the meter off.
    meterTicker = nil
    guard permission == "granted" else { return fail(id, "permission_denied", "Screen Recording is not granted") }
    var target = request["target"] as? [String: Any] ?? [:]
    if target["kind"] as? String == "last_region" {
      guard let last = settings["last_region"] as? [String: Any] else {
        return fail(id, "not_found", "there is no last region yet")
      }
      target = ["kind": "region", "display": last["display"] ?? 0, "rect": last["rect"] ?? [:]]
    }
    var size = CGSize(width: 1280, height: 800)
    var scale: CGFloat = 2
    switch target["kind"] as? String {
    case "display":
      let display = (target["display"] as? NSNumber)?.uint32Value ?? 0
      let screen = NSScreen.screens.first { $0.displayID == display } ?? NSScreen.screens[0]
      size = screen.frame.size
      scale = screen.backingScaleFactor
    case "region":
      let display = (target["display"] as? NSNumber)?.uint32Value ?? 0
      let r = target["rect"] as? [String: Any] ?? [:]
      size = CGSize(width: r["w"] as? Double ?? 100, height: r["h"] as? Double ?? 100)
      scale = NSScreen.screens.first { $0.displayID == display }?.backingScaleFactor ?? 2
      settings["last_region"] = ["display": display, "rect": r]
    case "window":
      let number = target["window"] as? Int ?? 0
      let frame = windows().first { $0["id"] as? Int == number }?["frame"] as? [String: Any] ?? [:]
      size = CGSize(width: frame["w"] as? Double ?? 640, height: frame["h"] as? Double ?? 480)
    default:
      return fail(id, "invalid_argument", "unknown target kind")
    }
    let micWanted = request["mic"] as? Bool ?? settings["record_mic"] as? Bool ?? false
    let micOn = micWanted && micPermission == "granted"
    let deviceId = settings["record_mic_device"] as? String
    let device = devices.first { $0["id"] as? String == deviceId } ?? devices.first { $0["default"] as? Bool == true }
    var mic: [String: Any] = ["enabled": micOn]
    if let deviceId { mic["device"] = deviceId }
    if let name = device?["name"] { mic["device_name"] = name }
    let countdown = request["countdown_s"] as? Int ?? settings["record_countdown_s"] as? Int ?? 0
    counter += 1
    rec = [
      "id": "fake-rec-\(counter)", "target": target, "width_px": Int(size.width * scale),
      "height_px": Int(size.height * scale), "started_unix_ms": Int(Date().timeIntervalSince1970 * 1000), "mic": mic,
      "system_audio": request["system_audio"] as? Bool ?? settings["record_system_audio"] as? Bool ?? true,
      "clicks": (settings["record_clicks"] as? Bool ?? true) && inputPermission == "granted",
      "keys": (settings["record_keys"] as? Bool ?? false) && inputPermission == "granted",
    ]
    recTarget = target
    recEdit = request["edit"] as? Bool ?? settings["open_editor_after_recording"] as? Bool ?? false
    recMarkers = []
    recElapsedBefore = 0
    if countdown > 0 {
      recPhase = "countdown"
      recCountdownEnd = Date().addingTimeInterval(TimeInterval(countdown))
      recSegmentStart = nil
    } else {
      recPhase = "recording"
      recSegmentStart = Date()
    }
    replyState(id)
    recTicks = 0
    recTicker?.invalidate()
    recTicker = Timer.scheduledTimer(withTimeInterval: 1.0 / 15, repeats: true) { [weak self] _ in
      MainActor.assumeIsolated { self?.recTick() }
    }
  }

  private func recTick() {
    guard let current = rec else { return }
    recTicks += 1
    if recPhase == "countdown", let end = recCountdownEnd, end.timeIntervalSinceNow <= 0 {
      recPhase = "recording"
      recSegmentStart = Date()
      recCountdownEnd = nil
      event("record.state", ["state": recState()])
    }
    if recPhase == "recording" || recPhase == "paused" {
      levelPhase += 0.21
      var levels: [String: Any] = [:]
      let micOn = (current["mic"] as? [String: Any])?["enabled"] as? Bool ?? false
      if micOn {
        // Speech-like: bursts with pauses.
        let speaking = sin(levelPhase * 0.35) > -0.2
        levels["mic_dbfs"] = speaking ? -28 + 18 * abs(sin(levelPhase * 2.3)) + Double.random(in: -3...3) : -58
      }
      if current["system_audio"] as? Bool ?? true {
        levels["system_dbfs"] = -24 + 10 * sin(levelPhase) + Double.random(in: -2...2)
      }
      event("record.levels", levels)
    }
    if recTicks % 15 == 0 { event("record.state", ["state": recState()]) }
  }

  private func endRecording() {
    recTicker?.invalidate()
    recTicker = nil
    rec = nil
    recPhase = ""
  }

  /// Stop (or an automatic stop): "stopping", then a finished fake item.
  private func finishRecording(reply: UInt64?, reason: String) {
    guard let current = rec else { return }
    let duration = Int(elapsedSeconds() * 1000)
    recPhase = "stopping"
    event("record.state", ["state": recState()])
    let markers = recMarkers
    endRecording()
    let micOn = (current["mic"] as? [String: Any])?["enabled"] as? Bool ?? false
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.3) { [self] in
      MainActor.assumeIsolated {
        let item = makeVideoItem(
          id: current["id"] as? String ?? "fake-rec", widthPx: current["width_px"] as? Int ?? 1280,
          heightPx: current["height_px"] as? Int ?? 800, durationMs: duration, markers: markers, mic: micOn,
          recovered: false, kindLabel: "recording")
        items.insert(item, at: 0)
        if let reply { ok(reply, item) }
        event("record.state", ["state": NSNull()])
        var finished: [String: Any] = [
          "item": item, "copied": settings["copy_after_capture"] as? Bool ?? true, "reason": reason,
          "opened_editor": recEdit,
        ]
        if settings["save_after_capture"] as? Bool == true { finished["saved_path"] = item["media_path"] }
        event("record.finished", finished)
        if recEdit { event("ui.requested", ["action": "editor.open", "args": ["id": item["id"] ?? ""]]) }
        event("library.changed", ["reason": "added", "id": item["id"] ?? ""])
      }
    }
  }

  private func autoStop(reason: String) {
    guard let current = rec else { return log("autostop: nothing is recording") }
    let id = current["id"] as? String ?? ""
    if reason != "stopped" {
      event("record.failed", ["code": reason, "message": "Fake automatic stop: \(reason).", "id": id])
    }
    finishRecording(reply: nil, reason: reason)
  }

  private func addRecovered(announce: Bool) {
    counter += 1
    let id = "fake-recovered-\(counter)"
    let empty = counter % 4 == 0
    let item = makeVideoItem(
      id: id, widthPx: 2880, heightPx: 1800, durationMs: empty ? 0 : 42_000 + counter * 1000, markers: [],
      mic: false, recovered: true, kindLabel: "recovered")
    items.insert(item, at: 0)
    if announce { event("library.changed", ["reason": "recovered", "id": id]) }
  }

  private func makeVideoItem(
    id: String, widthPx: Int, heightPx: Int, durationMs: Int, markers: [Int], mic: Bool, recovered: Bool,
    kindLabel: String
  ) -> [String: Any] {
    let bundle = directory.appendingPathComponent("\(id).showoff")
    try? FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
    let media = bundle.appendingPathComponent("recording.mp4")
    let poster = bundle.appendingPathComponent("poster.png")
    let thumb = bundle.appendingPathComponent("thumb.png")
    // A placeholder, not a playable file; dragging it out still hands over a file.
    try? Data("FAKE RECORDING \(id)\n".utf8).write(to: media)
    let label = "\(kindLabel) \(durationMs / 1000) s"
    let scale = min(1, 480 / CGFloat(max(widthPx, heightPx)))
    writePNG(width: widthPx / 2, height: heightPx / 2, label: label, to: poster)
    writePNG(
      width: max(Int(CGFloat(widthPx) * scale), 1), height: max(Int(CGFloat(heightPx) * scale), 1), label: label,
      to: thumb)
    return [
      "id": id, "kind": "video", "created_unix_ms": Int(Date().timeIntervalSince1970 * 1000), "width_px": widthPx,
      "height_px": heightPx, "scale": 2, "title": "Fake \(kindLabel)", "source": ["kind": "display"],
      "bundle_path": bundle.path, "media_path": media.path, "source_path": media.path, "thumb_path": thumb.path,
      "edited": false, "bytes": 0, "duration_ms": durationMs, "recovered": recovered,
      "tracks": ["system_audio": true, "mic": mic, "input": true], "markers": markers,
    ]
  }

  // MARK: Export queue

  private static let presets: [[String: Any]] = [
    ["id": "mp4-source", "name": "MP4 \u{2013} source", "builtin": true, "format": "mp4", "codec": "hevc", "audio": true],
    [
      "id": "mp4-1080p", "name": "MP4 \u{2013} 1080p", "builtin": true, "format": "mp4", "codec": "h264",
      "max_width_px": 1920, "max_height_px": 1080, "audio": true,
    ],
    [
      "id": "gif-720p", "name": "GIF \u{2013} 720p 15 fps", "builtin": true, "format": "gif", "max_width_px": 1280,
      "max_height_px": 720, "fps": 15, "audio": false,
    ],
    ["id": "audio-m4a", "name": "Audio \u{2013} M4A", "builtin": true, "format": "m4a", "audio": true],
  ]

  private func markNewestVideoEdited() {
    guard let index = items.firstIndex(where: { $0["kind"] as? String == "video" }) else {
      return log("edit: no recording in the fake library")
    }
    items[index]["edited"] = true
    let bundle = URL(fileURLWithPath: items[index]["bundle_path"] as? String ?? directory.path)
    try? Data("{\"version\":1,\"kind\":\"video\",\"fake\":true}\n".utf8).write(
      to: bundle.appendingPathComponent("project.json"))
    event("library.changed", ["reason": "updated", "id": items[index]["id"] ?? ""])
  }

  /// Queue a job; returns its id. The ticker runs the first queued job.
  private func enqueue(itemId: String, presetId: String, destination: String, fails: Bool) -> Int {
    let id = nextJob
    nextJob += 1
    let preset = Self.presets.first { $0["id"] as? String == presetId }
    var job: [String: Any] = [
      "id": id, "item_id": itemId, "preset_id": presetId, "label": "\(preset?["name"] ?? presetId) \u{00B7} \(itemId)",
      "destination": destination, "state": "queued", "progress": 0.0,
      "created_unix_ms": Int(Date().timeIntervalSince1970 * 1000),
    ]
    if fails { job["fake_fails"] = true }
    jobs.append(job)
    event("export.progress", ["job": publicJob(job)])
    if jobTicker == nil {
      jobTicker = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
        MainActor.assumeIsolated { self?.jobTick() }
      }
    }
    return id
  }

  private func publicJob(_ job: [String: Any]) -> [String: Any] {
    job.filter { $0.key != "fake_fails" }
  }

  private func jobTick() {
    guard let index = jobs.firstIndex(where: { $0["state"] as? String == "running" })
      ?? jobs.firstIndex(where: { $0["state"] as? String == "queued" })
    else {
      jobTicker?.invalidate()
      jobTicker = nil
      return
    }
    var job = jobs[index]
    job["state"] = "running"
    let progress = min((job["progress"] as? Double ?? 0) + 0.085, 1)
    job["progress"] = progress
    job["eta_s"] = (1 - progress) / 0.085 * 0.25
    jobs[index] = job
    if job["fake_fails"] as? Bool == true, progress >= 0.5 {
      return finishJob(at: index, state: "failed", error: "Fake engine failure halfway (engine: encoder).")
    }
    if progress >= 1 { return finishJob(at: index, state: "done", error: nil) }
    event("export.progress", ["job": publicJob(job)])
  }

  private func finishJob(at index: Int, state: String, error: String?) {
    var job = jobs[index]
    job["state"] = state
    job.removeValue(forKey: "eta_s")
    job["finished_unix_ms"] = Int(Date().timeIntervalSince1970 * 1000)
    if let error { job["error"] = error }
    let itemId = job["item_id"] as? String ?? ""
    if state == "done" {
      job["progress"] = 1.0
      let preset = Self.presets.first { $0["id"] as? String == job["preset_id"] as? String }
      let ext = preset?["format"] as? String ?? "mp4"
      let path = directory.appendingPathComponent("ShowOff export \(itemId) \(job["id"] ?? 0).\(ext)").path
      try? Data("FAKE EXPORT \(itemId)\n".utf8).write(to: URL(fileURLWithPath: path))
      job["path"] = path
      if let item = items.firstIndex(where: { $0["id"] as? String == itemId }) {
        items[item]["exported_path"] = path
        items[item]["exported_unix_ms"] = job["finished_unix_ms"]
      }
    }
    jobs[index] = job
    event("export.progress", ["job": publicJob(job)])
    if state == "done" { event("library.changed", ["reason": "exported", "id": itemId]) }
    if let id = job["id"] as? Int, let request = runWaiting.removeValue(forKey: id) {
      if state == "done" {
        ok(request, ["path": job["path"] ?? NSNull()])
      } else {
        fail(request, state == "cancelled" ? "cancelled" : "engine", error ?? "the export was \(state)")
      }
    }
  }

  // MARK: Wire

  private func log(_ text: String) {
    FileHandle.standardError.write(Data("showoff[fake]: \(text)\n".utf8))
  }

  private func send(_ object: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: object) else { return }
    client?.receive(data)
  }

  private func ok(_ id: UInt64, _ value: [String: Any]) {
    send(["k": "res", "id": id, "ok": value])
  }

  private func fail(_ id: UInt64, _ code: String, _ message: String) {
    send(["k": "res", "id": id, "err": ["code": code, "message": message]])
  }

  private func event(_ name: String, _ value: [String: Any]) {
    send(["k": "evt", "t": name, "v": value])
  }

  private func find(_ request: [String: Any]) -> [String: Any]? {
    items.first { $0["id"] as? String == request["id"] as? String }
  }

  private func rect(_ r: CGRect) -> [String: Any] {
    ["x": r.minX, "y": r.minY, "w": r.width, "h": r.height]
  }

  // MARK: Content

  private func displays() -> [[String: Any]] {
    NSScreen.screens.enumerated().map { index, screen in
      [
        "id": screen.displayID, "name": screen.localizedName,
        "frame": rect(CGDisplayBounds(screen.displayID)), "scale": screen.backingScaleFactor, "main": index == 0,
      ]
    }
  }

  /// Real on-screen window geometry, front to back, from the window server's
  /// list (bounds and owner need no permission).
  private func windows() -> [[String: Any]] {
    let options: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
    guard let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID) as? [[String: Any]] else { return [] }
    let me = ProcessInfo.processInfo.processIdentifier
    var out: [[String: Any]] = []
    for info in list {
      guard (info[kCGWindowLayer as String] as? Int) == 0,
        let pid = info[kCGWindowOwnerPID as String] as? Int32, pid != me,
        let boundsDict = info[kCGWindowBounds as String] as? NSDictionary,
        let bounds = CGRect(dictionaryRepresentation: boundsDict), bounds.width > 40, bounds.height > 40
      else { continue }
      out.append([
        "id": info[kCGWindowNumber as String] as? Int ?? 0, "title": info[kCGWindowName as String] as? String ?? "",
        "app": info[kCGWindowOwnerName as String] as? String ?? "", "bundle_id": "", "pid": pid,
        "frame": rect(bounds), "layer": 0, "z": out.count, "display": 0,
      ])
    }
    return out
  }

  /// A display-sized BGRA surface with a pattern that makes the magnifier's
  /// position and orientation checkable: red rises with x, green with y (from
  /// the top), on a 4 px checker, with a white 1 px line every 100 px and, in
  /// every 16 px block, a white mark in its top-left corner whose long arm
  /// (8 px) points down and short arm (5 px) points right.
  private func snapshot(_ id: UInt64, display: UInt32) {
    guard let screen = NSScreen.screens.first(where: { $0.displayID == display }) else {
      return fail(id, "not_found", "no display \(display)")
    }
    let width = Int(screen.frame.width * screen.backingScaleFactor)
    let height = Int(screen.frame.height * screen.backingScaleFactor)
    guard
      let surface = IOSurface(properties: [
        .width: width, .height: height, .bytesPerElement: 4, .pixelFormat: kCVPixelFormatType_32BGRA,
      ])
    else { return fail(id, "internal", "IOSurface") }
    surface.lock(options: [], seed: nil)
    let base = surface.baseAddress.assumingMemoryBound(to: UInt8.self)
    let stride = surface.bytesPerRow
    for y in 0..<height {
      let row = base + y * stride
      let green = UInt8(y * 255 / max(height - 1, 1))
      for x in 0..<width {
        let bx = x % 16
        let by = y % 16
        let mark = (bx < 2 && by < 8) || (by < 2 && bx < 5)
        let line = x % 100 == 0 || y % 100 == 0 || mark
        let dark = ((x / 4) + (y / 4)) % 2 == 0
        let pixel = row + x * 4
        pixel[0] = line ? 255 : dark ? 40 : 110
        pixel[1] = line ? 255 : green
        pixel[2] = line ? 255 : UInt8(x * 255 / max(width - 1, 1))
        pixel[3] = 255
      }
    }
    surface.unlock(options: [], seed: nil)
    let token = nextToken
    nextToken += 1
    surfaces[token] = surface
    ok(id, ["surface_token": token, "width_px": width, "height_px": height])
  }

  // MARK: Capture

  /// The canned lines of `capture.text` (made up; nothing is recognised).
  private func fakeTextLines() -> [[String: Any]]? {
    let setting = ProcessInfo.processInfo.environment["SHOWOFF_SWIFT_FAKE_TEXT"] ?? "4"
    if setting == "unsupported" { return nil }
    let count = max(Int(setting) ?? 4, 0)
    return (0..<count).map { i in
      [
        "text": "Fake line \(i + 1)", "box": ["x": 0.1, "y": 0.1 + Double(i) * 0.1, "w": 0.5, "h": 0.06],
        "confidence": 0.9,
      ]
    }
  }

  private func captureText(_ id: UInt64, request: [String: Any]) {
    if request["id"] != nil {
      guard let item = find(request) else { return fail(id, "not_found", "no such capture") }
      guard item["kind"] as? String == "still" else { return fail(id, "invalid_argument", "not a still") }
    } else {
      guard permission == "granted" else { return fail(id, "permission_denied", "Screen Recording is not granted") }
      let kind = (request["target"] as? [String: Any])?["kind"] as? String ?? ""
      if kind == "last_region", settings["last_region"] == nil {
        return fail(id, "not_found", "there is no last region yet")
      }
      guard ["display", "region", "window", "last_region"].contains(kind) else {
        return fail(id, "invalid_argument", "unknown target kind \(kind)")
      }
      if kind == "region", let target = request["target"] as? [String: Any] {
        // Remembered as the last region, as `capture.take` does.
        settings["last_region"] = ["display": target["display"] ?? 0, "rect": target["rect"] ?? [:]]
      }
    }
    guard let lines = fakeTextLines() else { return fail(id, "unsupported", "no text engine on this platform") }
    let copy = request["copy"] as? Bool ?? true
    let text = lines.compactMap { $0["text"] as? String }.joined(separator: "\n")
    ok(id, ["text": text, "lines": lines, "copied": copy && !lines.isEmpty])
  }

  private func take(_ id: UInt64, target: [String: Any], edit: Bool, copyText: Bool = false) {
    guard permission == "granted" else {
      fail(id, "permission_denied", "Screen Recording is not granted")
      event("capture.failed", ["code": "permission_denied", "message": "Screen Recording is not granted"])
      return
    }
    var kind = target["kind"] as? String ?? ""
    var size = CGSize(width: 800, height: 500)
    var scale: CGFloat = 2
    var label = kind
    var source: [String: Any] = [:]
    var region = target
    if kind == "last_region" {
      guard let last = settings["last_region"] as? [String: Any] else {
        fail(id, "not_found", "there is no last region yet")
        event("capture.failed", ["code": "not_found", "message": "there is no last region yet"])
        return
      }
      region = last
      kind = "region"
    }
    switch kind {
    case "display":
      let display = (target["display"] as? NSNumber)?.uint32Value ?? 0
      let screen = NSScreen.screens.first { $0.displayID == display } ?? NSScreen.screens[0]
      size = screen.frame.size
      scale = screen.backingScaleFactor
      label = "display \(display)"
      source = ["kind": "display", "display": display]
    case "region":
      let display = (region["display"] as? NSNumber)?.uint32Value ?? 0
      let r = region["rect"] as? [String: Any] ?? [:]
      size = CGSize(width: r["w"] as? Double ?? 100, height: r["h"] as? Double ?? 100)
      scale = NSScreen.screens.first { $0.displayID == display }?.backingScaleFactor ?? 2
      label = "region \(r["x"] ?? 0),\(r["y"] ?? 0) \(r["w"] ?? 0)x\(r["h"] ?? 0) pt on display \(display)"
      source = ["kind": "region", "display": display]
      settings["last_region"] = ["display": display, "rect": r]
    case "window":
      let number = target["window"] as? Int ?? 0
      let window = windows().first { $0["id"] as? Int == number }
      let frame = window?["frame"] as? [String: Any] ?? [:]
      size = CGSize(width: frame["w"] as? Double ?? 640, height: frame["h"] as? Double ?? 480)
      label = "window \(number) \(window?["app"] ?? "?")"
      source = ["kind": "window", "app": window?["app"] ?? "", "window_title": window?["title"] ?? ""]
    default:
      return fail(id, "invalid_argument", "unknown target kind \(kind)")
    }

    counter += 1
    let itemId = "fake-\(counter)"
    let bundle = directory.appendingPathComponent("\(itemId).showoff")
    try? FileManager.default.createDirectory(at: bundle, withIntermediateDirectories: true)
    let widthPx = max(Int(size.width * scale), 1)
    let heightPx = max(Int(size.height * scale), 1)
    let media = bundle.appendingPathComponent("capture.png")
    let thumb = bundle.appendingPathComponent("thumb.png")
    let thumbScale = min(1, 480 / CGFloat(max(widthPx, heightPx)))
    writePNG(width: widthPx, height: heightPx, label: label, to: media)
    writePNG(
      width: max(Int(CGFloat(widthPx) * thumbScale), 1), height: max(Int(CGFloat(heightPx) * thumbScale), 1),
      label: label, to: thumb)
    let item: [String: Any] = [
      "id": itemId, "kind": "still", "created_unix_ms": Int(Date().timeIntervalSince1970 * 1000),
      "width_px": widthPx, "height_px": heightPx, "scale": scale, "title": "Fake \(label)", "source": source,
      "bundle_path": bundle.path, "media_path": media.path, "thumb_path": thumb.path, "edited": false,
      "bytes": 0,
    ]
    items.insert(item, at: 0)
    ok(id, item)
    // Wave 20261202082141: `edit` (or `open_editor_after_still`) asks for
    // the editor right after, and the thumbnail is skipped.
    // Wave 20261203081857: with Copy text, the text replaces the picture on
    // the clipboard when there is any.
    // Asked for but unreadable (`unsupported`): absent, as the core does.
    let textLines: Int? = copyText ? fakeTextLines()?.count : nil
    let copied = (textLines ?? 0) > 0 || (settings["copy_after_capture"] as? Bool ?? true)
    event(
      "capture.finished",
      [
        "item": item, "copied": copied, "opened_editor": edit, "text_lines": textLines.map { $0 as Any } ?? NSNull(),
      ])
    if edit { event("ui.requested", ["action": "editor.open", "args": ["id": itemId]]) }
    event("library.changed", ["reason": "added", "id": itemId])
  }

  private func writePNG(width: Int, height: Int, label: String, to url: URL) {
    guard
      let context = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
    else { return }
    let hue = CGFloat(counter % 7) / 7
    context.setFillColor(NSColor(hue: hue, saturation: 0.55, brightness: 0.75, alpha: 1).cgColor)
    context.fill(CGRect(x: 0, y: 0, width: width, height: height))
    context.setFillColor(NSColor(white: 1, alpha: 0.25).cgColor)
    context.fill(CGRect(x: 0, y: 0, width: width / 2, height: height / 2))
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
    let fontSize = max(CGFloat(min(width, height)) / 14, 9)
    ("FAKE CAPTURE\n\(label)\n\(width) x \(height) px" as NSString).draw(
      in: CGRect(x: fontSize, y: fontSize, width: CGFloat(width) - 2 * fontSize, height: CGFloat(height) - 2 * fontSize),
      withAttributes: [.font: NSFont.boldSystemFont(ofSize: fontSize), .foregroundColor: NSColor.white])
    NSGraphicsContext.restoreGraphicsState()
    guard let image = context.makeImage() else { return }
    let rep = NSBitmapImageRep(cgImage: image)
    try? rep.representation(using: .png, properties: [:])?.write(to: url)
  }
}

// MARK: - The fake live annotation (wave 20261201065826)

/// The fake live session's state. DEBUG STAND-IN.
struct FakeLive {
  var on = false
  var mode = "drawing"
  var tool = "pen"
  var color = "#ff3b30ff"
  var width = 6.0
  var fade = false
  var pointer = "none"
  var recording = false
  var objects: [[String: Any]] = []
  var undo: [[[String: Any]]] = []
  var redo: [[[String: Any]]] = []
  var selection: [UInt64] = []
  var editing: UInt64?
  var nextId: UInt64 = 1
  var gestureTool = ""
  var gesturePoints: [CGPoint] = []
  var gestureObject: UInt64?
  var owner: UInt32?
  var geometry: [String: Any]?
  var lensTimer: Timer?
  var lensToken: Int64 = 0
  var lensSurface: IOSurface?
}

extension CoreFake {
  fileprivate func answerLive(_ op: CoreOp, id: UInt64, request: [String: Any]) {
    switch op {
    case .liveStart:
      if !liveFake.on {
        liveFake.on = true
        liveFake.mode = request["mode"] as? String ?? "drawing"
        if let pointer = request["pointer"] as? String { liveFake.pointer = pointer }
      }
      ok(id, liveState())
      liveEmit()
    case .liveMode:
      guard liveFake.on else { return fail(id, "invalid_state", "live annotation is off") }
      liveFake.mode = request["mode"] as? String ?? liveFake.mode
      if liveFake.mode == "pointing" { liveFake.editing = nil }
      ok(id, liveState())
      liveEmit()
    case .liveTool:
      guard liveFake.on else { return fail(id, "invalid_state", "live annotation is off") }
      if let tool = request["tool"] as? String { liveFake.tool = tool }
      if let color = request["color"] as? String { liveFake.color = color }
      if let width = request["width"] as? Double { liveFake.width = width }
      if let fade = request["fade"] as? Bool { liveFake.fade = fade }
      if let pointer = request["pointer"] as? String { liveFake.pointer = pointer }
      ok(id, liveState())
      liveEmit()
    case .liveGesture:
      guard liveFake.on else { return fail(id, "invalid_state", "live annotation is off") }
      let point = request["point"] as? [String: Any] ?? [:]
      let p = CGPoint(x: point["x"] as? Double ?? 0, y: point["y"] as? Double ?? 0)
      let changed = liveGesture(request["phase"] as? String ?? "", p)
      ok(id, ["state": liveState(), "scene_changed": changed])
      if changed { liveEmit() }
    case .liveAnnot:
      guard liveFake.on else { return fail(id, "invalid_state", "live annotation is off") }
      let command = request["command"] as? [String: Any] ?? [:]
      var touched: [UInt64] = []
      liveAnnot(command, touched: &touched)
      ok(id, ["state": liveState(), "touched": touched])
      liveEmit()
    case .liveClear:
      guard liveFake.on else { return fail(id, "invalid_state", "live annotation is off") }
      liveSnapshot()
      liveFake.objects = []
      liveFake.selection = []
      ok(id, liveState())
      liveEmit()
    case .liveUndo, .liveRedo:
      guard liveFake.on else { return fail(id, "invalid_state", "live annotation is off") }
      if op == .liveUndo, let previous = liveFake.undo.popLast() {
        liveFake.redo.append(liveFake.objects)
        liveFake.objects = previous
      } else if op == .liveRedo, let next = liveFake.redo.popLast() {
        liveFake.undo.append(liveFake.objects)
        liveFake.objects = next
      }
      liveFake.selection = []
      ok(id, liveState())
      liveEmit()
    case .liveHitTest:
      let point = request["point"] as? [String: Any] ?? [:]
      let p = CGPoint(x: point["x"] as? Double ?? 0, y: point["y"] as? Double ?? 0)
      ok(id, ["ids": liveHit(p).map { [$0] } ?? []])
    case .livePointer:
      ok(id, [:])
    case .liveStop:
      liveEnd()
      ok(id, [:])
    case .liveScene:
      ok(id, liveScene())
    case .liveLens:
      liveLens(request, reply: id)
    default:
      fail(id, "unsupported", "the Swift fake does not implement \(op)")
    }
  }

  fileprivate func liveScript(_ what: String) {
    let main = CGDisplayBounds(CGMainDisplayID())
    func at(_ fx: Double, _ fy: Double) -> CGPoint {
      CGPoint(x: main.minX + main.width * fx, y: main.minY + main.height * fy)
    }
    func drag(_ tool: String, _ points: [CGPoint]) {
      liveFake.tool = tool
      for (i, p) in points.enumerated() {
        _ = liveGesture(i == 0 ? "begin" : i == points.count - 1 ? "end" : "move", p)
      }
    }
    switch what {
    case "live":
      liveFake.on = true
      liveFake.mode = "drawing"
    case "livepoint": liveFake.mode = "pointing"
    case "livedraw": liveFake.mode = "drawing"
    case "livestroke":
      drag("pen", (0...60).map { i in at(0.15 + 0.6 * Double(i) / 60, 0.55 + 0.08 * sin(Double(i) / 5)) })
    case "liveshapes":
      drag("rectangle", [at(0.1, 0.15), at(0.2, 0.2), at(0.3, 0.3)])
      drag("ellipse", [at(0.35, 0.15), at(0.5, 0.32)])
      drag("arrow", [at(0.55, 0.35), at(0.7, 0.18)])
      drag("highlight", [at(0.1, 0.38), at(0.3, 0.42)])
      drag("step", [at(0.75, 0.2), at(0.75, 0.2)])
      drag("text", [at(0.1, 0.45), at(0.1, 0.45)])
      if let id = liveFake.editing { liveSetText(id, "Hello from the fake") }
      liveFake.editing = nil
      drag("spotlight", [at(0.6, 0.6), at(0.85, 0.85)])
    case "livefade":
      liveFake.fade = true
      drag("pen", (0...30).map { i in at(0.2 + 0.4 * Double(i) / 30, 0.7) })
    case "livetext":
      drag("text", [at(0.4, 0.5), at(0.4, 0.5)])
    case "livehide":
      if var g = liveFake.geometry {
        g["visible"] = false
        liveFake.geometry = g
        event("live.geometry", ["windows": [g]])
      }
    case "livelaser": liveFake.pointer = liveFake.pointer == "laser" ? "none" : "laser"
    case "livespot": liveFake.pointer = liveFake.pointer == "spotlight" ? "none" : "spotlight"
    case "livelens": liveFake.pointer = liveFake.pointer == "lens" ? "none" : "lens"
    case "liverec": liveFake.recording.toggle()
    case "liveclear":
      liveSnapshot()
      liveFake.objects = []
    case "liveundo":
      if let previous = liveFake.undo.popLast() { liveFake.objects = previous }
    case "livestop":
      liveEnd()
      return
    default:
      if what.hasPrefix("livegeom:") {
        let parts = what.dropFirst(9).split(separator: ":").compactMap { Double($0) }
        let dx = parts.first ?? 0
        let dy = parts.count > 1 ? parts[1] : 0
        liveFake.owner = 4242
        for i in liveFake.objects.indices { liveFake.objects[i]["owner"] = ["window": 4242] }
        let clip = CGRect(x: main.minX, y: main.minY, width: main.width / 2, height: main.height)
        let g: [String: Any] = [
          "window": 4242, "dx": dx, "dy": dy, "visible": true,
          "clip": [["x": clip.minX, "y": clip.minY, "width": clip.width, "height": clip.height]],
        ]
        liveFake.geometry = g
        liveEmit()
        event("live.geometry", ["windows": [g]])
        return
      }
      return log("\(what): unknown live script entry")
    }
    liveEmit()
  }

  private func liveState() -> [String: Any] {
    var state: [String: Any] = [
      "state": liveFake.mode, "tool": liveFake.tool, "color": liveFake.color, "width": liveFake.width,
      "fade": liveFake.fade, "pointer": liveFake.pointer, "objects": liveFake.objects.count,
      "can_undo": !liveFake.undo.isEmpty, "can_redo": !liveFake.redo.isEmpty, "recording": liveFake.recording,
      "hotkeys_failed": [String](),
    ]
    if let editing = liveFake.editing { state["editing_text"] = editing }
    return state
  }

  private func liveScene() -> [String: Any] {
    ["objects": liveFake.objects, "selection": liveFake.selection]
  }

  /// `live.state` and `live.scene`; the session ends when the screen is
  /// empty, no pointer tool is on and the mode is click-through.
  private func liveEmit() {
    guard liveFake.on else { return }
    if liveFake.mode == "pointing", liveFake.objects.isEmpty, liveFake.pointer == "none" {
      liveEnd()
      return
    }
    event("live.state", ["state": liveState()])
    event("live.scene", liveScene())
  }

  private func liveEnd() {
    let was = liveFake.on
    liveFake.lensTimer?.invalidate()
    liveFake = FakeLive()
    if was { event("live.state", ["state": NSNull()]) }
  }

  private func liveSnapshot() {
    liveFake.undo.append(liveFake.objects)
    liveFake.redo = []
  }

  // MARK: Gestures

  private func liveGesture(_ phase: String, _ p: CGPoint) -> Bool {
    switch phase {
    case "begin":
      liveFake.gestureTool = liveFake.tool
      liveFake.gesturePoints = [p]
      liveFake.gestureObject = nil
      if liveFake.tool == "select" {
        liveFake.selection = liveHit(p).map { [$0] } ?? []
        return true
      }
      if ["text", "callout", "step"].contains(liveFake.tool) { return false }
      liveSnapshot()
      return liveBuild()
    case "move":
      guard !liveFake.gesturePoints.isEmpty else { return false }
      let last = liveFake.gesturePoints.last ?? p
      liveFake.gesturePoints.append(p)
      if liveFake.gestureTool == "select" {
        guard let id = liveFake.selection.first else { return false }
        liveMove(id, dx: p.x - last.x, dy: p.y - last.y)
        return true
      }
      return liveBuild()
    case "end":
      guard !liveFake.gesturePoints.isEmpty else { return false }
      liveFake.gesturePoints.append(p)
      defer { liveFake.gesturePoints = [] }
      switch liveFake.gestureTool {
      case "select": return false
      case "text", "callout", "step":
        liveSnapshot()
        _ = liveBuild()
        if liveFake.gestureTool != "step" { liveFake.editing = liveFake.gestureObject }
        return true
      default:
        let changed = liveBuild()
        if liveFake.fade, let id = liveFake.gestureObject { liveScheduleFade(id) }
        return changed
      }
    case "cancel":
      if liveFake.gestureObject != nil, let previous = liveFake.undo.popLast() { liveFake.objects = previous }
      liveFake.gesturePoints = []
      return true
    default:
      return false
    }
  }

  /// (Re)builds the object the running gesture makes.
  private func liveBuild() -> Bool {
    let points = liveFake.gesturePoints
    guard let first = points.first, let last = points.last else { return false }
    let color = liveFake.color
    let width = liveFake.width
    let box = CGRect(
      x: min(first.x, last.x), y: min(first.y, last.y), width: abs(last.x - first.x), height: abs(last.y - first.y))
    var prims: [[String: Any]] = []
    switch liveFake.gestureTool {
    case "pen":
      let path = CGMutablePath()
      path.addLines(between: points.count == 1 ? [first, first.applying(.init(translationX: 0.01, y: 0))] : points)
      prims = Self.strokePolygons(path, width: width).map { ["kind": "polygon", "points": $0, "fill": color] }
    case "line", "arrow":
      let path = CGMutablePath()
      path.move(to: first)
      path.addLine(to: last)
      prims = Self.strokePolygons(path, width: width).map { ["kind": "polygon", "points": $0, "fill": color] }
      if liveFake.gestureTool == "arrow", first != last {
        let angle = atan2(last.y - first.y, last.x - first.x)
        let len = max(width * 4, 14)
        let head = [
          [last.x + cos(angle) * len * 0.3, last.y + sin(angle) * len * 0.3],
          [last.x - cos(angle - 0.5) * len, last.y - sin(angle - 0.5) * len],
          [last.x - cos(angle + 0.5) * len, last.y - sin(angle + 0.5) * len],
        ]
        prims.append(["kind": "polygon", "points": head, "fill": color])
      }
    case "rectangle":
      prims = [["kind": "rect", "rect": rect(box), "corner_radius": 8, "stroke": ["color": color, "width": width]]]
    case "ellipse":
      prims = [["kind": "ellipse", "rect": rect(box), "stroke": ["color": color, "width": width]]]
    case "highlight":
      prims = [
        [
          "kind": "polygon", "blend": "translucent", "fill": color,
          "points": [[box.minX, box.minY], [box.maxX, box.minY], [box.maxX, box.maxY], [box.minX, box.maxY]],
        ]
      ]
    case "spotlight":
      prims = [["kind": "matte", "dim": 0.6, "holes": [["rect": rect(box), "shape": "ellipse", "corner_radius": 0]]]]
    case "step":
      let n = liveFake.objects.filter { ($0["fake_tool"] as? String) == "step" }.count + 1
      let r = 18.0
      prims = [
        ["kind": "ellipse", "rect": rect(CGRect(x: first.x - r, y: first.y - r, width: 2 * r, height: 2 * r)), "fill": color],
        [
          "kind": "text", "rect": rect(CGRect(x: first.x - 6, y: first.y - 11, width: 12, height: 22)), "text": "\(n)",
          "size": 18, "font": "bold", "color": "#ffffffff", "align": "center",
        ],
      ]
    case "text", "callout":
      let r = CGRect(x: first.x, y: first.y, width: 240, height: 34)
      if liveFake.gestureTool == "callout" {
        prims.append([
          "kind": "polygon", "fill": color, "stroke": ["color": "#ffffffff", "width": 2],
          "points": [
            [r.minX - 8, r.minY - 6], [r.maxX + 8, r.minY - 6], [r.maxX + 8, r.maxY + 6], [r.minX + 40, r.maxY + 6],
            [r.minX + 10, r.maxY + 30], [r.minX + 20, r.maxY + 6], [r.minX - 8, r.maxY + 6],
          ],
        ])
      }
      prims.append([
        "kind": "text", "rect": rect(r), "text": "", "size": 24, "font": "regular",
        "color": liveFake.gestureTool == "callout" ? "#ffffffff" : color, "align": "left",
        "wrap": liveFake.gestureTool == "callout",
      ])
    default:
      return false
    }
    if let id = liveFake.gestureObject, let index = liveFake.objects.firstIndex(where: { $0["id"] as? UInt64 == id }) {
      liveFake.objects[index]["prims"] = prims
    } else {
      let id = liveFake.nextId
      liveFake.nextId += 1
      liveFake.gestureObject = id
      var object: [String: Any] = ["id": id, "prims": prims, "fake_tool": liveFake.gestureTool]
      if let owner = liveFake.owner { object["owner"] = ["window": owner] }
      liveFake.objects.append(object)
    }
    return true
  }

  private func liveScheduleFade(_ id: UInt64) {
    let hold = 2500
    let out = 500
    let start = UInt64(LiveLogic.localClockMs())
    guard let index = liveFake.objects.firstIndex(where: { $0["id"] as? UInt64 == id }) else { return }
    liveFake.objects[index]["fade"] = ["start_ms": start, "hold_ms": hold, "out_ms": out]
    DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(hold + out)) { [self] in
      MainActor.assumeIsolated {
        liveFake.objects.removeAll { $0["id"] as? UInt64 == id }
        liveEmit()
      }
    }
  }

  private func liveAnnot(_ command: [String: Any], touched: inout [UInt64]) {
    let id = (command["id"] as? NSNumber)?.uint64Value
    switch command["kind"] as? String {
    case "select":
      liveFake.selection = (command["ids"] as? [NSNumber])?.map(\.uint64Value) ?? []
    case "move":
      guard let id else { return }
      liveSnapshot()
      liveMove(id, dx: command["dx"] as? Double ?? 0, dy: command["dy"] as? Double ?? 0)
      touched = [id]
    case "remove":
      guard let id else { return }
      liveSnapshot()
      liveFake.objects.removeAll { $0["id"] as? UInt64 == id }
      liveFake.selection.removeAll { $0 == id }
      touched = [id]
    case "set_text":
      guard let id else { return }
      liveSetText(id, command["text"] as? String ?? "")
      liveFake.editing = nil
      touched = [id]
    case "update":
      guard let id, let shape = command["shape"] as? [String: Any], shape["kind"] as? String == "text" else { return }
      liveSetText(id, shape["text"] as? String ?? "")
      liveFake.editing = nil
      touched = [id]
    default:
      log("live.annot: \(command["kind"] ?? "?") not faked")
    }
  }

  private func liveSetText(_ id: UInt64, _ text: String) {
    guard let index = liveFake.objects.firstIndex(where: { $0["id"] as? UInt64 == id }) else { return }
    if text.isEmpty {
      liveFake.objects.remove(at: index)
      return
    }
    var prims = liveFake.objects[index]["prims"] as? [[String: Any]] ?? []
    for i in prims.indices where prims[i]["kind"] as? String == "text" { prims[i]["text"] = text }
    liveFake.objects[index]["prims"] = prims
  }

  private func liveMove(_ id: UInt64, dx: Double, dy: Double) {
    guard let index = liveFake.objects.firstIndex(where: { $0["id"] as? UInt64 == id }) else { return }
    func shift(_ r: [String: Any]) -> [String: Any] {
      var out = r
      out["x"] = (r["x"] as? Double ?? 0) + dx
      out["y"] = (r["y"] as? Double ?? 0) + dy
      return out
    }
    var prims = liveFake.objects[index]["prims"] as? [[String: Any]] ?? []
    for i in prims.indices {
      if let points = prims[i]["points"] as? [[Double]] { prims[i]["points"] = points.map { [$0[0] + dx, $0[1] + dy] } }
      if let r = prims[i]["rect"] as? [String: Any] { prims[i]["rect"] = shift(r) }
      if let holes = prims[i]["holes"] as? [[String: Any]] {
        prims[i]["holes"] = holes.map { hole in
          var h = hole
          if let r = hole["rect"] as? [String: Any] { h["rect"] = shift(r) }
          return h
        }
      }
    }
    liveFake.objects[index]["prims"] = prims
  }

  private func liveHit(_ p: CGPoint) -> UInt64? {
    for object in liveFake.objects.reversed() {
      guard let data = try? JSONSerialization.data(withJSONObject: object["prims"] ?? []),
        let prims = try? JSONDecoder().decode([LivePrim].self, from: data),
        let box = LiveLogic.bounds(of: prims), box.insetBy(dx: -6, dy: -6).contains(p)
      else { continue }
      return object["id"] as? UInt64
    }
    return nil
  }

  /// The outline of `path` stroked at `width` (round caps and joins), as
  /// polygons for a non-zero fill.
  static func strokePolygons(_ path: CGPath, width: Double) -> [[[Double]]] {
    let outline = path.copy(strokingWithWidth: width, lineCap: .round, lineJoin: .round, miterLimit: 10)
    var out: [[[Double]]] = []
    var current: [[Double]] = []
    var last = CGPoint.zero
    func close() {
      if current.count >= 3 { out.append(current) }
      current = []
    }
    outline.applyWithBlock { element in
      let e = element.pointee
      switch e.type {
      case .moveToPoint:
        close()
        last = e.points[0]
        current = [[last.x, last.y]]
      case .addLineToPoint:
        last = e.points[0]
        current.append([last.x, last.y])
      case .addQuadCurveToPoint:
        let c = e.points[0]
        let end = e.points[1]
        for i in 1...6 {
          let t = Double(i) / 6
          let x = (1 - t) * (1 - t) * last.x + 2 * (1 - t) * t * c.x + t * t * end.x
          let y = (1 - t) * (1 - t) * last.y + 2 * (1 - t) * t * c.y + t * t * end.y
          current.append([x, y])
        }
        last = end
      case .addCurveToPoint:
        let c1 = e.points[0]
        let c2 = e.points[1]
        let end = e.points[2]
        for i in 1...8 {
          let t = Double(i) / 8
          let u = 1 - t
          let x = u * u * u * last.x + 3 * u * u * t * c1.x + 3 * u * t * t * c2.x + t * t * t * end.x
          let y = u * u * u * last.y + 3 * u * u * t * c1.y + 3 * u * t * t * c2.y + t * t * t * end.y
          current.append([x, y])
        }
        last = end
      case .closeSubpath:
        close()
      @unknown default:
        break
      }
    }
    close()
    return out
  }

  // MARK: Lens

  /// A test pattern on the lens token, 30 times a second (no capture).
  private func liveLens(_ request: [String: Any], reply id: UInt64) {
    liveFake.lensTimer?.invalidate()
    liveFake.lensTimer = nil
    guard request["on"] as? Bool == true else { return ok(id, ["token": liveFake.lensToken, "width": 0, "height": 0]) }
    let token = (request["token"] as? NSNumber)?.int64Value ?? -77
    let display = (request["display"] as? NSNumber)?.uint32Value ?? CGMainDisplayID()
    let bounds = CGDisplayBounds(display)
    let scale = NSScreen.screens.first { $0.displayID == display }?.backingScaleFactor ?? 2
    let width = Int(bounds.width * scale)
    let height = Int(bounds.height * scale)
    liveFake.lensToken = token
    if liveFake.lensSurface.map({ IOSurfaceGetWidth($0) != width || IOSurfaceGetHeight($0) != height }) ?? true {
      liveFake.lensSurface = Self.testPattern(width: width, height: height)
    }
    ok(id, ["token": token, "width": width, "height": height])
    guard let surface = liveFake.lensSurface else { return }
    liveFake.lensTimer = Timer.scheduledTimer(withTimeInterval: 1.0 / 30, repeats: true) { _ in
      _ = LiveLensSink.shared.present(token, surface)
    }
  }

  /// BGRA: a grid every 100 px, a colour per quadrant and a red top band,
  /// so orientation and position can be checked by pixels.
  static func testPattern(width: Int, height: Int) -> IOSurface? {
    guard width > 0, height > 0,
      let surface = IOSurface(properties: [
        .width: width, .height: height, .bytesPerElement: 4, .pixelFormat: kCVPixelFormatType_32BGRA,
      ])
    else { return nil }
    surface.lock(options: [], seed: nil)
    let base = surface.baseAddress.assumingMemoryBound(to: UInt8.self)
    let row = surface.bytesPerRow
    for y in 0..<height {
      for x in 0..<width {
        let p = base + y * row + x * 4
        var (r, g, b): (UInt8, UInt8, UInt8) =
          x < width / 2 ? (y < height / 2 ? (40, 90, 200) : (40, 160, 60)) : (y < height / 2 ? (200, 160, 40) : (120, 40, 160))
        if y < height / 20 { (r, g, b) = (230, 30, 30) }
        if x % 100 < 3 || y % 100 < 3 { (r, g, b) = (255, 255, 255) }
        p[0] = b
        p[1] = g
        p[2] = r
        p[3] = 255
      }
    }
    surface.unlock(options: [], seed: nil)
    return surface
  }
}
