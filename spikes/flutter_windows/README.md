# spikes/flutter_windows

Wave 20261130141126, package -5 (spike 2). Evidence, not a base. Findings are
in `docs/notes/20261130141126-5.md`.

```
F=../../.toolchain/flutter/bin/flutter      # the pinned master checkout
$F build macos --release
tool/run.sh two_windows                     # also: texture latency agent idle overlay ffi
tool/texture_matrix.sh /tmp/out             # question 2 numbers
tool/idle.sh 0                              # question 5 numbers (0, 1 or 2 windows)
$F clean                                    # never a bare `cargo clean`
```

Spike 1 end to end (FilmCraft frames in the texture; the engine is loaded at
runtime from the shared cargo target dir, never built as a native asset):

```
(cd ../craft && ./make_media.sh && cargo build --release)
tool/craft_matrix.sh /tmp/out               # 1080p and 4K, one and two windows
tool/craft.sh real 2 /tmp/out SPIKE_CRAFT_VIDEO=/abs/path/recording.mp4
```

Scenario knobs are environment variables read in `lib/main.dart`.
