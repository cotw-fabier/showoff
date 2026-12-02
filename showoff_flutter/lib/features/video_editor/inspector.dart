import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';
import '../editor/editor_screen.dart' show EditorIconAction;
import 'timeline_layout.dart';
import 'slide_panel.dart';
import 'timeline_model.dart';
import 'video_editor_controller.dart';

/// The side panel: the selected clip, the selected annotation's timing and
/// keyframes, the camera, and the cursor.
class Inspector extends StatelessWidget {
  /// Creates the panel over [c].
  const Inspector({super.key, required this.c});

  /// The editor.
  final VideoEditorController c;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    return Container(
      color: colors.bar,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          // The pages as a segmented control: a Well track, the page on
          // show on a Surface thumb; keys in the tooltips.
          Padding(
            padding: const EdgeInsets.all(ShowOffSpace.sm),
            child: Container(
              height: controlHeight,
              padding: const EdgeInsets.all(2),
              decoration: BoxDecoration(
                color: colors.well,
                borderRadius: BorderRadius.circular(controlRadius),
              ),
              child: Row(
                children: [
                  for (final p in InspectorPage.values)
                    if (c.isStoryboard
                        ? p != InspectorPage.cursor
                        : p != InspectorPage.slide)
                      Expanded(
                        flex: p.label.length + 4,
                        child: _Tab(
                          label: p.label,
                          keys: p.keys,
                          selected: c.page == p,
                          onTap: () => c.showPage(p),
                        ),
                      ),
                ],
              ),
            ),
          ),
          Divider(height: 1, thickness: 1, color: colors.border),
          Expanded(
            child: SingleChildScrollView(
              padding: const EdgeInsets.all(12),
              child: switch (c.page) {
                InspectorPage.clip => _ClipPage(c: c),
                InspectorPage.annotation => _AnnotationPage(c: c),
                InspectorPage.camera => _CameraPage(c: c),
                InspectorPage.cursor => _CursorPage(c: c),
                InspectorPage.slide => SlidePage(c: c),
              },
            ),
          ),
        ],
      ),
    );
  }
}

class _Tab extends StatelessWidget {
  const _Tab({
    required this.label,
    required this.keys,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final String keys;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final c = context.colors;
    return ShowOffTooltip(
      name: label,
      shortcut: keys,
      child: Semantics(
        button: true,
        selected: selected,
        label: '$label, key $keys',
        child: MouseRegion(
          cursor: SystemMouseCursors.click,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTap: onTap,
            child: Container(
              alignment: Alignment.center,
              decoration: BoxDecoration(
                color: selected ? c.surface : null,
                border: Border.all(
                  color: selected ? c.border : ShowOffPalette.transparent,
                ),
                borderRadius: BorderRadius.circular(ShowOffRadius.xs),
              ),
              child: ExcludeSemantics(
                child: Text(
                  label,
                  maxLines: 1,
                  overflow: TextOverflow.fade,
                  softWrap: false,
                  style: ShowOffType.control.copyWith(
                    color: selected ? c.text : c.secondary,
                  ),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

Widget _heading(BuildContext context, String text, {String? keys}) => Padding(
  padding: const EdgeInsets.only(top: ShowOffSpace.md, bottom: ShowOffSpace.sm),
  child: SectionTitle(text, shortcut: keys),
);

Widget _hint(BuildContext context, String text) => Padding(
  padding: const EdgeInsets.only(bottom: 6),
  child: Text(
    text,
    style: TextStyle(
      fontSize: ShowOffFontSize.caption,
      color: context.colors.secondary,
    ),
  ),
);

Widget _line(BuildContext context, String label, String value) => Padding(
  padding: const EdgeInsets.symmetric(vertical: 2),
  child: Row(
    children: [
      SizedBox(
        width: 92,
        child: Text(
          label,
          style: TextStyle(
            fontSize: ShowOffFontSize.caption,
            color: context.colors.secondary,
          ),
        ),
      ),
      Expanded(
        child: Text(
          value,
          style: const TextStyle(fontSize: ShowOffFontSize.body),
        ),
      ),
    ],
  ),
);

String _n(double v) => v == v.roundToDouble()
    ? '${v.round()}'
    : v.toStringAsFixed(2).replaceFirst(RegExp(r'\.?0+$'), '');

class _ClipPage extends StatelessWidget {
  const _ClipPage({required this.c});

  final VideoEditorController c;

  @override
  Widget build(BuildContext context) {
    final d = c.document;
    final id = c.focusClip;
    final clip = id == null ? null : d?.clip(id);
    final track = id == null ? null : d?.trackOf(id);
    if (d == null || clip == null || track == null) {
      return _hint(
        context,
        'Click a clip on the timeline to select it. ⌘B splits at the '
        'playhead, Q and W trim the clip under it, ⌫ deletes, ⇧⌫ closes the '
        'gap, ⌘R changes speed. Hold ⌥ while clicking or dragging to act on '
        'one clip of a linked group.',
      );
    }
    final linked = d.linkedWith(clip.id).length;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        _heading(context, '${trackLabel(track)} clip'),
        _line(context, 'Starts', formatTimecode(clip.startUs)),
        _line(context, 'Length', formatTimecode(clip.durationUs)),
        _line(
          context,
          'Source',
          '${formatTimecode(clip.sourceInUs)} – ${formatTimecode(clip.sourceOutUs)}',
        ),
        if (linked > 1)
          _line(
            context,
            'Linked',
            c.advanced
                ? 'with ${linked - 1} other clips (⌥ edits this one alone)'
                : 'with ${linked - 1} other clips',
          ),
        _heading(context, 'Speed', keys: '⌘R'),
        Segmented<double>(
          segments: [
            for (final (i, s) in speedChoices.indexed)
              (s, '${_n(s)}×', '${i + 1}'),
          ],
          selected: clip.speed,
          onSelected: (s) => unawaited(c.setSpeed(s)),
        ),
        _heading(context, 'Clip gain'),
        _DbSlider(
          value: clip.gainDb,
          onDone: (v) => unawaited(c.setClipGain(v)),
        ),
        _heading(context, 'Track'),
        Row(
          children: [
            ActionButton(
              label: track.muted ? 'Unmute Track' : 'Mute Track',
              onPressed: () => unawaited(c.toggleMute(track)),
            ),
          ],
        ),
        _DbSlider(
          value: track.gainDb,
          onDone: (v) => unawaited(c.setTrackGain(track, v)),
        ),
      ],
    );
  }
}

/// A gain slider, -24 to +12 dB, sent on release.
class _DbSlider extends StatefulWidget {
  const _DbSlider({required this.value, required this.onDone});

  final double value;
  final ValueChanged<double> onDone;

  @override
  State<_DbSlider> createState() => _DbSliderState();
}

class _DbSliderState extends State<_DbSlider> {
  double? _v;

  @override
  Widget build(BuildContext context) {
    final v = _v ?? widget.value.clamp(-24.0, 12.0);
    return Row(
      children: [
        Expanded(
          child: Slider(
            value: v,
            min: -24,
            max: 12,
            divisions: 72,
            onChanged: (x) => setState(() => _v = x),
            onChangeEnd: (x) {
              setState(() => _v = null);
              widget.onDone(x);
            },
          ),
        ),
        SizedBox(
          width: 52,
          child: Text(
            '${v > 0 ? '+' : ''}${_n(v)} dB',
            style: const TextStyle(fontSize: ShowOffFontSize.caption),
          ),
        ),
      ],
    );
  }
}

class _AnnotationPage extends StatelessWidget {
  const _AnnotationPage({required this.c});

  final VideoEditorController c;

  @override
  Widget build(BuildContext context) {
    final d = c.document;
    final id = c.selectedAnnot;
    final o = id == null ? null : d?.annotation(id);
    if (d == null || o == null) {
      return _hint(
        context,
        'Select an annotation (click it in the picture or on the timeline). '
        'I and O set its in and out points at the playhead; ⇧K keys every '
        'property at the playhead.',
      );
    }
    final s = c.playheadSourceUs;
    final visible = o.visibleAt(s);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        _heading(context, annotLabel(o)),
        if (o.drawnLive) _line(context, 'Drawn', liveOriginLabel(o.liveOwner)),
        if (!visible)
          _hint(context, 'Hidden at the playhead (outside its in and out).'),
        if (o.shape case final LaserShape laser) ..._laser(context, c, laser),
        _heading(context, 'Timing'),
        _timing(
          context,
          label: 'In',
          value: o.inUs == null ? 'start' : formatTimecode(o.inUs!),
          setKey: 'I',
          clearKey: '⌥I',
          onSet: () => unawaited(c.setAnnotPoint(isIn: true)),
          onClear: o.inUs == null
              ? null
              : () => unawaited(c.clearAnnotPoint(isIn: true)),
        ),
        _timing(
          context,
          label: 'Out',
          value: o.outUs == null ? 'end' : formatTimecode(o.outUs!),
          setKey: 'O',
          clearKey: '⌥O',
          onSet: () => unawaited(c.setAnnotPoint(isIn: false)),
          onClear: o.outUs == null
              ? null
              : () => unawaited(c.clearAnnotPoint(isIn: false)),
        ),
        Row(
          children: [
            Expanded(child: _heading(context, 'Keyframes at the playhead')),
            ActionButton(
              label: 'Key All',
              shortcut: '⇧K',
              onPressed: () => unawaited(c.keyAllAtPlayhead()),
            ),
          ],
        ),
        for (final prop in AnnotProp.all) _PropRow(c: c, o: o, prop: prop),
        if (c.selectedAnnotKey != null) ...[
          _heading(context, 'Key at ${formatTimecode(c.selectedAnnotKey!)}'),
          Row(
            children: [
              ActionButton(
                label: 'Go To',
                onPressed: () => unawaited(c.seekSource(c.selectedAnnotKey!)),
              ),
              ActionButton(
                label: 'Delete Key',
                shortcut: '⌫',
                danger: true,
                onPressed: () =>
                    unawaited(c.removeAnnotKeysAt(c.selectedAnnotKey!)),
              ),
            ],
          ),
        ],
      ],
    );
  }
}

List<Widget> _laser(
  BuildContext context,
  VideoEditorController c,
  LaserShape laser,
) => [
  _heading(context, 'Laser'),
  Padding(
    padding: const EdgeInsets.only(bottom: 6),
    child: ColorSwatches(
      key: const ValueKey('inspector.laserColor'),
      colors: laserColors,
      selected: laser.color,
      onSelected: (v) => unawaited(c.setLaser(color: v)),
    ),
  ),
  _line(context, 'Width', '${_n(laser.width)} px'),
  Segmented<double>(
    key: const ValueKey('inspector.laserWidth'),
    segments: [
      for (final w in {...laserWidths, laser.width}.toList()..sort())
        (w, _n(w), null),
    ],
    selected: laser.width,
    onSelected: (w) => unawaited(c.setLaser(width: w)),
  ),
  _line(context, 'Trail', trailLabel(laser.trailMs)),
  Segmented<int>(
    key: const ValueKey('inspector.laserTrail'),
    segments: [
      for (final t in {...laserTrails, laser.trailMs}.toList()..sort())
        (t, trailLabel(t), null),
    ],
    selected: laser.trailMs,
    onSelected: (t) => unawaited(c.setLaser(trailMs: t)),
  ),
];

/// The colours offered for a laser.
const laserColors = [
  AnnotColor.red,
  AnnotColor(0xff, 0x9f, 0x0a),
  AnnotColor.yellow,
  AnnotColor(0x30, 0xd1, 0x58),
  AnnotColor.blue,
  AnnotColor(0xbf, 0x5a, 0xf2),
  AnnotColor.white,
];

/// The dot sizes offered for a laser, px.
const laserWidths = [6.0, 9.0, 12.0, 18.0, 24.0];

/// The trail lengths offered for a laser, ms.
const laserTrails = [200, 400, 800, 1500];

/// A trail length as shown: `400 ms`, `1.5 s`.
String trailLabel(int ms) => ms < 1000 ? '$ms ms' : '${_n(ms / 1000)} s';

/// Where an object drawn live was drawn, as the inspector says it.
String liveOriginLabel(LiveOwner? owner) => switch (owner) {
  LiveWindowOwner() => 'live, over a window',
  LiveDisplayOwner(:final display) => 'live, on display $display',
  null => 'live',
};

Widget _timing(
  BuildContext context, {
  required String label,
  required String value,
  required String setKey,
  required String clearKey,
  required VoidCallback onSet,
  required VoidCallback? onClear,
}) => Column(
  crossAxisAlignment: CrossAxisAlignment.start,
  children: [
    _line(context, label, value),
    Wrap(
      children: [
        ActionButton(label: 'Set $label', shortcut: setKey, onPressed: onSet),
        ActionButton(label: 'Clear', shortcut: clearKey, onPressed: onClear),
      ],
    ),
  ],
);

class _PropRow extends StatefulWidget {
  const _PropRow({required this.c, required this.o, required this.prop});

  final VideoEditorController c;
  final AnnotObject o;
  final String prop;

  @override
  State<_PropRow> createState() => _PropRowState();
}

class _PropRowState extends State<_PropRow> {
  final _text = TextEditingController();
  final _node = FocusNode();

  @override
  void dispose() {
    _text.dispose();
    _node.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final c = widget.c;
    final prop = widget.prop;
    final keys = widget.o.keys[prop] ?? const <VideoKey>[];
    final s = c.playheadSourceUs;
    final here = keys.where((k) => k.tUs == s).firstOrNull;
    final value = c.annotValue(prop);
    if (!_node.hasFocus) _text.text = _n(value);
    final colors = context.colors;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 2),
      child: Row(
        children: [
          SizedBox(
            width: 64,
            child: Text(
              propLabel(prop),
              style: TextStyle(
                fontSize: ShowOffFontSize.caption,
                color: colors.secondary,
              ),
            ),
          ),
          SizedBox(
            width: 56,
            height: controlHeight,
            child: Semantics(
              label: '${propLabel(prop)} at the playhead',
              child: TextField(
                controller: _text,
                focusNode: _node,
                style: const TextStyle(fontSize: ShowOffFontSize.body),
                onSubmitted: (v) {
                  final x = double.tryParse(v.trim());
                  if (x != null) unawaited(c.setAnnotKey(prop, x));
                },
              ),
            ),
          ),
          EditorIconAction(
            icon: here == null ? ShowOffIcons.add : ShowOffIcons.remove,
            label: here == null
                ? 'Add a ${propLabel(prop).toLowerCase()} key at the playhead'
                : 'Remove the ${propLabel(prop).toLowerCase()} key at the playhead',
            keys: '⇧K keys all',
            onTap: () => unawaited(
              here == null
                  ? c.setAnnotKey(prop, value)
                  : c.removeAnnotKey(prop, s),
            ),
          ),
          if (here != null)
            Flexible(
              child: PopupMenuButton<Ease>(
                tooltip: 'Ease to the next key',
                initialValue: here.ease,
                onSelected: (e) =>
                    unawaited(c.setAnnotKey(prop, here.value, ease: e)),
                itemBuilder: (_) => [
                  for (final e in Ease.values)
                    PopupMenuItem(value: e, child: Text(easeLabel(e))),
                ],
                child: Text(
                  easeLabel(here.ease),
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: ShowOffFontSize.caption,
                    color: colors.accent,
                  ),
                ),
              ),
            )
          else if (keys.isNotEmpty)
            Flexible(
              child: Text(
                '${keys.length} keys',
                overflow: TextOverflow.ellipsis,
                style: TextStyle(
                  fontSize: ShowOffFontSize.caption,
                  color: colors.secondary,
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _CameraPage extends StatelessWidget {
  const _CameraPage({required this.c});

  final VideoEditorController c;

  @override
  Widget build(BuildContext context) {
    final d = c.document;
    if (d == null) return const SizedBox.shrink();
    final base = d.camera.base;
    final keys = d.cameraKeys;
    final autos = keys.where((k) => k.auto).length;
    final selected = c.selectedCameraKey == null
        ? null
        : keys.where((k) => k.tUs == c.selectedCameraKey).firstOrNull;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        _heading(context, 'Crop'),
        _line(context, 'Crop', '${base.w.round()} × ${base.h.round()} px'),
        _line(context, 'Output', '${d.outputWidthPx} × ${d.outputHeightPx} px'),
        Wrap(
          children: [
            ActionButton(
              label: c.cameraTool ? 'Done' : 'Camera Tool',
              shortcut: '⇧C',
              onPressed: c.toggleCameraTool,
            ),
            ActionButton(
              label: 'Reset Crop',
              onPressed: base == d.sourceRect
                  ? null
                  : () => unawaited(c.resetCrop()),
            ),
          ],
        ),
        _hint(
          context,
          keys.isEmpty
              ? 'With the camera tool, drag in the picture to crop the whole '
                    'recording. Add a key (⌥K) to zoom and pan over time.'
              : 'With the camera tool, drag in the picture to change the key '
                    'at the playhead (or add one there).',
        ),
        _heading(context, 'Auto zoom'),
        Wrap(
          children: [
            ActionButton(
              label: autos == 0 ? 'Auto Zoom' : 'Regenerate',
              shortcut: 'Z',
              onPressed: () => unawaited(c.autoZoom()),
            ),
            ActionButton(
              label: 'Clear',
              shortcut: '⇧Z',
              onPressed: autos == 0 ? null : () => unawaited(c.clearAutoZoom()),
            ),
          ],
        ),
        _hint(
          context,
          'Zooms in on the clicks. The keys it makes are ordinary keys: drag '
          'them on the camera lane or delete them. Regenerating keeps the ones '
          'you changed.',
        ),
        Row(
          children: [
            Expanded(child: _heading(context, 'Keys (${keys.length})')),
            ActionButton(
              label: 'Add Key',
              shortcut: '⌥K',
              onPressed: () => unawaited(c.addCameraKey()),
            ),
          ],
        ),
        for (final k in keys)
          _CameraKeyRow(c: c, k: k, selected: identical(k, selected)),
      ],
    );
  }
}

class _CameraKeyRow extends StatelessWidget {
  const _CameraKeyRow({
    required this.c,
    required this.k,
    required this.selected,
  });

  final VideoEditorController c;
  final CameraKey k;
  final bool selected;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final zoom = c.document == null || k.rect.w == 0
        ? 1.0
        : c.document!.camera.base.w / k.rect.w;
    return Container(
      margin: const EdgeInsets.only(bottom: 2),
      decoration: BoxDecoration(
        color: selected ? colors.selection : null,
        borderRadius: BorderRadius.circular(controlRadius),
      ),
      child: Row(
        children: [
          Expanded(
            child: TextButton(
              onPressed: () {
                c.selectedCameraKey = k.tUs;
                unawaited(c.seekSource(k.tUs));
              },
              child: Align(
                alignment: Alignment.centerLeft,
                child: Text(
                  '${formatTimecode(k.tUs)}  ${_n(double.parse(zoom.toStringAsFixed(2)))}×'
                  '${k.auto ? '  auto' : ''}',
                  style: const TextStyle(fontSize: ShowOffFontSize.body),
                ),
              ),
            ),
          ),
          PopupMenuButton<Ease>(
            tooltip: 'Ease to the next key',
            initialValue: k.ease,
            onSelected: (e) => unawaited(c.setCameraKeyEase(k.tUs, e)),
            itemBuilder: (_) => [
              for (final e in Ease.values)
                PopupMenuItem(value: e, child: Text(easeLabel(e))),
            ],
            child: Text(
              easeLabel(k.ease),
              style: TextStyle(
                fontSize: ShowOffFontSize.caption,
                color: colors.accent,
              ),
            ),
          ),
          ShowOffTooltip(
            name: 'Delete key',
            shortcut: '⌫',
            child: IconButton(
              iconSize: 16,
              visualDensity: VisualDensity.compact,
              icon: Icon(ShowOffIcons.close, color: colors.secondary),
              onPressed: () => unawaited(c.removeCameraKey(k.tUs)),
            ),
          ),
        ],
      ),
    );
  }
}

class _CursorPage extends StatelessWidget {
  const _CursorPage({required this.c});

  final VideoEditorController c;

  @override
  Widget build(BuildContext context) {
    final s = c.state;
    final d = c.document;
    if (s == null || d == null) return const SizedBox.shrink();
    final cur = d.cursor;
    final available = s.cursorAvailable;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        _heading(context, 'Cursor'),
        if (c.isShow && d.angles.isNotEmpty)
          _hint(
            context,
            'These apply to every live angle, each drawn from its own '
            'cursor track: ${d.angles.map((a) => a.label).join(', ')}. '
            '${c.currentAngle?.live ?? false ? 'On show now: ${c.currentAngle!.label}.' : 'Slides and clips have no cursor.'}',
          ),
        if (!available)
          _hint(
            context,
            'Cursor effects are off for this recording: '
            '${s.cursorNote ?? 'it has no cursor track'}.',
          ),
        _Toggle(
          label: 'Show the cursor',
          value: cur.show,
          onChanged: available
              ? (v) => unawaited(c.setCursor(CursorCommand(show: v)))
              : null,
        ),
        _heading(context, 'Size'),
        _CursorSlider(
          value: cur.size,
          min: 0.5,
          max: 3,
          divisions: 25,
          label: (v) => '${_n(double.parse(v.toStringAsFixed(1)))}×',
          onDone: available
              ? (v) => unawaited(c.setCursor(CursorCommand(size: v)))
              : null,
        ),
        _heading(context, 'Smoothing'),
        _CursorSlider(
          value: cur.smoothing,
          min: 0,
          max: 1,
          divisions: 20,
          label: (v) => '${(v * 100).round()} %',
          onDone: available
              ? (v) => unawaited(c.setCursor(CursorCommand(smoothing: v)))
              : null,
        ),
        _heading(context, 'Hide when idle'),
        Segmented<int?>(
          segments: const [
            (null, 'Never', null),
            (1000, '1 s', null),
            (2000, '2 s', null),
            (5000, '5 s', null),
          ],
          selected: cur.hideIdleMs,
          onSelected: (v) {
            if (!available) return;
            unawaited(c.setCursor(CursorCommand(hideIdleMs: Change(v))));
          },
        ),
        const SizedBox(height: 6),
        _Toggle(
          label: 'Click rings',
          value: cur.clickRings,
          onChanged: available
              ? (v) => unawaited(c.setCursor(CursorCommand(clickRings: v)))
              : null,
        ),
        _Toggle(
          label: 'Click sound',
          value: cur.clickSound,
          onChanged: available
              ? (v) => unawaited(c.setCursor(CursorCommand(clickSound: v)))
              : null,
        ),
        _Toggle(
          label: 'Show keystrokes',
          value: cur.keystrokes,
          onChanged: available
              ? (v) => unawaited(c.setCursor(CursorCommand(keystrokes: v)))
              : null,
        ),
        _hint(
          context,
          'Keystrokes show only if keys were recorded (Settings, Recording).',
        ),
      ],
    );
  }
}

class _Toggle extends StatelessWidget {
  const _Toggle({required this.label, required this.value, this.onChanged});

  final String label;
  final bool value;
  final ValueChanged<bool>? onChanged;

  @override
  Widget build(BuildContext context) {
    return Row(
      children: [
        Expanded(
          child: Text(
            label,
            style: const TextStyle(fontSize: ShowOffFontSize.body),
          ),
        ),
        Switch(value: value, onChanged: onChanged),
      ],
    );
  }
}

class _CursorSlider extends StatefulWidget {
  const _CursorSlider({
    required this.value,
    required this.min,
    required this.max,
    required this.divisions,
    required this.label,
    required this.onDone,
  });

  final double value;
  final double min;
  final double max;
  final int divisions;
  final String Function(double) label;
  final ValueChanged<double>? onDone;

  @override
  State<_CursorSlider> createState() => _CursorSliderState();
}

class _CursorSliderState extends State<_CursorSlider> {
  double? _v;

  @override
  Widget build(BuildContext context) {
    final v = _v ?? widget.value.clamp(widget.min, widget.max);
    final done = widget.onDone;
    return Row(
      children: [
        Expanded(
          child: Slider(
            value: v,
            min: widget.min,
            max: widget.max,
            divisions: widget.divisions,
            onChanged: done == null ? null : (x) => setState(() => _v = x),
            onChangeEnd: done == null
                ? null
                : (x) {
                    setState(() => _v = null);
                    done(x);
                  },
          ),
        ),
        SizedBox(
          width: 44,
          child: Text(
            widget.label(v),
            style: const TextStyle(fontSize: ShowOffFontSize.caption),
          ),
        ),
      ],
    );
  }
}
