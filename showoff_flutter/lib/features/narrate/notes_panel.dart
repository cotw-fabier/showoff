import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';
import '../../ui/theme.dart';
import 'narrate_bridge.dart';

/// The speaker's notes during a narration pass, in a small window on the
/// library's display: the slide, the time, this slide's notes and the next
/// slide's. It follows `narrate.state` and closes itself when the pass
/// ends.
class NotesPanel extends ConsumerStatefulWidget {
  /// Creates the panel.
  const NotesPanel({super.key, required this.onClose});

  /// Closes the window.
  final VoidCallback onClose;

  @override
  ConsumerState<NotesPanel> createState() => _NotesPanelState();
}

class _NotesPanelState extends ConsumerState<NotesPanel> {
  StreamSubscription<CoreEvent>? _events;
  NarrateState? _state;
  bool _seen = false;

  @override
  void initState() {
    super.initState();
    _events = ref.read(coreProvider).events.listen((event) {
      if (event is! NarrateStateChanged) return;
      final s = event.state;
      if (s == null) {
        if (_seen) widget.onClose();
        return;
      }
      _seen = true;
      if (mounted) setState(() => _state = s);
    });
  }

  @override
  void dispose() {
    unawaited(_events?.cancel());
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final s = _state;
    if (s == null) {
      return Center(
        child: Text(
          'Waiting for the narration to start…',
          style: TextStyle(color: c.secondary),
        ),
      );
    }
    final state = switch (s.state) {
      NarratePhase.countdown => 'Starting',
      NarratePhase.live => 'Recording',
      NarratePhase.paused => 'Paused',
      NarratePhase.stopping => 'Finishing',
    };
    return Padding(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            mainAxisAlignment: MainAxisAlignment.spaceBetween,
            children: [
              Flexible(
                child: Text(
                  'Slide ${s.slide + 1} of ${s.slides}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    color: c.text,
                    fontSize: ShowOffFontSize.title,
                    fontWeight: FontWeight.w600,
                  ),
                ),
              ),
              const SizedBox(width: 12),
              Text(
                '$state  ${formatElapsed(s.elapsedMs)}',
                style: ShowOffType.timecode.copyWith(
                  color: s.state == NarratePhase.live
                      ? c.recording
                      : c.secondary,
                ),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Expanded(
            flex: 3,
            child: SingleChildScrollView(
              child: Text(
                s.notes?.isNotEmpty ?? false ? s.notes! : 'No notes.',
                key: const ValueKey('notes.current'),
                style: TextStyle(
                  color: s.notes?.isNotEmpty ?? false ? c.text : c.secondary,
                  fontSize: ShowOffFontSize.heading,
                  height: 1.35,
                ),
              ),
            ),
          ),
          Divider(color: c.border),
          Text(
            'Next',
            style: TextStyle(
              color: c.secondary,
              fontSize: ShowOffFontSize.caption,
            ),
          ),
          const SizedBox(height: 4),
          Expanded(
            child: SingleChildScrollView(
              child: Text(
                s.atLast
                    ? 'This is the last slide.'
                    : (s.nextNotes?.isNotEmpty ?? false)
                    ? s.nextNotes!
                    : 'No notes.',
                key: const ValueKey('notes.next'),
                style: TextStyle(
                  color: c.secondary,
                  fontSize: ShowOffFontSize.title,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }
}
