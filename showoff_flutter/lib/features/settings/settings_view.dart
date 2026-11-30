import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../app/platform_bridge.dart';
import '../../app/shortcuts.dart';
import '../../ui/controls.dart';
import '../../ui/theme.dart';
import 'settings_controller.dart';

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
            label: 'After a capture',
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
              ],
            ),
          ),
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
          const _Row(label: 'Screen Recording', child: _PermissionRow()),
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
      padding: const EdgeInsets.only(top: 14, bottom: 8),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            title.toUpperCase(),
            style: Theme.of(context).textTheme.titleSmall
                ?.copyWith(color: context.colors.secondary),
          ),
          const SizedBox(height: 6),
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
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          SizedBox(
            width: 140,
            child: Padding(
              padding: const EdgeInsets.only(top: 5, right: 12),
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
                    padding: const EdgeInsets.only(top: 4),
                    child: Text(
                      help!,
                      style: TextStyle(
                        fontSize: 11.5,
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
                  borderRadius: BorderRadius.circular(4),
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
    final c = context.colors;
    final value = _dragging ?? widget.value;
    return Row(
      children: [
        Expanded(
          child: SliderTheme(
            data: SliderThemeData(
              trackHeight: 3,
              activeTrackColor: c.accent,
              inactiveTrackColor: c.border,
              thumbColor: const Color(0xFFF4F4F6),
              overlayShape: SliderComponentShape.noOverlay,
              thumbShape: const RoundSliderThumbShape(
                enabledThumbRadius: 8,
                elevation: 2,
              ),
            ),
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
  });

  final Key fieldKey;
  final String value;
  final Future<String?> Function(String text) onCommit;
  final VoidCallback? onChoose;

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
    if (text.trim().isEmpty) {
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
            style: const TextStyle(fontSize: 13),
            decoration: InputDecoration(errorText: _error),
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

class _PermissionRow extends ConsumerWidget {
  const _PermissionRow();

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final c = context.colors;
    final status = ref.watch(permissionProvider);
    final permission = status.value?.screenRecording;
    final (label, color, detail) = switch (permission) {
      Permission.granted => ('Granted', c.ok, null),
      Permission.denied => (
        'Denied',
        c.danger,
        'Turn ShowOff on in System Settings, Privacy & Security, Screen & '
            'System Audio Recording, then check again.',
      ),
      Permission.unknown => (
        'Not requested yet',
        c.secondary,
        'ShowOff needs this to capture the screen.',
      ),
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
                label: 'Request Access',
                primary: true,
                onPressed: controller.request,
              ),
            ActionButton(label: 'Check Again', onPressed: controller.recheck),
          ],
        ),
        if (detail != null)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Text(
              detail,
              style: TextStyle(fontSize: 11.5, color: c.secondary),
            ),
          ),
      ],
    );
  }
}
