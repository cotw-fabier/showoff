# ShowOff logo sources

An open hand, palm up, presenting a butterfly. Original drawing in simple
shapes (see `DESIGN.md`, "Logo").

| File | What it is |
|---|---|
| `mark.src.svg` | The mark, drawn with strokes and white "cut" strokes so it stays editable. Only looks right on white. |
| `app-icon.src.svg` | The app icon frame: 1024 canvas, 824 superellipse body, shadow, and an empty `mark-slot` group. |
| `app-icon.svg` | Generated: the frame with the mark in it (hand in `#E5E5EA`). Kept for reference. |
| `build.py` | Regenerates every export below. |

Exports written by `build.py`:

- `showoff_flutter/assets/brand/mark.svg`: the mark, 256 box, absolute
  `M`/`L`/`C`/`Z` paths with plain `fill` attributes only. Hand `#8E8E93`.
- `showoff_flutter/assets/brand/butterfly.svg`: the butterfly alone,
  upright, centred, same constraints.
- `showoff_flutter/macos/Runner/Assets.xcassets/AppIcon.appiconset/app_icon_{16,32,64,128,256,512,1024}.png`
  (the names `Contents.json` already lists).
- `showoff_flutter/macos/Runner/Assets.xcassets/StatusMark.imageset/`:
  `status_mark.pdf` (black butterfly, 18 pt tall, vector) and its
  `Contents.json` (template rendering, preserves vector data).

## Run

From the repo root:

```sh
python3 design/logo/build.py
```

Needs Python 3 (standard library only) and the Inkscape 1.x command line
(`inkscape` on PATH, or `/Applications/Inkscape.app`). Inkscape converts the
strokes to outlines, does the boolean cuts and renders the PNGs and the PDF;
the script then bakes transforms and rewrites paths so the brand SVGs work
in a minimal renderer. It takes a few seconds and only writes the files
listed above.

## Editing

- Colours are fixed: hand `#8E8E93`, wings `#F5C542` (butterfly-yellow), body
  and antennae `#C8901A`. The build asserts nothing else appears in the mark.
- Keep the ids in `mark.src.svg`; `build.py` refers to them (`finger1..3`,
  `cut2`, `cut3a`, `cut3b`, `palm`, `thumb`, `butterfly`, `antennae`).
- If the mark's drawn area moves, update the `mark-slot` transform in
  `app-icon.src.svg` so it stays centred.
- Check the result at 16, 32, 128 and 512 px on light and dark before
  committing.
