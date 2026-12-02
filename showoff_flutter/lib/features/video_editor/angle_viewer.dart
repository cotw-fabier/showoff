import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../ui/controls.dart';
import '../../ui/icons.dart';
import '../../ui/theme.dart';

/// One choice in the angle viewer: a live angle (a tile of the grid
/// texture) or a slide or clip scene of the plan (a chip beside it).
@immutable
class AngleTile {
  /// Creates the tile.
  const AngleTile({
    required this.label,
    this.angle,
    this.scene,
    this.key,
    this.rect,
    this.kind,
  });

  /// Its name (the scene's label, or the angle's).
  final String label;

  /// The live angle it switches to, if it is one.
  final String? angle;

  /// The plan scene it switches to (a slide or clip; or the first scene of
  /// a live angle).
  final String? scene;

  /// Its number key, 1 to 9.
  final int? key;

  /// Where it is in the grid texture, texture pixels (live angles).
  final Rect? rect;

  /// The scene's kind as the plan says (`slide`, `clip`, `display`, …).
  final String? kind;

  /// Whether it is a live source (shown in the grid).
  bool get live => angle != null;

  /// Whether [other] is the same choice.
  bool same(AngleTile? other) =>
      other != null &&
      (angle != null ? angle == other.angle : scene == other.scene);
}

/// The colour a tile is marked with on the program track and in the
/// viewer: one per angle, a muted one for slides and clips.
Color angleTint(int index, {bool live = true}) {
  const tints = ShowOffTimeline.angles;
  if (!live) return ShowOffTimeline.angleOffline;
  return tints[index % tints.length];
}

/// Every live angle at the playhead (the core's grid texture) with labels,
/// keys and the angle on show lit, plus the slide and clip scenes as chips.
/// A click switches (paused) or cuts (playing), as a digit does.
class AngleViewer extends StatelessWidget {
  /// Creates the viewer.
  const AngleViewer({
    super.key,
    required this.tiles,
    required this.current,
    required this.onPick,
    required this.playing,
    this.texture,
    this.textureSize,
    this.problem,
    this.height = 150,
  });

  /// The choices, live ones first.
  final List<AngleTile> tiles;

  /// The one on show at the playhead.
  final AngleTile? current;

  /// A tile was clicked.
  final ValueChanged<AngleTile> onPick;

  /// Whether the editor is playing (a click cuts rather than switches).
  final bool playing;

  /// The grid texture, if attached.
  final int? texture;

  /// The grid texture's size, pixels.
  final Size? textureSize;

  /// Why there is no grid picture, if there is none.
  final String? problem;

  /// The viewer's height.
  final double height;

  /// The viewer.
  static const viewerKey = ValueKey('angle viewer');

  /// The key of [tile]'s hit area.
  static ValueKey<String> tileKey(AngleTile tile) =>
      ValueKey('angle ${tile.angle ?? 'scene ${tile.scene}'}');

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final live = [
      for (final t in tiles)
        if (t.live) t,
    ];
    final scenes = [
      for (final t in tiles)
        if (!t.live) t,
    ];
    return Container(
      key: viewerKey,
      height: height,
      color: colors.bar,
      padding: const EdgeInsets.fromLTRB(8, 6, 8, 6),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            width: 92,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Angles',
                  style: ShowOffType.body.copyWith(
                    color: colors.text,
                    fontWeight: FontWeight.w600,
                  ),
                ),
                const SizedBox(height: ShowOffSpace.xs),
                const Keycap('1–9'),
                const SizedBox(height: ShowOffSpace.xs),
                Text(
                  playing
                      ? 'or a click cuts here'
                      : 'or a click switches the clip at the playhead',
                  style: ShowOffType.caption.copyWith(color: colors.secondary),
                ),
              ],
            ),
          ),
          if (live.isNotEmpty)
            Expanded(
              child: LayoutBuilder(
                builder: (context, box) =>
                    _grid(context, colors, live, box.biggest),
              ),
            ),
          if (live.isEmpty)
            Expanded(
              child: Center(
                child: Text(
                  'This show has no live sources.',
                  style: TextStyle(
                    fontSize: ShowOffFontSize.caption,
                    color: colors.secondary,
                  ),
                ),
              ),
            ),
          if (scenes.isNotEmpty) ...[
            const SizedBox(width: 8),
            SizedBox(
              width: 168,
              child: SingleChildScrollView(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    for (final s in scenes)
                      _SceneChip(
                        key: tileKey(s),
                        tile: s,
                        lit: s.same(current),
                        onTap: () => onPick(s),
                      ),
                  ],
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }

  /// The grid: the texture fitted into [space] with a tile over each
  /// angle's rectangle. Without a texture (or rectangles) the tiles are laid
  /// out here in the same order.
  Widget _grid(
    BuildContext context,
    ShowOffColors colors,
    List<AngleTile> live,
    Size space,
  ) {
    final tex = textureSize;
    final haveRects =
        tex != null &&
        tex.width > 0 &&
        tex.height > 0 &&
        live.every((t) => t.rect != null);
    final Size picture;
    final List<Rect> rects;
    if (haveRects) {
      final k = math.min(space.width / tex.width, space.height / tex.height);
      picture = Size(tex.width * k, tex.height * k);
      rects = [
        for (final t in live)
          Rect.fromLTRB(
            t.rect!.left * k,
            t.rect!.top * k,
            t.rect!.right * k,
            t.rect!.bottom * k,
          ),
      ];
    } else {
      final cols = live.length <= 1
          ? 1
          : live.length <= 4
          ? math.min(live.length, 4)
          : 3;
      final rowsN = (live.length / cols).ceil();
      final cellH = space.height / rowsN;
      final cellW = math.min(space.width / cols, cellH * 16 / 9);
      picture = Size(cellW * cols, cellH * rowsN);
      rects = [
        for (var i = 0; i < live.length; i++)
          Rect.fromLTWH(
            (i % cols) * cellW,
            (i ~/ cols) * cellH,
            cellW,
            cellH,
          ).deflate(1.5),
      ];
    }
    return Align(
      alignment: Alignment.centerLeft,
      child: SizedBox.fromSize(
        size: picture,
        child: Stack(
          children: [
            Positioned.fill(child: ColoredBox(color: colors.well)),
            if (texture != null && haveRects)
              Positioned.fill(
                child: Texture(
                  textureId: texture!,
                  filterQuality: FilterQuality.low,
                ),
              ),
            for (final (i, t) in live.indexed)
              Positioned.fromRect(
                rect: rects[i],
                child: _AngleTileView(
                  key: tileKey(t),
                  tile: t,
                  index: i,
                  lit: t.same(current),
                  picture: texture != null && haveRects,
                  onTap: () => onPick(t),
                ),
              ),
            if (problem != null)
              Positioned(
                left: 4,
                right: 4,
                bottom: 4,
                child: Text(
                  problem!,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(
                    fontSize: ShowOffFontSize.micro,
                    color: colors.secondary,
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _AngleTileView extends StatelessWidget {
  const _AngleTileView({
    super.key,
    required this.tile,
    required this.index,
    required this.lit,
    required this.picture,
    required this.onTap,
  });

  final AngleTile tile;
  final int index;
  final bool lit;
  final bool picture;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final tint = angleTint(index);
    final keyText = tile.key == null ? '' : ', key ${tile.key}';
    return Semantics(
      button: true,
      selected: lit,
      label: 'Angle ${tile.label}$keyText',
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        child: Listener(
          behavior: HitTestBehavior.opaque,
          onPointerDown: (e) {
            if (e.buttons == kPrimaryButton) onTap();
          },
          child: Container(
            decoration: BoxDecoration(
              color: picture ? null : tint.withValues(alpha: 0.35),
              border: Border.all(
                color: lit ? colors.accent : tint,
                width: lit ? 2 : 1,
              ),
            ),
            child: ExcludeSemantics(
              child: Stack(
                children: [
                  if (tile.key != null)
                    Positioned(left: 4, top: 4, child: _keycap('${tile.key}')),
                  // The label sits on the float backing, never straight on
                  // the picture (No Bare Pixels).
                  Positioned(
                    left: 4,
                    bottom: 4,
                    right: 4,
                    child: Align(
                      alignment: Alignment.bottomLeft,
                      child: Container(
                        padding: const EdgeInsets.symmetric(
                          horizontal: ShowOffSpace.xs,
                          vertical: 1,
                        ),
                        decoration: BoxDecoration(
                          color: colors.floatBg,
                          borderRadius: BorderRadius.circular(ShowOffRadius.xs),
                          border: Border.all(color: colors.floatBorder),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Container(
                              width: 8,
                              height: 8,
                              decoration: BoxDecoration(
                                color: tint,
                                borderRadius: BorderRadius.circular(
                                  ShowOffRadius.xs,
                                ),
                              ),
                            ),
                            const SizedBox(width: ShowOffSpace.xs),
                            Flexible(
                              child: Text(
                                tile.label,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: ShowOffType.caption.copyWith(
                                  color: colors.floatText,
                                  fontWeight: lit
                                      ? FontWeight.w600
                                      : FontWeight.w400,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

Widget _keycap(String text) => Container(
  padding: const EdgeInsets.symmetric(horizontal: 5, vertical: 1),
  decoration: BoxDecoration(
    color: ShowOffPalette.floatBg,
    borderRadius: BorderRadius.circular(ShowOffRadius.xs),
    border: Border.all(color: ShowOffPalette.floatBorder),
  ),
  child: Text(
    text,
    style: ShowOffType.micro.copyWith(color: ShowOffPalette.floatText),
  ),
);

class _SceneChip extends StatelessWidget {
  const _SceneChip({
    super.key,
    required this.tile,
    required this.lit,
    required this.onTap,
  });

  final AngleTile tile;
  final bool lit;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final colors = context.colors;
    final keyText = tile.key == null ? '' : ', key ${tile.key}';
    return Padding(
      padding: const EdgeInsets.only(bottom: 3),
      child: Semantics(
        button: true,
        selected: lit,
        label:
            '${tile.kind == 'clip' ? 'Clip' : 'Slide'} ${tile.label}$keyText',
        child: MouseRegion(
          cursor: SystemMouseCursors.click,
          child: Listener(
            behavior: HitTestBehavior.opaque,
            onPointerDown: (e) {
              if (e.buttons == kPrimaryButton) onTap();
            },
            child: Container(
              height: 24,
              padding: const EdgeInsets.symmetric(horizontal: 6),
              decoration: BoxDecoration(
                color: lit ? colors.selection : colors.surface,
                borderRadius: BorderRadius.circular(ShowOffRadius.sm),
                border: Border.all(color: lit ? colors.accent : colors.border),
              ),
              child: ExcludeSemantics(
                child: Row(
                  children: [
                    Icon(
                      tile.kind == 'clip'
                          ? ShowOffIcons.clip
                          : ShowOffIcons.image,
                      size: 13,
                      color: colors.secondary,
                    ),
                    const SizedBox(width: 4),
                    Expanded(
                      child: Text(
                        tile.label,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(
                          fontSize: ShowOffFontSize.caption,
                          color: colors.text,
                        ),
                      ),
                    ),
                    if (tile.key != null) _keycap('${tile.key}'),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}
