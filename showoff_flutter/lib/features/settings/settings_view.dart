import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/platform_bridge.dart';
import '../../app/shortcuts.dart';
import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';
import '../export/export_controller.dart';
import '../show/accessibility_row.dart';
import 'settings_controller.dart';

/// The colours live annotation offers (keys 1–6 while drawing).
const liveColors = [
  AnnotColor.red,
  AnnotColor(0xff, 0x9f, 0x0a),
  AnnotColor.yellow,
  AnnotColor(0x30, 0xd1, 0x58),
  AnnotColor.blue,
  AnnotColor(0xbf, 0x5a, 0xf2),
];

/// The line widths live annotation offers, points.
const liveWidths = [2.0, 4.0, 6.0, 10.0, 16.0];

/// The settings window.
class SettingsView extends ConsumerStatefulWidget {
  /// Creates the page.
  const SettingsView({super.key});

  @override
  ConsumerState<SettingsView> createState() => _SettingsViewState();
}

class _SettingsViewState extends ConsumerState<SettingsView> {
  String? _error;

  Future<String?> _change(SettingsPatch patch) async {
    String? error;
    try {
      await ref.read(settingsProvider.notifier).change(patch);
    } on CoreException catch (e) {
      error = e.code == CoreErrorCode.invalidArgument
          ? 'Not accepted: ${e.message}'
          : 'Could not save (${e.code.wire})';
    }
    if (mounted) setState(() => _error = error);
    return error;
  }

  Future<void> _chooseFolder(
    String current,
    SettingsPatch Function(String path) patch,
  ) async {
    final choice = await ref
        .read(platformBridgeProvider)
        .chooseDirectory(directory: current);
    if (choice.path != null) await _change(patch(choice.path!));
  }

  Future<void> _setMic(bool on) async {
    final error = await _change(SettingsPatch(recordMic: on));
    if (error != null || !on) return;
    // Turning the mic on the first time asks for Microphone access.
    final permission = ref.read(permissionProvider).value?.microphone;
    if (permission == Permission.unknown) {
      await ref
          .read(permissionProvider.notifier)
          .request(PermissionKind.microphone);
    }
  }

  Future<String?> _setShortcut(
    String text,
    SettingsPatch Function(Change<String?> value) patch,
  ) {
    final trimmed = text.trim();
    return _change(patch(Change(trimmed.isEmpty ? null : trimmed)));
  }

  List<Widget> _recording(Settings s) {
    final permissions = ref.watch(permissionProvider).value;
    final micDenied = permissions?.microphone == Permission.denied;
    final inputDenied = permissions?.inputMonitoring == Permission.denied;
    return [
      _Row(
        label: 'Video format',
        help: s.recordCodec == RecordCodec.hevc
            ? 'HEVC makes smaller files. H.264 plays in more places.'
            : 'H.264 plays in more places. HEVC makes smaller files.',
        child: Align(
          alignment: Alignment.centerLeft,
          child: Segmented<RecordCodec>(
            selected: s.recordCodec,
            onSelected: (v) => _change(SettingsPatch(recordCodec: v)),
            segments: const [
              (RecordCodec.hevc, 'HEVC', null),
              (RecordCodec.h264, 'H.264', null),
            ],
          ),
        ),
      ),
      _Row(
        label: 'Frame rate',
        child: Align(
          alignment: Alignment.centerLeft,
          child: Segmented<int>(
            selected: s.recordFps,
            onSelected: (v) => _change(SettingsPatch(recordFps: v)),
            segments: const [(60, '60 fps', null), (30, '30 fps', null)],
          ),
        ),
      ),
      _Row(
        label: 'Countdown',
        child: Align(
          alignment: Alignment.centerLeft,
          child: Segmented<int>(
            key: const ValueKey('settings.recordCountdownS'),
            selected: s.recordCountdownS,
            onSelected: (v) => _change(SettingsPatch(recordCountdownS: v)),
            segments: const [
              (0, 'Off', null),
              (3, '3 s', null),
              (5, '5 s', null),
              (10, '10 s', null),
            ],
          ),
        ),
      ),
      _Row(
        label: 'Audio',
        help: s.recordMic && micDenied
            ? 'Microphone access is denied, so recordings have no mic track. '
                  'See Permissions below.'
            : 'Each is its own track in the recording, never mixed.',
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _Toggle(
              label: 'Record system audio',
              value: s.recordSystemAudio,
              onChanged: (v) => _change(SettingsPatch(recordSystemAudio: v)),
            ),
            _Toggle(
              label: 'Record the microphone',
              value: s.recordMic,
              onChanged: (v) => unawaited(_setMic(v)),
            ),
          ],
        ),
      ),
      _Row(
        label: 'Microphone',
        child: _MicPicker(
          selected: s.recordMicDevice,
          enabled: s.recordMic,
          onSelected: (id) =>
              _change(SettingsPatch(recordMicDevice: Change(id))),
        ),
      ),
      _Row(
        label: 'Pointer',
        help:
            'The pointer is never in the video file: its position is kept '
            'beside it and drawn when you edit or export, so you can turn it '
            'back on in the editor.',
        child: _Toggle(
          label: 'Show the pointer in new recordings',
          value: s.recordCursor,
          onChanged: (v) => _change(SettingsPatch(recordCursor: v)),
        ),
      ),
      _Row(
        label: 'Input',
        help:
            '${s.recordClicks && inputDenied ? 'Input Monitoring is denied, so '
                      'recordings keep the cursor only. ' : 'Clicks need Input '
                      'Monitoring. '}'
            'Keystrokes are recorded only when this is on, to show the keys '
            'in the video; when it is off no key press is written at all.',
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            _Toggle(
              label: 'Record clicks and scrolling',
              value: s.recordClicks,
              onChanged: (v) => _change(SettingsPatch(recordClicks: v)),
            ),
            _Toggle(
              label: 'Record keystrokes',
              value: s.recordKeys,
              onChanged: (v) => _change(SettingsPatch(recordKeys: v)),
            ),
          ],
        ),
      ),
      _Row(
        label: 'Stop shortcut',
        child: _CommitField(
          fieldKey: const ValueKey('settings.shortcutRecordStop'),
          value: s.shortcutRecordStop ?? '',
          hint: 'Not set',
          allowEmpty: true,
          onCommit: (text) =>
              _setShortcut(text, (v) => SettingsPatch(shortcutRecordStop: v)),
        ),
      ),
      _Row(
        label: 'Pause shortcut',
        child: _CommitField(
          fieldKey: const ValueKey('settings.shortcutRecordPause'),
          value: s.shortcutRecordPause ?? '',
          hint: 'Not set',
          allowEmpty: true,
          onCommit: (text) =>
              _setShortcut(text, (v) => SettingsPatch(shortcutRecordPause: v)),
        ),
      ),
      _Row(
        label: 'Marker shortcut',
        help:
            'Global shortcuts that act on a recording. None is set at first: '
            'while recording, ${formatAccelerator(s.primaryShortcut)} shows '
            'the recording keys instead. Empty the field to unset one.',
        child: _CommitField(
          fieldKey: const ValueKey('settings.shortcutRecordMarker'),
          value: s.shortcutRecordMarker ?? '',
          hint: 'Not set',
          allowEmpty: true,
          onCommit: (text) =>
              _setShortcut(text, (v) => SettingsPatch(shortcutRecordMarker: v)),
        ),
      ),
    ];
  }

  List<Widget> _editor(Settings s) => [
    _Row(
      label: 'Cursor size',
      help:
          'How a newly opened recording starts. Each recording keeps its '
          'own once opened.',
      child: ValueSlider(
        key: const ValueKey('settings.editorCursorSize'),
        value: s.editorCursorSize,
        min: 0.5,
        max: 3,
        divisions: 10,
        label: (v) => '${v.toStringAsFixed(2).replaceAll(RegExp(r'0$'), '')}×',
        onChanged: (v) => _change(SettingsPatch(editorCursorSize: v)),
      ),
    ),
    _Row(
      label: 'Cursor smoothing',
      child: ValueSlider(
        key: const ValueKey('settings.editorCursorSmoothing'),
        value: s.editorCursorSmoothing,
        min: 0,
        max: 1,
        divisions: 10,
        label: (v) => '${(v * 100).round()} %',
        onChanged: (v) => _change(SettingsPatch(editorCursorSmoothing: v)),
      ),
    ),
    _Row(
      label: 'Cursor',
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          _Toggle(
            label: 'Show rings at clicks',
            value: s.editorClickRings,
            onChanged: (v) => _change(SettingsPatch(editorClickRings: v)),
          ),
          _Toggle(
            label: 'Hide the cursor when it stops moving',
            value: s.editorHideIdleCursor,
            onChanged: (v) => _change(SettingsPatch(editorHideIdleCursor: v)),
          ),
        ],
      ),
    ),
  ];

  List<Widget> _narration(Settings s) {
    const lengths = [2000, 3000, 5000, 8000, 10000, 15000, 30000];
    const prerolls = [0, 1000, 2000, 3000, 5000];
    String secs(int ms) => ms == 0
        ? 'None'
        : ms == 1000
        ? '1 second'
        : ms % 1000 == 0
        ? '${ms ~/ 1000} seconds'
        : '${ms / 1000} seconds';
    final displays = ref.watch(displaysProvider).value ?? const [];
    final display = s.narrateDisplay ?? -1;
    return [
      _Row(
        label: 'Image slides last',
        help: 'How long an image shows when it is added to a storyboard.',
        child: PickerBox<int>(
          key: const ValueKey('settings.slideImageMs'),
          selected: s.slideImageMs,
          items: [
            for (final ms in {...lengths, s.slideImageMs}.toList()..sort())
              (ms, secs(ms)),
          ],
          onSelected: (v) => _change(SettingsPatch(slideImageMs: v)),
        ),
      ),
      _Row(
        label: 'Voiceover pre-roll',
        help:
            'How much of the video plays before a voiceover take starts '
            'recording (⌥R in the editor).',
        child: PickerBox<int>(
          key: const ValueKey('settings.voicePrerollMs'),
          selected: s.voicePrerollMs,
          items: [
            for (final ms in {...prerolls, s.voicePrerollMs}.toList()..sort())
              (ms, secs(ms)),
          ],
          onSelected: (v) => _change(SettingsPatch(voicePrerollMs: v)),
        ),
      ),
      _Row(
        label: 'Voiceover',
        child: _Toggle(
          label: 'Mute the voice track while recording a take',
          value: s.voiceMuteTrack,
          onChanged: (v) => _change(SettingsPatch(voiceMuteTrack: v)),
        ),
      ),
      _Row(
        label: 'Presenter display',
        help:
            'Where the presenter fills the screen when you narrate. With '
            'another display, the speaker notes show on the library\'s.',
        child: PickerBox<int>(
          key: const ValueKey('settings.narrateDisplay'),
          selected: display,
          items: [
            (-1, 'The display the library is on'),
            for (final d in displays)
              (d.id, d.main ? '${d.name} (main)' : d.name),
            if (display != -1 && !displays.any((d) => d.id == display))
              (display, 'A display that is not connected'),
          ],
          onSelected: (v) =>
              _change(SettingsPatch(narrateDisplay: Change(v < 0 ? null : v))),
        ),
      ),
    ];
  }

  List<Widget> _shows(Settings s) {
    final displays = ref.watch(displaysProvider).value ?? const [];
    final display = s.showStageDisplay ?? -1;
    const mods = [
      ('ctrl+alt', '⌃⌥'),
      ('ctrl+shift', '⌃⇧'),
      ('ctrl+alt+cmd', '⌃⌥⌘'),
      ('ctrl+alt+shift', '⌃⌥⇧'),
    ];
    String glyphs(String m) =>
        mods.where((e) => e.$1 == m).firstOrNull?.$2 ??
        m
            .split('+')
            .map(
              (p) => switch (p) {
                'ctrl' || 'control' => '⌃',
                'alt' || 'option' => '⌥',
                'shift' => '⇧',
                'cmd' || 'command' || 'super' => '⌘',
                _ => p,
              },
            )
            .join();
    return [
      _Row(
        label: 'Stage display',
        help:
            'Where slides and clips fill the screen during a show, unless '
            "the show's plan names a display.",
        child: PickerBox<int>(
          key: const ValueKey('settings.showStageDisplay'),
          selected: display,
          items: [
            (-1, 'Where the library window is'),
            for (final d in displays)
              (d.id, d.main ? '${d.name} (main)' : d.name),
            if (display != -1 && !displays.any((d) => d.id == display))
              (display, 'A display that is not connected'),
          ],
          onSelected: (v) => _change(
            SettingsPatch(showStageDisplay: Change(v < 0 ? null : v)),
          ),
        ),
      ),
      _Row(
        label: 'Countdown',
        help: 'Before a show goes live.',
        child: PickerBox<int>(
          key: const ValueKey('settings.showCountdownS'),
          selected: s.showCountdownS,
          items: [
            for (final v in {0, 3, 5, 10, s.showCountdownS}.toList()..sort())
              (v, v == 0 ? 'None' : '$v seconds'),
          ],
          onSelected: (v) => _change(SettingsPatch(showCountdownS: v)),
        ),
      ),
      _Row(
        label: 'Live sources record at',
        help: 'Each display, window or region in a show is its own recording.',
        child: Align(
          alignment: Alignment.centerLeft,
          child: Segmented<int>(
            selected: s.showSourceFps,
            onSelected: (v) => _change(SettingsPatch(showSourceFps: v)),
            segments: [
              for (final v in {30, 60, s.showSourceFps}.toList()..sort())
                (v, '$v per second', null),
            ],
          ),
        ),
      ),
      _Row(
        label: 'Show shortcuts',
        help:
            'Held while a show runs, from any app: '
            '${glyphs(s.showHotkeyMods)}1–9 scenes, '
            '${glyphs(s.showHotkeyMods)}→ / ← next and back, '
            '${glyphs(s.showHotkeyMods)}P pause, '
            '${glyphs(s.showHotkeyMods)}S stop.',
        child: PickerBox<String>(
          key: const ValueKey('settings.showHotkeyMods'),
          selected: s.showHotkeyMods,
          items: [
            for (final (m, g) in mods) (m, '$g + key'),
            if (!mods.any((e) => e.$1 == s.showHotkeyMods))
              (s.showHotkeyMods, '${glyphs(s.showHotkeyMods)} + key'),
          ],
          onSelected: (v) => _change(SettingsPatch(showHotkeyMods: v)),
        ),
      ),
      const _Row(
        label: 'Window scenes',
        help:
            'Optional. Without it, a window scene brings its app to the '
            'front; with it, the exact window.',
        child: AccessibilityRow(),
      ),
    ];
  }

  List<Widget> _live(Settings s) {
    String secs(int ms) => ms % 1000 == 0
        ? (ms == 1000 ? '1 second' : '${ms ~/ 1000} seconds')
        : '${ms / 1000} seconds';
    final mods = formatAccelerator('${s.showHotkeyMods}+x');
    final m = mods.substring(0, mods.length - 1);
    return [
      _Row(
        label: 'Draw shortcut',
        help:
            'Now ${formatAccelerator(s.liveDrawShortcut)}, from any app, with '
            'or without a recording: draws over the screen, then again to '
            'work in your apps with the drawings left on. While drawings '
            'are on screen, ${m}C clears them, ${m}Q laser, ${m}G spotlight, '
            '${m}Z zoom lens (the show shortcut keys). Type it as text, for '
            'example ctrl+alt+a, then press Return.',
        child: _CommitField(
          fieldKey: const ValueKey('settings.liveDrawShortcut'),
          value: s.liveDrawShortcut,
          onCommit: (text) =>
              _change(SettingsPatch(liveDrawShortcut: text.trim())),
        ),
      ),
      _Row(
        label: 'Fading',
        help: 'F while drawing turns it on and off.',
        child: _Toggle(
          label: 'Strokes fade away by themselves',
          value: s.liveFade,
          onChanged: (v) => _change(SettingsPatch(liveFade: v)),
        ),
      ),
      _Row(
        label: 'Fade after',
        child: PickerBox<int>(
          key: const ValueKey('settings.liveFadeHoldMs'),
          selected: s.liveFadeHoldMs,
          items: [
            for (final ms in {
              1000,
              2500,
              5000,
              10000,
              s.liveFadeHoldMs,
            }.toList()..sort())
              (ms, secs(ms)),
          ],
          onSelected: (v) => _change(SettingsPatch(liveFadeHoldMs: v)),
        ),
      ),
      _Row(
        label: 'Fade out over',
        child: PickerBox<int>(
          key: const ValueKey('settings.liveFadeOutMs'),
          selected: s.liveFadeOutMs,
          items: [
            for (final ms in {
              250,
              500,
              1000,
              2000,
              s.liveFadeOutMs,
            }.toList()..sort())
              (ms, secs(ms)),
          ],
          onSelected: (v) => _change(SettingsPatch(liveFadeOutMs: v)),
        ),
      ),
      _Row(
        label: 'Colour',
        help: 'What drawing starts with; 1–6 change it while drawing.',
        child: Align(
          alignment: Alignment.centerLeft,
          child: ColorSwatches(
            key: const ValueKey('settings.liveColor'),
            colors: liveColors,
            selected: s.liveColor,
            onSelected: (v) => _change(SettingsPatch(liveColor: v)),
          ),
        ),
      ),
      _Row(
        label: 'Line width',
        help: '[ and ] change it while drawing.',
        child: Align(
          alignment: Alignment.centerLeft,
          child: Segmented<double>(
            key: const ValueKey('settings.liveWidth'),
            selected: s.liveWidth,
            onSelected: (v) => _change(SettingsPatch(liveWidth: v)),
            segments: [
              for (final w in {...liveWidths, s.liveWidth}.toList()..sort())
                (w, '${w.round()} pt', null),
            ],
          ),
        ),
      ),
      _Row(
        label: 'Zoom lens',
        child: ValueSlider(
          key: const ValueKey('settings.liveLensZoom'),
          value: s.liveLensZoom,
          min: 1.5,
          max: 4,
          divisions: 10,
          label: (v) =>
              '${v.toStringAsFixed(2).replaceFirst(RegExp(r'\.?0+$'), '')}×',
          semantics: (v) => 'magnified ${v.toStringAsFixed(2)} times',
          onChanged: (v) => _change(SettingsPatch(liveLensZoom: v)),
        ),
      ),
      _Row(
        label: 'Lens size',
        child: PickerBox<int>(
          key: const ValueKey('settings.liveLensSize'),
          selected: s.liveLensSize,
          items: [
            for (final v in {
              200,
              280,
              360,
              440,
              s.liveLensSize,
            }.toList()..sort())
              (v, '$v points across'),
          ],
          onSelected: (v) => _change(SettingsPatch(liveLensSize: v)),
        ),
      ),
      _Row(
        label: 'Spotlight size',
        child: PickerBox<int>(
          key: const ValueKey('settings.liveSpotlightSize'),
          selected: s.liveSpotlightSize,
          items: [
            for (final v in {
              160,
              220,
              300,
              400,
              s.liveSpotlightSize,
            }.toList()..sort())
              (v, '$v points across'),
          ],
          onSelected: (v) => _change(SettingsPatch(liveSpotlightSize: v)),
        ),
      ),
      _Row(
        label: 'Recordings',
        help:
            'While a recording or show runs, strokes, laser trails and the '
            'spotlight are kept as annotations you can edit or delete later. '
            'Screen sharing apps see the drawings either way.',
        child: _Toggle(
          label: 'Keep drawings in recordings and shows',
          value: s.liveKeepInRecording,
          onChanged: (v) => _change(SettingsPatch(liveKeepInRecording: v)),
        ),
      ),
    ];
  }

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final settings = ref.watch(settingsProvider);
    return switch (settings) {
      AsyncData(value: final s) => ListView(
        padding: const EdgeInsets.fromLTRB(24, 18, 24, 24),
        children: [
          const _Section('Capture'),
          _Row(
            label: 'Shortcut',
            help:
                'Now ${formatAccelerator(s.primaryShortcut)}. Type it as '
                'text, for example cmd+shift+2, then press Return.',
            child: _CommitField(
              fieldKey: const ValueKey('settings.shortcut'),
              value: s.primaryShortcut,
              onCommit: (text) =>
                  _change(SettingsPatch(primaryShortcut: text.trim())),
            ),
          ),
          _Row(
            label: 'Screenshot shortcut',
            child: _CommitField(
              fieldKey: const ValueKey('settings.shortcutScreenshotOpen'),
              value: s.shortcutScreenshotOpen ?? '',
              hint: 'Not set',
              allowEmpty: true,
              onCommit: (text) => _setShortcut(
                text,
                (v) => SettingsPatch(shortcutScreenshotOpen: v),
              ),
            ),
          ),
          _Row(
            label: 'Video shortcut',
            child: _CommitField(
              fieldKey: const ValueKey('settings.shortcutRecordOpen'),
              value: s.shortcutRecordOpen ?? '',
              hint: 'Not set',
              allowEmpty: true,
              onCommit: (text) => _setShortcut(
                text,
                (v) => SettingsPatch(shortcutRecordOpen: v),
              ),
            ),
          ),
          _Row(
            label: 'Text shortcut',
            help:
                'Optional shortcuts that open the capture bar straight in '
                'Screenshot, Video or Text. Text copies the words in the '
                'area you choose and keeps no picture. The shortcut above '
                'opens the bar in Screenshot or Video, whichever you used '
                'last. Empty a field to unset it.',
            child: _CommitField(
              fieldKey: const ValueKey('settings.shortcutTextOpen'),
              value: s.shortcutTextOpen ?? '',
              hint: 'Not set',
              allowEmpty: true,
              onCommit: (text) =>
                  _setShortcut(text, (v) => SettingsPatch(shortcutTextOpen: v)),
            ),
          ),
          _Row(
            label: 'After a capture',
            help:
                'When a capture opens in the editor, no thumbnail is shown '
                'for it. E on the capture bar turns this around for one '
                'capture.',
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                _Toggle(
                  label: 'Copy to the clipboard',
                  value: s.copyAfterCapture,
                  onChanged: (v) => _change(SettingsPatch(copyAfterCapture: v)),
                ),
                _Toggle(
                  label: 'Save a file to the export folder',
                  value: s.saveAfterCapture,
                  onChanged: (v) => _change(SettingsPatch(saveAfterCapture: v)),
                ),
                _Toggle(
                  label: 'Show the corner thumbnail',
                  value: s.showThumbnail,
                  onChanged: (v) => _change(SettingsPatch(showThumbnail: v)),
                ),
                _Toggle(
                  label: 'Open screenshots in the editor',
                  value: s.openEditorAfterStill,
                  onChanged: (v) =>
                      _change(SettingsPatch(openEditorAfterStill: v)),
                ),
                _Toggle(
                  label: 'Open recordings in the editor',
                  value: s.openEditorAfterRecording,
                  onChanged: (v) =>
                      _change(SettingsPatch(openEditorAfterRecording: v)),
                ),
              ],
            ),
          ),
          _Row(
            label: 'Screenshot delay',
            help:
                'The capture bar closes so you can open a menu or hover, '
                'then the screenshot is taken. Esc cancels.',
            child: Align(
              alignment: Alignment.centerLeft,
              child: Segmented<int>(
                key: const ValueKey('settings.stillDelayS'),
                selected: s.stillDelayS,
                onSelected: (v) => _change(SettingsPatch(stillDelayS: v)),
                segments: const [
                  (0, 'Off', null),
                  (3, '3 s', null),
                  (5, '5 s', null),
                  (10, '10 s', null),
                ],
              ),
            ),
          ),
          _Row(
            label: 'Pointer',
            child: _Toggle(
              label: 'Show the pointer in screenshots',
              value: s.stillCursor,
              onChanged: (v) => _change(SettingsPatch(stillCursor: v)),
            ),
          ),
          const _Section('Recording'),
          ..._recording(s),
          const _Section('Video editor'),
          ..._editor(s),
          const _Section('Storyboards and narration'),
          ..._narration(s),
          const _Section('Live shows'),
          ..._shows(s),
          const _Section('Drawing on the screen'),
          ..._live(s),
          const _Section('Export'),
          _Row(
            label: 'Still format',
            child: Align(
              alignment: Alignment.centerLeft,
              child: Segmented<StillFormat>(
                selected: s.stillFormat,
                onSelected: (f) => _change(SettingsPatch(stillFormat: f)),
                segments: const [
                  (StillFormat.png, 'PNG', null),
                  (StillFormat.jpeg, 'JPEG', null),
                  (StillFormat.webp, 'WebP', null),
                ],
              ),
            ),
          ),
          _Row(
            label: 'JPEG quality',
            help: s.stillFormat == StillFormat.jpeg
                ? null
                : 'Used when the format is JPEG.',
            child: _Quality(
              value: s.jpegQuality,
              onChanged: (q) => _change(SettingsPatch(jpegQuality: q)),
            ),
          ),
          _Row(
            label: 'Video preset',
            help:
                'What a recording is exported with unless you choose '
                'otherwise, and what Copy renders an edited recording with.',
            child: _PresetPicker(
              selected: s.exportPreset,
              onSelected: (id) => _change(SettingsPatch(exportPreset: id)),
            ),
          ),
          _Row(
            label: 'Export folder',
            child: _CommitField(
              fieldKey: const ValueKey('settings.exportDir'),
              value: s.exportDir,
              onCommit: (text) =>
                  _change(SettingsPatch(exportDir: text.trim())),
              onChoose: () => _chooseFolder(
                s.exportDir,
                (path) => SettingsPatch(exportDir: path),
              ),
            ),
          ),
          const _Section('Library'),
          _Row(
            label: 'Library folder',
            child: _CommitField(
              fieldKey: const ValueKey('settings.libraryDir'),
              value: s.libraryDir,
              onCommit: (text) =>
                  _change(SettingsPatch(libraryDir: text.trim())),
              onChoose: () => _chooseFolder(
                s.libraryDir,
                (path) => SettingsPatch(libraryDir: path),
              ),
            ),
          ),
          _Row(
            label: 'Keep captures',
            help: s.retentionDays == null
                ? null
                : 'Captures you have not edited are removed after '
                      '${s.retentionDays} days. Edited ones are kept.',
            child: Align(
              alignment: Alignment.centerLeft,
              child: Segmented<int?>(
                selected: s.retentionDays,
                onSelected: (days) => _change(
                  days == null
                      ? const SettingsPatch(keepForever: true)
                      : SettingsPatch(retentionDays: days),
                ),
                segments: [
                  const (null, 'Forever', null),
                  for (final days in {
                    7,
                    30,
                    90,
                    ?s.retentionDays,
                  }.toList()..sort())
                    (days, '$days days', null),
                ],
              ),
            ),
          ),
          const _Section('Permissions'),
          for (final kind in PermissionKind.values)
            _Row(label: _permissionName(kind), child: _PermissionRow(kind)),
          if (_error != null)
            Padding(
              padding: const EdgeInsets.only(top: 14),
              child: Semantics(
                liveRegion: true,
                child: Text(_error!, style: TextStyle(color: c.danger)),
              ),
            ),
        ],
      ),
      AsyncError(:final error) => Center(
        child: Text(
          'Settings are unavailable.\n$error',
          textAlign: TextAlign.center,
          style: TextStyle(color: c.secondary),
        ),
      ),
      _ => const SizedBox.shrink(),
    };
  }
}

class _Section extends StatelessWidget {
  const _Section(this.title);

  final String title;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.only(
        top: ShowOffSpace.xl,
        bottom: ShowOffSpace.sm,
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // Title in sentence case: no uppercase tracked labels (the No
          // Shouting Rule).
          Text(
            title,
            style: ShowOffType.title.copyWith(color: context.colors.text),
          ),
          const SizedBox(height: ShowOffSpace.sm),
          Divider(height: 1, thickness: 1, color: context.colors.border),
        ],
      ),
    );
  }
}

class _Row extends StatelessWidget {
  const _Row({required this.label, required this.child, this.help});

  final String label;
  final Widget child;
  final String? help;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: ShowOffSpace.xs),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          // A field label: Caption in Secondary, to the left of its field.
          SizedBox(
            width: 140,
            child: Padding(
              padding: const EdgeInsets.only(top: 6, right: ShowOffSpace.md),
              child: Text(
                label,
                textAlign: TextAlign.right,
                style: ShowOffType.caption.copyWith(
                  color: context.colors.secondary,
                ),
              ),
            ),
          ),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                child,
                if (help != null)
                  Padding(
                    padding: const EdgeInsets.only(top: 4),
                    child: Text(
                      help!,
                      style: TextStyle(
                        fontSize: ShowOffFontSize.caption,
                        color: context.colors.secondary,
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _Toggle extends StatelessWidget {
  const _Toggle({
    required this.label,
    required this.value,
    required this.onChanged,
  });

  final String label;
  final bool value;
  final ValueChanged<bool> onChanged;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return MergeSemantics(
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTap: () => onChanged(!value),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            SizedBox(
              height: 26,
              width: 26,
              child: Checkbox(
                value: value,
                onChanged: (v) => onChanged(v ?? false),
                activeColor: c.accent,
                checkColor: c.onAccent,
                side: BorderSide(color: c.secondary, width: 1.2),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(ShowOffRadius.xs),
                ),
                materialTapTargetSize: MaterialTapTargetSize.shrinkWrap,
              ),
            ),
            const SizedBox(width: 4),
            Flexible(child: Text(label)),
          ],
        ),
      ),
    );
  }
}

class _Quality extends StatefulWidget {
  const _Quality({required this.value, required this.onChanged});

  final int value;
  final ValueChanged<int> onChanged;

  @override
  State<_Quality> createState() => _QualityState();
}

class _QualityState extends State<_Quality> {
  int? _dragging;

  @override
  Widget build(BuildContext context) {
    final value = _dragging ?? widget.value;
    return Row(
      children: [
        Expanded(
          child: SliderTheme(
            data: showOffSliderTheme(context),
            child: Slider(
              value: value.toDouble().clamp(1, 100),
              min: 1,
              max: 100,
              semanticFormatterCallback: (v) => '${v.round()} percent',
              onChanged: (v) => setState(() => _dragging = v.round()),
              onChangeEnd: (v) {
                setState(() => _dragging = null);
                widget.onChanged(v.round());
              },
            ),
          ),
        ),
        const SizedBox(width: 10),
        SizedBox(width: 28, child: Text('$value', textAlign: TextAlign.right)),
      ],
    );
  }
}

/// A text field that applies its value on Return or when focus leaves, and
/// shows why a value was refused.
class _CommitField extends StatefulWidget {
  const _CommitField({
    required this.fieldKey,
    required this.value,
    required this.onCommit,
    this.onChoose,
    this.hint,
    this.allowEmpty = false,
  });

  final Key fieldKey;
  final String value;
  final Future<String?> Function(String text) onCommit;
  final VoidCallback? onChoose;
  final String? hint;

  /// Whether an empty field is a value (it unsets the setting) rather than a
  /// slip that puts the old text back.
  final bool allowEmpty;

  @override
  State<_CommitField> createState() => _CommitFieldState();
}

class _CommitFieldState extends State<_CommitField> {
  late final _text = TextEditingController(text: widget.value);
  final _focus = FocusNode();
  String? _error;

  @override
  void initState() {
    super.initState();
    _focus.addListener(() {
      if (!_focus.hasFocus) unawaited(_commit());
    });
  }

  @override
  void didUpdateWidget(_CommitField old) {
    super.didUpdateWidget(old);
    // A change from elsewhere replaces the text, unless the user is typing.
    if (widget.value != old.value && !_focus.hasFocus) {
      _text.text = widget.value;
      _error = null;
    }
  }

  @override
  void dispose() {
    _text.dispose();
    _focus.dispose();
    super.dispose();
  }

  Future<void> _commit() async {
    final text = _text.text;
    if (text.trim() == widget.value) {
      if (_error != null) setState(() => _error = null);
      return;
    }
    if (text.trim().isEmpty && !widget.allowEmpty) {
      setState(() {
        _text.text = widget.value;
        _error = null;
      });
      return;
    }
    final error = await widget.onCommit(text);
    if (mounted) setState(() => _error = error);
  }

  @override
  Widget build(BuildContext context) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(
          child: TextField(
            key: widget.fieldKey,
            controller: _text,
            focusNode: _focus,
            autocorrect: false,
            enableSuggestions: false,
            style: const TextStyle(fontSize: ShowOffFontSize.body),
            decoration: InputDecoration(
              errorText: _error,
              hintText: widget.hint,
            ),
            onSubmitted: (_) => _commit(),
          ),
        ),
        if (widget.onChoose != null) ...[
          const SizedBox(width: 6),
          Padding(
            padding: const EdgeInsets.only(top: 2),
            child: ActionButton(label: 'Choose…', onPressed: widget.onChoose),
          ),
        ],
      ],
    );
  }
}

String _permissionName(PermissionKind kind) => switch (kind) {
  PermissionKind.screenRecording => 'Screen Recording',
  PermissionKind.microphone => 'Microphone',
  PermissionKind.inputMonitoring => 'Input Monitoring',
};

class _PermissionRow extends ConsumerWidget {
  const _PermissionRow(this.kind);

  final PermissionKind kind;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = context.colors;
    final status = ref.watch(permissionProvider);
    final permission = status.value?.of(kind);
    final pane = switch (kind) {
      PermissionKind.screenRecording => 'Screen & System Audio Recording',
      PermissionKind.microphone => 'Microphone',
      PermissionKind.inputMonitoring => 'Input Monitoring',
    };
    final why = switch (kind) {
      PermissionKind.screenRecording =>
        'ShowOff needs this to capture the screen.',
      PermissionKind.microphone =>
        'Needed only to record your voice with a recording.',
      PermissionKind.inputMonitoring =>
        'Needed to record clicks and scrolling, and keystrokes when they are '
            'turned on. Without it a recording keeps the cursor only.',
    };
    final (label, color, detail) = switch (permission) {
      Permission.granted => ('Granted', c.ok, null),
      Permission.denied => (
        'Denied',
        c.danger,
        'Turn ShowOff on in System Settings, Privacy & Security, $pane, then '
            'check again.',
      ),
      Permission.unknown => ('Not requested yet', c.secondary, why),
      null => (
        status.hasError ? 'Unavailable' : 'Checking…',
        c.secondary,
        null,
      ),
    };
    final controller = ref.read(permissionProvider.notifier);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Wrap(
          crossAxisAlignment: WrapCrossAlignment.center,
          runSpacing: 4,
          children: [
            Container(
              width: 8,
              height: 8,
              decoration: BoxDecoration(color: color, shape: BoxShape.circle),
            ),
            const SizedBox(width: 7),
            Text(label),
            const SizedBox(width: 12),
            if (permission != null && permission != Permission.granted)
              ActionButton(
                key: ValueKey('permission.request.${kind.wire}'),
                label: 'Request Access',
                primary: true,
                onPressed: () => controller.request(kind),
              ),
            ActionButton(
              key: ValueKey('permission.recheck.${kind.wire}'),
              label: 'Check Again',
              onPressed: controller.recheck,
            ),
          ],
        ),
        if (detail != null)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Text(
              detail,
              style: TextStyle(
                fontSize: ShowOffFontSize.caption,
                color: c.secondary,
              ),
            ),
          ),
      ],
    );
  }
}

/// The microphone to record: the system default, or one device. The list is
/// kept current from `audio.devices`; a chosen device that is not connected
/// stays listed, marked, so the choice is not lost.
class _MicPicker extends ConsumerWidget {
  const _MicPicker({
    required this.selected,
    required this.enabled,
    required this.onSelected,
  });

  final String? selected;
  final bool enabled;
  final ValueChanged<String?> onSelected;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = context.colors;
    final devices = ref.watch(audioDevicesProvider);
    final inputs = devices.value ?? const <AudioDevice>[];
    final current = inputs.where((d) => d.isDefault).firstOrNull;
    final missing =
        selected != null && !inputs.any((device) => device.id == selected);
    final style = ShowOffType.body.copyWith(
      color: enabled ? c.text : c.secondary,
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Container(
          height: controlHeight,
          padding: const EdgeInsets.symmetric(horizontal: 8),
          decoration: BoxDecoration(
            color: c.surface,
            border: Border.all(color: c.border),
            borderRadius: BorderRadius.circular(controlRadius),
          ),
          child: DropdownButtonHideUnderline(
            child: DropdownButton<String?>(
              key: const ValueKey('settings.micDevice'),
              icon: Icon(
                ShowOffIcons.chevronDown,
                size: 14,
                color: c.secondary,
              ),
              value: selected,
              isExpanded: true,
              isDense: true,
              style: style,
              dropdownColor: c.surface,
              borderRadius: BorderRadius.circular(ShowOffRadius.md),
              focusColor: ShowOffPalette.transparent,
              onChanged: (id) {
                if (id != selected) onSelected(id);
              },
              items: [
                DropdownMenuItem<String?>(
                  value: null,
                  child: Text(
                    current == null
                        ? 'System default'
                        : 'System default (${current.name})',
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                for (final device in inputs)
                  DropdownMenuItem<String?>(
                    value: device.id,
                    child: Text(device.name, overflow: TextOverflow.ellipsis),
                  ),
                if (missing)
                  DropdownMenuItem<String?>(
                    value: selected,
                    child: const Text(
                      'A device that is not connected',
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
              ],
            ),
          ),
        ),
        if (devices.hasError || missing)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Text(
              devices.hasError
                  ? 'The list of microphones is unavailable.'
                  : 'Until it is connected again, recordings use the system '
                        'default.',
              style: TextStyle(
                fontSize: ShowOffFontSize.caption,
                color: c.secondary,
              ),
            ),
          ),
      ],
    );
  }
}

class _PresetPicker extends ConsumerWidget {
  const _PresetPicker({required this.selected, required this.onSelected});

  final String selected;
  final ValueChanged<String> onSelected;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final presets = ref.watch(presetsProvider);
    final list = presets.value ?? const <ExportPreset>[];
    return PickerBox<String>(
      key: const ValueKey('settings.exportPreset'),
      selected: selected,
      enabled: list.isNotEmpty,
      items: [
        for (final p in list)
          if (p.id != null) (p.id!, p.name),
        if (!list.any((p) => p.id == selected))
          (selected, presets.isLoading ? 'Loading…' : 'A preset that is gone'),
      ],
      onSelected: onSelected,
    );
  }
}
