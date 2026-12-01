import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/core_provider.dart';
import '../../app/platform_bridge.dart';
import '../../ui/controls.dart';
import '../../ui/theme.dart';
import '../settings/settings_controller.dart';
import 'export_controller.dart';

/// Opens the export panel for the recording [itemId] over the window of
/// [context], and resolves to the job it queued, or null if cancelled.
///
/// The video editor passes this as its `onExport` (the router wires it); the
/// library calls it for Export.
Future<ExportJob?> showExportPanel(
  BuildContext context, {
  required String itemId,
}) => showDialog<ExportJob>(
  context: context,
  builder: (_) => ExportPanel(itemId: itemId),
);

/// Queues [itemId] with what the export panel queued last (the default
/// preset to a file before the first). For "export with the last settings"
/// (⇧⌘E).
Future<ExportJob> exportWithLastSettings(
  BuildContext context, {
  required String itemId,
}) {
  final container = ProviderScope.containerOf(context, listen: false);
  final last = container.read(lastExportProvider);
  return container
      .read(coreProvider)
      .exportEnqueue(
        ExportEnqueue(
          id: itemId,
          presetId: last?.presetId,
          preset: last?.preset,
          destination: last?.destination,
        ),
      );
}

/// The heights the size picker offers; the width box is 16:9 of it, as the
/// built-in presets are. The output fits inside keeping its aspect and is
/// never scaled up.
const _heights = [2160, 1440, 1080, 720, 480];

/// The frame rates the picker offers; null is the source's.
const _rates = [60.0, 30.0, 24.0, 15.0, 10.0];

/// The export panel: a preset, its settings (changing one makes them
/// custom, which can be saved as a preset), where the file goes, and
/// Export. Return exports, Esc cancels.
class ExportPanel extends ConsumerStatefulWidget {
  /// Creates the panel for the recording [itemId].
  const ExportPanel({super.key, required this.itemId});

  /// The recording.
  final String itemId;

  /// The Export button.
  static const exportKey = ValueKey('export.go');

  /// The preset picker.
  static const presetKey = ValueKey('export.preset');

  /// The name field of Save as Preset.
  static const presetNameKey = ValueKey('export.presetName');

  @override
  ConsumerState<ExportPanel> createState() => _ExportPanelState();
}

class _ExportPanelState extends ConsumerState<ExportPanel> {
  CaptureItem? _item;
  String? _presetId;
  ExportPreset? _draft;
  var _destination = JobDestination.file;
  String? _path;
  String? _error;
  var _naming = false;
  var _busy = false;
  final _name = TextEditingController();

  CoreApi get _core => ref.read(coreProvider);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _name.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final item = await _core.libraryGet(widget.itemId);
      final presets = await ref.read(presetsProvider.future);
      final settings = await ref.read(settingsProvider.future);
      if (!mounted) return;
      final last = ref.read(lastExportProvider);
      setState(() {
        _item = item;
        _destination = last?.destination ?? JobDestination.file;
        if (last?.preset case final custom?) {
          _presetId = null;
          _draft = custom;
        } else {
          _pick(presets, last?.presetId ?? settings.exportPreset);
        }
      });
    } on CoreException catch (e) {
      if (mounted) setState(() => _error = 'Cannot export (${e.code.wire})');
    }
  }

  void _pick(List<ExportPreset> presets, String? id) {
    final preset =
        presets.where((p) => p.id == id).firstOrNull ?? presets.firstOrNull;
    _presetId = preset?.id;
    _draft = preset;
    _path = null;
  }

  ExportPreset? get _saved {
    final presets = ref.read(presetsProvider).value ?? const [];
    return presets.where((p) => p.id == _presetId).firstOrNull;
  }

  /// Whether the settings shown are a saved preset's, unchanged.
  bool get _isPreset {
    final saved = _saved;
    final draft = _draft;
    if (saved == null || draft == null) return false;
    return _sameSettings(saved, draft);
  }

  static bool _sameSettings(ExportPreset a, ExportPreset b) =>
      a.format == b.format &&
      a.codec == b.codec &&
      a.maxWidthPx == b.maxWidthPx &&
      a.maxHeightPx == b.maxHeightPx &&
      a.fps == b.fps &&
      a.quality == b.quality &&
      a.audio == b.audio;

  void _edit(ExportPreset Function(ExportPreset p) change) {
    final draft = _draft;
    if (draft == null) return;
    setState(() {
      _draft = change(draft);
      _path = null;
    });
  }

  String get _suggestedName {
    final title = (_item?.title ?? 'Export').replaceAll(RegExp('[/:]'), '-');
    return '$title.${_draft?.format.extension ?? 'mp4'}';
  }

  Future<void> _chooseFile() async {
    final settings = ref.read(settingsProvider).value;
    final choice = await ref
        .read(platformBridgeProvider)
        .chooseSavePath(
          suggestedName: _suggestedName,
          directory: settings?.exportDir,
        );
    if (!mounted) return;
    if (!choice.available) {
      setState(() => _error = 'Choosing a file is not available here.');
    } else if (choice.path != null) {
      setState(() => _path = choice.path);
    }
  }

  Future<void> _savePreset() async {
    final draft = _draft;
    final name = _name.text.trim();
    if (draft == null || name.isEmpty) return;
    try {
      final saved = await _core.exportPresetSave(
        draft.copyWith(id: const Change(null), name: name, builtin: false),
      );
      await ref.read(presetsProvider.notifier).reload();
      if (!mounted) return;
      setState(() {
        _presetId = saved.id;
        _draft = saved;
        _naming = false;
        _error = null;
        _name.clear();
      });
    } on CoreException catch (e) {
      if (mounted) setState(() => _error = 'Not saved: ${e.message}');
    }
  }

  Future<void> _deletePreset() async {
    final saved = _saved;
    if (saved == null || saved.builtin) return;
    try {
      await _core.exportPresetDelete(saved.id!);
      await ref.read(presetsProvider.notifier).reload();
      final presets = ref.read(presetsProvider).value ?? const [];
      final settings = await ref.read(settingsProvider.future);
      if (mounted) setState(() => _pick(presets, settings.exportPreset));
    } on CoreException catch (e) {
      if (mounted) setState(() => _error = 'Not deleted (${e.code.wire})');
    }
  }

  Future<void> _makeDefault() async {
    final id = _presetId;
    if (id == null || !_isPreset) return;
    try {
      await ref
          .read(settingsProvider.notifier)
          .change(SettingsPatch(exportPreset: id));
      if (mounted) setState(() {});
    } on CoreException catch (e) {
      if (mounted) setState(() => _error = 'Not saved (${e.code.wire})');
    }
  }

  Future<void> _export() async {
    final draft = _draft;
    if (draft == null || _busy) return;
    final asPreset = _isPreset;
    setState(() => _busy = true);
    try {
      final job = await _core.exportEnqueue(
        ExportEnqueue(
          id: widget.itemId,
          presetId: asPreset ? _presetId : null,
          preset: asPreset ? null : draft.copyWith(id: const Change(null)),
          destination: _destination,
          path: _destination == JobDestination.clipboard ? null : _path,
        ),
      );
      ref.read(lastExportProvider.notifier).remember((
        presetId: asPreset ? _presetId : null,
        preset: asPreset ? null : draft,
        destination: _destination,
      ));
      if (mounted) Navigator.of(context).pop(job);
    } on CoreException catch (e) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = 'Could not export (${e.code.wire}): ${e.message}';
        });
      }
    }
  }

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent || PlatformBridge.panelHasTheKeys) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.escape) {
      if (_naming) {
        setState(() => _naming = false);
      } else {
        Navigator.of(context).pop();
      }
      return KeyEventResult.handled;
    }
    if ((key == LogicalKeyboardKey.enter ||
            key == LogicalKeyboardKey.numpadEnter) &&
        !_naming) {
      unawaited(_export());
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    final presets = ref.watch(presetsProvider).value ?? const <ExportPreset>[];
    final settings = ref.watch(settingsProvider).value;
    final draft = _draft;
    return Dialog(
      backgroundColor: c.surface,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(ShowOffRadius.md),
        side: BorderSide(color: c.border),
      ),
      child: Focus(
        autofocus: true,
        onKeyEvent: _onKey,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 520),
          child: Padding(
            padding: const EdgeInsets.fromLTRB(20, 18, 20, 14),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(
                  _item == null ? 'Export' : 'Export “${_item!.title}”',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: Theme.of(context).textTheme.titleMedium,
                ),
                const SizedBox(height: 14),
                if (draft == null)
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 20),
                    child: Text(
                      _error ?? 'Loading…',
                      style: TextStyle(color: c.secondary),
                    ),
                  )
                else
                  ..._form(context, presets, settings, draft),
                const SizedBox(height: 16),
                Row(
                  children: [
                    if (_error != null && draft != null)
                      Expanded(
                        child: Semantics(
                          liveRegion: true,
                          child: Text(
                            _error!,
                            maxLines: 2,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: ShowOffFontSize.caption,
                              color: c.danger,
                            ),
                          ),
                        ),
                      )
                    else
                      const Spacer(),
                    ActionButton(
                      label: 'Cancel',
                      shortcut: 'Esc',
                      onPressed: () => Navigator.of(context).pop(),
                    ),
                    const SizedBox(width: 6),
                    ActionButton(
                      key: ExportPanel.exportKey,
                      label: 'Export',
                      shortcut: 'Return',
                      primary: true,
                      onPressed: draft == null || _busy ? null : _export,
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  List<Widget> _form(
    BuildContext context,
    List<ExportPreset> presets,
    Settings? settings,
    ExportPreset draft,
  ) {
    final c = context.colors;
    final saved = _saved;
    final custom = !_isPreset;
    final video = !draft.format.isAudio;
    final hasAudioChoice = draft.format == ExportFormat.mp4;
    final isDefault = !custom && settings?.exportPreset == _presetId;
    return [
      _Line(
        label: 'Preset',
        child: Row(
          children: [
            Expanded(
              child: PickerBox<String?>(
                key: ExportPanel.presetKey,
                selected: custom ? null : _presetId,
                items: [
                  if (custom) (null, 'Custom'),
                  for (final p in presets)
                    (
                      p.id,
                      settings?.exportPreset == p.id
                          ? '${p.name} (default)'
                          : p.name,
                    ),
                ],
                onSelected: (id) {
                  if (id != null) setState(() => _pick(presets, id));
                },
              ),
            ),
            if (!custom && saved != null && !saved.builtin) ...[
              const SizedBox(width: 4),
              ActionButton(
                label: 'Delete',
                danger: true,
                onPressed: _deletePreset,
              ),
            ],
          ],
        ),
      ),
      _Line(
        label: 'Format',
        child: Align(
          alignment: Alignment.centerLeft,
          child: Segmented<ExportFormat>(
            selected: draft.format,
            onSelected: (f) => _edit(
              (p) => p.copyWith(
                format: f,
                codec: Change(
                  f == ExportFormat.mp4 ? (p.codec ?? ExportCodec.h264) : null,
                ),
                audio: f == ExportFormat.gif || f == ExportFormat.webp
                    ? false
                    : f.isAudio || p.audio,
              ),
            ),
            segments: const [
              (ExportFormat.mp4, 'MP4', null),
              (ExportFormat.gif, 'GIF', null),
              (ExportFormat.webp, 'WebP', null),
              (ExportFormat.m4a, 'M4A', null),
              (ExportFormat.wav, 'WAV', null),
            ],
          ),
        ),
      ),
      if (draft.format == ExportFormat.mp4)
        _Line(
          label: 'Codec',
          child: Align(
            alignment: Alignment.centerLeft,
            child: Segmented<ExportCodec>(
              selected: draft.codec ?? ExportCodec.hevc,
              onSelected: (v) => _edit((p) => p.copyWith(codec: Change(v))),
              segments: const [
                (ExportCodec.hevc, 'HEVC', null),
                (ExportCodec.h264, 'H.264', null),
              ],
            ),
          ),
        ),
      if (video) ...[
        _Line(
          label: 'Size',
          help:
              'At most this size, keeping the picture’s shape. Never '
              'larger than the recording.',
          child: PickerBox<int?>(
            selected: draft.maxHeightPx,
            items: [
              (null, 'Source'),
              for (final h in {..._heights, ?draft.maxHeightPx}) (h, '${h}p'),
            ],
            onSelected: (h) => _edit(
              (p) => p.copyWith(
                maxHeightPx: Change(h),
                maxWidthPx: Change(h == null ? null : h * 16 ~/ 9),
              ),
            ),
          ),
        ),
        _Line(
          label: 'Frame rate',
          child: PickerBox<double?>(
            selected: draft.fps,
            items: [
              (null, 'Source'),
              for (final f in {..._rates, ?draft.fps})
                (f, '${f == f.roundToDouble() ? f.round() : f} fps'),
            ],
            onSelected: (f) => _edit((p) => p.copyWith(fps: Change(f))),
          ),
        ),
      ],
      if (hasAudioChoice)
        _Line(
          label: 'Audio',
          child: Align(
            alignment: Alignment.centerLeft,
            child: Segmented<bool>(
              selected: draft.audio,
              onSelected: (v) => _edit((p) => p.copyWith(audio: v)),
              segments: const [(true, 'Include', null), (false, 'None', null)],
            ),
          ),
        ),
      _Line(
        label: '',
        child: Row(
          children: [
            if (custom && !_naming)
              ActionButton(
                label: 'Save as Preset…',
                onPressed: () => setState(() => _naming = true),
              ),
            if (_naming) ...[
              Expanded(
                child: TextField(
                  key: ExportPanel.presetNameKey,
                  controller: _name,
                  autofocus: true,
                  style: const TextStyle(fontSize: ShowOffFontSize.body),
                  decoration: const InputDecoration(hintText: 'Preset name'),
                  onSubmitted: (_) => _savePreset(),
                ),
              ),
              const SizedBox(width: 4),
              ActionButton(label: 'Save', onPressed: _savePreset),
            ],
            if (!custom && !isDefault)
              ActionButton(label: 'Use as Default', onPressed: _makeDefault),
            if (isDefault)
              Text(
                'The default preset',
                style: TextStyle(
                  fontSize: ShowOffFontSize.caption,
                  color: c.secondary,
                ),
              ),
          ],
        ),
      ),
      const SizedBox(height: 4),
      Divider(height: 1, thickness: 1, color: c.border),
      const SizedBox(height: 8),
      _Line(
        label: 'Send to',
        child: Align(
          alignment: Alignment.centerLeft,
          child: Segmented<JobDestination>(
            selected: _destination,
            onSelected: (d) => setState(() => _destination = d),
            segments: const [
              (JobDestination.file, 'File', null),
              (JobDestination.clipboard, 'Clipboard', null),
              (JobDestination.both, 'Both', null),
            ],
          ),
        ),
      ),
      if (_destination != JobDestination.clipboard)
        _Line(
          label: 'Save to',
          child: Row(
            children: [
              Expanded(
                child: Text(
                  _path ??
                      'Export folder${settings == null ? '' : ' (${settings.exportDir})'}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: ShowOffFontSize.caption,
                    color: c.secondary,
                  ),
                ),
              ),
              ActionButton(label: 'Choose…', onPressed: _chooseFile),
              if (_path != null)
                ActionButton(
                  label: 'Reset',
                  onPressed: () => setState(() => _path = null),
                ),
            ],
          ),
        )
      else
        _Line(
          label: '',
          child: Text(
            'The file is rendered into the export folder and put on the '
            'clipboard.',
            style: TextStyle(
              fontSize: ShowOffFontSize.caption,
              color: c.secondary,
            ),
          ),
        ),
    ];
  }
}

class _Line extends StatelessWidget {
  const _Line({required this.label, required this.child, this.help});

  final String label;
  final Widget child;
  final String? help;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 4),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 90,
            child: Padding(
              padding: const EdgeInsets.only(top: 5, right: 10),
              child: Text(label, textAlign: TextAlign.right),
            ),
          ),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                child,
                if (help != null)
                  Padding(
                    padding: const EdgeInsets.only(top: 3),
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
