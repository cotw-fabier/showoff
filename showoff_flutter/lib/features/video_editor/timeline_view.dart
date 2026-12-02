import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

import '../../ui/theme.dart';
import 'timeline_layout.dart';
import 'timeline_model.dart';
import 'timeline_painter.dart';
import 'video_editor_controller.dart';

/// The timeline: ruler, rows, filmstrip, and the pointer handling that
/// seeks, selects, trims, moves and retimes.
class TimelineView extends StatefulWidget {
  /// Creates the timeline over [c].
  const TimelineView({super.key, required this.c, required this.focus});

  /// The editor.
  final VideoEditorController c;

  /// Given the keys back after a click.
  final FocusNode focus;

  /// The timeline's area.
  static const areaKey = ValueKey('video timeline');

  @override
  State<TimelineView> createState() => _TimelineViewState();
}

class _TimelineViewState extends State<TimelineView> {
  MouseCursor _cursor = MouseCursor.defer;
  double _pinch = 1;

  VideoEditorController get c => widget.c;

  void _hover(TimelineLayout layout, Offset p) {
    final hit = layout.hitAt(p);
    final cursor = switch (hit) {
      CutHit() ||
      ClipHit(part: SpanPart.start || SpanPart.end) ||
      AnnotHit(
        part: SpanPart.start || SpanPart.end,
        keyUs: null,
      ) => SystemMouseCursors.resizeLeftRight,
      ClipHit() || AnnotHit() || CameraKeyHit() => SystemMouseCursors.grab,
      HeaderHit(mute: true) || MarkerHit() => SystemMouseCursors.click,
      _ => MouseCursor.defer,
    };
    if (cursor != _cursor) setState(() => _cursor = cursor);
  }

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    return LayoutBuilder(
      builder: (context, constraints) {
        c.setTimelineWidth(constraints.maxWidth);
        final layout = c.timelineLayout();
        if (layout == null) return ColoredBox(color: colors.well);
        final keys = HardwareKeyboard.instance;
        final body = Listener(
          key: TimelineView.areaKey,
          behavior: HitTestBehavior.opaque,
          onPointerDown: (e) {
            if (e.buttons != kPrimaryButton) return;
            widget.focus.requestFocus();
            c.timelineDown(
              e.localPosition,
              alt: keys.isAltPressed,
              shift: keys.isShiftPressed,
            );
          },
          onPointerMove: (e) => c.timelineMove(e.localPosition),
          onPointerUp: (_) => c.timelineUp(),
          onPointerCancel: (_) => c.timelineUp(),
          onPointerHover: (e) => _hover(layout, e.localPosition),
          onPointerSignal: (e) {
            if (e is PointerScrollEvent) {
              if (keys.isMetaPressed) {
                c.zoomTimeline(
                  e.scrollDelta.dy < 0 ? 1.15 : 1 / 1.15,
                  focusX: e.localPosition.dx,
                );
              } else {
                final d = e.scrollDelta.dx != 0
                    ? e.scrollDelta.dx
                    : e.scrollDelta.dy;
                c.scrollTimeline(d);
              }
            } else if (e is PointerScaleEvent) {
              c.zoomTimeline(e.scale, focusX: e.localPosition.dx);
            }
          },
          onPointerPanZoomStart: (_) => _pinch = 1,
          onPointerPanZoomUpdate: (e) {
            if (e.scale != _pinch) {
              c.zoomTimeline(e.scale / _pinch, focusX: e.localPosition.dx);
              _pinch = e.scale;
            }
            if (e.panDelta.dx != 0) c.scrollTimeline(-e.panDelta.dx);
          },
          child: MouseRegion(
            cursor: _cursor,
            child: ClipRect(
              child: Stack(
                children: [
                  Positioned.fill(child: ColoredBox(color: colors.well)),
                  ..._filmstrip(layout),
                  Positioned.fill(
                    child: CustomPaint(
                      painter: TimelinePainter(
                        layout: layout,
                        colors: colors,
                        playheadUs: c.playheadUs,
                        selection: TimelineSelection(
                          clips: c.selectedClips,
                          annot: c.selectedAnnot,
                          cameraKeyUs: c.selectedCameraKey,
                          annotKeyUs: c.selectedAnnotKey,
                        ),
                        peaks: c.peaks,
                        ghost: c.ghost,
                        filmstrip: c.filmstrip.isNotEmpty,
                        rangeInUs: c.rangeInUs,
                        rangeOutUs: c.rangeOutUs,
                        take: c.takeSpan,
                        clipLabel: c.clipLabel,
                        angleColor: c.clipTint,
                        angleNumber: c.clipAngleNumber,
                        activeCutUs: c.activeCutUs,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        );
        return SizedBox(
          height: math.max(layout.height + 6, 120),
          child: Semantics(
            label:
                'Timeline, ${formatTimecode(c.durationUs)} long, playhead at '
                '${formatTimecode(c.playheadUs)}',
            child: body,
          ),
        );
      },
    );
  }

  /// Frames of the filmstrip tiled along the primary clips of the video
  /// row: each tile shows the frame nearest its middle.
  List<Widget> _filmstrip(TimelineLayout layout) {
    final frames = c.filmstrip;
    final row = layout.row(RowKind.video);
    final d = c.document;
    if (frames.isEmpty || row == null || d == null) return const [];
    final (w, h) = d.sourceSize;
    final tileH = row.height - 4;
    final tileW = math.max(16.0, tileH * (h == 0 ? 16 / 9 : w / h));
    final tiles = <Widget>[];
    for (final clip in row.track?.clips ?? const <VideoClip>[]) {
      final r = layout.clipRect(row, clip);
      final left = math.max(r.left, TimelineLayout.header);
      final right = math.min(r.right, layout.width);
      if (right <= left) continue;
      for (var x = r.left; x < right; x += tileW) {
        if (x + tileW < left) continue;
        final t = layout.tAt(x + tileW / 2);
        FilmstripFrame? best;
        for (final f in frames) {
          if (best == null || (f.tUs - t).abs() < (best.tUs - t).abs()) {
            best = f;
          }
        }
        if (best == null) continue;
        final tileLeft = x, tileRight = math.min(x + tileW, r.right);
        tiles.add(
          Positioned(
            left: tileLeft,
            top: r.top,
            width: tileRight - tileLeft,
            height: r.height,
            child: ClipRect(
              child: Image.file(
                File(best.path),
                fit: BoxFit.cover,
                alignment: Alignment.centerLeft,
                gaplessPlayback: true,
                excludeFromSemantics: true,
                filterQuality: FilterQuality.low,
                errorBuilder: (_, _, _) => const SizedBox.shrink(),
              ),
            ),
          ),
        );
      }
    }
    return [
      Positioned.fill(
        child: ClipRect(
          clipper: _LanesClipper(),
          child: Stack(children: tiles),
        ),
      ),
    ];
  }
}

class _LanesClipper extends CustomClipper<Rect> {
  @override
  Rect getClip(Size size) =>
      Rect.fromLTRB(TimelineLayout.header, 0, size.width, size.height);

  @override
  bool shouldReclip(_LanesClipper old) => false;
}
