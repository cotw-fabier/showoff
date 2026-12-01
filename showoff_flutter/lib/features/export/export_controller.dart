import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';
import '../../app/platform_bridge.dart';

/// The export presets: built-ins first, then the user's. Read afresh while a
/// window that shows them is open; [PresetsController.reload] after a save
/// or delete.
class PresetsController extends AsyncNotifier<List<ExportPreset>> {
  @override
  Future<List<ExportPreset>> build() => ref.watch(coreProvider).exportPresets();

  /// Reads the list again.
  Future<void> reload() async {
    state = await AsyncValue.guard(ref.read(coreProvider).exportPresets);
  }
}

/// The export presets.
final presetsProvider =
    AsyncNotifierProvider.autoDispose<PresetsController, List<ExportPreset>>(
      PresetsController.new,
      retry: (_, _) => null,
    );

/// What the export panel queued last: a saved preset's id, or settings
/// given in full, and the destination. ⇧⌘E repeats it.
typedef LastExport = ({
  String? presetId,
  ExportPreset? preset,
  JobDestination destination,
});

/// Remembers [LastExport] until the app quits.
class LastExportController extends Notifier<LastExport?> {
  @override
  LastExport? build() => null;

  /// Records what was queued.
  void remember(LastExport last) => state = last;
}

/// The settings of the last export, app-wide; null before the first.
final lastExportProvider = NotifierProvider<LastExportController, LastExport?>(
  LastExportController.new,
);

/// The render queue window's state.
class RenderQueueState {
  /// Creates the state.
  const RenderQueueState({
    this.jobs = const [],
    this.selectedId,
    this.loaded = false,
    this.notice,
    this.noticeIsError = false,
  });

  /// This launch's jobs, oldest first.
  final List<ExportJob> jobs;

  /// The selected job.
  final int? selectedId;

  /// Whether the list has arrived.
  final bool loaded;

  /// The latest status line.
  final String? notice;

  /// Whether [notice] is a failure.
  final bool noticeIsError;

  /// The selected job, if any.
  ExportJob? get selected => jobs.where((j) => j.id == selectedId).firstOrNull;

  /// Whether any job is over (for Clear Finished).
  bool get hasFinished => jobs.any((j) => j.state.isFinished);

  RenderQueueState _copy({
    List<ExportJob>? jobs,
    int? Function()? selectedId,
    bool? loaded,
    String? Function()? notice,
    bool? noticeIsError,
  }) => RenderQueueState(
    jobs: jobs ?? this.jobs,
    selectedId: selectedId == null ? this.selectedId : selectedId(),
    loaded: loaded ?? this.loaded,
    notice: notice == null ? this.notice : notice(),
    noticeIsError: noticeIsError ?? this.noticeIsError,
  );
}

/// Keeps the render queue current from `export.progress` and carries out
/// its actions.
class RenderQueueController extends Notifier<RenderQueueState> {
  late CoreApi _core;

  @override
  RenderQueueState build() {
    _core = ref.watch(coreProvider);
    final events = _core.events.listen((event) {
      if (event is ExportProgress) _upsert(event.job);
    });
    ref.onDispose(events.cancel);
    unawaited(Future.microtask(refresh));
    return const RenderQueueState();
  }

  void _upsert(ExportJob job) {
    if (!ref.mounted) return;
    final jobs = [...state.jobs];
    final at = jobs.indexWhere((j) => j.id == job.id);
    if (at < 0) {
      jobs.add(job);
    } else {
      jobs[at] = job;
    }
    state = state._copy(
      jobs: jobs,
      selectedId: () => state.selectedId ?? job.id,
    );
  }

  /// Reads the jobs again.
  Future<void> refresh() async {
    try {
      final jobs = await _core.exportJobs();
      if (!ref.mounted) return;
      final selected = state.selectedId;
      state = state._copy(
        jobs: jobs,
        loaded: true,
        selectedId: () =>
            jobs.any((j) => j.id == selected) ? selected : jobs.lastOrNull?.id,
      );
    } on CoreException catch (e) {
      if (!ref.mounted) return;
      state = state._copy(
        loaded: true,
        notice: () => 'Could not read the queue (${e.code.wire})',
        noticeIsError: true,
      );
    }
  }

  /// Selects [job].
  void select(int job) => state = state._copy(selectedId: () => job);

  /// Moves the selection by [delta] rows.
  void moveSelection(int delta) {
    final jobs = state.jobs;
    if (jobs.isEmpty) return;
    final at = jobs.indexWhere((j) => j.id == state.selectedId);
    final next = (at < 0 ? 0 : at + delta).clamp(0, jobs.length - 1);
    select(jobs[next].id);
  }

  void _notify(String text, {bool isError = false}) {
    if (!ref.mounted) return;
    state = state._copy(notice: () => text, noticeIsError: isError);
  }

  Future<void> _run(String what, Future<String?> Function() action) async {
    try {
      final text = await action();
      if (text != null) _notify(text);
    } on CoreException catch (e) {
      _notify('$what failed (${e.code.wire})', isError: true);
    }
  }

  /// Cancels a queued or running job.
  Future<void> cancel(ExportJob job) => _run('Cancel', () async {
    _upsert(await _core.exportCancel(job.id));
    return 'Cancelled “${job.label}”';
  });

  /// Queues a failed or cancelled job again.
  Future<void> retry(ExportJob job) => _run('Retry', () async {
    final again = await _core.exportRetry(job.id);
    _upsert(again);
    select(again.id);
    return 'Queued “${job.label}” again';
  });

  /// Takes a job that is not running off the list.
  Future<void> remove(ExportJob job) => _run('Remove', () async {
    await _core.exportRemove(job.id);
    if (!ref.mounted) return null;
    final jobs = [
      for (final j in state.jobs)
        if (j.id != job.id) j,
    ];
    final at = state.jobs.indexWhere((j) => j.id == job.id);
    state = state._copy(
      jobs: jobs,
      selectedId: () => state.selectedId != job.id
          ? state.selectedId
          : jobs.isEmpty
          ? null
          : jobs[at.clamp(0, jobs.length - 1)].id,
    );
    return null;
  });

  /// Removes every finished job.
  Future<void> clearFinished() async {
    for (final job in [...state.jobs.where((j) => j.state.isFinished)]) {
      await remove(job);
    }
  }

  /// Shows a finished job's file in Finder (the capture, where the runner
  /// cannot show a file).
  Future<void> reveal(ExportJob job) => _run('Reveal', () async {
    final path = job.path;
    final shown =
        path != null && await ref.read(platformBridgeProvider).revealPath(path);
    if (!shown) await _core.libraryReveal(job.itemId);
    return 'Shown in Finder';
  });
}

/// The render queue. Lives while the queue window is open.
final renderQueueProvider =
    NotifierProvider.autoDispose<RenderQueueController, RenderQueueState>(
      RenderQueueController.new,
    );

/// A job's state in a few words: `Queued`, `Exporting 42 % · about 12 s
/// left`, `Done`, `Failed: why`, `Cancelled`.
String describeJob(ExportJob job) => switch (job.state) {
  ExportJobState.queued => 'Queued',
  ExportJobState.running => [
    'Exporting ${(job.progress * 100).floor()} %',
    if (job.etaS case final eta?) 'about ${formatEta(eta)} left',
  ].join(' · '),
  ExportJobState.done => switch (job.destination) {
    JobDestination.clipboard => 'Copied',
    JobDestination.both => 'Saved and copied',
    JobDestination.file => 'Saved',
  },
  ExportJobState.failed => 'Failed${job.error == null ? '' : ': ${job.error}'}',
  ExportJobState.cancelled => 'Cancelled',
};

/// Seconds left, briefly: `3 s`, `2 min`.
String formatEta(double seconds) {
  final s = seconds.ceil();
  if (s < 60) return '$s s';
  return '${(s / 60).round()} min';
}
