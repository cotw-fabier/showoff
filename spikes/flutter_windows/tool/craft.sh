#!/bin/zsh
# Spike 1 end to end. Usage: tool/craft.sh <1080|4k> <windows> <outdir> [KEY=VALUE ...]
# Needs: (cd ../craft && ./make_media.sh && cargo build --release)
here=${0:a:h}
res=$1; win=$2; out=$3; shift 3
mkdir -p $out
tgt=${CARGO_TARGET_DIR:-$HOME/.cargo-target}
tag=${res}_${win}win
echo "== $tag  $(uptime | sed 's/.*load averages:/load:/')" >&2
SPIKE_STDERR=$out/$tag.stderr $here/run.sh craft SPIKE_RES=$res SPIKE_WINDOWS=$win \
  SPIKE_CRAFT_DYLIB=$tgt/release/libcraft_spike.dylib SPIKE_CRAFT_MEDIA=${here:h:h}/craft/out/media \
  SPIKE_PNG_0=$out/${tag}_window0.png SPIKE_PNG_1=$out/${tag}_window1.png SPIKE_ENGINE_PNG=$out/${tag}_engine.png \
  SPIKE_HARD_TIMEOUT_S=150 SPIKE_DART_TIMEOUT_S=140 "$@" > $out/$tag.json
