import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import 'core_provider.dart';

/// Files from disk coming into ShowOff: drops from Finder on any window
/// (the runner's `showoff/files` channel, `docs/notes/20261201002821-5.md`),
/// the files picked in the open panel for `ui.request import.pick`, and the
/// `library.import` calls they turn into.
///
/// A window marks where files may land with [FileDropRegion]; a drop on a
/// region goes to its `onDrop`, a drop anywhere else in a window is imported
/// into the library. Progress is the core's `library.import_progress`
/// events, kept here as [progress] for whichever window shows it.
class ImportCenter extends ChangeNotifier {
  /// Creates the center over [core]. Call [attach] to hear the runner.
  ImportCenter(this.core) {
    _events = core.events.listen((event) {
      if (event is ImportProgress) {
        progress = event.done >= event.total ? null : event;
        notifyListeners();
      }
    });
  }

  /// The core imports go to.
  final CoreApi core;

  static const _channel = MethodChannel('showoff/files');

  StreamSubscription<CoreEvent>? _events;
  final _regions = <_RegionEntry>[];
  _RegionEntry? _hovered;
  final _results = StreamController<ImportOutcome>.broadcast();
  var _running = 0;

  /// The import under way, as its last progress event; null when none.
  ImportProgress? progress;

  /// Whether an import started here is still running.
  bool get busy => _running > 0;

  /// Every import made through [importPaths], once it is done.
  Stream<ImportOutcome> get results => _results.stream;

  /// Handles the runner's `showoff/files` calls. Install it after the
  /// `ui.requested` listener: the runner sends its launch-time requests only
  /// once this answers `ping`.
  void attach() => _channel.setMethodCallHandler(
    (call) => handleCall(call.method, call.arguments),
  );

  /// Answers one `showoff/files` call (tests call it directly).
  Future<Object?> handleCall(String method, Object? arguments) async {
    final args = arguments is Map
        ? arguments.cast<String, Object?>()
        : const <String, Object?>{};
    final view = (args['view'] as num?)?.toInt();
    final at = Offset(
      (args['x'] as num?)?.toDouble() ?? 0,
      (args['y'] as num?)?.toDouble() ?? 0,
    );
    List<String> paths() => [
      for (final p in (args['paths'] as List?) ?? const []) '$p',
    ];
    switch (method) {
      case 'ping':
        return true;
      case 'dropEnter' || 'dropMove':
        _hover(view == null ? null : _regionAt(view, at));
        return true;
      case 'dropExit':
        _hover(null);
        return null;
      case 'drop':
        final region = view == null ? null : _regionAt(view, at);
        _hover(null);
        if (region != null) {
          region.onDrop(paths());
        } else {
          unawaited(importPaths(paths()));
        }
        return null;
      case 'importFiles':
        final openIn = (args['open_in'] as num?)?.toInt();
        unawaited(importPaths(paths(), openIn: openIn));
        return null;
    }
    throw MissingPluginException('showoff/files $method');
  }

  /// `library.import` of [paths] (into the video session [openIn] too).
  /// Failures of the call itself come back in the outcome's [ImportOutcome
  /// .error]; files that could not be imported in its result.
  Future<ImportOutcome> importPaths(List<String> paths, {int? openIn}) async {
    if (paths.isEmpty) return const ImportOutcome(ImportResult());
    _running++;
    notifyListeners();
    ImportOutcome outcome;
    try {
      outcome = ImportOutcome(
        await core.libraryImport(paths, openIn: openIn),
        openIn: openIn,
      );
    } on CoreException catch (e) {
      outcome = ImportOutcome(const ImportResult(), error: e, openIn: openIn);
    }
    _running--;
    progress = null;
    notifyListeners();
    if (!_results.isClosed) _results.add(outcome);
    return outcome;
  }

  void _hover(_RegionEntry? region) {
    if (identical(region, _hovered)) return;
    _hovered?.onHover?.call(false);
    _hovered = region;
    region?.onHover?.call(true);
  }

  /// The smallest region of view [view] holding [at].
  _RegionEntry? _regionAt(int view, Offset at) {
    _RegionEntry? best;
    var bestArea = double.infinity;
    for (final r in _regions) {
      if (r.viewId() != view) continue;
      final rect = r.rect();
      if (rect == null || !rect.contains(at)) continue;
      final area = rect.width * rect.height;
      if (area < bestArea) (best, bestArea) = (r, area);
    }
    return best;
  }

  void _add(_RegionEntry r) => _regions.add(r);

  void _remove(_RegionEntry r) {
    _regions.remove(r);
    if (identical(_hovered, r)) _hovered = null;
  }

  @override
  void dispose() {
    unawaited(_events?.cancel());
    unawaited(_results.close());
    super.dispose();
  }
}

/// How a [ImportCenter.importPaths] call ended.
class ImportOutcome {
  /// Creates the outcome.
  const ImportOutcome(this.result, {this.error, this.openIn});

  /// What the core imported and what it could not.
  final ImportResult result;

  /// Why the whole call failed, if it did.
  final CoreException? error;

  /// The video session the items were added to, if any.
  final int? openIn;

  /// A sentence for a status line: "Imported 3 files", "1 file could not be
  /// imported: …".
  String get summary {
    if (error != null) return 'Import failed: ${error!.message}';
    final n = result.items.length;
    final failed = result.failed;
    final done = n == 0 ? '' : 'Imported $n ${n == 1 ? 'file' : 'files'}';
    if (failed.isEmpty) return done;
    String why(ImportFailure f) => switch (f.code) {
      CoreErrorCode.unsupportedFormat => 'not an image or video ShowOff reads',
      CoreErrorCode.tooLarge => 'too large',
      CoreErrorCode.notFound => 'not found',
      _ => f.message,
    };
    final first = failed.first;
    final name = first.path.split('/').last;
    final rest = failed.length > 1 ? ' (and ${failed.length - 1} more)' : '';
    return '${done.isEmpty ? '' : '$done. '}'
        'Could not import $name: ${why(first)}$rest';
  }
}

class _RegionEntry {
  _RegionEntry({
    required this.viewId,
    required this.rect,
    required this.onDrop,
    this.onHover,
  });

  final int? Function() viewId;
  final Rect? Function() rect;
  final void Function(List<String> paths) onDrop;
  final ValueChanged<bool>? onHover;
}

/// The import center. `main` overrides it with the one attached to the
/// runner; by default (tests) one that is not.
final importCenterProvider = Provider<ImportCenter>((ref) {
  final center = ImportCenter(ref.watch(coreProvider));
  ref.onDispose(center.dispose);
  return center;
});

/// Where files dragged from Finder may land in a window. A drop over
/// [child] calls [onDrop] with every path on the drag; [onHover] says when
/// a drag is over it. The innermost region under the pointer wins.
class FileDropRegion extends ConsumerStatefulWidget {
  /// Creates the region.
  const FileDropRegion({
    super.key,
    required this.onDrop,
    this.onHover,
    required this.child,
  });

  /// Files were dropped here.
  final void Function(List<String> paths) onDrop;

  /// A drag came over (true) or left (false).
  final ValueChanged<bool>? onHover;

  /// The area.
  final Widget child;

  @override
  ConsumerState<FileDropRegion> createState() => _FileDropRegionState();
}

class _FileDropRegionState extends ConsumerState<FileDropRegion> {
  late final ImportCenter _center;
  late final _RegionEntry _entry;
  final _key = GlobalKey();
  int? _viewId;

  @override
  void initState() {
    super.initState();
    _center = ref.read(importCenterProvider);
    _entry = _RegionEntry(
      viewId: () => _viewId,
      rect: () {
        final box = _key.currentContext?.findRenderObject();
        if (box is! RenderBox || !box.attached || !box.hasSize) return null;
        return box.localToGlobal(Offset.zero) & box.size;
      },
      onDrop: (paths) => widget.onDrop(paths),
      onHover: (over) => widget.onHover?.call(over),
    );
    _center._add(_entry);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _viewId = View.maybeOf(context)?.viewId;
  }

  @override
  void dispose() {
    _center._remove(_entry);
    super.dispose();
  }

  @override
  Widget build(BuildContext context) =>
      KeyedSubtree(key: _key, child: widget.child);
}
