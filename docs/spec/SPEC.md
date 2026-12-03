# ShowOff: product and architecture spec

Status: DRAFT 0.8, 2026-12-01. Not yet approved. Revised after M0 to M6;
items marked **[M0]** to **[M6]** were measured or decided there, with
evidence in `docs/notes/M0.md` to `docs/notes/M6.md`.

## 1. What ShowOff is

A fast, keyboard-first screenshot and screen recording app with a built-in
editor. Open source under **MIT OR Apache-2.0**. macOS first.

The gap it fills: paid tools are polished but closed, and the open-source ones
are either capture-only or awkward to use. ShowOff joins a native capture path
to an existing open-source NLE engine and puts a small, quick UI on top.

### Principles

1. **Speed is the feature.** Every capture starts from a hotkey and reaches the
   clipboard or a file without opening a main window.
2. **Keyboard first.** Every action has a shortcut; every shortcut is
   rebindable; overlays show their keys.
3. **Simple surface, NLE underneath.** The UI exposes a small slice. The
   project model is a full multi-track timeline from day one.
4. **One model for everything.** A screenshot, a recording, a narrated deck and
   a live show are all the same project type.
5. **Permissive only.** ShowOff's own code is MIT OR Apache-2.0. No GPL, AGPL
   or source-available code is linked or copied. MPL-2.0 dependencies may be
   linked unmodified. See section 9.

### Out of scope for v1 (roadmap, section 11)

Webcam, upload and share links, plugins, virtual camera or streaming into
Zoom/Meet, instant no-render share, browser tab and website capture, game
capture, Linux, Windows, iOS, Android.

## 2. Features

### 2.1 Capture

| Target | Screenshot | Video |
|---|---|---|
| Whole display (any display) | v1 | v1 |
| Region (drag, with pixel readout and magnifier) | v1 | v1 |
| Window (hover to highlight, click to snap) | v1 | v1 |
| Last region again | v1 | v1 |
| UI element under cursor (Accessibility, opt-in) | v1 stretch | no |
| Scrolling capture, tab, website, game | roadmap | roadmap |

- ShowOff's own overlays, HUD and windows are always excluded from capture.
- Video records at native resolution, **without the system cursor**. Cursor
  position, cursor image changes, clicks and key presses are written to a
  separate **input track** (section 5.3) and drawn at render time.
- Recording controls: start, stop, pause, resume, restart, discard, drop a
  marker. All by hotkey and from the HUD.
- Countdown is optional and off by default (3, 5 or 10 s:
  `record_countdown_s`). A screenshot can wait too (`still_delay_s`: 0, 3, 5
  or 10 s; the overlay counts down, the core only stores it).
- The pointer: a recording's edit draws it unless the recording was made
  with it off (`record_cursor`, default on, or `record.start {cursor}`);
  the position is kept either way, so the editor can turn it back on. A
  screenshot contains the system pointer only when asked (`still_cursor`,
  default off, or `capture.take {cursor}`).
- Into the editor: `open_editor_after_still` and
  `open_editor_after_recording` (both off), or `edit` on `capture.take` /
  `record.start` for one capture. The core then sends `ui.requested
  editor.open {id}` right after `capture.finished` / `record.finished`,
  which carry `opened_editor: true` so no thumbnail is shown.
- Before a recording, `record.meter {on}` opens the chosen microphone
  (nothing kept) and sends its level as `record.levels`, for the armed
  capture bar. It closes at `record.start`, on `{on: false}`, or 60 s after
  the last ask; without the Microphone permission it is refused
  (`permission_denied`) and opens nothing **[wave 20261202082141]**.
- Text from a capture, read on the device by the operating system's engine
  (macOS: Vision, accurate, automatic language, language correction; other
  platforms answer `unsupported` until their ports) through `showoff-ocr`.
  Nothing is sent anywhere, no model is shipped, recognised text is never
  logged. `capture.text` (op 43) reads a fresh capture that is not kept
  (`{target}`: no library item, no file, no capture event) or a library
  still (`{id}`), and with `copy` (default true) puts the text on the
  clipboard when some is found; it replies `{text, lines: [{text, box,
  confidence}], copied}`, `box` in fractions of the picture from the top
  left, lines top to bottom then left to right. On a screenshot,
  `copy_text` (`capture.take`, else `still_copy_text`, default off) puts the
  text on the clipboard in place of the picture; with none found the usual
  clipboard setting applies. `capture.finished.text_lines` is the number of
  lines copied (0: none found), absent when text was not asked for or could
  not be read **[wave 20261203081857]**.

### 2.2 Audio

- Microphone and system audio, each on its own track, never pre-mixed.
- Input device switching before and during recording. A device change mid-take
  continues the same track.
- v1 commits to two tracks: one mic, one system audio. A separate track per
  app is a stretch goal (ScreenCaptureKit supports it).
- No virtual audio driver is required.
- **Voiceover after the fact:** record narration against the timeline in the
  editor, with punch-in.

### 2.3 Presentation modes

All three are the same project with different amounts decided in advance.

1. **Narrate a storyboard (M4).** Arrange screenshots and clips (captured,
   or imported from disk: images and videos) as slides,
   then record one live pass of narration and annotation over them. Advancing
   is by key. The result is an editable timeline, not a flat video.
2. **Live show (M5).** Arrange scenes ahead of time (slides, clips, a live
   display or window). During recording, hotkeys bring scenes in and out. Each
   switch is recorded as an edit on the timeline, and every live source is
   recorded in full on its own track so the cut can be changed afterwards.
3. **Plain recording with voiceover later (M2 + M4).**

### 2.4 Annotation and screencast effects

One annotation model for stills and video (section 5.4). On a screenshot the
objects are static. On video each has an in point, an out point and
keyframeable properties.

- Arrow, line, rectangle, ellipse, freehand, text, callout.
- **Step counter:** numbered badges that auto-increment and renumber on delete.
- Highlight, spotlight (dim everything else), blur and pixelate for redaction.
- **Live annotation [M6]:** the same tools drawn straight over the screen,
  with or without a recording (for example while screen sharing): `⌃⌥A`
  toggles drawing and click-through, strokes can fade by themselves,
  `⌃⌥C` clears, and a laser pointer, a pointer spotlight and a zoom lens
  run in either mode. Drawings begun over a window follow it. While a
  recording or show runs, strokes, laser trails and the spotlight's path
  are kept as editable annotations on the recorded media.
- **Crop** to reduce the output size. On video, crop is keyframeable.
- **Cursor effects:** size, smoothing, hide when idle, click rings, click
  sounds, optional keystroke display.
- **Auto zoom:** zoom-and-follow keyframes generated from the click track.
  They are ordinary keyframes the user can move, retime or delete.
- Background padding, rounded corners and shadow for framed exports.

### 2.5 Editor

Simple by default: a single visible video lane, an annotation lane, audio
lanes, trim handles, split, ripple delete, speed change, undo history. An
"advanced" toggle reveals the full track list. Nothing in the simple view is a
different data model from the advanced one.

### 2.6 Library

Every capture lands in a persistent library with its editable project.

- Browsable grid with search, filter by kind, and quick actions (copy, reveal,
  re-edit, delete).
- Retention setting (keep forever, or prune unedited captures after N days).
- **OS integration:** exports go to a normal user-visible folder, so Finder,
  Spotlight and Quick Look work with no extra code. "Add to Photos" is an
  export destination (PhotoKit). The library itself is not stored inside the
  Photos library.

### 2.7 Sharing

- Copy image or video file to the clipboard.
- Export: PNG, JPEG, WebP; MP4 (H.264, HEVC), GIF, animated WebP; audio-only.
- Drag out of the post-capture thumbnail or the library straight into another
  app.
- Destinations sit behind a trait (section 5.6). v1 ships clipboard, file and
  Photos.

## 3. Platform

- **macOS 26 minimum.** macOS 27 features (`SCClipBufferingOutput`,
  `SCRecordingEditor`) are runtime-gated when adopted.
- Apple Silicon is the tuning target. Intel isn't a distribution target.
- Bundle identifier: `app.fabier.showoff`.
- Distributed as a signed, notarised `.app` outside the App Store. Screen
  Recording permission requires a signed bundle to behave reliably.
- Permissions requested lazily, each with a plain explanation: Screen
  Recording (first capture), Microphone (first mic use), Input Monitoring
  (clicks, scroll and keys in the input track), Accessibility (element
  snapping only), Photos (first Add to Photos). Cursor position and cursor
  image need no permission **[M0]**.
- Grants belong to the signed bundle. A development binary run from a
  terminal uses the terminal's grants and says nothing about the app's first
  run.

## 4. Architecture

Same shape as labyrinth: a Rust core behind a thin, non-blocking C ABI, built
as a Dart native asset, with an API / fake / real package split on the Dart
side.

```
+--------------------------------------------------------------------+
|  ShowOff.app (one process)                                         |
|                                                                    |
|  Flutter (master channel, multi-window)      Swift / AppKit        |
|    library, editor, settings windows           status item (tray)  |
|    widgets -> providers -> CoreApi              capture overlays   |
|        |                 ^                      recording HUD      |
|        | so_call(op)     | events, native port       |             |
|        v                 |                           | C ABI       |
|  +------------------------------------------------------------+    |
|  |  showoff-ffi   (C ABI, handle registry, catch_unwind)      |    |
|  +------------------------------------------------------------+    |
|  |  showoff-api   (op dispatch, CoreBackend trait)            |    |
|  +------------------------------------------------------------+    |
|  |  showoff-core  (sessions, library, jobs, event bus)        |    |
|  |    capture   record   input   annot   craft   dest         |    |
|  +------------------------------------------------------------+    |
|        |            |                       |                      |
|  ScreenCaptureKit  VideoToolbox /      FilmCraft engine            |
|  Core Audio        AVAssetWriter       (wgpu compositor, export)   |
+--------------------------------------------------------------------+
```

### 4.1 Boundaries

1. **FFI is non-blocking both ways.** A call enqueues and returns; results and
   events come back on a Dart native port. No `block_on` in `showoff-ffi`.
2. **Pixels never cross as bytes.** Preview frames reach Flutter as
   IOSurface-backed external textures **[M0]**. Thumbnails are file paths.
   The contract: the core renders into a pooled BGRA IOSurface (three,
   rotated) on its own worker thread and hands the surface to a Swift
   `FlutterTexture` by a C call; a `Texture` widget shows it in any window.
   Decoded video is still uploaded to the GPU from CPU planes inside the
   engine; only the output side is copy-free.
3. **Swift talks to the same core as Dart**, through the same C ABI. Swift
   holds no state of its own beyond view state. Overlays never go through
   Dart, so a capture works with no Flutter window open.
4. **Capture is not allowed to depend on the editor.** The capture and record
   crates do not link the FilmCraft engine. A recording is safe on disk before
   any editing code loads.

### 4.2 Rust workspace (`rust/crates/`)

| Crate | Owns |
|---|---|
| `showoff-types` | Ids, DTOs, errors, the op and event tables |
| `showoff-capture` | `CaptureBackend` trait; shareable content, window geometry, stills, frame streams. macOS backend on the `screencapturekit` crate |
| `showoff-audio` | Device enumeration, switching, levels; mic and system audio sources |
| `showoff-record` | `RecordingSink` trait; hardware encode and fragmented-MP4 writing; pause, resume, crash recovery |
| `showoff-input` | Cursor, click and key capture; the input track format |
| `showoff-annot` | The annotation model, step numbering, and lowering to engine graphics |
| `showoff-fx` | Auto zoom, cursor smoothing and click effects: input track in, keyframes out |
| `showoff-craft` | The only crate that imports FilmCraft / craft-libs. Adapter over the engine: project build, command dispatch, preview, export |
| `showoff-library` | Capture bundles on disk, the SQLite index, thumbnails, retention |
| `showoff-dest` | `Destination` trait; clipboard, file, Photos |
| `showoff-hotkey` | Global shortcut registration (`global-hotkey` crate) |
| `showoff-ocr` | `TextRecognizer` trait: an image in, lines of text out (text, normalised box, confidence). macOS backend on Vision; a stub answering `unsupported` elsewhere |
| `showoff-core` | Sessions, jobs, the event bus; wires the above together |
| `showoff-api` | Transport-neutral op dispatcher and `CoreBackend` trait |
| `showoff-ffi` | The C ABI. No logic |
| `showoff-cli` | Headless front-end for tests and scripting |

Rules carried over from labyrinth: no `unwrap`/`expect` on fallible library
paths; every FFI entry point wraps in `catch_unwind`; one global tokio
runtime; all dependencies declared once in `[workspace.dependencies]`.
`unsafe` is permitted only in `showoff-capture`, `showoff-record`,
`showoff-audio`, `showoff-input` and `showoff-ffi`, and in one module each of
`showoff-dest` (pasteboard, ImageIO), `showoff-craft` (IOSurface import) and
`showoff-ocr` (`src/mac.rs`, Vision and CoreGraphics).

### 4.3 Dart side

```
showoff_flutter/              the app (macos runner holds the Swift code)
packages/showoff_core_api/    CoreApi interface and DTOs
packages/showoff_core_fake/   in-memory fake for widget tests and UI work
packages/showoff_core/        real core: hook/build.dart builds showoff-ffi
                              via native_toolchain_rust
```

- **Flutter is pinned to a master-channel commit**, recorded in the repo and
  bumped deliberately in its own wave. First-party multi-window is master-only
  and its API is still `@internal` and being renamed.
- **All windowing calls live in one wrapper** (`lib/app/window/`). Nothing
  else imports the internal windowing library, so an upstream rename is a
  one-file change. Upstream has no show, hide, position or level, so the
  wrapper also owns those, through the `NSWindow` handle the controller
  exposes **[M0]**.
- The runner has no window of its own: a bare `FlutterEngine` in the app
  delegate, `LSUIElement`, and every window created from Dart. No window open
  is a normal state. The Dock icon shows only while a window is open
  **[M0]**.
- Flutter owns the library, editor and settings windows. As upstream gains
  overlay properties (borderless, transparent, floating, click-through), the
  HUD and then the overlays may move from Swift to Flutter; the wrapper is
  where that switch happens.

### 4.4 Swift side (in the macOS runner)

- **Status item** with menu: capture actions, recent captures, open library.
  The app runs as an agent (no Dock icon) until a Flutter window is open.
- **Overlay panels:** one borderless, non-activating `NSPanel` per display,
  created at launch, kept ordered out (not transparent: a transparent panel
  keeps key status and swallows the keyboard) and prewarmed once. Level is
  set after `isFloatingPanel`, which otherwise resets it. Region drawing is
  plain AppKit / Core Animation. Cold creation misses the budget on the first
  press **[M0]**.
- The overlay never takes key status, so the window being captured keeps
  drawing as active. While it is up, its keys and the rest of the plain
  keyboard are registered as temporary global hotkeys through the core and
  released on close **[M1]**. Two limits: a key typed in the few milliseconds
  before registration completes reaches the app underneath, and the pointer
  stays an arrow over other apps (changing it from a background app needs a
  private API, which we do not use); the overlay draws its own crosshair.
- The overlay is live, not frozen: the still is taken when the selection is
  confirmed, and the core's content filter keeps the overlay out of it. The
  magnifier reads a snapshot taken when the overlay opens.
- **Recording HUD:** floating non-activating panel, SwiftUI content, movable
  by its background. Nothing is held as a hotkey while a recording runs:
  pressing the primary shortcut puts the HUD in a key mode that takes the
  plain keyboard for 3 s or until one key (`S`/`Return` stop, `P` pause,
  `M` marker, `R` restart, `⌫` twice discard, `A` mic, `Esc`). Direct
  shortcuts for stop, pause and marker are registered only while recording
  **[M2]**. A recorded region is outlined by a frame outside it.
- **Live annotation overlay [M6]:** a second set of panels, one per
  display, below the capture overlay. Click-through by toggling
  `ignoresMouseEvents`; left readable to screen sharing apps (ShowOff's own
  recordings exclude it, as all its windows). The core owns the live
  document and sends each object as a display list of primitives in global
  points (section 5.4); Swift paints them with Core Animation, drawing the
  stroke under the pointer itself until the core's primitives arrive. A
  window's drawings are one layer group moved and clipped by the window's
  geometry. The panel takes key status only while a text or callout is
  typed into. The zoom lens shows a live `SCStream` of the display under
  the pointer through the surface presenter.
- **Post-capture thumbnail:** corner preview with drag-out, click to edit,
  keys for copy / save / discard.

## 5. Core design

### 5.1 Capture

`CaptureBackend` exposes: list displays and windows with geometry and z-order,
take a still of a target, open a frame stream on a target. The macOS backend
uses ScreenCaptureKit throughout, excludes ShowOff's own windows by content
filter **[M0]**, and sets `excludesCurrentProcessAudio`.

Window snapping uses `SCShareableContent` plus `CGWindowListCopyWindowInfo`
for ordering. Element snapping uses the Accessibility API and is off until the
user grants it.

### 5.2 Recording

- Video: hardware HEVC (H.264 selectable) from IOSurface sample buffers, no
  CPU copy. `SCStream` feeds our own `AVAssetWriter` (`.mp4`,
  `movieFragmentInterval` 1 s, `initialMovieFragmentInterval` 0.25 s)
  **[M0]**. `SCRecordingOutput` is not used for the master: one audio track,
  no fragments, no pause.
- The file is fragmented only while recording; finishing consolidates it to
  a plain MP4. A crash loses the open fragment, measured at up to 1.06 s, and
  nothing before the first 0.25 s. Recovery trims to the last decodable
  sample, because a cut fragment still reports its full duration.
- Starting has a timeout and one retry: ScreenCaptureKit occasionally never
  answers `startCapture`. The writer is pre-created and shareable content
  cached to keep the start inside its budget.
- Audio: mic and system audio as separate tracks, both from the one
  `SCStream`. Switching the mic is `updateConfiguration` with a new device
  id: it keeps the same track and leaves a 0.1 to 0.4 s hole, filled with
  silence. The mic's buffers arrive in the device's own format whatever the
  configuration asks, so they are normalised to 48 kHz mono before the
  writer. The file always has a mic track (silent when the mic is off), so
  the mic can be turned on mid-take **[M2]**.
- An `AVAssetWriter` writes a fragment only when every input has data past
  it, so a silent input or a still screen would stop fragments and leave
  nothing to recover. A starved audio input is fed silence and the last
  video frame is repeated after 500 ms without a new one **[M2]**.
- Frame sizes are rounded down to even; a region gives up its last pixel
  column or row rather than being scaled **[M2]**.
- A recording writes into its library bundle from the first frame. On next
  launch, unfinished bundles are finalised and offered back to the user.
- `RecordingSink` is a trait and a session can hold several sinks. v1 has one
  (the editable master). **This is the hook for instant share:** a later
  "baked" sink can write a cursor-included, ready-to-send file in parallel
  without touching the master path.
- **Live shows [M5].** A show records each live source (display, window,
  region; deduplicated by target) through its own `SCStream` and encoder on
  one host clock, video only, with mic and system audio on the first
  source (a display is put first, so a closed window cannot end the
  audio). Pause applies one host time to every source; a source that fails
  ends alone. Each source has its own input track with its own
  `capture_frame` records. Measured on an M4 Max: six 1080p sources at
  60 fps with no pipeline drop, and encoder sessions are not the limit (16
  held at once); ScreenCaptureKit delivery is. Because that machine has a
  second media engine most Macs lack, **the limits are half of what it
  sustained**: at most three live sources, and 60 fps only while the
  sources together are at most three 1080p frames of pixels, else 30 fps
  (a single 4K source records at 30).

### 5.3 Input track

A timestamped event log beside the video, on the same clock: cursor position,
cursor image changes, button down/up, scroll, key down/up (keys only when the
user enables keystroke display). It is data, not pixels, so cursor size,
smoothing, click effects and auto zoom are all decided at edit time and can be
changed without re-recording.

Events and video frames share one clock (host time, offset zero). A frame
that first shows a cursor move is stamped about 12 ms after the event, which
is compositor latency and is compensated at render time. The on-disk format
is append-only, length-prefixed binary records that read back cleanly up to a
truncation **[M0]**.

The track also records the capture geometry, a `capture_frame` record (the
global-point rect the whole frame shows and its pixels per point), written at
video start and whenever a recorded window moves or resizes, so the editor
can map points to video pixels. ScreenCaptureKit shrinks a window that grows
past the recording size to fit, top-left aligned, and the record follows it.
Recordings made before M3 lack it: a display recording falls back to the
display's frame; otherwise cursor effects are off **[M3]**.

### 5.4 Annotations

`showoff-annot` defines the objects once. For rendering they are lowered to
FilmCraft graphic clips with keyframed properties **[M0]**. The engine has
rectangle, ellipse, text and path layers; an arrow is a path we generate, a
step badge is two layers, and auto-numbering is ours. Lines, arrows, freehand
strokes and callout bubbles are outline polygons we generate; highlight is a
rectangle in Multiply; spotlight is a Multiply matte with the lit shapes in
Divide; blur and pixelate are second clips of the base image, so they act on
the capture and sit under every drawn object whatever the z-order **[M1]**. A
laser is a list of timed points drawn as a dot and a tapering, fading trail,
regenerated per frame from its own times **[M6]**. For the live overlay,
`outline` turns an object into a display list (polygons, rectangles,
ellipses, text runs, the spotlight matte, the laser dot) from the same
geometry as the lowering, tested against it **[M6]**. A screenshot is
a one-frame sequence exported through the engine's still export, so stills and
video share one renderer and one annotation implementation. PhotoCraft's
engines are held in reserve if still editing outgrows this.

### 5.5 The editing engine

ShowOff uses **FilmCraft** (`storytold/filmcraft`, MIT OR Apache-2.0) as its
timeline, compositor and exporter, and **craft-libs** for codecs and formats.

- Consumed as git dependencies pinned by revision. Bumps are their own wave.
- Only `showoff-craft` imports them. The rest of the core sees our own types.
- The engine is driven through its command façade (`Session::execute`, stable
  command ids with JSON parameters), which upstream designed so the UI is
  swappable. The Flutter editor is a second front-end to that façade.
- Preview: `showoff-craft` owns the wgpu device. The engine's compositor
  renders to its own texture and one GPU draw copies it into the pooled
  IOSurface Flutter shows **[M0]**. The façade has no GPU render call, so
  preview uses the engine's frame planner and compositor directly; only edits
  go through `Session::execute`.
- Export at 4K is below real time (frames are read back before the encoder).
  Accepted for v1.
- The render loop is a worker thread in the core. It owns the timeline clock,
  holds each frame to its slot, waits for the GPU before presenting, and
  calls the texture's present function itself. Dart sends play, pause and
  seek only **[M0]**.
- 4K preview is at the edge of 60 fps and scrubbing backward across a GOP
  hitches. The recorder keeps a 1 s key frame interval: 0.5 s cost 23 to
  32 % more bitrate for a seek only about 10 % faster **[M3]**.
- **Video editing [M3].** Our `VideoDocument` (`showoff-timeline`) is the
  source of truth and holds the one undo stack; `showoff-craft` writes the
  engine's track items directly (`Session::edit_sequence`, 0.3 to 0.8 ms an
  edit) rather than replaying trim, razor and ripple commands, so a FilmCraft
  revision bump must re-run its video tests. Eased keys are sampled into
  linear keys every 1/60 s from the document's own evaluation, because the
  engine's segment ease cannot express an outgoing ease exactly. The preview
  plans tracks that do not change once per edit and only the moving ones
  each frame, and pads every frame to a fixed layer count so the
  compositor's upload cache holds one frame. A drawing with moving keys is
  re-rasterised on the CPU each frame (about 0.3 to 2 ms); opacity keys are
  free. The audio output's played frames are the master clock.
- **Storyboards and narration [M4].** The document has an optional
  primary recording; every annotation names the media it sits on and is
  timed in that media's source time, and a revisited slide is a new media
  instance, so drawings stay with their slide and visit. Slides are fitted
  (or filled) into a fixed output frame over a background colour. A
  narration pass is rendered by a `Presenter` (the current slide, held or
  playing, plus live annotations, at most one sync a frame) and becomes the
  timeline in one undo step. Voiceover takes are placed by the playback
  clock, output and input latency included (measured -1.1 ms on the
  built-in speaker and mic). Imported videos are probed from their headers
  only.
- **Live shows [M5].** A show is a library item with a plan (`show.json`:
  scenes, each a slide, clip, display, window or region with a number key)
  and, once recorded, a video document of kind `show` with no primary: its
  frame is the output, like a storyboard's. Recording writes a switch log
  as it goes (so a crash keeps the cut), stamped with each key's host time;
  stopping builds the cut like a narration pass. Every live source is a
  media entry with `show_offset_us` (the show time of its first frame) and
  an **angle**; show time is `source_at(t) + show_offset_us` on every clip
  (a hold with a negative source range covers the fraction of a frame
  before a source's first frame), so `switch_angle`, `cut` and `roll` keep
  any segment in sync. Mic, system and voice tracks are **sync-locked** to
  the program: a rippling edit of the program applies the same ripple to
  them (never a stretch); angle edits and lifts leave them alone. Each live
  angle draws its own cursor from its own input track, only while it is on
  the program. The editor's angle grid is its own engine scene in show
  time, one decoder thread per angle kept open between refreshes; the
  preview starts the next angle's decoder up to 500 ms before a cut (this
  took cuts from 1.5 to 1.9 % dropped frames to none).
- Where the engine lacks something we need (for example a cursor layer driven
  by the input track), the order of preference is: express it with existing
  engine features, then contribute upstream, then carry a small patch.

Upstream is pre-1.0 and describes itself as moving fast. The adapter crate and
the pinned revision are what contain that risk.

### 5.6 Library and destinations

- A capture is a bundle directory: source media, input track, project file,
  thumbnails, and a small manifest. The SQLite index is a cache that can be
  rebuilt from the bundles.
- `Destination` takes a finished export and reports progress and a result
  (for example a path or, later, a URL). Destinations register in a table, so
  a future plugin system adds entries rather than changing call sites.

### 5.7 Hotkeys

Global shortcuts via the `global-hotkey` crate (Carbon hotkeys, no extra
permission), created on the platform main thread. ShowOff uses its
own shortcuts and leaves the system's ⌘⇧3 / ⌘⇧4 / ⌘⇧5 alone.

**⌘⇧2 is the primary shortcut**, chosen because it sits beside the system's
screenshot keys and is not assigned by macOS. It opens the capture overlay; everything
else (region, window, display, still or video, last region) is one further
key inside the overlay, shown on screen. Direct shortcuts for individual
actions exist but are unbound by default. All are rebindable. Three of them
open the overlay in one kind: `shortcut_screenshot_open` (Screenshot),
`shortcut_record_open` (Video) and `shortcut_text_open` (Text: copy the text
in an area, keep no picture); the front-end registers them. The primary
shortcut reopens in Screenshot or Video, never in Text.

A global shortcut is taken from every other app, so first run shows the
shortcut and offers to change it. ⌘⇧1 is
reserved as the first candidate for a direct action such as "repeat last
region".

One exception to unbound direct shortcuts, asked for by the user so it is
reachable mid-webinar: **`⌃⌥A` (live annotation) is held from launch**
(setting `live_draw_shortcut`). While live annotation runs, `⌃⌥C`, `⌃⌥Q`,
`⌃⌥G` and `⌃⌥Z` are held too and released when it ends **[M6]**.

## 6. Performance budgets

Targets on Apple Silicon, measured in M0 and held as regression tests where
practical.

| Action | Budget |
|---|---|
| Key event to first composited overlay frame, every display | 100 ms |
| Region confirmed to image on clipboard | 300 ms |
| Start recording to first frame written | 500 ms |
| Stop recording to file safe on disk | 500 ms |
| Open a capture in the editor (warm) | 1 s |
| Frames dropped in our pipeline, plus frames a full interval late | under 0.5 % |
| Idle footprint with no window open | under 150 MB, near 0 % CPU |
| Editor open, one 4K clip | 1.5 GB, playing with the camera zoomed **[M3]** |

Measured in M0 under load from parallel builds, so as upper bounds: overlay
26 to 38 ms median (pre-created panels); recording start 266 ms median, stop
54 ms; pipeline drops 0, late frames 0.15 %; agent app with no window 20 MB
footprint. Known ways to exceed a budget: the first overlay press after
launch, heavy WindowServer load, and a cold recording start with audio. A
"60 fps" capture delivers about 57 on 120 and 144 Hz panels and is variable
frame rate.

Measured in M1 **[M1]**: region confirmed to image on the clipboard 60 ms
median, 90 ms worst, through the app under load; in the core alone on a quiet
machine 30 to 49 ms, and about 190 ms when the capture is the first thing a
process does. Overlay 25 ms median with the temporary hotkeys. Idle 31 MB,
55 MB after a capture. An edit reaches the screen in 2 to 4 ms; dragging a
blur or a frame-sized object takes 15 to 19 ms. The first editor open in a
process takes about 1.2 s to the first picture (engine start); the 1 s budget
is for a warm open.

Measured in M2 **[M2]**, under load (load average 6 to 14), so as upper
bounds: start to first frame written 44 ms median in the recorder, 141 ms
median (281 worst) for `record.start` through the core; stop to file safe
on disk 68 ms in the recorder, 185 ms median (275 worst) through the core
including poster and thumbnail; 57.3 fps, 0 pipeline drops, 0.17 % late;
recording a display with both audio tracks about 7 % of a core in the
recorder and 5 to 9 % for the whole app; a `kill -9` loses 0.05 to 1 s and
the next launch recovers the rest. Idle 40 MB.

Measured in M3 **[M3]**, under load (load average 7 to 27), so as upper
bounds: a 1080p recording opens to its first picture in 218 ms; exact seek
65 ms median (106 max), scrub 2 ms, frame step 1.6 ms; playback 59.6 fps
with 1 frame dropped and 2 late in 298; 4K seeks at worst 221 ms and plays
with 0 to 0.33 % dropped; an edit is on screen in 6 to 11 ms while paused,
synced to the engine in 0.3 to 0.8 ms. Editor memory with one 4K recording
playing 1.1 GB, 1.38 GB with the camera zoomed. Export of a 30 s 1080p edit:
HEVC 6.8 s, H.264 1080p 6.9 s, 720p 10.3 s, GIF 720p 4.3 s, WebP 720p
3.6 s, M4A 0.4 s.

Measured in M5 **[M5]** (M4 Max, under load, so upper bounds): show start
to every source's first frame 167 ms for one source to 467 ms for six,
stop 61 to 164 ms; sources in step within one capture interval (0 to
21 ms); an angle edit synced in 0.35 ms (1.2 ms worst) on a 30-minute show
of 201 clips; the angle grid of four 1080p angles refreshes in 13 to 16 ms
while playing (30 ms worst) and 67 ms after a random jump (126 ms worst,
four decoders seeking at once), with no program frame dropped at 14
refreshes a second.

Measured in M6 **[M6]** (M4 Max, under load): window follow 21 ms median
(27 ms worst) from a window move to the report, a minimise reported when
its animation ends, a close in 34 ms; the window watch at 0.5 to 0.9 % of a
core for four still windows and about 1.5 % while one moves (accepted:
moves are short); the lens stream at 72 fps on a 144 Hz display, a frame
reaching Swift 13 ms median after the screen drew it; placing 1 000 live
objects into a recording in 3.4 ms.

## 7. Milestones

Large objective waves are **M-waves**. Each is carried out as timestamp
subwaves following labyrinth's convention: plan at
`docs/notes/WAVE_<YYYYMMDDHHMMSS>.md`, packages `<id>-0` (the spec package),
`<id>-1`…, branch `w/<id>`, a notes file per package, exclusive path ownership
per package. Each M-wave has `docs/notes/M<n>.md` listing its subwaves and its
exit criteria.

| Wave | Objective | Exit criteria |
|---|---|---|
| **M0** | Foundations and spikes | Repo scaffold, pinned toolchains, conventions and checks in place; every spike answered with a measured go / no-go |
| **M1** | Screenshots end to end | Tray, hotkeys, region / window / display capture, annotate, crop, clipboard and file export, library v1 |
| **M2** | Recording | Video with mic and system audio, device switching, HUD, pause / resume, input track, crash recovery |
| **M3** | Video editor | Timeline, trim / split / ripple, keyframed annotations, cursor effects, auto zoom, keyframed crop, export presets and render queue |
| **M4** | Narration and storyboard | Voiceover with punch-in; import images and videos from disk into the library and onto the timeline; arrange slides, then record live narration and annotation over them |
| **M5** | Live show | Pre-arranged scenes switched by hotkey during recording, with every source kept editable |
| **M6** | Live annotation | Draw over the screen anywhere, with or without a recording (for example while screen sharing in a webinar): a hotkey toggles a click-through overlay into drawing mode; the annotation tools and keys; clear on command and fading strokes; laser pointer, spotlight and zoom lens; drawings over a window follow it; while a recording or show runs, every stroke is also kept as an editable annotation in that source's time |
| **M7** | Webcam module | Its own capture, track, live flow and editing, built for later background removal |
| **M8** | Linux | X11, then Wayland (portal + PipeWire); overlays rewritten for the platform |

M0 spikes:

1. FilmCraft engine embedded behind `showoff-craft`, rendering a preview frame
   into a Flutter external texture with no CPU copy.
2. Flutter master multi-window: two windows, an external texture in a
   secondary window, hidden-to-shown latency, idle cost.
3. Swift overlay panels: hotkey-to-visible latency across multiple displays
   and Spaces, including over full-screen apps.
4. ScreenCaptureKit to hardware HEVC to fragmented MP4, with a kill test for
   recovery, and decode of that file by the engine.
5. Input track capture and clock alignment against video; permission flow.
6. Annotations lowered to engine graphics, and a cursor layer from the input
   track.
7. Global hotkeys coexisting with Flutter's run loop.

## 8. Testing

- Rust: unit and property tests per crate; `showoff-cli` drives capture and
  export headlessly; golden-image tests for annotation rendering.
- Dart: widget tests against `showoff_core_fake`; a conformance suite run
  against both fake and real cores.
- Performance budgets from section 6 as scripted measurements.
- Definition of done per package follows labyrinth's: analysers, formatters,
  clippy with warnings denied, named tests green, real output in the report.

## 9. Licences

| Use | Source | Licence |
|---|---|---|
| Link | `screencapturekit`, `cpal`, `global-hotkey`, `objc2-*` | MIT / Apache-2.0 / Zlib |
| Link | FilmCraft, craft-libs (and PhotoCraft, EffectCraft if needed) | MIT OR Apache-2.0 |
| Link, unmodified | `symphonia-*` (pulled in by FilmCraft) | MPL-2.0 |
| May copy | Cap's `scap-*` and `cap-camera-*` crates | MIT |
| Read only | OBS Studio (GPL-2.0), Cap core (AGPL-3.0), Flameshot, ShareX, Kooha, GPU Screen Recorder (GPL-3.0) | not linked, not copied |
| Avoid | `gifski` (AGPL-3.0), Screenpipe (commercial) | not used |

MPL-2.0 is file-level copyleft: it covers the MPL files themselves, not the
program that links them. It is allowed for dependencies used unmodified from
their published source. We do not patch MPL files in this repo; a fix goes
upstream. `NOTICE` names each MPL dependency and where its source is.

`cargo deny` enforces the allowed licence list in CI. Attribution and NOTICE
files are kept as upstream requires.

## 10. Risks

1. **Flutter master.** API churn and regressions. Contained by the pinned
   commit and the single windowing wrapper.
2. **FilmCraft is young.** Contained by the adapter crate and pinned revision;
   spike 1 and 6 decide how much we can lean on it.
3. **External textures in secondary Flutter windows**: closed. They work at
   the same cost as in the primary window (M0, spike 2).
4. **macOS permission prompts** recur for non-picker capture. The cadence on
   macOS 26 / 27 is unconfirmed; measure it in M0 and design the flow around
   what we find.
5. **Render before share** costs seconds per video. Accepted for v1; the
   second recording sink is the planned way out.
6. **Cursor images** come from `NSCursor.currentSystemCursor`, which Apple
   marks deprecated ("will always be nil in a future version"). If it goes,
   the input track has positions but no images and the renderer draws a
   standard arrow.

## 11. Roadmap after M8

Upload destinations and share links; destination and effect plugins; instant
share; webcam background removal; virtual camera and live streaming for
webinars; browser tab and full-page website capture; scrolling capture; game
capture; Windows; iOS and Android.

## 12. Decisions

Open:

1. Signing identity. Until it is set, development runs borrow the terminal's
   Screen Recording grant and the first-run permission flow is untested.
2. Direct shortcuts beyond ⌘⇧2.

Taken in M1:

3. Overlay key map: `R` region, `W` window, `D` display, `L` last region,
   `Space` toggles region and window, `Return` captures the highlighted
   window or display, `Esc` cancels. Releasing a drag captures at once.
   `Space` held moves the selection, `Shift` locks an axis.
4. The overlay stays non-key (section 4.4).
5. Locations: library `~/Pictures/ShowOff/Library/<id>.showoff/`, saved
   exports in `~/Pictures/ShowOff/`, settings and index in
   `~/Library/Application Support/app.fabier.showoff/`. `SHOWOFF_DATA_DIR`
   moves all of it, and tests always set it.
6. After a capture: always into the library; clipboard on by default; file
   off by default; corner thumbnail on by default.
7. An unedited still never touches the engine. The engine starts on the
   first edit or the first export of an edited capture.
8. The core owns the annotation document; the editor sends commands and
   draws only chrome. Edits autosave into the bundle; the source image is
   never changed.

Taken in M2 (`docs/notes/WAVE_20261130195709.md`, decisions 1 to 14):

9. Recording defaults: HEVC, 60 fps, system audio on, mic off, clicks on
   (Input Monitoring asked at the first recording, cursor only if refused),
   keys off (and then never written), countdown off.
10. A recording writes into its library bundle from the first frame; at
    launch unfinished bundles are finished in the background and marked
    recovered, never deleted.
11. A recording stops and saves itself when its window closes, its display
    goes away, the stream fails, or free disk falls under 1 GB; start is
    refused under 2 GB.
12. Opening a recording opens the video editor (M3; until then it opened
    in the default player, which stays in the library's menu).

Taken in M3 (`docs/notes/WAVE_20261130221546.md`, decisions 1 to 14):

13. The core owns the video document (`project.json` in the bundle) and its
    one undo stack; the engine is synced from it. Annotation in and out
    points and all keyframes are in the recording's source time, so timeline
    edits never move them.
14. Crop and zoom are one camera: a static crop plus keyframed views of the
    same aspect. Auto zoom writes ordinary camera keys marked `auto`.
15. Exports run one at a time from a render queue in the core, with seven
    built-in presets (HEVC source, H.264 1080p and 720p, GIF 720p and 480p,
    WebP 720p, M4A) and user presets. GIF and animated WebP use our own
    writers (changed regions only; permissive crates).
16. Copying or dragging an edited video uses its latest export when that is
    newer than the last edit; otherwise copying renders with the default
    preset first.

Taken in M4 (`docs/notes/WAVE_20261201002821.md`, decisions 1 to 11):

17. Imports are copied into their own bundle (images decoded to
    `capture.png` with the original kept; videos copied unchanged). A
    storyboard is a library item that copies its slides into its bundle.
18. A narration pass replaces the storyboard's timeline (the arranged order
    is the plan, the pass is the cut); each slide lasts as long as it was
    shown and a revisit appears again; the voice is its own track.
19. Voiceover records from the playhead with a pre-roll and overwrites the
    voice track in its range, never rippling; unused takes are deleted when
    the editor closes.

Taken in M5 (`docs/notes/WAVE_20261201054417.md`, decisions 1 to 11):

20. A show is a library item that copies its slides and clips into its
    bundle; recording one records every live source in full, deduplicated
    by target, and a second recording replaces the cut in one undo step
    (the earlier take's sources are deleted when nothing uses them).
21. Scene switches are stamped with the host time of the key that caused
    them. Global shortcuts (⌃⌥1–9, ⌃⌥→ / ←, ⌃⌥P, ⌃⌥S) are registered by
    the core only while a show runs; the stage window takes plain keys;
    the HUD's key mode takes digits.
22. The stage window shows slide and clip scenes; Swift orders it out for
    live scenes, straight from `show.state`, and brings a window scene's
    app forward. With the optional Accessibility permission (asked only on
    the user's click) the exact window is raised.
23. After a show the cut is edited by angle: `1`–`9` cut while playing and
    switch while paused, cut lines roll without ripple, and mic, system
    and voice audio are sync-locked to the program.
24. Show limits are set for the average Mac, at half of what an M4 Max
    sustained: three live sources, 60 fps up to three 1080p frames of
    pixels, else 30 fps.

Taken in M6 (`docs/notes/WAVE_20261201065826.md`, decisions 1 to 13):

25. Live annotation is a core session independent of recording, show and
    narration; the core owns its document in global points and Swift paints
    display lists, so there is still one annotation implementation.
26. `⌃⌥A` is held from launch (amending section 5.7); the other live keys
    only while live annotation runs. Blur, pixelate and crop are not live
    tools (they act on captured pixels).
27. While a recording or show runs, live strokes, laser trails and the
    pointer spotlight's path are kept as annotations on the recorded media
    in its source time (a window recording keeps that window's and the
    display's drawings; a show puts them on the source on program); the
    zoom lens is not kept. Nothing is burned in.
