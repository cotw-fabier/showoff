import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/sheet.dart';
import '../../ui/theme.dart';

/// ⇧⌘L: picks library items (stills and videos, not storyboards or shows) to add as
/// slides. Click toggles an item, Return adds, Esc cancels. Replies the ids
/// in the order they were picked, or null.
Future<List<String>?> showLibraryPicker(
  BuildContext context, {
  required CoreApi core,
  String? exclude,
}) => showSheet<List<String>>(
  context,
  builder: (_) => LibraryPicker(core: core, exclude: exclude),
);

/// The picker's sheet.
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
    return ShowOffSheet(
      title: 'Add from Library',
      width: 620,
      onReturn: _picked.isEmpty ? null : _done,
      actions: [
        const SheetCancel(),
        ActionButton(
          label: _picked.isEmpty ? 'Add' : 'Add ${_picked.length}',
          shortcut: 'Return',
          primary: true,
          onPressed: _picked.isEmpty ? null : _done,
        ),
      ],
      child: SizedBox(
        height: 380,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            TextField(
              controller: _search,
              autofocus: true,
              onChanged: (_) => setState(() {}),
              onSubmitted: (_) => _done(),
              decoration: const InputDecoration(hintText: 'Search titles'),
            ),
            const SizedBox(height: ShowOffSpace.sm),
            Text(
              'Click captures and imports in the order they should play. '
              'Return adds them after the selected slide.',
              style: ShowOffType.caption.copyWith(color: colors.secondary),
            ),
            const SizedBox(height: ShowOffSpace.md),
            Expanded(
              child: _problem != null
                  ? Text(
                      'The library could not be read: $_problem',
                      style: ShowOffType.body.copyWith(color: colors.danger),
                    )
                  : _items == null
                  ? const SizedBox.shrink()
                  : items.isEmpty
                  ? Center(
                      child: Text(
                        q.isEmpty ? 'Nothing to add yet.' : 'No titles match.',
                        style: ShowOffType.body.copyWith(
                          color: colors.secondary,
                        ),
                      ),
                    )
                  : GridView.builder(
                      gridDelegate:
                          const SliverGridDelegateWithMaxCrossAxisExtent(
                            maxCrossAxisExtent: 136,
                            mainAxisSpacing: ShowOffSpace.sm,
                            crossAxisSpacing: ShowOffSpace.sm,
                            childAspectRatio: 1.1,
                          ),
                      itemCount: items.length,
                      itemBuilder: (_, i) => _tile(items[i], colors),
                    ),
            ),
          ],
        ),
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
        child: ExcludeSemantics(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Expanded(
                child: Container(
                  padding: const EdgeInsets.all(2),
                  decoration: BoxDecoration(
                    borderRadius: BorderRadius.circular(ShowOffRadius.sm),
                    border: Border.all(
                      width: 2,
                      color: picked
                          ? colors.accent
                          : ShowOffPalette.transparent,
                    ),
                  ),
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(ShowOffRadius.xs),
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
                            right: ShowOffSpace.xs,
                            top: ShowOffSpace.xs,
                            child: Container(
                              constraints: const BoxConstraints(minWidth: 18),
                              height: 18,
                              alignment: Alignment.center,
                              decoration: BoxDecoration(
                                color: colors.accent,
                                borderRadius: BorderRadius.circular(
                                  ShowOffRadius.xs,
                                ),
                              ),
                              child: Text(
                                '${n + 1}',
                                style: ShowOffType.micro.copyWith(
                                  color: colors.onAccent,
                                ),
                              ),
                            ),
                          ),
                        Positioned(
                          left: ShowOffSpace.xs,
                          bottom: ShowOffSpace.xs,
                          child: Container(
                            padding: const EdgeInsets.all(2),
                            decoration: BoxDecoration(
                              color: colors.floatBg,
                              borderRadius: BorderRadius.circular(
                                ShowOffRadius.xs,
                              ),
                            ),
                            child: Icon(
                              item.kind == CaptureKind.video
                                  ? ShowOffIcons.clip
                                  : ShowOffIcons.image,
                              size: 12,
                              color: colors.floatSecondary,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
              const SizedBox(height: ShowOffSpace.xs),
              Text(
                item.title,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: ShowOffType.body.copyWith(color: colors.text),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
