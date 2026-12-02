part of 'dto.dart';

/// A new value for a settings key or option that can also be set to null.
///
/// Where null already means "leave as is" (as in [SettingsPatch]), a field of
/// type `Change<T?>?` tells the two apart: null leaves the value alone,
/// `Change(null)` sets it to null.
class Change<T> {
  /// Sets the value to [value].
  const Change(this.value);

  /// The new value.
  final T value;
}

/// The video codec of a recording.
enum RecordCodec {
  /// HEVC (H.265), the default.
  hevc,

  /// H.264, for players that cannot play HEVC.
  h264;

  /// The value for a wire name; [hevc] for one this version does not know.
  static RecordCodec fromWire(String wire) =>
      values.firstWhere((c) => c.name == wire, orElse: () => hevc);
}

/// An audio input device.
class AudioDevice {
  /// Creates the device.
  const AudioDevice({
    required this.id,
    required this.name,
    required this.isDefault,
    required this.channels,
  });

  /// Decodes the wire form.
  factory AudioDevice.fromJson(Map<String, Object?> json) => AudioDevice(
    id: json['id']! as String,
    name: json['name']! as String,
    isDefault: json['default']! as bool,
    channels: json['channels']! as int,
  );

  /// The CoreAudio UID. Stable across launches.
  final String id;

  /// The device's name.
  final String name;

  /// Whether it is the system's default input now.
  final bool isDefault;

  /// Input channels.
  final int channels;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'id': id,
    'name': name,
    'default': isDefault,
    'channels': channels,
  };
}

List<AudioDevice> _devices(Map<String, Object?> json) => [
  for (final d in json['inputs']! as List) AudioDevice.fromJson(_map(d)),
];

/// The tracks a recording has.
class RecordTracks {
  /// Creates the value.
  const RecordTracks({
    required this.systemAudio,
    required this.mic,
    required this.input,
  });

  /// Decodes the wire form.
  factory RecordTracks.fromJson(Map<String, Object?> json) => RecordTracks(
    systemAudio: json['system_audio']! as bool,
    mic: json['mic']! as bool,
    input: json['input']! as bool,
  );

  /// A system audio track.
  final bool systemAudio;

  /// A microphone track.
  final bool mic;

  /// An input track (`input.soit`).
  final bool input;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'system_audio': systemAudio,
    'mic': mic,
    'input': input,
  };
}

/// Where a recording is in its life.
enum RecordingPhase {
  /// Counting down; nothing is written yet.
  countdown,

  /// Writing.
  recording,

  /// Paused; nothing is written.
  paused,

  /// Finishing the file.
  stopping;

  /// The value for a wire name; [recording] for one this version does not
  /// know.
  static RecordingPhase fromWire(String wire) =>
      values.firstWhere((p) => p.name == wire, orElse: () => recording);
}

/// The microphone of a recording.
class RecordingMic {
  /// Creates the value.
  const RecordingMic({required this.enabled, this.device, this.deviceName});

  /// Decodes the wire form.
  factory RecordingMic.fromJson(Map<String, Object?> json) => RecordingMic(
    enabled: json['enabled']! as bool,
    device: json['device'] as String?,
    deviceName: json['device_name'] as String?,
  );

  /// Whether the mic is being recorded.
  final bool enabled;

  /// The device's UID, when known.
  final String? device;

  /// The device's name, when known.
  final String? deviceName;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'enabled': enabled,
    'device': ?device,
    'device_name': ?deviceName,
  };
}

/// A recording in progress, as `record.*` ops reply and `record.state`
/// announces.
class RecordingState {
  /// Creates the state.
  const RecordingState({
    required this.id,
    required this.phase,
    required this.target,
    required this.widthPx,
    required this.heightPx,
    required this.started,
    required this.elapsedMs,
    this.countdownMs,
    required this.mic,
    required this.systemAudio,
    required this.clicks,
    required this.keys,
    this.markers = const [],
    required this.bytes,
  });

  /// Decodes the wire form.
  factory RecordingState.fromJson(Map<String, Object?> json) => RecordingState(
    id: json['id']! as String,
    phase: RecordingPhase.fromWire(json['state']! as String),
    target: CaptureTarget.fromJson(_map(json['target'])),
    widthPx: json['width_px']! as int,
    heightPx: json['height_px']! as int,
    started: DateTime.fromMillisecondsSinceEpoch(
      json['started_unix_ms']! as int,
    ),
    elapsedMs: json['elapsed_ms']! as int,
    countdownMs: json['countdown_ms'] as int?,
    mic: RecordingMic.fromJson(_map(json['mic'])),
    systemAudio: json['system_audio']! as bool,
    clicks: json['clicks']! as bool,
    keys: json['keys']! as bool,
    markers: [for (final m in (json['markers'] as List?) ?? const []) m as int],
    bytes: json['bytes']! as int,
  );

  /// The capture id the recording will have in the library.
  final String id;

  /// Counting down, recording, paused or stopping.
  final RecordingPhase phase;

  /// What is being recorded.
  final CaptureTarget target;

  /// Video width in pixels.
  final int widthPx;

  /// Video height in pixels.
  final int heightPx;

  /// When `record.start` was answered.
  final DateTime started;

  /// Recorded time, pauses left out.
  final int elapsedMs;

  /// What is left of the countdown, while counting down.
  final int? countdownMs;

  /// The microphone.
  final RecordingMic mic;

  /// Whether system audio is recorded.
  final bool systemAudio;

  /// Whether clicks and scrolls go to the input track.
  final bool clicks;

  /// Whether key presses go to the input track.
  final bool keys;

  /// Markers, video time in ms.
  final List<int> markers;

  /// Bytes written so far.
  final int bytes;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'id': id,
    'state': phase.name,
    'target': target.toJson(),
    'width_px': widthPx,
    'height_px': heightPx,
    'started_unix_ms': started.millisecondsSinceEpoch,
    'elapsed_ms': elapsedMs,
    'countdown_ms': ?countdownMs,
    'mic': mic.toJson(),
    'system_audio': systemAudio,
    'clicks': clicks,
    'keys': keys,
    'markers': markers,
    'bytes': bytes,
  };
}

/// Why a recording ended and was saved.
enum RecordEndReason {
  /// `record.stop`.
  stopped('stopped'),

  /// The recorded window closed.
  windowClosed('window_closed'),

  /// The recorded display went away.
  displayRemoved('display_removed'),

  /// Free disk space fell under 1 GB.
  diskLow('disk_low'),

  /// The capture stream failed.
  streamFailed('stream_failed');

  const RecordEndReason(this.wire);

  /// The name used on the wire.
  final String wire;

  /// The value for a wire name; [stopped] for one this version does not know.
  static RecordEndReason fromWire(String wire) =>
      values.firstWhere((r) => r.wire == wire, orElse: () => stopped);
}

/// The recording state changed, or a second passed while recording.
final class RecordStateChanged extends CoreEvent {
  /// Creates the event.
  const RecordStateChanged(this.state);

  /// The recording now; null when none is running.
  final RecordingState? state;
}

/// Audio levels while recording or paused, about 15 a second.
final class RecordLevels extends CoreEvent {
  /// Creates the event.
  const RecordLevels({this.micDbfs, this.systemDbfs});

  /// Microphone level in dBFS, when the mic is on.
  final double? micDbfs;

  /// System audio level in dBFS, when it is recorded.
  final double? systemDbfs;
}

/// A recording ended and is in the library.
final class RecordFinished extends CoreEvent {
  /// Creates the event.
  const RecordFinished({
    required this.item,
    required this.copied,
    this.openedEditor = false,
    this.savedPath,
    required this.reason,
  });

  /// The new library item.
  final CaptureItem item;

  /// Whether the file was put on the clipboard.
  final bool copied;

  /// Whether the core asked for the editor ([UiRequested] `editor.open`,
  /// right after this event); no thumbnail is shown then.
  final bool openedEditor;

  /// The exported file, if one was saved.
  final String? savedPath;

  /// Why it ended.
  final RecordEndReason reason;
}

/// A recording could not start, or ended with an error.
final class RecordFailed extends CoreEvent {
  /// Creates the event.
  const RecordFailed({required this.code, required this.message, this.id});

  /// Machine-readable reason.
  final CoreErrorCode code;

  /// Detail for logs.
  final String message;

  /// The item that was still saved, if any.
  final String? id;
}

/// An audio input was added or removed, or the default changed.
final class AudioDevicesChanged extends CoreEvent {
  /// Creates the event.
  const AudioDevicesChanged(this.inputs);

  /// The inputs now.
  final List<AudioDevice> inputs;
}
