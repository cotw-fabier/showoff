# M3 research: video editor on FilmCraft

Read-only research, 2026-11-30. Nothing in the repo was modified.

Path shorthands:
- `FC/` = `~/.cargo/git/checkouts/filmcraft-58288263de9b27d9/431d5df/` (the only checkout,
  matches the pinned rev `431d5df1…` in `rust/Cargo.toml:69-75`).
- Repo paths are relative to `the repository root`.

Command ids and parameter docs below come from the engine's own registry. I built a 5-line
scratch binary against the pinned rev (`commands::command_specs()`, built offline into the
scratchpad) and it lists **748 commands**. The full dump, id / label / params as TSV, is
`docs/notes/M3-engine-commands.tsv`.
The grammar of the parameter docs: `ticks` is `filmcraft_time::Tick` at 254 016 000 000 per second
(`FC/crates/time/src/lib.rs:4`); `?` means optional; `=x` gives the default.

---

## 1. Timeline model

### Data (filmcraft-project)

- **Track** (`FC/crates/project/src/track.rs:299-324`): `kind`, `items: Vec<TrackItem>`,
  `transitions`, `locked`, `sync_lock`, `enabled`, `muted`, `solo`, `channels`, `volume_db`,
  `pan`, track `effects` (inserts), `mixer: MixerStrip`.
- **TrackItem (clip)** (`track.rs:63-130`): `item` (the project media item), `start`, `duration`
  (timeline ticks), `source_in` (media time of its first frame), `speed` (1.0 = 100 %, negative
  means reverse), `reverse`, `enabled`, `link: Option<u64>` (linked video/audio partners),
  `group`, `effects: Vec<EffectInstance>`, `gain_db`, `frame_hold`, `maintain_pitch`,
  `time_interpolation`, `source_channels`, `audio_stream` (which container audio stream it plays),
  `graphic` (graphic-clip metadata).
- **Media time.** `source_time_at` / `effect_time_at` / `moving_source_time_at`
  (`track.rs:192-221`). **Keyframes are stored in media time, so trims and splits never need
  to move them** (`FC/crates/edit/src/lib.rs:16`). Effects are evaluated at
  `item.effect_time_at(t)` (`FC/crates/render/src/lib.rs:348`). This matters most for the
  cursor layer (section 5).
- **Keyframes** (`FC/crates/project/src/keyframe.rs`):
  - `ParamValue` = Float | Vec2 | Color | Bool | Choice | Text | Curve | Path (`:12-27`).
  - `Interpolation` = Linear, Hold, Bezier, AutoBezier, ContinuousBezier, EaseIn, EaseOut
    (`:109-118`).
  - `Keyframe {time, value, interp, out_influence, in_influence}` (`:144-155`).
  - `Param {value, keyframes}`, where an empty list means static (`:169-174`).
  - Every Float, Point, Color and Angle parameter is animatable. Bool and Choice parameters
    are not (`FC/crates/project/src/effect.rs:174-215`, the `animatable` field).
- **Intrinsic effects on every clip** (`effect.rs:265-330`):
  - `motion`: `position` (Vec2), `scale`, `scale_width`, `uniform_scale`, `rotation`,
    `anchor`, `anti_flicker`.
  - `opacity`: `opacity` (%), `blend` (choice: Normal, Multiply, Divide…).
  - `time_remap.speed`.
  - Audio: `volume` (`bypass`, `level` in dB from -287.5 to 15), and `channel_volume`
    (`left`, `right`).
- **Standard effects relevant to M3:**
  - `crop` (`left/top/right/bottom` in %, `zoom`, `feather`; all animatable, GPU) at
    `effect.rs:614`.
  - `transform` (anchor/position/scale/skew/rotation/opacity, GPU) at `effect.rs:630`.
  - `drop_shadow` at `effect.rs:687`.
  - `magnify` (loupe) at `FC/crates/project/src/effect/vfx.rs:330`.
  - `rounded_crop` (radius/feather/border) at `vfx.rs:446`.
  - `gaussian_blur` and `mosaic` (already used for stills).
  - GPU-implemented effects are listed in `FC/crates/render/src/gpufx.rs:240-250`. Transform
    is among them (`:469`).
- **Graphic clips** (`FC/crates/project/src/graphic.rs:1-21`): a graphic clip's layers are hidden
  effect instances (`graphic_text`, `graphic_shape`). Every animatable layer property can be
  keyframed. The shapes are rectangle, ellipse, polygon and path. **There is no image layer**:
  an image is a media clip (`graphics.newFromFile` imports it and places it as a clip).
- **Adjustment layers** (`FC/crates/render/src/plan.rs:103-110`, `:318`): an adjustment layer
  is planned as a GPU `PlanStep::Adjust` when its effects are GPU effects, full frame, at
  100 % opacity and with no masks. A Transform on an adjustment layer moves the whole
  composite below it (`FC/crates/render/src/adjustment_tests.rs:160-175`). This is the
  cleanest way to do auto zoom (section 7).
- **Nested sequences** render on the CPU (`plan.rs:9-12`). Avoid them in the preview path.

### Command façade: ids and params relevant to M3

`Session::execute(id, params)` is defined at `FC/crates/engine/src/lib.rs:851`. Each command
below is listed with its definition site in `FC/crates/engine/src/` and its parameter shape.

**Media and sequence**

- `file.import` → `{"paths":[str],"bin":binId?,"imageSequence":bool?,"replace":bool?}`
- `file.newSequence` → `{"name":str,"width":u32=1920,"height":u32=1080,"fps":f64=23.976,"sampleRate":u32=48000,"video":n=3,"audio":n=3,"mix":"Stereo|Mono|5.1|Adaptive"?,"fromItem":itemId?,…}`
- `sequence.settings` → `{"width":u32?,"height":u32?,"fps":f64?,"sampleRate":u32?,…}`
- `sequence.addTracks` → `{"video":n=1,"audio":n=0,"videoAfter":…,"audioAfter":…,"audioType":"standard|5.1|adaptive|mono"?}`
- `sequence.deleteTrack` → `{"track":"V3"|id}`
- `file.newAdjustmentLayer` → `{"seconds":f64=5,"bin":binId?}`
- `file.newColorMatte` (used for stills already)

**Placing and editing clips**

- `timeline.place` (commands.rs:1250) → `{"item":id|"items":[id],"track":"V1"|id|"A1"|"new"?,"audioTrack":"A1"|id|"new"?,"time":ticks|"frame":i64|"seconds":f64,"insert":bool,"sourceIn":ticks|{…}?,"duration":ticks|{…}?,"video":bool=true,"audio":bool=true,"matchSequence":bool=false}`
  - Placing an A/V file creates V plus one linked audio clip per container stream, each on
    its own track (`audio_placement_specs`, `commands.rs:1185-1215`). A recording.mp4 with
    system and mic audio therefore becomes V1 + A1 (stream 0) + A2 (stream 1), all linked.
- **Trim:** `timeline.trim` (commands.rs:3430) → `{"clip":id,"edge":"in|out","mode":"regular|ripple","delta":ticks|"deltaFrames":i64,"linked":bool?}`
  - Related: `timeline.roll` `{"left":id,"right":id,"delta"…}`, `timeline.slip`
    `{"clip":id,"delta"…}`, and the `trim.*` family (39 commands, for a trim mode UI).
- **Split:** `timeline.razor` (commands.rs:3636) → `{"time":ticks,"track":"V1"|id?,"clip":id?}`.
  With `clip`, the clip and its linked partners are split (`with_links`, then
  `edit::razor_items` at `FC/crates/edit/src/lib.rs:374`). Alternatives: `sequence.addEdit`
  `{"time":ticks?}` (commands.rs:2731, targeted tracks) and `sequence.addEditAllTracks`.
- **Delete and ripple:**
  - `timeline.delete` (commands.rs:3367) → `{"clips":[id]?,"clip":id?,"ripple":bool?}`
  - `edit.rippleDelete` (commands.rs:2210) → `{"clips":[id]?,"clip":id?}`
  - `edit.rippleDeleteHead`, `sequence.extract {}` (ripple out the In/Out range),
    `sequence.lift {}`, `sequence.closeGap {"track"?,"time"?}`
- `timeline.move` (commands.rs:532) → `{"moves":[{"clip":id,"track":id|"V2"|"new","time":…}],"insert":bool,"linked":bool?,"copy":bool?}`
- **Speed:**
  - `clip.speedDuration` (commands.rs:2452) → `{"clips":[id]?,"speed":percent=100,"reverse":bool,"ripple":bool,"maintainPitch":bool?,"interpolation":"frameSampling|frameBlending|opticalFlow"?}`
  - `timeline.rateStretch` (commands.rs:3623) → `{"clip":id,"edge":"in|out","delta":ticks,"linked":bool?}`
  - Variable speed would go through `time_remap.speed` keyframes.
- `clip.link` `{"clips":[id]?}`, `clip.group {}`, `clip.enable {"clips":[id]?}`,
  `clip.frameHold`
- `timeline.select` `{"clips":[id],"add":bool,"toggle":bool,"linked":bool?}`. Most commands
  accept explicit `clip` / `clips` instead of a selection (`commands.rs:44-74`).
- `edit.undo` / `edit.redo` `{}`. The still path clears the engine's history after each sync
  (`rust/crates/showoff-craft/src/project.rs:494-497`).

**Keyframes and effects**

- **`effects.setParam`** (commands.rs:3826) → `{"clip":id,"effect":"motion"|index,"param":str,"mask":n?,"value":num|[x,y]|"#rrggbb"|bool|path|"option name","time":ticks?,"keyframe":bool?,"merge":bool|key?,"begin":bool?}`
  - With `keyframe:true` it writes a keyframe at `time` and makes the parameter animated.
  - `merge` coalesces repeated calls into one undo step.
- `effects.addKeyframe` (:4007) → `{"clip":id,"effect":str|index,"param":str,"mask":n?,"time":ticks?}`
- `effects.deleteKeyframe` → `{"clip":id,"effect":…,"param":str,"mediaTime":ticks}`
- `effects.moveKeyframe` (:4019) → `{"clip":id,"effect":…,"param":str,"mediaTime":ticks,"to":ticks,"value":any?,"merge":bool?}`
- `effects.moveKeyframes` → `{"keyframes":[{"clip","effect":index,"param","mask"?,"time":mediaTicks}],"delta":timelineTicks}`
- `effects.setKeyframe` (:4046) → `{"clip":id,"effect":…,"param":str,"mediaTime":ticks,"value":any?,"inInfluence":0..1?,"outInfluence":0..1?}`
- `effects.setInterpolation` (:4037) → `{"clip","effect","param","mediaTime","interpolation":"linear|bezier|autoBezier|continuousBezier|hold|easeIn|easeOut"}` or `{"keyframes":[…],"interpolation":str}`
- `effects.toggleAnimation`, `effects.resetParam`
- `effects.apply` (:3725) → `{"clips":[id]?,"effect":"gaussian_blur|crop|transform|…"}`, which
  returns `applied[].index`. Also `effects.remove {"clip","index"}`.
- `masks.add` (masks.rs:39) → `{"clip","effect"="opacity","shape":"ellipse|polygon|rectangle|bezier","center","size","cornerRadius"?,…}`
- `masks.set` → `{… "feather","opacity","expansion","path","time","inverted","mode"…}`.
  The mask `path` is keyframable.
- **There is no bulk keyframe command.** M0 spike 6 measured two ways to write 3600 keyframes:
  3600 `effects.setParam` calls take 53 ms; `Session::edit_sequence` (`lib.rs:1152`), writing
  `Param.keyframes` directly, takes 0.04 ms (`docs/notes/20261130141126-2.md:187-204`).
  Audio has a bulk precedent: `mixer.writeAutomation {"strip","lane","points":[[ticks,value]],"tolerance"?}`.

**Graphics (annotations)**

- `graphics.newShape` (graphics.rs:1075) → `{"shape":"rectangle|ellipse|polygon|path","position":[x,y]?,"size":[w,h]=[400,200],"points":[[x,y]]?,"clip":id?,"seconds":f64=5,"track":index?,"time":ticks?}`
- `graphics.newText` → `{"text","position","box","clip"?,"newClip"?,"size":px=100,"font"?,"fontStyle"?,"seconds":f64=5,"track"?,"time"?}`
- **`graphics.set`** (graphics.rs:1131) → `{"clip":id?,"clips":[id]?,"layer":n|name?,"props":{…},"time":ticks?,"keyframe":bool?,"merge":bool?,"begin":bool?}`.
  This is the per-layer keyframe route. M0 measured about 2 ms per clip per frame of CPU
  re-raster while a layer property animates. Animating a clip's `motion`/`opacity` instead
  keeps the raster cached (`docs/notes/20261130141126-2.md:206-218`).
- `graphics.newFromFile` → `{"path":str,"time":ticks?,"track":index?}`
- `graphics.list {"clip"?}`, `graphics.deleteLayer`, `graphics.arrangeLayer`

**Audio**

- Track level: `timeline.setTrack` (commands.rs:3650) → `{"track":"A1"|id,"locked"?,"enabled"?,"muted"?,"solo"?,"name"?,"volumeDb":f64?,"pan":f64?}`
- Mixer:
  - `mixer.setStrip` → `{"strip":"A1"|"Mix"|id,"volumeDb"?,"pan"?,"muted"?,"solo"?,"inputMap":"Stereo|Left|Right|Swap|Mono"?,"channels"?,…}`
  - `mixer.setValue` / `mixer.setKeyframe` → `{"strip","lane":"volume|pan|mute|…","value":f64,"time":ticks?}`
  - `mixer.writeAutomation`, `mixer.inspect {"time"?}`
- Clip level:
  - Keyframed volume: `effects.setParam {"clip","effect":"volume","param":"level","value":dB,"time","keyframe":true}`.
  - Gain: `clip.audioGain {"clips"?,"mode":"set|adjust|normalizeMax|normalizeAll"?,"db":f64}`
    (clip_ops.rs:337).
  - A mono mic stream plays on both sides by default (`track.rs:120-122`).

**Transport and queries**

- `playhead.set` (commands.rs:3260) → `{"time":ticks|"frame":i64|"seconds":f64|"timecode":str}`
- `sequence.inspect {"item"?}`, `project.inspect`, `state.inspect`, `history.list`, `perf.stats`

---

## 2. Export

The entry point is `file.exportMedia` (`FC/crates/engine/src/export_tools.rs:614`, registered
at commands.rs:2119):

```
{"path":str,"preset":str?,"settings":ExportSettings?,
 "format":"h264|hevc|prores|dnxhr|apv|mjpeg|mxf-op1a|mxf-opatom|png|tiff|bmp|jpg|tga|dpx|exr|gif|wav|aiff|aac|mp3|flac"?,
 "audioCodec":"auto|aac|pcm|flac"?,"width":u32?,"height":u32?,"fps":f64?,"bitrateKbps":u32?,
 "bitrateMode":"cbr|vbr1Pass|vbr2Pass|crf"?,"crf":0..51=23,"hardwareEncoding":"off|auto"?,
 "scale":f32=1,"audio":bool=true,"quality":0..100,"alpha":bool=false,"loudnessLufs":f64?,
 "h264Profile":"baseline|main|high|high10"?,"sequence":id?,
 "range":"entire|inOut|workArea|custom"?,"startSeconds":f64?,"endSeconds":f64?,"wait":bool=false}
```

- **MP4:**
  - H.264 has a built-in software encoder. The spike measured 194 fps at 1080p.
  - HEVC (and AV1) exist **only where a hardware encoder registers**
    (`FC/crates/export/src/format.rs:20-24`). On macOS that registration is
    `filmcraft_platform::register()`, which installs the VideoToolbox decoder and encoder and the
    HEVC probe (`FC/crates/platform/src/lib.rs:73-92`).
  - **Our workspace does not depend on `filmcraft-platform` or `filmcraft-export` today**
    (no match in `rust/Cargo.toml` or `rust/Cargo.lock`). So M3 must add them. Without
    them, decode uses the pure-Rust HEVC decoder (fast on synthetic content; real screen
    content untested) and HEVC export is unavailable.
- **GPU compositing in export** needs `filmcraft_export::register_frame_renderer`
  (`FC/crates/export/src/registry.rs:164`), wrapping `filmcraft_gpu::ExportRenderer`. Upstream's
  six lines are at `FC/apps/filmcraft-cli/src/main.rs:293-297`. Frames are read back to the CPU
  before the encoder. M0 measured 4K HEVC export at 0.66x real time and 1080p at 2.6x.
- **GIF:** built in (`Format::Gif`, `format.rs:59`). It encodes with the `image` crate's
  `GifEncoder::new_with_speed(…, 10)`, infinite repeat, a per-frame NeuQuant palette, and
  delays computed exactly in centiseconds (`FC/crates/export/src/run.rs:45-56`, `:207-280`).
  Transparency is binary. There is no dithering control. A preset exists: "Animated GIF
  640×360 at 15 fps" (`FC/crates/export/src/presets.rs:221-224`). Licences: `gif` and
  `color_quant` are MIT. Do not swap in `imagequant`/libimagequant (GPL-3) or gifski (AGPL).
- **Animated WebP: not supported.** The engine has no WebP format at all. Our
  `image-webp 0.2` (`rust/Cargo.toml:52-53`, used by showoff-dest for still WebP) encodes
  **lossless stills only**; I found no animation API in its encoder. Two options:
  - (a) Encode each frame with image-webp to a VP8L bitstream and wrap the frames in RIFF
    `ANIM`/`ANMF` chunks ourselves. That is a small container writer, lossless, and lets
    ANMF use changed-region sub-rects. Screen content compresses well losslessly.
  - (b) For lossy, use libwebp via `libwebp-sys` (BSD-3, C, needs a licence check against
    `deny.toml`). Frames would come from the engine as a PNG sequence (`format:"png"`) or
    through our own render loop.
- **Audio only:** `wav`, `aiff`, `aac` (`.m4a`, or ADTS when the path is `.aac`), `mp3` (own
  encoder) and `flac` (`format.rs:61-80`).
- **Resolution and fps:** `width`/`height` (`frame_size`), `fps` (`frame_rate`), `scale`, and
  the `scaling` mode when the aspect ratio differs (`ExportSettings`, `format.rs:263-330`).
- **Range:** `range` together with `startSeconds`/`endSeconds`.
- **Progress:** asynchronous by default. The reply is `{"job":id,"poll":"jobs.list","cancel":"jobs.cancel"}`.
  - `jobs.list {}` returns per job `{id,label,progress (0..1),etaSeconds,done,total,status,finished,result}`
    (`FC/crates/engine/src/lib.rs:623-638`).
  - **Cancel:** `jobs.cancel {"job":id}` (commands.rs:2129). This sets the shared atomic that
    the frame loop checks (`run.rs:228`).
  - `wait:true` blocks.
- **Render queue:** `export.queue.add|list|start|stop|cancel|retry|remove|move|clear`.
- **Presets:** `export.presets.list|get|save|…`, plus `export.formats`, `export.resolve` and
  `export.quick`. These cover M3's "export presets and render queue".

---

## 3. Preview and playback

### What `showoff-craft` does today: stills only

`StillPreview` (`rust/crates/showoff-craft/src/preview.rs`):

- It plans **per track** on a scratch clone of the project with only that track enabled
  (`plan_tracks`, `:446-553`). It calls `filmcraft_render::plan::plan_frame` (`FC/crates/render/src/plan.rs:277`)
  at `Tick(0)` (`project.rs:411`).
- It caches each track's `PlanLayer`s and composites with `GpuCompositor::composite`
  (`FC/crates/gpu/src/lib.rs:861`), then blits into a pooled IOSurface (`preview.rs:356-442`).
- It bakes blurs, cuts mosaics to size, merges static layers and flushes the engine raster cache.
- It **rejects `FramePlan::Composite`** (`preview.rs:500-504`). That form is what an adjustment
  layer (zoom) or a Push transition produces.
- There is no clock, no time parameter and no audio. Only edits go through `execute`.

### The M0 video player spike

`spikes/craft/src/player.rs:1-26` is a C-API player that ran on a worker thread with
play(from, fps), pause, seek, a GPU wait and a present callback. It planned the whole sequence
per frame. Results: 1080p at 60 fps (3 ms per frame), and 4K mostly at 60 fps. **It had no
audio.** Decoded frames are CPU YUV planes uploaded each frame (`docs/notes/20261130141126-2.md:153-156`).
Seeking costs up to a GOP: 31 to 224 ms at 4K with 1 s GOPs, and the recorder still writes
1 s GOPs (`rust/crates/showoff-record/src/av.rs:193-200`).

### Audio in FilmCraft

- The **engine has no audio output.** cpal lives only in the egui app
  (`FC/apps/filmcraft/Cargo.toml:41`, `FC/apps/filmcraft/src/audio.rs`).
- **The mixing side is public and pull-based:**
  - `Session.previews.mix(&project, seq, start_sample, frames, &provider)` and `mix_layout`
    (`FC/crates/engine/src/previews.rs:410-430`) use rendered audio previews where they are
    valid and the live mix elsewhere.
  - `filmcraft_render::audio::mix_sequence` (`FC/crates/render/src/audio.rs:35`).
  - The full mixer graph, which is sample-accurate and evaluates automation per sample, is
    in `FC/crates/render/src/mixer.rs:1-40`, with `mix_graph` at `:876`.
- **Upstream's playback recipe** (`FC/crates/ui-egui/src/audio.rs:31-70`, `app/playback.rs:186-215`,
  `play_ahead.rs:1-20`):
  - A closure `mix(cursor, buf, ch)` calls `previews.mix_layout` with the newest project
    snapshot (`previews.live.publish_project`), so edits are heard while playing.
  - It is resampled with `filmcraft_audio_dsp::resample::StreamResampler` when the device rate
    differs.
  - A play-ahead thread keeps a ring 0.2 s ahead of the device. The device callback only
    copies samples out.
  - The **audio device's played-frame count is the master clock**, and video follows it.
  - Shuttle speeds resample, or pitch-correct with `PitchedStream` (`ui-egui/src/shuttle.rs:14-23`).

### What A/V playback in our editor needs (new `VideoPreview` in showoff-craft)

1. **Render loop.** One worker owns the session, compositor and surface pool, as in the
   spike player. Dart sends play, pause, seek and rate only (spec 5.5). The loop calls
   `plan_frame` for the **whole sequence** at the playhead each frame; the still path's
   per-track scratch clone is too costly to repeat every frame with large keyframe tracks.
   - Static graphic clips keep stable raster `Arc`s through the engine's raster cache, so
     their compositor uploads are reused.
   - The loop must handle `FramePlan::Composite` (for adjustment layers) as well as
     `Layers`, and keep the GPU wait before present.
2. **Audio out.** `cpal` (Apache-2.0, already allowed by spec 9) or a CoreAudio
   AudioUnit/AVAudioEngine through objc2 (`objc2-core-audio` is already in `Cargo.lock`).
   Feed it from a play-ahead ring filled by `previews.mix` on a mixer thread, as upstream
   does. Video presents the frame for `played_frames / rate`.
3. **Seek and scrub.** Seek renders one frame through the same loop. Scrub audio (short
   grains) is optional for M3.
4. **Play rate.** Video steps the clock at the rate. For audio, resample or pitch-correct
   with `filmcraft_audio_dsp`, or mute when the rate is not 1.
5. **4K.** Use proxies (`media.createProxies {"items","preset":"h264_half|prores_proxy_half|…","attach":true}`,
   `media.toggleProxies`), shorter GOPs in the recorder (0.5 s), or both. Spec 5.5 leaves
   this to M3.
6. **Registration.** Call `filmcraft_platform::register()` once for VideoToolbox decode.
   The spike measured 294 fps at 4K.

---

## 4. The current still editor, and how to extend it to video

### Pieces

- **`showoff-core/src/edit.rs`** (`:1-30`):
  - Edit sessions live on one `showoff-engine` worker thread, which is the only caller of
    the engine.
  - The core owns `showoff_annot::History`. Drags are coalesced: each changed session is
    drawn once per round, and a reply means the change is on screen.
  - Autosave runs 400 ms after the last change, with a 2 s maximum. A `SurfacePresenter`
    callback hands the IOSurface to Swift.
  - Sessions are hard-wired to a PNG base (`starting_document`, `:673-716`, reads the PNG
    header).
- **`showoff-annot`:**
  - `Document {version, base:{width_px,height_px,scale}, crop, objects, next_id}`
    (`document.rs:42-59`).
  - `Command` = add, update, move, remove, reorder, set_crop, clear (`command.rs:21-70`).
  - `lower()` produces a `Scene {regions (blur/pixelate), spotlight, drawings}`
    (`lower.rs:24-33`). Each `Drawing {object, opacity, blend, layers}` holds
    `Layer::{Polygon, Rect, Ellipse, Text}` (`lower.rs:101-146`).
  - The JSON already plans for video: "unknown keys are ignored, which is how video fields
    (in and out points, keyframes) will be added" (`showoff-annot/src/lib.rs:22-23`).
- **`showoff-craft/src/project.rs`** (`StillProject`):
  - Imports the PNG and makes a one-frame 60 fps sequence (`:273-315`).
  - Puts the base clip on V1. Every slot (blur, pixelate, dim, holes or one drawing) is a
    clip on its own track (`slots_for` `:174-214`, `build` `:512-633`).
  - Diff-syncs slots by `SlotSpec` equality (`sync` `:447-500`).
  - Graphic layers are created with `graphics.newShape`/`newText`, then `graphics.set` props
    (`:649-767`). Effects are set with `effects.apply` + `effects.setParam`.
  - All clips last one frame (`FRAME_SECONDS`).
- **`showoff-craft/src/export.rs`**: `render_still` uses `Session::try_render_program_at(1.0, t)`
  on the CPU (`:22-48`). There is no media export yet.

### How keyframes could be added to annotation objects

Add optional video fields to `Object`, next to the flattened `shape`:

- `in_ms`/`out_ms`, or better `in`/`out` in recording media time.
- `keys: { "<prop>": [ {t, value, interp} ] }` for clip-level properties.
- Older documents read them as static and always visible.

Lowering then gives each `Drawing` a time span and keyframe tracks, mapped like this:

- Object in/out → the graphic clip's `start`/`duration`. It is no longer one frame.
- Moving and fading → keyframes on the clip's `motion.position`/`motion.scale`/`motion.rotation`
  and `opacity.opacity`, through `effects.setParam {keyframe:true}`, or `edit_sequence` for
  bulk. This keeps the CPU raster cached. Position the drawing relative to its own anchor so
  that a move is a translation.
- Shape changes over time (an arrow endpoint, a rectangle size) → layer keyframes through
  `graphics.set {time, keyframe:true}`. These re-raster on the CPU at about 2 ms per frame
  while animating; use them sparingly.
- Blur and pixelate regions → `crop` params are animatable, so a moving blur rectangle can
  use keyframed crop on the blur clip. Pixelate masks have a keyframable `path`.
- Keyframed **output crop** (spec 2.4) cannot be a keyframed sequence size. Express it as a
  fixed output frame plus keyframed zoom: Transform on an adjustment layer (section 7), or
  `crop` with `zoom:true`.

### Cleanest extension for video: a `VideoProject` beside `StillProject`

- **Our document stays the source of truth.** A `VideoDocument` holds:
  - the recording's edit list (segments of source time, each with a speed);
  - track gains and mutes;
  - annotation objects with in/out and keys;
  - cursor and zoom settings;
  - zoom keyframes, generated and then user-editable;
  - the output crop and frame.

  The engine project is synced from it, as in `StillProject::sync`. Undo stays in our
  `History`, so the engine history is cleared after each sync, as now.
- **Alternative:** let the engine timeline be the truth and call `timeline.trim/razor/rippleDelete`
  directly. This gives trim, ripple, linked edits and speed for free, but undo and persistence
  then live in the engine (`.fcproj` through `file.save`). Undo would need `edit.undo`, and the
  engine's history would no longer be cleared.
  - A hybrid works well: let the engine own the timeline edits (it already solves
    linked/ripple/speed semantics) and keep annotations in our document. Since **keyframes
    are in media time**, our annotation, cursor and zoom keyframes keyed to recording source
    time survive engine trims and splits unchanged.
  - Decide this at the start of M3. It decides where undo lives.
- **Engine layout for one recording**, sequence sized to the recording (or the output crop),
  60 fps or the source rate:
  - V1 holds recording.mp4. `timeline.place` adds linked A1 (stream 0, system, stereo) and A2
    (stream 1, mic, mono). If only one audio stream was recorded, use `manifest.tracks` to
    label it.
  - V2…Vn hold the cursor-image clips and click rings, **linked to V1**.
  - Above them: an adjustment layer with a Transform effect for zoom.
  - Above that: annotations (graphic clips) and the blur/pixelate/spotlight slots as in
    `StillProject`.
  - Whether annotations sit above or below the zoom layer is a product choice: either they
    zoom with the content or they stay fixed.

---

## 5. The input track and what cursor, clicks and zoom consume

### Reader API (`rust/crates/showoff-input`)

- `read(path) -> Track` (`format.rs:611`), `parse(bytes)`, `repair(path)` and `dump_jsonl`
  (`lib.rs:36-39`).
- `Track {header, records: Vec<Record{t_host_ns, event}>, valid_len, trailing_bytes}`
  (`format.rs:531-541`). Its methods:
  - `video_start()` (`:748`)
  - `pauses()` (`:757`)
  - **`video_time_ns(t_host_ns)`** (`:780`): host time to video time, with pauses removed.
- `Event` (`format.rs:210-297`):
  - `Move{x,y}`
  - `Button{button,down,clicks,x,y}`
  - `Scroll{dx,dy,continuous,x,y}`
  - `Key{keycode,down,repeat,flags}` and `Flags{flags}` (only when keys were enabled)
  - `Cursor{id}`
  - `CursorDef{id,hot_x,hot_y,width_pt,height_pt,png}`
  - `VideoStart{first_pts_host_ns}`
  - `Mark(Pause|Resume|Marker)`
- Coordinates are **global display points, top-left origin**. Records are in write order and
  must be sorted by time (M2 open item 9).
- Frames trail events by about 12 ms of compositor latency, which render time compensates
  (spec 5.3).

### What showoff-fx (empty today, `rust/crates/showoff-fx/src/lib.rs`) should produce

Pure Rust, `Track` plus capture geometry in, keyframe lists out (media time = video time).

- **Cursor path:**
  - Inputs: sorted `Move`, `Button` and `Scroll` positions mapped to video pixels; smoothing
    (spring or one-euro, then resample to a fixed rate with simplification); size
    (`motion.scale`); hide when idle (`opacity` Hold keyframes after N ms without movement).
  - Output: `motion.position` keyframes in which the hotspot is honoured. `motion.anchor` is
    the hotspot in image pixels, scaled by PNG px over pt.
- **Cursor images:** `CursorDef` PNGs are written to a cache dir and imported as items.
  - The spike did not try image changes (`20261130141126-2.md:202-204`).
  - Recommended: **one full-length clip per distinct cursor image** (usually 5 to 15), each on
    its own track and linked to V1. All share the position keyframes, and `opacity` Hold
    keyframes switch which image shows (from `Cursor{id}` records).
  - Clip-level Motion and Opacity do not re-raster. 3600 keyframes cost nothing measurable
    (`20261130141126-2.md:187-200`).
- **Click rings:** an ellipse graphic clip per click (or per burst), with clip-level
  `motion.scale` and `opacity` keyframes over about 300 ms. One to three tracks handle
  overlap. Click sounds would be a short audio clip placed on its own track.
- **Keystroke display:** text graphic clips from `Key` records (opt-in), merged into strings.
- **Auto zoom:** from `Button` downs, cluster clicks in time and space. Emit
  `scale`/`position` keyframes, with ease in and ease out, for a Transform on an adjustment
  layer. The keyframes are ordinary, so the user can move, retime or delete them (spec 2.4).
  The cursor and click rings sit under the adjustment layer and zoom with the video for free.

### Did spike 6 draw the cursor from keyframes?

Yes, but it was **synthetic**:

- A generated 48x48 PNG (`spikes/craft/src/bin/annot.rs:13`) on its own track.
- 3600 `motion.position` keyframes from a formula, written two ways: through
  `effects.setParam {keyframe:true, merge:"cursor"}` (`annot.rs:198-211`) and through
  `Session::edit_sequence` setting `Param.keyframes` directly (`annot.rs:213-227`).
- Zoom used `motion.scale`/`position` keyframes on the video clip (`annot.rs:149-155`).
- **No input track was read, there were no cursor image changes, and no hotspot** (the note
  says `motion.anchor` is needed).

### Gap found: capture geometry is not stored

- To map global points to video pixels, the editor needs the recorded rect in global points
  and the pixel scale, and for **window recordings** the window's frame over time (SCK
  follows a moving window).
- Neither `Manifest` (`rust/crates/showoff-library/src/manifest.rs:84-125`) nor `VideoMeta`
  (`types.rs:305-318`, which has `size_px` only) nor `Tracks` (`types.rs:75-82`) holds it.
- Fix: write it at record time. Either add a manifest field (`extra`-compatible), or add a
  SOIT record kind ("capture_frame" with rect pts and scale, appended when the window moves).
  The SOIT reader keeps unknown kinds (`format.rs:289-296`). Recordings made before M3 can
  fall back to "display, origin from `source.display`" or disable cursor effects.

---

## 6. The Flutter editor today

Location: `showoff_flutter/lib/features/editor/`, four files and 3143 lines.

- `editor_controller.dart` (1191 lines):
  - `EditorController` (`:155`) is a ChangeNotifier per editor window.
  - It calls `CoreApi`: `editOpen`, `editApply(session, EditCommand, gesture)`,
    `editEndGesture`, `editUndo`/`editRedo`, `editRevert`, `editHitTest`, `editClose`, and
    `export(ExportRequest.clipboard|file)`. All calls are serialised through `_serial`.
  - It owns drag state, handles and selection.
  - `EditorView` (`:119-150`) maps view points to image pixels.
- `editor_screen.dart` (1218 lines):
  - `EditorScreen` creates a texture through `TextureBridge` (`app/texture_bridge.dart`,
    MethodChannel `showoff/texture`) and calls `editAttachTexture` (`:88`).
  - It shows `Texture(…)` (`:364`) with a `_ChromePainter` overlay for selection and crop
    handles, and `_InlineText` editing.
  - `_Toolbar`, `_StyleBar`, `_Swatch` and `_CustomColour` handle tools and styles;
    `_StatusBar` and `_Banner` show status.
- `editor_tools.dart` (435 lines): the `EditorTool` enum with one key each, and style models.
- `fallback_painter.dart` (299 lines): an approximate painter for when no texture is
  available.
- **The contract** (`packages/showoff_core_api/lib/src/core_api.dart:130-168`): `edit.*` ops
  70 to 78 (`rust/crates/showoff-types/src/lib.rs:95-110`). The annotation DTOs are in
  `annot.dart` (1916 lines). The fake core has `edit_session.dart`.
- **Videos open in the default player.** `library_controller.dart:305-310` says "there is no
  video editor yet", as does spec decision 12.
- **What can be reused for video:**
  - the whole annotation canvas: tools, chrome, handles, inline text, the style bar, the
    `EditorView` maths;
  - the texture plumbing;
  - the serialised op pattern and the "reply = on screen" model.
- **What is new:**
  - a transport (play/pause/seek/rate, timecode, driven by a `video.state`/playhead event
    stream);
  - a timeline widget: one visible video lane, an annotation lane and audio lanes, with trim
    handles, split, ripple delete, speed, and an advanced toggle for all tracks (spec 2.5);
  - a keyframe lane for the selected object, zoom keyframes and the cursor effects panel;
  - export with progress and a cancel / queue view;
  - new core ops, for example `video.open`, `video.apply` (timeline commands), `video.play`,
    `video.pause`, `video.seek`, `video.export`, `video.export_cancel`, and events
    `video.playhead` and `export.progress`.
- **Hit testing:** the existing hit test works per frame once it takes a time.

---

## 7. Gaps and risks, with an approach per spec 5.5

The order is: existing engine features first, then upstream, then a small patch.

| Need | FilmCraft today | Suggested approach |
|---|---|---|
| Cursor image layer driven by the input track | No cursor or image layer. Image clips with Motion keyframes work; there is no bulk keyframe command | **Existing:** one clip per cursor image, Motion/Opacity keyframes (opacity Hold switches images), written with `Session::edit_sequence`, linked to V1 so trim, split and speed follow (keyframes are in media time). **Upstream:** `effects.setKeyframes` bulk command (spike request 2). |
| Click rings, keystrokes | Ellipse and text graphics | **Existing:** graphic clips with clip-level scale and opacity keyframes. |
| Auto zoom | Motion keyframes; Transform on an adjustment layer is a GPU `PlanStep::Adjust` | **Existing:** an adjustment layer plus Transform, keyframed, so cursor and video zoom together. The preview must handle `FramePlan::Composite`. Check zoom quality: it resamples the output-sized canvas, so keep the sequence at source resolution. |
| Keyframed crop | `crop` params animatable; the sequence frame size is static | **Existing:** a fixed output size plus zoom (Transform), or `crop` with `zoom:true`. A truly varying output size is not expressible, and is not needed. |
| Keyframed annotations | Clip and layer keyframes exist | **Existing.** Prefer clip-level Motion/Opacity: layer animation costs about 2 ms per clip per frame. |
| Audio playback in the editor | Mixer is public (`previews.mix`, `mix_sequence`); no device output in the engine crates | **Ours:** cpal or CoreAudio output with a play-ahead ring, copying upstream's `ui-egui` design (audio is the master clock). Not an engine gap. |
| Separate system and mic tracks | `timeline.place` makes one linked audio clip per stream | **Existing.** Use `manifest.tracks` to label A1 and A2. |
| Trim, split, ripple, speed, undo | All present, including linked edits | **Existing** (section 1). Decide early whether undo lives in our History or the engine's. |
| HEVC export and VT decode | Only through `filmcraft-platform` registration | **Existing:** add `filmcraft-platform` and `filmcraft-export` to showoff-craft. Call `register()` and `register_frame_renderer` once. |
| GIF export | Built in (image/gif, NeuQuant speed 10, no dithering) | **Existing.** If quality disappoints, use a permissive quantiser (`quantette` or `exoquant`, MIT) in our own GIF writer. **Never** gifski (AGPL) or imagequant (GPL). |
| Animated WebP | Absent (engine and image-webp) | **Ours:** a small ANIM/ANMF muxer over image-webp lossless frames (or libwebp-sys, BSD, for lossy), fed by an engine PNG-sequence export or our render loop. Upstream could later take a `Format::WebP`. |
| Export progress and cancel | `jobs.list` / `jobs.cancel`, queue commands | **Existing.** Poll on the engine worker and push `export.progress` events to Dart. |
| 4K scrubbing | GOP-bound seeks (31 to 224 ms) | **Existing:** `media.createProxies` (`h264_half`) plus a recorder GOP of about 0.5 s (`showoff-record/src/av.rs:193-200`). |
| Export below real time at 4K | CPU readback before the encoder | Accepted (spec 5.5). **Upstream:** zero-copy encode (spike request 5). |
| Capture geometry for cursor mapping | Not recorded (our gap, not the engine's) | **Ours:** persist the rect in points, the scale and the window frame track at record time (section 5). |
| Engine memory | 1.1 to 1.7 GB preview at 4K (M0); raster cache bounded by entries, not bytes | Measure early. Keep `flush_engine_rasters`; set the editor budget (spec 6 says "to be set in M3"). |
| A truncated or recovered file reports more duration than it can decode | Engine counts every moof header | M2 recovery trims to the last decodable sample. Clamp clip duration on import anyway. |
| Process-global engine state (decoder registry, raster cache) | Shared across Sessions | Keep one engine thread and worker (as `edit.rs` does). Still and video sessions share it. |
