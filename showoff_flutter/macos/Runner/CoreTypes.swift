import CoreGraphics
import Foundation

// The contract of wave 20261130153507 (docs/notes/WAVE_20261130153507.md), with
// the additions of waves 20261130195709 (WAVE_20261130195709.md),
// 20261130221546 (WAVE_20261130221546.md, the video editor) and later (the
// live annotation types of wave 20261201065826 are in LiveLogic.swift), as
// Swift sees it. Field names are the wire names in camelCase; the coders
// convert to and from snake_case. Fields Swift does not read are left out or
// optional, so an addition on the core side never breaks decoding here.

/// Op codes. Stable; mirrors `showoff-types`.
enum CoreOp: UInt32 {
  case corePing = 1
  case coreInfo = 2
  case hotkeyRegister = 10
  case hotkeyUnregister = 11
  case settingsGet = 20
  case settingsSet = 21
  case permissionStatus = 30
  case permissionRequest = 31
  case captureContent = 40
  case captureSnapshot = 41
  case captureTake = 42
  /// Text from a fresh capture (not kept) or a still in the library (wave
  /// 20261203081857).
  case captureText = 43
  case libraryList = 50
  case libraryGet = 51
  case libraryDelete = 52
  case libraryReveal = 53
  /// Opens the media in the default app (wave 20261130195709).
  case libraryOpen = 54
  case libraryAckRecovered = 55
  /// Copies images and videos from disk into the library (wave 20261201002821).
  case libraryImport = 56
  case exportRun = 60
  // Edit session (wave 20261130164613). Swift itself uses these only in the
  // texture self-test (`TextureSelfTest.swift`); the editor is Dart's.
  case editOpen = 70
  case editApply = 71
  case editAttachTexture = 75
  case editClose = 76
  case uiRequest = 80
  // Recording (wave 20261130195709, docs/notes/WAVE_20261130195709.md).
  case recordPrepare = 90
  case recordStart = 91
  case recordPause = 92
  case recordResume = 93
  case recordStop = 94
  case recordDiscard = 95
  case recordRestart = 96
  case recordMarker = 97
  case recordStatus = 98
  case recordSetMic = 99
  case audioDevices = 100
  /// The microphone's level before a recording (wave 20261202082141).
  case recordMeter = 101
  // Video editor (wave 20261130221546). The editor is Dart's; Swift lists the
  // codes so its view of the contract is complete, and uses none of them.
  case videoOpen = 110
  case videoApply = 111
  case videoEndGesture = 112
  case videoUndo = 113
  case videoRedo = 114
  case videoAttachTexture = 115
  case videoClose = 116
  case videoHitTest = 117
  case videoRevert = 118
  case videoPlay = 119
  case videoPause = 120
  case videoSeek = 121
  case videoStep = 122
  case videoWaveform = 123
  case videoFilmstrip = 124
  // Export queue (wave 20261130221546). Swift uses `export.jobs`,
  // `export.cancel` and `export.retry` from the status menu.
  case exportPresets = 130
  case exportPresetSave = 131
  case exportPresetDelete = 132
  case exportEnqueue = 133
  case exportJobs = 134
  case exportCancel = 135
  case exportRetry = 136
  case exportRemove = 137
  // Storyboards (wave 20261201002821). Swift sends only `storyboard.create`
  // (status menu); the editor and the presenter are Dart's.
  case storyboardCreate = 140
  // The live show (wave 20261201054417). Swift sends `show.create` (status
  // menu), `show.get` (the HUD's scene list) and the HUD's controls; the
  // planner and the stage are Dart's.
  case videoAnglesAttach = 125
  case videoAnglesDetach = 126
  case showCreate = 160
  case showGet = 161
  case showEdit = 162
  case showStart = 163
  case showSwitch = 164
  case showNext = 165
  case showPrev = 166
  case showAnnot = 167
  case showClear = 168
  case showPause = 169
  case showResume = 170
  case showMarker = 171
  case showStop = 172
  case showCancel = 173
  case showHitTest = 174
  // Live annotation (wave 20261201065826). All Swift's: the overlay, the
  // toolbar, the status menu. 193 to 199 are reserved.
  case liveStart = 180
  case liveMode = 181
  case liveTool = 182
  case liveGesture = 183
  case liveAnnot = 184
  case liveClear = 185
  case liveUndo = 186
  case liveRedo = 187
  case liveHitTest = 188
  case livePointer = 189
  case liveStop = 190
  case liveScene = 191
  case liveLens = 192
}

/// An error from the core, or from the transport (`code == "transport"`).
struct CoreError: Error, Codable, CustomStringConvertible {
  let code: String
  let message: String

  var description: String { "\(code): \(message)" }

  /// The op is not implemented by this build of the core.
  var isUnsupported: Bool { code == "unsupported" || code == "unknown_op" }
  var isPermissionDenied: Bool { code == "permission_denied" }
}

struct EmptyReply: Codable {}

/// `{"x","y","w","h"}` in points.
struct CoreRect: Codable, Equatable {
  var x: Double
  var y: Double
  var w: Double
  var h: Double

  init(_ rect: CGRect) {
    x = rect.origin.x
    y = rect.origin.y
    w = rect.width
    h = rect.height
  }

  var cgRect: CGRect { CGRect(x: x, y: y, width: w, height: h) }
}

struct CoreInfo: Codable {
  let version: String
  let abi: UInt32
  let dataDir: String?
  let libraryDir: String?
}

struct CoreDisplay: Codable {
  let id: UInt32
  let name: String?
  /// CoreGraphics global space: origin top-left of the main display, y down.
  let frame: CoreRect
  let scale: Double?
  let main: Bool?
}

struct CoreWindow: Codable {
  let id: UInt32
  let title: String?
  let app: String?
  let bundleId: String?
  let pid: Int32?
  /// CoreGraphics global space.
  let frame: CoreRect
  let layer: Int32?
  /// 0 is frontmost.
  let z: UInt32?
  let display: UInt32?
}

struct CaptureContent: Codable {
  let displays: [CoreDisplay]
  /// Front to back.
  let windows: [CoreWindow]
}

/// What to capture or record.
enum CaptureTarget: Codable, Equatable {
  case display(UInt32)
  /// `rect` is in display-local points, origin top-left, y down.
  case region(display: UInt32, rect: CoreRect)
  case window(UInt32)
  case lastRegion

  private enum Key: String, CodingKey { case kind, display, rect, window }

  func encode(to encoder: Encoder) throws {
    var c = encoder.container(keyedBy: Key.self)
    switch self {
    case .display(let id):
      try c.encode("display", forKey: .kind)
      try c.encode(id, forKey: .display)
    case .region(let display, let rect):
      try c.encode("region", forKey: .kind)
      try c.encode(display, forKey: .display)
      try c.encode(rect, forKey: .rect)
    case .window(let id):
      try c.encode("window", forKey: .kind)
      try c.encode(id, forKey: .window)
    case .lastRegion:
      try c.encode("last_region", forKey: .kind)
    }
  }

  init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: Key.self)
    switch try c.decode(String.self, forKey: .kind) {
    case "display": self = .display(try c.decode(UInt32.self, forKey: .display))
    case "region":
      self = .region(display: try c.decode(UInt32.self, forKey: .display), rect: try c.decode(CoreRect.self, forKey: .rect))
    case "window": self = .window(try c.decode(UInt32.self, forKey: .window))
    default: self = .lastRegion
    }
  }
}

struct CaptureTakeRequest: Encodable {
  let target: CaptureTarget
  /// Open it in the editor; absent means `open_editor_after_still` (wave
  /// 20261202082141).
  var edit: Bool? = nil
  /// Capture with the system pointer shown; absent means `still_cursor`.
  var cursor: Bool? = nil
  /// Put the recognised text on the clipboard in place of the picture;
  /// absent means `still_copy_text` (wave 20261203081857).
  var copyText: Bool? = nil
}

// MARK: Text (wave 20261203081857)

/// `capture.text`: a fresh capture of `target` (not kept), or the still `id`
/// in the library. One of the two.
struct CaptureTextRequest: Encodable {
  var target: CaptureTarget? = nil
  var id: String? = nil
  /// Put the text on the clipboard.
  var copy: Bool = true
}

/// One recognised line. Swift reads only the count; the boxes are for later
/// editor features. Never logged.
struct CaptureTextLine: Codable {
  let text: String
  /// Normalised 0...1, top-left origin.
  var box: CoreRect? = nil
  var confidence: Double? = nil
}

struct CaptureTextReply: Codable {
  /// The lines joined with newlines.
  let text: String
  var lines: [CaptureTextLine]? = nil
  var copied: Bool? = nil

  var lineCount: Int { TextCaptureWording.count(lines: lines?.count, text: text) }
}

/// `settings.set`: the keys to change, as a JSON object. A string value of
/// nil is sent as JSON null (clears an optional setting).
struct SettingsPatch: Encodable {
  let values: [CaptureBarSetting]

  private struct Key: CodingKey {
    var stringValue: String
    var intValue: Int? { nil }
    init(stringValue: String) { self.stringValue = stringValue }
    init?(intValue: Int) { nil }
  }

  func encode(to encoder: Encoder) throws {
    var c = encoder.container(keyedBy: Key.self)
    for value in values {
      let key = Key(stringValue: value.key)
      switch value {
      case .bool(_, let b): try c.encode(b, forKey: key)
      case .uint(_, let u): try c.encode(u, forKey: key)
      case .string(_, let s):
        if let s { try c.encode(s, forKey: key) } else { try c.encodeNil(forKey: key) }
      }
    }
  }
}

extension CaptureBarOptions {
  /// The bar's options from the settings, with the contract's defaults for
  /// what an older core leaves out.
  init(_ s: CoreSettings) {
    self.init(
      mic: s.recordMic ?? false, micDevice: s.recordMicDevice, systemAudio: s.recordSystemAudio ?? true,
      recordCursor: s.recordCursor ?? true, stillCursor: s.stillCursor ?? false,
      countdownS: s.recordCountdownS ?? 0, stillDelayS: s.stillDelayS ?? 0,
      openEditorAfterStill: s.openEditorAfterStill ?? false,
      openEditorAfterRecording: s.openEditorAfterRecording ?? false, copyText: s.stillCopyText ?? false)
  }
}

struct SnapshotRequest: Encodable {
  let display: UInt32
}

struct SnapshotReply: Codable {
  let surfaceToken: UInt64
  let widthPx: Int
  let heightPx: Int
}

struct CaptureSource: Codable {
  let kind: String
  let app: String?
  let windowTitle: String?
  let display: UInt32?
}

struct CaptureItem: Codable {
  let id: String
  let kind: String
  let createdUnixMs: Int64?
  let widthPx: Int
  let heightPx: Int
  let scale: Double?
  let title: String?
  let source: CaptureSource?
  let bundlePath: String?
  let mediaPath: String
  let thumbPath: String?
  let edited: Bool?
  // Videos (wave 20261130195709).
  var durationMs: UInt64? = nil
  var recovered: Bool? = nil
  var markers: [UInt64]? = nil
  // Wave 20261130221546.
  /// What was captured, never changed by editing.
  var sourcePath: String? = nil
  /// The latest export of an edited video, and when it was written.
  var exportedPath: String? = nil
  var exportedUnixMs: UInt64? = nil
  /// When the video document last changed (contract, wave 20261130221546).
  var editedUnixMs: UInt64? = nil
  // Wave 20261201002821.
  /// A storyboard's number of slides.
  var slides: UInt32? = nil
  // Wave 20261201054417.
  /// A show's number of scenes.
  var scenes: UInt32? = nil

  var isVideo: Bool { kind == "video" }
  var isStoryboard: Bool { kind == "storyboard" }
  var isShow: Bool { kind == "show" }
}

struct LastRegion: Codable {
  let display: UInt32
  let rect: CoreRect
}

struct CoreSettings: Codable {
  var primaryShortcut: String
  var showThumbnail: Bool
  var copyAfterCapture: Bool?
  var saveAfterCapture: Bool?
  var lastRegion: LastRegion?
  // Recording (wave 20261130195709). Optional so an older core still decodes.
  var recordMic: Bool?
  var recordClicks: Bool?
  var recordKeys: Bool?
  var recordCountdownS: UInt32?
  var shortcutRecordStop: String?
  var shortcutRecordPause: String?
  var shortcutRecordMarker: String?
  // The live show (wave 20261201054417).
  var showStageDisplay: UInt32?
  var showHotkeyMods: String?
  // Live annotation (wave 20261201065826).
  var liveDrawShortcut: String?
  var liveFade: Bool?
  var liveFadeHoldMs: UInt32?
  var liveFadeOutMs: UInt32?
  var liveColor: String?
  var liveWidth: Double?
  var liveLensZoom: Double?
  /// Diameter in points.
  var liveLensSize: UInt32?
  /// Diameter in points.
  var liveSpotlightSize: UInt32?
  var liveKeepInRecording: Bool?
  // The capture bar (wave 20261202082141). Optional so an older core still
  // decodes; `CaptureBarOptions(settings)` applies the contract's defaults.
  var recordMicDevice: String?
  var recordSystemAudio: Bool?
  var recordCursor: Bool?
  var openEditorAfterStill: Bool?
  var openEditorAfterRecording: Bool?
  var stillDelayS: UInt32?
  var stillCursor: Bool?
  var shortcutScreenshotOpen: String?
  var shortcutRecordOpen: String?
  // Text (wave 20261203081857).
  var stillCopyText: Bool?
  var shortcutTextOpen: String?

  /// What Swift assumes until the core has answered `settings.get`.
  static let fallback = CoreSettings(primaryShortcut: "cmd+shift+2", showThumbnail: true)
}

struct PermissionReply: Codable {
  /// "granted" | "denied" | "unknown"
  let screenRecording: String
  /// Wave 20261130195709; absent from an older core.
  var microphone: String? = nil
  var inputMonitoring: String? = nil
}

struct PermissionRequest: Encodable {
  let kind: String
}

struct HotkeyBinding: Encodable {
  let id: String
  let accelerator: String
}

struct HotkeyId: Encodable {
  let id: String
}

struct LibraryListRequest: Encodable {
  var kind: String?
  let limit: UInt32
  let offset: UInt32
}

struct LibraryListReply: Codable {
  let items: [CaptureItem]
  let total: UInt32?
}

struct ItemId: Encodable {
  let id: String
}

struct ExportRequest: Encodable {
  let id: String
  /// "clipboard" | "file"
  let destination: String
}

struct ExportReply: Codable {
  let path: String?
}

/// The arguments Swift sends or reads in `ui.request` / `ui.requested`.
struct UiArgs: Codable {
  var mode: String?
  var id: String?
  /// `import.pick` (wave 20261201002821): the video session the picked
  /// files go to, when Dart asked from an editor. Passed back to Dart as is.
  var openIn: UInt64? = nil
  /// `show.stage` (wave 20261201054417): the show the stage is for.
  var show: UInt64? = nil
}

struct UiRequest: Encodable {
  let action: String
  var args: UiArgs?
}

struct CaptureFinished: Codable {
  let item: CaptureItem
  let copied: Bool?
  let savedPath: String?
  /// The core asked for the editor (`ui.requested editor.open`) for this
  /// capture: no thumbnail (wave 20261202082141). Absent from an older core.
  var openedEditor: Bool? = nil
  /// `capture.finished` only: nil when text was not asked for, else the
  /// lines copied (0 when none was found) (wave 20261203081857).
  var textLines: UInt32? = nil
  /// `record.finished` only: "stopped" | "window_closed" | "display_removed" |
  /// "disk_low" | "stream_failed".
  var reason: String? = nil
}

// MARK: Recording (wave 20261130195709)

struct AudioDevice: Codable, Equatable {
  /// CoreAudio UID.
  let id: String
  let name: String
  let `default`: Bool?
  let channels: UInt32?
}

struct AudioDevicesReply: Codable {
  let inputs: [AudioDevice]
}

struct RecordingMic: Codable, Equatable {
  let enabled: Bool
  let device: String?
  let deviceName: String?
}

/// The core's recording state. Only `id` and `state` are required here, so
/// a field the core leaves out degrades the HUD instead of dropping events.
struct RecordingState: Codable, Equatable {
  let id: String
  /// "countdown" | "recording" | "paused" | "stopping"
  let state: String
  let target: CaptureTarget?
  let widthPx: Int?
  let heightPx: Int?
  let startedUnixMs: Int64?
  /// Excludes pauses.
  let elapsedMs: UInt64?
  let countdownMs: UInt64?
  let mic: RecordingMic?
  let systemAudio: Bool?
  let clicks: Bool?
  let keys: Bool?
  let markers: [UInt64]?
  let bytes: UInt64?
}

struct RecordStatusReply: Codable {
  let state: RecordingState?
}

struct RecordPrepareRequest: Encodable {
  var target: CaptureTarget?
}

/// Absent fields mean "as the settings say".
struct RecordStartRequest: Encodable {
  let target: CaptureTarget
  var mic: Bool?
  var systemAudio: Bool? = nil
  var countdownS: UInt32? = nil
  /// Draw the pointer in the edit (wave 20261202082141).
  var cursor: Bool? = nil
  /// Open the recording in the editor when it finishes.
  var edit: Bool? = nil
}

/// `record.set_mic`. `device` is sent as JSON null for "system default",
/// which the synthesised encoder would leave out.
struct SetMicRequest: Encodable {
  enum Device { case unchanged, systemDefault, uid(String) }
  var enabled: Bool?
  var device: Device = .unchanged

  private enum Key: String, CodingKey { case enabled, device }

  func encode(to encoder: Encoder) throws {
    var c = encoder.container(keyedBy: Key.self)
    try c.encodeIfPresent(enabled, forKey: .enabled)
    switch device {
    case .unchanged: break
    case .systemDefault: try c.encodeNil(forKey: .device)
    case .uid(let uid): try c.encode(uid, forKey: .device)
    }
  }
}

/// `record.meter`: while on, the core opens the chosen microphone and sends
/// `record.levels` (`mic_dbfs` only); it turns itself off at `record.start`
/// and 60 s after the last `{on: true}`.
struct RecordMeterRequest: Encodable {
  let on: Bool
}

struct MarkerReply: Codable {
  let atMs: UInt64
}

struct RecordFailed: Codable {
  let code: String
  let message: String
  let id: String?
}

// MARK: Export queue (wave 20261130221546)

/// One render-queue job. Only `id`, `itemId` and `state` are required here.
struct ExportJob: Codable, Equatable {
  let id: UInt64
  let itemId: String
  var presetId: String? = nil
  var label: String? = nil
  var path: String? = nil
  /// "file" | "clipboard" | "both"
  var destination: String? = nil
  /// "queued" | "running" | "done" | "failed" | "cancelled"
  let state: String
  /// 0...1
  var progress: Double? = nil
  var etaS: Double? = nil
  var error: String? = nil
  var createdUnixMs: UInt64? = nil
  var finishedUnixMs: UInt64? = nil

  var isActive: Bool { state == "queued" || state == "running" }
  var isFinished: Bool { state == "done" || state == "failed" || state == "cancelled" }
}

struct ExportJobsReply: Codable {
  let jobs: [ExportJob]
}

/// `export.cancel`, `export.retry`, `export.remove`.
struct ExportJobRequest: Encodable {
  let job: UInt64
}

// MARK: Import and storyboards (wave 20261201002821)

/// `library.import`. Swift sends it only when Dart does not take the files
/// (no handler on `showoff/files`).
struct ImportRequest: Encodable {
  let paths: [String]
  var openIn: UInt64? = nil
}

struct ImportFailure: Codable {
  let path: String
  let code: String
  let message: String
}

struct ImportResult: Codable {
  let items: [CaptureItem]
  let failed: [ImportFailure]
}

struct StoryboardCreateRequest: Encodable {
  let ids: [String]
  var title: String? = nil
}

// MARK: The live show (wave 20261201054417)

struct ShowCreateRequest: Encodable {
  let ids: [String]
  var title: String? = nil
}

/// `{show}`: pause, resume, stop, cancel, marker.
struct ShowRef: Encodable {
  let show: UInt64
}

struct ShowSwitchRequest: Encodable {
  let show: UInt64
  let scene: String
  /// Host time (mach absolute time in ns) of the key or click that asked.
  var hostNs: UInt64?
}

/// `show.next` / `show.prev`.
struct ShowStepRequest: Encodable {
  let show: UInt64
  var hostNs: UInt64?
}

struct ShowSourceStatus: Codable, Equatable {
  let angle: String
  var label: String? = nil
  var fps: Float? = nil
  var dropped: UInt64? = nil
  var ok: Bool? = nil
}

/// The core's show state. Only `show`, `id` and `state` are required here,
/// so a field the core leaves out degrades the HUD instead of dropping events.
struct ShowState: Codable, Equatable {
  let show: UInt64
  let id: String
  /// "countdown" | "live" | "paused" | "stopping"
  let state: String
  var scene: String? = nil
  var sceneIndex: UInt32? = nil
  var scenes: UInt32? = nil
  /// "slide" | "clip" | "display" | "window" | "region"
  var sceneKind: String? = nil
  /// "shown" | "hidden"
  var stage: String? = nil
  var activatePid: Int32? = nil
  var elapsedMs: UInt64? = nil
  var sceneElapsedMs: UInt64? = nil
  var countdownMs: UInt64? = nil
  var sources: [ShowSourceStatus]? = nil
  var annotations: UInt32? = nil
  var levelDbfs: Float? = nil
  var notes: String? = nil
  var nextScene: String? = nil
  var hotkeysFailed: [String]? = nil

  var stageHidden: Bool { stage == "hidden" }
}

/// The parts of a plan scene's source Swift reads (HUD placement).
struct ShowSceneSource: Codable, Equatable {
  let kind: String
  var display: UInt32? = nil
  var window: UInt32? = nil
  var rect: CoreRect? = nil
  /// A window scene's title when picked (to find the AX window again).
  var title: String? = nil
}

struct ShowScene: Codable, Equatable {
  let id: String
  var label: String? = nil
  var key: UInt8? = nil
  var notes: String? = nil
  let source: ShowSceneSource
}

struct ShowPlanView: Codable, Equatable {
  var title: String? = nil
  var stageDisplay: UInt32? = nil
  let scenes: [ShowScene]
}

struct ShowInfo: Codable {
  let id: String
  let plan: ShowPlanView
}

struct ShowResult: Codable {
  let item: CaptureItem
  var durationUs: Int64? = nil
  var sources: UInt32? = nil
}

/// An event from the core, decoded.
enum CoreEvent {
  case hotkeyPressed(id: String, atUnixUs: UInt64)
  case captureFinished(CaptureFinished)
  case captureFailed(CoreError)
  case libraryChanged(reason: String?, id: String?)
  case settingsChanged(CoreSettings)
  case uiRequested(action: String, args: UiArgs?)
  // Wave 20261130195709.
  case recordState(RecordingState?)
  case recordLevels(micDbfs: Float?, systemDbfs: Float?)
  case recordFinished(CaptureFinished)
  case recordFailed(RecordFailed)
  case audioDevices([AudioDevice])
  // Wave 20261130221546.
  case exportProgress(ExportJob)
  // Wave 20261201054417.
  case showState(ShowState?)
  // Wave 20261201065826 (types in LiveLogic.swift).
  case liveState(LiveState?)
  case liveScene(LiveScene)
  case liveGeometry(LiveGeometry)
}
