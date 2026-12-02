import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/platform_bridge.dart';
import '../../ui/bar_message.dart';
import '../../ui/controls.dart';
import '../../ui/empty_state.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';
import 'export_controller.dart';

/// The render queue window: this launch's exports with their progress, and
/// Cancel, Retry, Remove and Reveal. ↑ ↓ select; every action has a key.
class RenderQueueView extends ConsumerStatefulWidget {
  /// Creates the page.
  const RenderQueueView({super.key});

  @override
  ConsumerState<RenderQueueView> createState() => _RenderQueueViewState();
}

class _RenderQueueViewState extends ConsumerState<RenderQueueView> {
  final _focus = FocusNode(debugLabel: 'render queue');

  RenderQueueController get _c => ref.read(renderQueueProvider.notifier);

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  void _withSelected(void Function(ExportJob job) action) {
    final job = ref.read(renderQueueProvider).selected;
    if (job != null) action(job);
  }

  static bool _canCancel(ExportJob j) => !j.state.isFinished;
  static bool _canRetry(ExportJob j) =>
      j.state == ExportJobState.failed || j.state == ExportJobState.cancelled;
  static bool _canRemove(ExportJob j) => j.state != ExportJobState.running;
  static bool _canReveal(ExportJob j) =>
      j.state == ExportJobState.done &&
      j.destination != JobDestination.clipboard;

  Map<ShortcutActivator, VoidCallback> get _shortcuts {
    const on = SingleActivator.new;
    void guarded(
      bool Function(ExportJob) can,
      Future<void> Function(ExportJob) act,
    ) => _withSelected((j) {
      if (can(j)) unawaited(act(j));
    });
    return {
      for (final MapEntry(:key, :value) in {
        on(LogicalKeyboardKey.period, meta: true): () =>
            guarded(_canCancel, _c.cancel),
        on(LogicalKeyboardKey.keyR, meta: true, shift: true): () =>
            guarded(_canRetry, _c.retry),
        on(LogicalKeyboardKey.keyR, meta: true): () =>
            guarded(_canReveal, _c.reveal),
        on(LogicalKeyboardKey.backspace): () => guarded(_canRemove, _c.remove),
        on(LogicalKeyboardKey.delete): () => guarded(_canRemove, _c.remove),
        on(LogicalKeyboardKey.backspace, meta: true, shift: true): () =>
            unawaited(_c.clearFinished()),
        on(LogicalKeyboardKey.arrowDown): () => _c.moveSelection(1),
        on(LogicalKeyboardKey.arrowUp): () => _c.moveSelection(-1),
      }.entries)
        key: () {
          if (!PlatformBridge.panelHasTheKeys) value();
        },
    };
  }

  @override
  Widget build(BuildContext context) {
    final state = ref.watch(renderQueueProvider);
    final c = context.colors;
    final selected = state.selected;
    VoidCallback? when(
      bool Function(ExportJob) can,
      Future<void> Function(ExportJob) act,
    ) => selected != null && can(selected)
        ? () => unawaited(act(selected))
        : null;
    return CallbackShortcuts(
      bindings: _shortcuts,
      child: Focus(
        focusNode: _focus,
        autofocus: true,
        child: Column(
          children: [
            Expanded(
              child: !state.loaded
                  ? const SizedBox.shrink()
                  : state.jobs.isEmpty
                  ? const EmptyState(
                      heading: 'No exports yet',
                      body:
                          'Exports from the editor and the library line '
                          'up here.',
                      action: 'exports from the editor',
                      shortcut: '⌘E',
                    )
                  : ListView.builder(
                      padding: const EdgeInsets.all(ShowOffSpace.sm),
                      // Newest at the top.
                      itemCount: state.jobs.length,
                      itemBuilder: (context, i) {
                        final job = state.jobs[state.jobs.length - 1 - i];
                        return _JobRow(
                          key: ValueKey('job ${job.id}'),
                          job: job,
                          selected: job.id == state.selectedId,
                          onSelect: () {
                            _focus.requestFocus();
                            _c.select(job.id);
                          },
                          onCancel: _canCancel(job)
                              ? () => _c.cancel(job)
                              : null,
                          onRetry: _canRetry(job) ? () => _c.retry(job) : null,
                          onReveal: _canReveal(job)
                              ? () => _c.reveal(job)
                              : null,
                          onRemove: _canRemove(job)
                              ? () => _c.remove(job)
                              : null,
                        );
                      },
                    ),
            ),
            Divider(height: 1, thickness: 1, color: c.border),
            // The action bar, with what just happened at its end.
            Container(
              color: c.bar,
              height: 40,
              padding: const EdgeInsets.symmetric(horizontal: ShowOffSpace.sm),
              // The actions come first (scrolling when the window is
              // narrow); what just happened takes what is left, up to a
              // quarter of the bar.
              child: Row(
                children: [
                  Flexible(
                    flex: 3,
                    child: SingleChildScrollView(
                      scrollDirection: Axis.horizontal,
                      child: Row(
                        children: [
                          ActionButton(
                            label: 'Cancel',
                            shortcut: '⌘.',
                            onPressed: when(_canCancel, _c.cancel),
                          ),
                          ActionButton(
                            label: 'Retry',
                            shortcut: '⇧⌘R',
                            onPressed: when(_canRetry, _c.retry),
                          ),
                          ActionButton(
                            label: 'Reveal',
                            shortcut: '⌘R',
                            onPressed: when(_canReveal, _c.reveal),
                          ),
                          ActionButton(
                            label: 'Remove',
                            shortcut: '⌫',
                            onPressed: when(_canRemove, _c.remove),
                          ),
                          ActionButton(
                            label: 'Clear Finished',
                            shortcut: '⇧⌘⌫',
                            onPressed: state.hasFinished
                                ? () => unawaited(_c.clearFinished())
                                : null,
                          ),
                        ],
                      ),
                    ),
                  ),
                  if (state.notice != null) ...[
                    const SizedBox(width: ShowOffSpace.lg),
                    Flexible(
                      child: Align(
                        alignment: Alignment.centerRight,
                        child: BarMessage(
                          state.notice!,
                          error: state.noticeIsError,
                        ),
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _JobRow extends StatelessWidget {
  const _JobRow({
    super.key,
    required this.job,
    required this.selected,
    required this.onSelect,
    this.onCancel,
    this.onRetry,
    this.onReveal,
    this.onRemove,
  });

  final ExportJob job;
  final bool selected;
  final VoidCallback onSelect;
  final VoidCallback? onCancel;
  final VoidCallback? onRetry;
  final VoidCallback? onReveal;
  final VoidCallback? onRemove;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final failed = job.state == ExportJobState.failed;
    final file = job.path?.split('/').last;
    return Semantics(
      selected: selected,
      label: '${job.label}, ${describeJob(job)}',
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapDown: (_) => onSelect(),
        onDoubleTap: onReveal,
        // No dividers between rows; selected is the selection fill with a
        // 6 pt radius (DESIGN.md "Lists and thumbnails").
        child: Container(
          decoration: BoxDecoration(
            color: selected ? c.selection : null,
            borderRadius: BorderRadius.circular(ShowOffRadius.sm),
          ),
          padding: const EdgeInsets.fromLTRB(
            ShowOffSpace.sm,
            ShowOffSpace.sm,
            ShowOffSpace.xs,
            ShowOffSpace.sm,
          ),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      job.label,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: ShowOffType.body.copyWith(color: c.text),
                    ),
                    const SizedBox(height: 3),
                    if (job.state == ExportJobState.running)
                      Padding(
                        padding: const EdgeInsets.only(bottom: 3),
                        child: ClipRRect(
                          borderRadius: BorderRadius.circular(ShowOffRadius.xs),
                          child: LinearProgressIndicator(
                            value: job.progress.clamp(0.0, 1.0),
                            minHeight: 4,
                            color: c.accent,
                            backgroundColor: c.border,
                          ),
                        ),
                      ),
                    Text(
                      [
                        describeJob(job),
                        if (job.state == ExportJobState.done && file != null)
                          file,
                      ].join(' · '),
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: ShowOffType.caption.copyWith(
                        color: failed ? c.danger : c.secondary,
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 8),
              if (onCancel != null)
                _RowIcon(ShowOffIcons.close, 'Cancel', onCancel!),
              if (onRetry != null)
                _RowIcon(ShowOffIcons.retry, 'Retry', onRetry!),
              if (onReveal != null)
                _RowIcon(ShowOffIcons.reveal, 'Reveal in Finder', onReveal!),
              if (onRemove != null && onCancel == null)
                _RowIcon(ShowOffIcons.removeItem, 'Remove', onRemove!),
            ],
          ),
        ),
      ),
    );
  }
}

class _RowIcon extends StatelessWidget {
  const _RowIcon(this.icon, this.tooltip, this.onPressed);

  final IconData icon;
  final String tooltip;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => ShowOffTooltip(
    name: tooltip,
    child: IconButton(
      icon: Icon(icon, size: 16),
      visualDensity: VisualDensity.compact,
      onPressed: onPressed,
    ),
  );
}
