import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';
import 'timeline_layout.dart';
import 'video_editor_controller.dart';

/// Pre-roll choices, ms, each with a digit shown beside it.
const prerollChoices = [0, 1000, 2000, 3000, 5000];

/// The voiceover bar (⌥V, or ⌥R to record at once): where the take goes,
/// the pre-roll, the record and stop button, a level meter while
/// recording, and the headphones hint.
class VoiceoverPanel extends StatelessWidget {
  /// Creates the bar over [c].
  const VoiceoverPanel({super.key, required this.c});

  /// The editor.
  final VideoEditorController c;

  /// The bar's area.
  static const areaKey = ValueKey('voiceover panel');

  /// The level meter.
  static const meterKey = ValueKey('voiceover level');

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final small = TextStyle(
      fontSize: ShowOffFontSize.caption,
      color: colors.secondary,
    );
    final v = c.voice;
    final recording = v != null;
    final phase = v?.state;
    return Container(
      key: areaKey,
      color: colors.bar,
      height: 40,
      padding: const EdgeInsets.symmetric(horizontal: 12),
      child: SingleChildScrollView(
        scrollDirection: Axis.horizontal,
        child: Row(
          children: [
            Icon(
              ShowOffIcons.mic,
              size: 16,
              color: recording ? colors.recording : colors.secondary,
            ),
            const SizedBox(width: 6),
            Text(
              'Voiceover',
              style: TextStyle(
                fontSize: ShowOffFontSize.body,
                color: colors.text,
              ),
            ),
            const SizedBox(width: 10),
            ActionButton(
              label: recording ? 'Stop' : 'Record',
              shortcut: recording ? '⌥R or Space' : '⌥R',
              primary: !recording,
              danger: recording,
              onPressed: c.ready ? c.toggleVoice : null,
            ),
            if (recording) ...[
              const SizedBox(width: 4),
              ActionButton(
                label: 'Cancel',
                shortcut: 'Esc',
                onPressed: c.cancelVoice,
              ),
              const SizedBox(width: 12),
              Semantics(
                liveRegion: true,
                label: 'Voiceover state',
                child: Text(
                  switch (phase) {
                    VoicePhase.preroll =>
                      'Pre-roll… recording starts at ${formatTimecode(v.atUs)}',
                    VoicePhase.recording =>
                      'Recording ${formatTimecode(v.elapsedMs * 1000, hundredths: false)}'
                          '${v.outUs == null ? '' : ', stops at ${formatTimecode(v.outUs!)}'}',
                    _ => 'Stopping…',
                  },
                  style: small.copyWith(
                    color: phase == VoicePhase.recording
                        ? colors.recording
                        : colors.secondary,
                  ),
                ),
              ),
              const SizedBox(width: 10),
              LevelMeter(key: meterKey, dbfs: v.levelDbfs),
            ] else ...[
              const SizedBox(width: 12),
              Text('Pre-roll', style: small),
              const SizedBox(width: 4),
              const Keycap('⇧⌥R'),
              const SizedBox(width: 6),
              Segmented<int>(
                segments: [
                  for (final ms in prerollChoices)
                    (ms, '${ms ~/ 1000} s', null),
                ],
                selected: c.prerollMs,
                onSelected: (ms) => unawaited(c.setPreroll(ms)),
              ),
              const SizedBox(width: 12),
              Text(
                'Records ${c.rangeDescription} (I and O set a range with '
                'nothing selected; ⌥I ⌥O clear it).',
                style: small,
              ),
            ],
            const SizedBox(width: 12),
            Icon(ShowOffIcons.headphones, size: 14, color: colors.secondary),
            const SizedBox(width: 4),
            Text(
              'Use headphones, so the program is not recorded again.',
              style: small,
            ),
            if (!recording) ...[
              const SizedBox(width: 8),
              ActionButton(
                label: 'Close',
                shortcut: '⌥V',
                onPressed: c.toggleVoicePanel,
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// A horizontal level meter, -60 to 0 dBFS; red above -6.
class LevelMeter extends StatelessWidget {
  /// Creates the meter at [dbfs] (null: no signal yet).
  const LevelMeter({super.key, required this.dbfs});

  /// The level, dBFS.
  final double? dbfs;

  /// The fraction of the meter lit for [dbfs].
  static double fraction(double? dbfs) {
    if (dbfs == null || dbfs.isNaN) return 0;
    return ((dbfs + 60) / 60).clamp(0.0, 1.0);
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final f = fraction(dbfs);
    return Semantics(
      label: dbfs == null
          ? 'Microphone level: no signal'
          : 'Microphone level ${dbfs!.round()} dBFS',
      child: Container(
        width: 120,
        height: 8,
        decoration: BoxDecoration(
          color: colors.well,
          borderRadius: BorderRadius.circular(ShowOffRadius.xs),
          border: Border.all(color: colors.border),
        ),
        alignment: Alignment.centerLeft,
        child: FractionallySizedBox(
          widthFactor: math.max(0.001, f),
          child: Container(
            decoration: BoxDecoration(
              color: f > 0.9
                  ? colors.danger
                  : f > 0.75
                  ? ShowOffPalette.meterHot
                  : colors.ok,
              borderRadius: BorderRadius.circular(ShowOffRadius.xs),
            ),
          ),
        ),
      ),
    );
  }
}
