import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';
import 'timeline_layout.dart';
import 'timeline_model.dart';
import 'video_editor_controller.dart';

/// A storyboard's slides in order, as thumbnails: click to select (and put
/// the playhead on it), drag (or ⌥← / ⌥→) to reorder, then add more.
class SlideStrip extends StatelessWidget {
  /// Creates the strip over [c]. [onAdd] opens the library picker.
  const SlideStrip({super.key, required this.c, required this.onAdd});

  /// The editor.
  final VideoEditorController c;

  /// "Add from Library…" (⇧⌘L).
  final VoidCallback onAdd;

  /// The strip's area.
  static const areaKey = ValueKey('slide strip');

  /// The key of slide tile [clip].
  static ValueKey<String> tileKey(int clip) => ValueKey('slide $clip');

  /// Height of the strip.
  static const height = 104.0;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final slides = c.slides;
    final selected = c.selectedSlide?.id;
    final current = c.mainClip?.id;
    return Container(
      key: areaKey,
      height: height,
      color: colors.bar,
      child: Row(
        children: [
          Expanded(
            child: ReorderableListView.builder(
              scrollDirection: Axis.horizontal,
              buildDefaultDragHandles: false,
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
              itemCount: slides.length,
              onReorderItem: (from, to) {
                if (to == from || from >= slides.length) return;
                unawaited(c.reorderSlide(slides[from], to));
              },
              proxyDecorator: (child, _, _) =>
                  Material(color: ShowOffPalette.transparent, child: child),
              itemBuilder: (context, i) {
                final s = slides[i];
                return ReorderableDragStartListener(
                  key: tileKey(s.id),
                  index: i,
                  child: _SlideTile(
                    c: c,
                    clip: s,
                    index: i,
                    selected: s.id == selected,
                    current: s.id == current,
                  ),
                );
              },
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 8),
            child: Column(
              mainAxisAlignment: MainAxisAlignment.center,
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                ActionButton(
                  label: 'Add from Library…',
                  shortcut: '⇧⌘L',
                  onPressed: c.ready ? onAdd : null,
                ),
                const SizedBox(height: 4),
                ActionButton(
                  label: 'Import Files…',
                  shortcut: '⌘I',
                  onPressed: c.ready ? c.pickImport : null,
                ),
                const SizedBox(height: 4),
                Text(
                  'Drag to reorder, or ⌥← ⌥→',
                  style: TextStyle(
                    fontSize: ShowOffFontSize.caption,
                    color: colors.secondary,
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

class _SlideTile extends StatelessWidget {
  const _SlideTile({
    required this.c,
    required this.clip,
    required this.index,
    required this.selected,
    required this.current,
  });

  final VideoEditorController c;
  final VideoClip clip;
  final int index;
  final bool selected;
  final bool current;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final d = c.document!;
    final label = d.mediaLabel(clip.media);
    final notes = clip.notes?.trim() ?? '';
    return Padding(
      padding: const EdgeInsets.only(right: 6),
      child: Semantics(
        button: true,
        selected: selected,
        label:
            'Slide ${index + 1}, $label, ${formatTimecode(clip.durationUs)}'
            '${notes.isEmpty ? '' : ', has notes'}',
        child: MouseRegion(
          cursor: SystemMouseCursors.click,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: () {
              c.refocusEditor?.call();
              unawaited(c.selectSlide(clip));
            },
            child: Container(
              width: 136,
              decoration: BoxDecoration(
                color: selected ? colors.selection : colors.surface,
                borderRadius: BorderRadius.circular(ShowOffRadius.sm),
                border: Border.all(
                  width: selected ? 2 : 1,
                  color: selected
                      ? colors.accent
                      : current
                      ? colors.secondary
                      : colors.border,
                ),
              ),
              padding: const EdgeInsets.all(4),
              child: ExcludeSemantics(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Expanded(
                      child: ClipRRect(
                        borderRadius: BorderRadius.circular(ShowOffRadius.xs),
                        child: ColoredBox(
                          color: Color(d.background.argb),
                          child: _thumb(d),
                        ),
                      ),
                    ),
                    const SizedBox(height: 3),
                    Row(
                      children: [
                        Text(
                          '${index + 1}',
                          style: TextStyle(
                            fontSize: ShowOffFontSize.caption,
                            fontWeight: FontWeight.w600,
                            color: colors.text,
                          ),
                        ),
                        const SizedBox(width: 4),
                        Expanded(
                          child: Text(
                            label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: TextStyle(
                              fontSize: ShowOffFontSize.caption,
                              color: colors.secondary,
                            ),
                          ),
                        ),
                        if (notes.isNotEmpty)
                          Icon(
                            ShowOffIcons.notes,
                            size: 12,
                            color: colors.secondary,
                          ),
                        if (clip.fill)
                          Icon(
                            ShowOffIcons.region,
                            size: 12,
                            color: colors.secondary,
                          ),
                        const SizedBox(width: 3),
                        Text(
                          formatTimecode(clip.durationUs, hundredths: false),
                          style: TextStyle(
                            fontSize: ShowOffFontSize.caption,
                            color: colors.text,
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _thumb(VideoDocument d) {
    final m = d.mediaOf(clip.media);
    String? path;
    if (m != null && m.isImage) {
      path = m.path.startsWith('/')
          ? m.path
          : '${c.item?.bundlePath ?? ''}/${m.path}';
    } else {
      // A clip: the filmstrip frame nearest its start.
      FilmstripFrame? best;
      final t = clip.startUs + clip.durationUs ~/ 10;
      for (final f in c.filmstrip) {
        if (best == null || (f.tUs - t).abs() < (best.tUs - t).abs()) best = f;
      }
      path = best?.path;
    }
    final icon = Center(
      child: Icon(
        m == null || m.isImage ? ShowOffIcons.image : ShowOffIcons.clip,
        size: 22,
        color: ShowOffPalette.floatSecondary,
      ),
    );
    if (path == null) return icon;
    return Image.file(
      File(path),
      fit: clip.fill ? BoxFit.cover : BoxFit.contain,
      gaplessPlayback: true,
      filterQuality: FilterQuality.low,
      errorBuilder: (_, _, _) => icon,
    );
  }
}
