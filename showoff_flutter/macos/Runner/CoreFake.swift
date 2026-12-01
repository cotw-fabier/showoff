import AppKit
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
      take(id, target: request["target"] as? [String: Any] ?? [:])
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
      fail(id, "unsupported", "the Swift fake does not implement \(op)")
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
        ]
        if settings["save_after_capture"] as? Bool == true { finished["saved_path"] = item["media_path"] }
        event("record.finished", finished)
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

  private func take(_ id: UInt64, target: [String: Any]) {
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
    event("capture.finished", ["item": item, "copied": settings["copy_after_capture"] as? Bool ?? true])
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
