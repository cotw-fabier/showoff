import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';

/// ⇧⌘L: picks library items (stills and videos, not storyboards or shows) to add as
/// slides. Click toggles an item, Return adds, Esc cancels. Replies the ids
/// in the order they were picked, or null.
Future<List<String>?> showLibraryPicker(
  BuildContext context, {
  required CoreApi core,
  String? exclude,
}) => showDialog<List<String>>(
  context: context,
  builder: (_) => LibraryPicker(core: core, exclude: exclude),
);

/// The picker's dialog.
class LibraryPicker extends StatefulWidget {
  /// Creates the dialog over [core], leaving out the item [exclude].
  const LibraryPicker({super.key, required this.core, this.exclude});

  /// The core.
  final CoreApi core;

  /// An item not offered (the storyboard itself).
  final String? exclude;

  /// The key of item [id]'s tile.
  static ValueKey<String> tileKey(String id) => ValueKey('pick $id');

  @override
  State<LibraryPicker> createState() => _LibraryPickerState();
}

class _LibraryPickerState extends State<LibraryPicker> {
  List<CaptureItem>? _items;
  String? _problem;
  final _picked = <String>[];
  final _search = TextEditingController();

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final page = await widget.core.libraryList(
        const LibraryQuery(limit: 500),
      );
      if (!mounted) return;
      setState(
        () => _items = [
          for (final i in page.items)
            if (i.kind != CaptureKind.storyboard &&
                i.kind != CaptureKind.show &&
                i.id != widget.exclude)
              i,
        ],
      );
    } on Object catch (e) {
      if (mounted) setState(() => _problem = '$e');
    }
  }

  void _toggle(String id) => setState(() {
    if (!_picked.remove(id)) _picked.add(id);
  });

  void _done() {
    if (_picked.isEmpty) return;
    Navigator.of(context).pop(List<String>.of(_picked));
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final q = _search.text.trim().toLowerCase();
    final items = [
      for (final i in _items ?? const <CaptureItem>[])
        if (q.isEmpty || i.title.toLowerCase().contains(q)) i,
    ];
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.enter): _done,
        const SingleActivator(LogicalKeyboardKey.escape): () =>
            Navigator.of(context).pop(),
      },
      child: AlertDialog(
        title: const Text('Add from Library'),
        content: SizedBox(
          width: 560,
          height: 380,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              TextField(
                controller: _search,
                autofocus: true,
                onChanged: (_) => setState(() {}),
                onSubmitted: (_) => _done(),
                decoration: const InputDecoration(
                  hintText: 'Search titles',
                  isDense: true,
                ),
              ),
              const SizedBox(height: 6),
              Text(
                'Click captures and imports in the order they should play. '
                'Return adds them after the selected slide.',
                style: TextStyle(
                  fontSize: ShowOffFontSize.caption,
                  color: colors.secondary,
                ),
              ),
              const SizedBox(height: 8),
              Expanded(
                child: _problem != null
                    ? Text('The library could not be read: $_problem')
                    : _items == null
                    ? const SizedBox.shrink()
                    : items.isEmpty
                    ? Text(
                        'Nothing to add.',
                        style: TextStyle(color: colors.secondary),
                      )
                    : GridView.builder(
                        gridDelegate:
                            const SliverGridDelegateWithMaxCrossAxisExtent(
                              maxCrossAxisExtent: 132,
                              mainAxisSpacing: 6,
                              crossAxisSpacing: 6,
                              childAspectRatio: 1.15,
                            ),
                        itemCount: items.length,
                        itemBuilder: (_, i) => _tile(items[i], colors),
                      ),
              ),
            ],
          ),
        ),
        actions: [
          ActionButton(
            label: 'Cancel',
            shortcut: 'Esc',
            onPressed: () => Navigator.of(context).pop(),
          ),
          ActionButton(
            label: _picked.isEmpty ? 'Add' : 'Add ${_picked.length}',
            shortcut: 'Return',
            primary: true,
            onPressed: _picked.isEmpty ? null : _done,
          ),
        ],
      ),
    );
  }

  Widget _tile(CaptureItem item, ShowOffColors colors) {
    final n = _picked.indexOf(item.id);
    final picked = n >= 0;
    return Semantics(
      key: LibraryPicker.tileKey(item.id),
      button: true,
      selected: picked,
      label: '${item.title}${picked ? ', number ${n + 1}' : ''}',
      child: GestureDetector(
        onTap: () => _toggle(item.id),
        child: Container(
          decoration: BoxDecoration(
            color: picked ? colors.selection : colors.surface,
            borderRadius: BorderRadius.circular(ShowOffRadius.sm),
            border: Border.all(
              width: picked ? 2 : 1,
              color: picked ? colors.accent : colors.border,
            ),
          ),
          padding: const EdgeInsets.all(4),
          child: ExcludeSemantics(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(
                  child: Stack(
                    fit: StackFit.expand,
                    children: [
                      ColoredBox(
                        color: colors.well,
                        child: Image.file(
                          File(item.thumbPath),
                          fit: BoxFit.contain,
                          errorBuilder: (_, _, _) => const SizedBox.shrink(),
                        ),
                      ),
                      if (picked)
                        Positioned(
                          right: 3,
                          top: 3,
                          child: CircleAvatar(
                            radius: 9,
                            backgroundColor: colors.accent,
                            child: Text(
                              '${n + 1}',
                              style: TextStyle(
                                fontSize: ShowOffFontSize.micro,
                                color: colors.onAccent,
                              ),
                            ),
                          ),
                        ),
                      Positioned(
                        left: 3,
                        bottom: 3,
                        child: Icon(
                          item.kind == CaptureKind.video
                              ? ShowOffIcons.clip
                              : ShowOffIcons.image,
                          size: 13,
                          color: ShowOffPalette.floatSecondary,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 3),
                Text(
                  item.title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: const TextStyle(fontSize: ShowOffFontSize.caption),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
