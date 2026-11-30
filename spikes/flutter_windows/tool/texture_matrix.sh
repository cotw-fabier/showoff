#!/bin/zsh
# Runs the texture scenario over the matrix used in the notes and prints one
# summary line per run. Usage: tool/texture_matrix.sh <outdir>
here=${0:a:h}
out=${1:?outdir}
mkdir -p $out
run() { # name windows textured source anim
  uptime | sed 's/.*load averages:/load:/' | tr '\n' ' '
  $here/run.sh texture SPIKE_WINDOWS=$2 SPIKE_TEXTURED=$3 SPIKE_SOURCE=$4 SPIKE_DART_ANIM=$5 SPIKE_SECONDS=10 2>/dev/null > $out/tex_$1.json
  python3 -I -c '
import json,sys
d=json.load(open(sys.argv[1])); s=d["source"]; f=d["flutter"]; ci=s["copyPixelBufferIntervalMs"]
print(sys.argv[2], "| present/s", s["presentedPerS"], "| pull/s", s["copyPixelBufferPerS"], "| pull interval ms med/p95/p99/max", ci["median"],ci["p95"],ci["p99"],ci["max"], "over25:",ci["over25ms"], "| wraps", s["pixelBufferWrapsCreatedTotal"], "errs", s["presentErrors"])
if f["frames"]: print("    dart frames", f["frames"], "fps", f["fps"], "| build ms med/p95/max", f["buildMs"]["median"], f["buildMs"]["p95"], f["buildMs"]["max"], "| raster ms med/p95/max", f["rasterMs"]["median"], f["rasterMs"]["p95"], f["rasterMs"]["max"], "| >25ms", f["intervalsOver25ms"])
print("    bars", [(c["barX1"],c["barX2"]) for c in d["captures"]])
' $out/tex_$1.json $1
}
run 1win_internal 1 1 internal 0
run 2win_both_internal 2 2 internal 0
run 2win_one_textured 2 1 internal 0
run 2win_both_external 2 2 external 0
run 1win_internal_dartanim 1 1 internal 1
run 2win_both_internal_dartanim 2 2 internal 1
run 2win_both_external_dartanim 2 2 external 1
