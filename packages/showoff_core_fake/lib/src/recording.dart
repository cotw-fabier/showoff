part of '../showoff_core_fake.dart';

/// A fake recording in progress.
class _FakeRecording {
  _FakeRecording({
    required this.id,
    required this.target,
    required this.title,
    required this.source,
    required this.widthPx,
    required this.heightPx,
    required this.started,
    required this.bundle,
    required this.micEnabled,
    required this.micDevice,
    required this.systemAudio,
    required this.clicks,
    required this.keys,
    required this.countdownS,
    required this.options,
  }) : phase = countdownS > 0
           ? RecordingPhase.countdown
           : RecordingPhase.recording,
       countdownMs = countdownS > 0 ? countdownS * 1000 : null;

  final String id;
  final CaptureTarget target;
  final String title;
  final CaptureSource source;
  final int widthPx;
  final int heightPx;
  final DateTime started;
  final Directory bundle;
  final int countdownS;

  /// What `record.start` was given, for `record.restart`.
  final ({
    bool? mic,
    bool? systemAudio,
    int? countdownS,
    bool? cursor,
    bool? edit,
  })
  options;

  RecordingPhase phase;
  int elapsedMs = 0;
  int? countdownMs;
  bool micEnabled;
  String? micDevice;
  final bool systemAudio;
  final bool clicks;
  final bool keys;
  final markers = <int>[];
  int bytes = 0;

  /// Whether the mic was on at any point, so the file has a mic track.
  late bool hadMic = micEnabled;

  RecordingState state(List<AudioDevice> inputs) {
    final device = micDevice == null
        ? inputs.where((d) => d.isDefault).firstOrNull
        : inputs.where((d) => d.id == micDevice).firstOrNull;
    return RecordingState(
      id: id,
      phase: phase,
      target: target,
      widthPx: widthPx,
      heightPx: heightPx,
      started: started,
      elapsedMs: elapsedMs,
      countdownMs: countdownMs,
      mic: RecordingMic(
        enabled: micEnabled,
        device: device?.id ?? micDevice,
        deviceName: device?.name,
      ),
      systemAudio: systemAudio,
      clicks: clicks,
      keys: keys,
      markers: List.unmodifiable(markers),
      bytes: bytes,
    );
  }
}
