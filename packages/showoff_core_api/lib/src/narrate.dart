part of 'dto.dart';

// M4: imports, voiceover and the narration pass. The contract is
// `docs/notes/WAVE_20261201002821.md`. Times are integer microseconds
// (`…Us`) or milliseconds (`…Ms`) as the wire names them.

double? _dbfs(Object? value) => (value as num?)?.toDouble();

/// One file `library.import` could not import.
class ImportFailure {
  /// Creates the failure.
  const ImportFailure({
    required this.path,
    required this.code,
    required this.message,
  });

  /// Decodes the wire form.
  factory ImportFailure.fromJson(Map<String, Object?> json) => ImportFailure(
    path: json['path']! as String,
    code: CoreErrorCode.fromWire(json['code']! as String),
    message: json['message'] as String? ?? '',
  );

  /// The file.
  final String path;

  /// Why: `unsupported_format`, `too_large`, `not_found`, `io`, …
  final CoreErrorCode code;

  /// Detail for logs.
  final String message;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'path': path,
    'code': code.wire,
    'message': message,
  };
}

/// Reply to `library.import`.
class ImportResult {
  /// Creates the reply.
  const ImportResult({this.items = const [], this.failed = const []});

  /// Decodes the wire form.
  factory ImportResult.fromJson(Map<String, Object?> json) => ImportResult(
    items: [
      for (final i in (json['items'] as List?) ?? const [])
        CaptureItem.fromJson(_map(i)),
    ],
    failed: [
      for (final f in (json['failed'] as List?) ?? const [])
        ImportFailure.fromJson(_map(f)),
    ],
  );

  /// The new library items, in the order of the paths given.
  final List<CaptureItem> items;

  /// The files that could not be imported.
  final List<ImportFailure> failed;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'items': [for (final i in items) i.toJson()],
    'failed': [for (final f in failed) f.toJson()],
  };
}

/// Where a voiceover take is.
enum VoicePhase {
  /// The program plays before the take starts; nothing is recorded yet.
  preroll,

  /// The mic is recording.
  recording,

  /// The take is being finished and placed.
  stopping;

  /// The value for a wire name; [stopping] for one this version does not
  /// know.
  static VoicePhase fromWire(Object? wire) =>
      values.firstWhere((p) => p.name == wire, orElse: () => stopping);
}

/// A voiceover take in progress (`voice.start`, `voice.state`).
class VoiceState {
  /// Creates the state.
  const VoiceState({
    required this.session,
    required this.state,
    required this.atUs,
    this.outUs,
    required this.playheadUs,
    required this.elapsedMs,
    this.levelDbfs,
  });

  /// Decodes the wire form.
  factory VoiceState.fromJson(Map<String, Object?> json) => VoiceState(
    session: _int(json['session']),
    state: VoicePhase.fromWire(json['state']),
    atUs: _int(json['at_us']),
    outUs: (json['out_us'] as num?)?.toInt(),
    playheadUs: _int(json['playhead_us']),
    elapsedMs: _int(json['elapsed_ms']),
    levelDbfs: _dbfs(json['level_dbfs']),
  );

  /// The video session it records into.
  final int session;

  /// Pre-roll, recording or stopping.
  final VoicePhase state;

  /// Where the take starts, timeline time.
  final int atUs;

  /// Where it stops by itself, timeline time; null runs to the end.
  final int? outUs;

  /// The program's playhead, timeline time.
  final int playheadUs;

  /// How long the mic has recorded.
  final int elapsedMs;

  /// The mic's level now, dBFS; null when not known.
  final double? levelDbfs;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'session': session,
    'state': state.name,
    'at_us': atUs,
    'out_us': ?outUs,
    'playhead_us': playheadUs,
    'elapsed_ms': elapsedMs,
    'level_dbfs': ?levelDbfs,
  };
}

/// Where a narration pass is.
enum NarratePhase {
  /// Counting down before the pass starts; nothing is recorded yet.
  countdown,

  /// Recording: the clock runs, the mic records, slides advance by key.
  live,

  /// Paused: the mic and the clock are stopped (no gap is left).
  paused,

  /// The pass is being turned into the timeline.
  stopping;

  /// The value for a wire name; [stopping] for one this version does not
  /// know.
  static NarratePhase fromWire(Object? wire) =>
      values.firstWhere((p) => p.name == wire, orElse: () => stopping);
}

/// A narration pass in progress (`narrate.*`, `narrate.state`).
class NarrateState {
  /// Creates the state.
  const NarrateState({
    required this.session,
    required this.state,
    required this.slide,
    required this.slides,
    required this.elapsedMs,
    required this.slideElapsedMs,
    this.notes,
    this.nextNotes,
    this.annotations = 0,
    this.levelDbfs,
    this.countdownMs,
  });

  /// Decodes the wire form.
  factory NarrateState.fromJson(Map<String, Object?> json) => NarrateState(
    session: _int(json['session']),
    state: NarratePhase.fromWire(json['state']),
    slide: _int(json['slide']),
    slides: _int(json['slides']),
    elapsedMs: _int(json['elapsed_ms']),
    slideElapsedMs: _int(json['slide_elapsed_ms']),
    notes: json['notes'] as String?,
    nextNotes: json['next_notes'] as String?,
    annotations: _int(json['annotations']),
    levelDbfs: _dbfs(json['level_dbfs']),
    countdownMs: (json['countdown_ms'] as num?)?.toInt(),
  );

  /// The video session (a storyboard) it narrates.
  final int session;

  /// Countdown, live, paused or stopping.
  final NarratePhase state;

  /// The slide on screen, counted from 0.
  final int slide;

  /// How many slides the storyboard has.
  final int slides;

  /// Time recorded so far (pauses and the countdown excluded).
  final int elapsedMs;

  /// How long the current slide has been shown.
  final int slideElapsedMs;

  /// The current slide's speaker notes.
  final String? notes;

  /// The next slide's speaker notes.
  final String? nextNotes;

  /// How many live annotations are on screen.
  final int annotations;

  /// The mic's level now, dBFS; null when not known.
  final double? levelDbfs;

  /// During the countdown: how long is left. Not in the contract; a core
  /// that does not send it leaves it null.
  final int? countdownMs;

  /// Whether the slide on screen is the last.
  bool get atLast => slides == 0 || slide >= slides - 1;

  /// The wire form.
  Map<String, Object?> toJson() => {
    'session': session,
    'state': state.name,
    'slide': slide,
    'slides': slides,
    'elapsed_ms': elapsedMs,
    'slide_elapsed_ms': slideElapsedMs,
    'notes': ?notes,
    'next_notes': ?nextNotes,
    'annotations': annotations,
    'level_dbfs': ?levelDbfs,
    'countdown_ms': ?countdownMs,
  };
}

/// Reply to `narrate.annot`.
class NarrateAnnotReply {
  /// Creates the reply.
  const NarrateAnnotReply({required this.state, this.touched = const []});

  /// Decodes the wire form.
  factory NarrateAnnotReply.fromJson(Map<String, Object?> json) =>
      NarrateAnnotReply(
        state: NarrateState.fromJson(_map(json['state'])),
        touched: [
          for (final t in (json['touched'] as List?) ?? const []) t as int,
        ],
      );

  /// The pass now.
  final NarrateState state;

  /// The live annotations the command added or changed.
  final List<int> touched;
}

/// `library.import` moved on: one file's bytes, or a file done.
final class ImportProgress extends CoreEvent {
  /// Creates the event.
  const ImportProgress({
    required this.done,
    required this.total,
    required this.path,
    required this.bytesDone,
    required this.bytesTotal,
  });

  /// Decodes the wire form.
  factory ImportProgress.fromJson(Map<String, Object?> json) => ImportProgress(
    done: _int(json['done']),
    total: _int(json['total']),
    path: json['path'] as String? ?? '',
    bytesDone: _int(json['bytes_done']),
    bytesTotal: _int(json['bytes_total']),
  );

  /// Files finished.
  final int done;

  /// Files asked for.
  final int total;

  /// The file being copied.
  final String path;

  /// Bytes of [path] copied.
  final int bytesDone;

  /// Bytes of [path] in all.
  final int bytesTotal;

  /// 0 to 1 over the whole import, counting [path]'s bytes.
  double get fraction {
    if (total <= 0) return 1;
    final part = bytesTotal <= 0 ? 0.0 : bytesDone / bytesTotal;
    return ((done + (done < total ? part : 0)) / total).clamp(0.0, 1.0);
  }
}

/// A voiceover take changed: each change, and 4 times a second while
/// recording. Null when it ended.
final class VoiceStateChanged extends CoreEvent {
  /// Creates the event.
  const VoiceStateChanged(this.state);

  /// The take, or null when there is none.
  final VoiceState? state;
}

/// A narration pass changed: each change, and once a second while live.
/// Null when it ended.
final class NarrateStateChanged extends CoreEvent {
  /// Creates the event.
  const NarrateStateChanged(this.state);

  /// The pass, or null when there is none.
  final NarrateState? state;
}
