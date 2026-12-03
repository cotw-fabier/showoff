import Foundation
import IOSurface

/// Swift's connection to the Rust core: one sink on the shared core, typed
/// async calls matched by request id, and the event stream.
///
/// Envelopes arrive on a core worker thread. The callback copies the bytes
/// and hops to the main queue; everything else here runs on the main actor.
@MainActor
final class CoreClient {
  let library: CoreLibrary
  private var sink: UInt32 = 0
  private var nextRequestId: UInt64 = 1
  private var pending: [UInt64: (Data) -> Void] = [:]
  private var listeners: [(CoreEvent) -> Void] = []

  /// DEBUG STAND-IN. Set only when `SHOWOFF_SWIFT_FAKE` is in the environment.
  var fake: CoreFake?

  /// Called first for `hotkey.pressed`, before the listeners, with the time
  /// the envelope reached the main thread. Used by the latency bench only.
  var onHotkeyArrival: ((_ id: String, _ atUnixUs: UInt64) -> Void)?

  /// `SHOWOFF_TRACE=1` prints every request, reply and event to stderr,
  /// except `record.levels` (about 15 a second), `video.playhead` (about
  /// 30 a second while the editor plays) and live annotation's `live.scene`,
  /// `live.geometry` and the gesture and pointer requests (up to 120 a
  /// second while drawing), which `SHOWOFF_TRACE=all` adds.
  private let trace = ProcessInfo.processInfo.environment["SHOWOFF_TRACE"]
  private static let noisyMarkers = [
    Data("\"record.levels\"".utf8), Data("\"video.playhead\"".utf8), Data("\"live.scene\"".utf8),
    Data("\"live.geometry\"".utf8), Data("\"live.pointer\"".utf8),
  ]

  /// Requests whose replies hold recognised text (`capture.text`): traced
  /// by size only, never their content (wave 20261203081857).
  private var quietReplies: Set<UInt64> = []

  private func traceLine(_ direction: String, _ data: Data?) {
    guard let trace else { return }
    if trace != "all", let data, Self.noisyMarkers.contains(where: { data.range(of: $0) != nil }) { return }
    let text = data.flatMap { String(data: $0.prefix(600), encoding: .utf8) } ?? ""
    FileHandle.standardError.write(Data("showoff[swift] \(direction) \(text)\n".utf8))
  }

  private let decoder: JSONDecoder = {
    let d = JSONDecoder()
    d.keyDecodingStrategy = .convertFromSnakeCase
    return d
  }()
  private let encoder: JSONEncoder = {
    let e = JSONEncoder()
    e.keyEncodingStrategy = .convertToSnakeCase
    return e
  }()

  init(library: CoreLibrary) {
    self.library = library
  }

  /// `so_core_init`, then attach the sink. Call once at launch, before the
  /// Flutter engine starts, so the data directory is Swift's to choose.
  func start() throws {
    if let coreInit = library.coreInit {
      var config: [String: String] = [:]
      if let dir = ProcessInfo.processInfo.environment["SHOWOFF_DATA_DIR"], !dir.isEmpty {
        config["data_dir"] = dir
      }
      let json = (try? JSONSerialization.data(withJSONObject: config)) ?? Data("{}".utf8)
      let status = json.withUnsafeBytes { raw in
        coreInit(raw.bindMemory(to: UInt8.self).baseAddress, raw.count)
      }
      if status == -5 {
        // ALREADY_INITIALISED: someone attached first with another data root.
        // The core that exists is the one to use; say so and carry on.
        NSLog("showoff: so_core_init: %@", library.takeLastError() ?? "already initialised")
      } else if status != 0 {
        throw CoreError(code: "transport", message: "so_core_init: \(library.takeLastError() ?? "status \(status)")")
      }
    }
    let context = Unmanaged.passUnretained(self).toOpaque()
    let status = library.attachCallback(coreSinkCallback, context, &sink)
    if status != 0 {
      throw CoreError(
        code: "transport", message: "so_attach_callback: \(library.takeLastError() ?? "status \(status)")")
    }
  }

  func stop() {
    if sink != 0 {
      _ = library.detach(sink)
      sink = 0
    }
  }

  func addListener(_ listener: @escaping (CoreEvent) -> Void) {
    listeners.append(listener)
  }

  // MARK: Calls

  func call<Reply: Decodable>(_ op: CoreOp, _ payload: some Encodable, as type: Reply.Type = Reply.self) async throws
    -> Reply
  {
    let body: Data
    do {
      body = try encoder.encode(payload)
    } catch {
      throw CoreError(code: "transport", message: "encode \(op): \(error)")
    }
    return try decodeReply(op, await roundTrip(op, body))
  }

  func call<Reply: Decodable>(_ op: CoreOp, as type: Reply.Type = Reply.self) async throws -> Reply {
    try decodeReply(op, await roundTrip(op, nil))
  }

  /// A call whose reply carries nothing Swift reads.
  func send(_ op: CoreOp, _ payload: some Encodable) async throws {
    let _: EmptyReply = try await call(op, payload)
  }

  /// The surface for a token from a reply. Tokens are single use.
  func takeSurface(_ token: UInt64) -> IOSurface? {
    if let fake, let surface = fake.takeSurface(token) { return surface }
    guard let take = library.surfaceTake, let pointer = take(token) else { return nil }
    return Unmanaged<IOSurface>.fromOpaque(pointer).takeRetainedValue()
  }

  private struct ResponseBody<T: Decodable>: Decodable {
    let ok: T?
    let err: CoreError?
  }

  private func decodeReply<Reply: Decodable>(_ op: CoreOp, _ envelope: Data) throws -> Reply {
    let body: ResponseBody<Reply>
    do {
      body = try decoder.decode(ResponseBody<Reply>.self, from: envelope)
    } catch {
      // An error envelope whose `ok` would not decode is still an error reply.
      if let failed = try? decoder.decode(ResponseBody<EmptyReply>.self, from: envelope), let err = failed.err {
        throw err
      }
      throw CoreError(code: "transport", message: "decode reply to \(op): \(error)")
    }
    if let err = body.err { throw err }
    if let ok = body.ok { return ok }
    if let empty = EmptyReply() as? Reply { return empty }
    throw CoreError(code: "transport", message: "reply to \(op) has neither ok nor err")
  }

  private func roundTrip(_ op: CoreOp, _ payload: Data?) async -> Data {
    await withCheckedContinuation { continuation in
      let id = nextRequestId
      nextRequestId += 1
      pending[id] = { continuation.resume(returning: $0) }
      if op == .captureText, trace != nil { quietReplies.insert(id) }
      if trace == "all" || (op != .liveGesture && op != .livePointer) { traceLine("-> #\(id) \(op)", payload) }
      if let fake, fake.handles(op) {
        fake.handle(op, id: id, payload: payload)
        return
      }
      let status: Int32
      if let payload, !payload.isEmpty {
        status = payload.withUnsafeBytes { raw in
          library.call(sink, id, op.rawValue, raw.bindMemory(to: UInt8.self).baseAddress, raw.count)
        }
      } else {
        status = library.call(sink, id, op.rawValue, nil, 0)
      }
      if status != 0 {
        let message = library.takeLastError() ?? "so_call status \(status)"
        receive(Self.errorEnvelope(id: id, code: "transport", message: message))
      }
    }
  }

  static func errorEnvelope(id: UInt64, code: String, message: String) -> Data {
    let object: [String: Any] = ["k": "res", "id": id, "err": ["code": code, "message": message]]
    return (try? JSONSerialization.data(withJSONObject: object)) ?? Data()
  }

  // MARK: Receiving

  private struct Head: Decodable {
    let k: String
    let id: UInt64?
    let t: String?
  }

  private struct EventBody<V: Decodable>: Decodable {
    let v: V
  }

  private struct HotkeyPressed: Decodable {
    let id: String
    let atUnixUs: UInt64
  }

  private struct SettingsChanged: Decodable {
    let settings: CoreSettings
  }

  private struct UiRequested: Decodable {
    let action: String
    let args: UiArgs?
  }

  private struct LibraryChanged: Decodable {
    let reason: String?
    let id: String?
  }

  private struct RecordStateEvent: Decodable {
    let state: RecordingState?
  }

  private struct ShowStateEvent: Decodable {
    let state: ShowState?
  }

  private struct LiveStateEvent: Decodable {
    let state: LiveState?
  }

  private struct ExportProgress: Decodable {
    let job: ExportJob
  }

  private struct RecordLevels: Decodable {
    let micDbfs: Float?
    let systemDbfs: Float?
  }

  /// One envelope, on the main actor. Also the way the debug fake replies.
  func receive(_ data: Data) {
    let head = try? decoder.decode(Head.self, from: data)
    if head?.k == "res", let id = head?.id, quietReplies.remove(id) != nil {
      traceLine("<- #\(id) capture.text reply, \(data.count) bytes (text not logged)", nil)
    } else {
      traceLine("<-", data)
    }
    guard let head else {
      NSLog("showoff: undecodable envelope (%d bytes)", data.count)
      return
    }
    if head.k == "res" {
      if let id = head.id, let resume = pending.removeValue(forKey: id) { resume(data) }
      return
    }
    guard head.k == "evt", let name = head.t, let event = decodeEvent(name, data) else { return }
    if case .hotkeyPressed(let id, let at) = event { onHotkeyArrival?(id, at) }
    for listener in listeners { listener(event) }
  }

  private func decodeEvent(_ name: String, _ data: Data) -> CoreEvent? {
    func body<V: Decodable>(_ type: V.Type) -> V? {
      do {
        return try decoder.decode(EventBody<V>.self, from: data).v
      } catch {
        NSLog("showoff: event %@ did not decode: %@", name, String(describing: error))
        return nil
      }
    }
    switch name {
    case "hotkey.pressed":
      return body(HotkeyPressed.self).map { .hotkeyPressed(id: $0.id, atUnixUs: $0.atUnixUs) }
    case "capture.finished":
      return body(CaptureFinished.self).map { .captureFinished($0) }
    case "capture.failed":
      return body(CoreError.self).map { .captureFailed($0) }
    case "library.changed":
      let changed = try? decoder.decode(EventBody<LibraryChanged>.self, from: data).v
      return .libraryChanged(reason: changed?.reason, id: changed?.id)
    case "settings.changed":
      return body(SettingsChanged.self).map { .settingsChanged($0.settings) }
    case "ui.requested":
      return body(UiRequested.self).map { .uiRequested(action: $0.action, args: $0.args) }
    case "record.state":
      return body(RecordStateEvent.self).map { .recordState($0.state) }
    case "record.levels":
      return body(RecordLevels.self).map { .recordLevels(micDbfs: $0.micDbfs, systemDbfs: $0.systemDbfs) }
    case "record.finished":
      return body(CaptureFinished.self).map { .recordFinished($0) }
    case "record.failed":
      return body(RecordFailed.self).map { .recordFailed($0) }
    case "audio.devices":
      return body(AudioDevicesReply.self).map { .audioDevices($0.inputs) }
    case "export.progress":
      return body(ExportProgress.self).map { .exportProgress($0.job) }
    case "show.state":
      return body(ShowStateEvent.self).map { .showState($0.state) }
    case "live.state":
      return body(LiveStateEvent.self).map { .liveState($0.state) }
    case "live.scene":
      return body(LiveScene.self).map { .liveScene($0) }
    case "live.geometry":
      return body(LiveGeometry.self).map { .liveGeometry($0) }
    default:
      // Includes video.changed, video.playhead and video.closed: the video
      // editor is Dart's, and Swift has nothing to do with them.
      return nil  // An event this build does not know.
    }
  }
}

/// Runs on a core worker thread. The buffer is borrowed for the call only.
private let coreSinkCallback: CoreLibrary.SinkCallback = { context, bytes, length in
  guard let context, let bytes, length > 0 else { return }
  let data = Data(bytes: bytes, count: length)
  let client = Unmanaged<CoreClient>.fromOpaque(context)
  DispatchQueue.main.async {
    MainActor.assumeIsolated {
      client.takeUnretainedValue().receive(data)
    }
  }
}

/// A set of global hotkeys that exist only while some piece of UI is up
/// (the overlay's key map, the thumbnail's keys). The panels never take key
/// status, so their keys are registered through the core and removed again.
///
/// Presses come back as `hotkey.pressed` with id `<prefix><name>`.
@MainActor
final class TemporaryHotkeys {
  private let client: CoreClient
  private let prefix: String
  private let keys: [(name: String, accelerator: String)]
  private var wanted = false
  private var registered: Set<String> = []
  private var worker: Task<Void, Never>?
  /// Called each time the set settles, with whether it is now registered.
  var onSettled: ((Bool) -> Void)?

  init(client: CoreClient, prefix: String, keys: [(name: String, accelerator: String)]) {
    self.client = client
    self.prefix = prefix
    self.keys = keys
  }

  /// The key name if `id` belongs to this set.
  func name(forEvent id: String) -> String? {
    guard wanted, id.hasPrefix(prefix) else { return nil }
    return String(id.dropFirst(prefix.count))
  }

  func activate() { set(true) }
  func deactivate() { set(false) }

  private func set(_ on: Bool) {
    guard wanted != on else { return }
    wanted = on
    guard worker == nil else { return }  // The running worker converges on `wanted`.
    worker = Task { [weak self] in
      await self?.converge()
    }
  }

  private func converge() async {
    while wanted != !registered.isEmpty {
      if wanted {
        await withTaskGroup(of: (String, Bool).self) { group in
          for key in keys {
            let id = prefix + key.name
            let binding = HotkeyBinding(id: id, accelerator: key.accelerator)
            group.addTask { @MainActor [client] in
              do {
                try await client.send(.hotkeyRegister, binding)
                return (id, true)
              } catch let error as CoreError where error.code == "already_exists" {
                return (id, true)
              } catch {
                NSLog("showoff: temporary key %@ not registered: %@", id, String(describing: error))
                return (id, false)
              }
            }
          }
          for await (id, ok) in group where ok { registered.insert(id) }
        }
        if registered.isEmpty { break }  // Nothing could be registered; do not spin.
      } else {
        let ids = registered
        await withTaskGroup(of: Void.self) { group in
          for id in ids {
            group.addTask { @MainActor [client] in
              try? await client.send(.hotkeyUnregister, HotkeyId(id: id))
            }
          }
        }
        registered.removeAll()
      }
    }
    worker = nil
    onSettled?(!registered.isEmpty)
  }
}
