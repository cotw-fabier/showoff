import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/controls.dart';
import '../../ui/empty_state.dart';
import '../../ui/theme.dart';
import 'timeline_layout.dart';
import 'timeline_model.dart';
import 'video_editor_controller.dart';

/// Background colours offered beside the hex field.
const backgroundSwatches = [
  AnnotColor.black,
  AnnotColor(0x10, 0x10, 0x14),
  AnnotColor(0x2b, 0x2d, 0x33),
  AnnotColor(0x80, 0x80, 0x80),
  AnnotColor(0xf2, 0xf2, 0xf2),
  AnnotColor.white,
];

/// Parses a length typed as seconds (`5`, `2.5`, `2.5s`) or `m:ss(.cc)`.
int? parseSlideLength(String text) {
  final t = text.trim().toLowerCase().replaceAll(RegExp(r'\s*s$'), '');
  if (t.isEmpty) return null;
  final parts = t.split(':');
  double? secs;
  if (parts.length == 1) {
    secs = double.tryParse(parts[0]);
  } else if (parts.length == 2) {
    final m = int.tryParse(parts[0]);
    final s = double.tryParse(parts[1]);
    if (m != null && s != null) secs = m * 60 + s;
  }
  if (secs == null || secs.isNaN || secs <= 0) return null;
  return (secs * 1e6).round();
}

String _secs(int us) {
  final s = us / 1e6;
  return s == s.roundToDouble()
      ? '${s.round()}'
      : s.toStringAsFixed(2).replaceFirst(RegExp(r'0+$'), '');
}

/// The inspector's Slide page: the selected slide's length, notes and fill,
/// moving and removing it, and the storyboard's background.
class SlidePage extends StatelessWidget {
  /// Creates the page over [c].
  const SlidePage({super.key, required this.c});

  /// The editor.
  final VideoEditorController c;

  @override
  Widget build(BuildContext context) {
    final d = c.document;
    final colors = context.colors;
    if (d == null) return const SizedBox.shrink();
    final hint = TextStyle(
      fontSize: ShowOffFontSize.caption,
      color: colors.secondary,
    );
    if (!d.isStoryboard) {
      return Text(
        'Slides belong to storyboards. Select captures in the library and '
        'press ⇧⌘N to make one.',
        style: hint,
      );
    }
    final slide = c.slideTarget;
    final slides = c.slides;
    final i = slide == null ? -1 : slides.indexWhere((s) => s.id == slide.id);
    final media = slide == null ? null : d.mediaOf(slide.media);
    final timed = slide != null && (slide.hold || (media?.isImage ?? true));
    if (slides.isEmpty) {
      return const Padding(
        padding: EdgeInsets.only(top: ShowOffSpace.xl),
        child: EmptyState(
          heading: 'No slides yet',
          body:
              'Add captures from the library, import files, or drop them '
              'on this window.',
          action: 'adds from the library',
          shortcut: '⇧⌘L',
          markSize: 48,
        ),
      );
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (slide == null)
          Text('Click a slide in the strip to select it.', style: hint)
        else ...[
          _heading(
            context,
            'Slide ${i + 1} of ${slides.length}: ${d.mediaLabel(slide.media)}',
          ),
          Text(
            slide.hold
                ? 'Holds the last frame of the clip before it.'
                : (media?.isImage ?? true)
                ? 'A picture.'
                : 'A clip; it plays at its length (Q and W trim it).',
            style: hint,
          ),
          const SizedBox(height: 8),
          _LengthField(
            key: ValueKey('length ${slide.id}'),
            c: c,
            clip: slide,
            enabled: timed,
          ),
          const SizedBox(height: 8),
          Row(
            children: [
              Semantics(
                toggled: slide.fill,
                label: 'Fill the frame, key F',
                child: ActionButton(
                  label: slide.fill ? 'Fill: On' : 'Fill: Off',
                  shortcut: 'F',
                  onPressed: () => unawaited(c.toggleFill(slide)),
                ),
              ),
              const SizedBox(width: 6),
              Flexible(
                child: Text(
                  slide.fill ? 'Cropped to fill.' : 'Fitted, over the colour.',
                  style: hint,
                  overflow: TextOverflow.ellipsis,
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 4,
            runSpacing: 4,
            children: [
              ActionButton(
                label: 'Move Left',
                shortcut: '⌥←',
                onPressed: i > 0 ? () => unawaited(c.moveSlide(-1)) : null,
              ),
              ActionButton(
                label: 'Move Right',
                shortcut: '⌥→',
                onPressed: i >= 0 && i < slides.length - 1
                    ? () => unawaited(c.moveSlide(1))
                    : null,
              ),
            ],
          ),
          const SizedBox(height: 4),
          ActionButton(
            label: 'Remove Slide',
            shortcut: '⌫',
            danger: true,
            onPressed: () => unawaited(c.removeSlide(slide)),
          ),
          _heading(context, 'Speaker notes', keys: '⌥N'),
          _NotesField(key: ValueKey('notes ${slide.id}'), c: c, clip: slide),
          Text(
            'Shown to you on the presenter, never in the video. '
            '⌘Return or leaving the field saves.',
            style: hint,
          ),
        ],
        _heading(context, 'Background', keys: '⌥B'),
        Text(
          'Behind slides of another shape than the frame '
          '(${d.outputWidthPx} × ${d.outputHeightPx}).',
          style: hint,
        ),
        const SizedBox(height: 6),
        _BackgroundPicker(c: c, current: d.background),
      ],
    );
  }
}

Widget _heading(BuildContext context, String text, {String? keys}) => Padding(
  padding: const EdgeInsets.only(top: ShowOffSpace.lg, bottom: ShowOffSpace.sm),
  child: SectionTitle(text, shortcut: keys),
);

/// Leaves a field with Esc, giving the keys back to the editor.
Widget _escapes(VideoEditorController c, FocusNode node, Widget child) => Focus(
  skipTraversal: true,
  canRequestFocus: false,
  onKeyEvent: (_, e) {
    if (e is KeyDownEvent && e.logicalKey == LogicalKeyboardKey.escape) {
      node.unfocus();
      c.refocusEditor?.call();
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  },
  child: child,
);

class _LengthField extends StatefulWidget {
  const _LengthField({
    super.key,
    required this.c,
    required this.clip,
    required this.enabled,
  });

  final VideoEditorController c;
  final VideoClip clip;
  final bool enabled;

  @override
  State<_LengthField> createState() => _LengthFieldState();
}

class _LengthFieldState extends State<_LengthField> {
  final _text = TextEditingController();

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _commit() {
    final us = parseSlideLength(_text.text);
    if (us == null) {
      widget.c.say(
        'Type a length in seconds, for example 5 or 2.5.',
        error: true,
      );
      return;
    }
    if (us != widget.clip.durationUs) {
      unawaited(widget.c.setSlideDuration(widget.clip, us));
    }
    widget.c.durationFocus.unfocus();
    widget.c.refocusEditor?.call();
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.c;
    final colors = context.colors;
    if (!c.durationFocus.hasFocus) {
      _text.text = _secs(widget.clip.durationUs);
    }
    return Row(
      children: [
        SizedBox(
          width: 64,
          child: Text(
            'Length',
            style: TextStyle(
              fontSize: ShowOffFontSize.caption,
              color: colors.secondary,
            ),
          ),
        ),
        SizedBox(
          width: 70,
          height: controlHeight,
          child: Semantics(
            label: 'Slide length in seconds, key D',
            child: _escapes(
              c,
              c.durationFocus,
              TextField(
                key: const ValueKey('slide length'),
                controller: _text,
                focusNode: c.durationFocus,
                enabled: widget.enabled,
                style: const TextStyle(fontSize: ShowOffFontSize.body),
                onSubmitted: (_) => _commit(),
              ),
            ),
          ),
        ),
        const SizedBox(width: 6),
        Text(
          's',
          style: TextStyle(
            fontSize: ShowOffFontSize.caption,
            color: colors.secondary,
          ),
        ),
        const SizedBox(width: 8),
        Keycap(widget.enabled ? 'D' : formatTimecode(widget.clip.durationUs)),
      ],
    );
  }
}

class _NotesField extends StatefulWidget {
  const _NotesField({super.key, required this.c, required this.clip});

  final VideoEditorController c;
  final VideoClip clip;

  @override
  State<_NotesField> createState() => _NotesFieldState();
}

class _NotesFieldState extends State<_NotesField> {
  late final _text = TextEditingController(text: widget.clip.notes ?? '');
  bool _had = false;

  @override
  void initState() {
    super.initState();
    widget.c.notesFocus.addListener(_focusChanged);
  }

  @override
  void dispose() {
    widget.c.notesFocus.removeListener(_focusChanged);
    if (_had) _save();
    _text.dispose();
    super.dispose();
  }

  void _focusChanged() {
    final has = widget.c.notesFocus.hasFocus;
    if (_had && !has) _save();
    _had = has;
  }

  void _save() {
    if (_text.text != (widget.clip.notes ?? '')) {
      unawaited(widget.c.setNotes(widget.clip, _text.text));
    }
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.c;
    if (!c.notesFocus.hasFocus && _text.text != (widget.clip.notes ?? '')) {
      _text.text = widget.clip.notes ?? '';
    }
    return Semantics(
      label: 'Speaker notes, key ⌥N',
      child: CallbackShortcuts(
        bindings: {
          const SingleActivator(LogicalKeyboardKey.enter, meta: true): () {
            c.notesFocus.unfocus();
            c.refocusEditor?.call();
          },
        },
        child: _escapes(
          c,
          c.notesFocus,
          TextField(
            key: const ValueKey('slide notes'),
            controller: _text,
            focusNode: c.notesFocus,
            minLines: 3,
            maxLines: 8,
            style: const TextStyle(fontSize: ShowOffFontSize.body),
            decoration: const InputDecoration(
              hintText: 'What to say on this slide',
            ),
          ),
        ),
      ),
    );
  }
}

class _BackgroundPicker extends StatefulWidget {
  const _BackgroundPicker({required this.c, required this.current});

  final VideoEditorController c;
  final AnnotColor current;

  @override
  State<_BackgroundPicker> createState() => _BackgroundPickerState();
}

class _BackgroundPickerState extends State<_BackgroundPicker> {
  final _text = TextEditingController();

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  static String _hex(AnnotColor c) =>
      '#${[c.r, c.g, c.b].map((v) => v.toRadixString(16).padLeft(2, '0')).join()}';

  void _commit() {
    final color = AnnotColor.tryParse(_text.text);
    if (color == null) {
      widget.c.say('Type a colour as #rrggbb.', error: true);
      return;
    }
    if (color != widget.current) unawaited(widget.c.setBackground(color));
    widget.c.backgroundFocus.unfocus();
    widget.c.refocusEditor?.call();
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.c;
    final colors = context.colors;
    if (!c.backgroundFocus.hasFocus) _text.text = _hex(widget.current);
    return Wrap(
      spacing: 6,
      runSpacing: 6,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        for (final s in backgroundSwatches)
          Semantics(
            button: true,
            selected: s == widget.current,
            label: 'Background ${_hex(s)}',
            child: MouseRegion(
              cursor: SystemMouseCursors.click,
              child: GestureDetector(
                onTap: () => unawaited(c.setBackground(s)),
                child: Container(
                  width: 22,
                  height: 22,
                  decoration: BoxDecoration(
                    color: Color(s.argb),
                    borderRadius: BorderRadius.circular(ShowOffRadius.xs),
                    border: Border.all(
                      width: s == widget.current ? 2 : 1,
                      color: s == widget.current
                          ? colors.accent
                          : colors.border,
                    ),
                  ),
                ),
              ),
            ),
          ),
        SizedBox(
          width: 84,
          height: controlHeight,
          child: Semantics(
            label: 'Background colour, key ⌥B',
            child: _escapes(
              c,
              c.backgroundFocus,
              TextField(
                key: const ValueKey('background colour'),
                controller: _text,
                focusNode: c.backgroundFocus,
                style: const TextStyle(fontSize: ShowOffFontSize.body),
                onSubmitted: (_) => _commit(),
              ),
            ),
          ),
        ),
      ],
    );
  }
}
