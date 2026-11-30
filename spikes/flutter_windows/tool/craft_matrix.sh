#!/bin/zsh
# Spike 1 end to end, all four cells. Usage: tool/craft_matrix.sh <outdir>
here=${0:a:h}; out=${1:?outdir}
for cell in "1080 1" "1080 2" "4k 1" "4k 2"; do
  set -- ${=cell}
  $here/craft.sh $1 $2 $out SPIKE_SECONDS=12
  python3 -I - $out/${1}_${2}win.json <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
if 'error' in d: print(d); sys.exit()
def s(m, ks=('median', 'p95', 'max')): return '/'.join(str(m.get(k)) for k in ks)
def play(tag, p):
    e = p['engine']
    print(f"  {tag}: engine {e['renderedPerS']} fps, dropped {e['dropped']}, late {e['late']}, engine ms med/p95/max {s(e['engineMs'])}, present interval {s(e['presentIntervalMs'])}")
    print(f"     flutter pulled {p['flutterPulledPerS']}/s, pull interval med/p95/max {s(p['flutterPullIntervalMs'])} over25ms {p['flutterPullIntervalMs']['over25ms']}, present->pull {s(p['presentToPullMs'])}, cpu {p['cpuPercent']} %, rss {p['rssMB']} MB, errs {e['presentErrors']} panics {e['renderPanics']}")
print(' ', d['config'], 'open blocked', d['openBlockedCallerMs'], 'ms', d.get('footprintAfterPlayback'))
print('  footprint top:', d.get('footprintTopCategories'))
play('playback', d['playback'])
for sc in d.get('scrub', []):
    print(f"  scrub [{sc['pattern']}]: request->present ms med/p95/max {s(sc['requestToPresentMs'])}; present->flutter pull {s(sc['presentToFlutterPullMs'])}")
if 'syncProbe' in d:
    sp = d['syncProbe']
    print(f"  sync probe: {sp['framesNotReadyAtReturnWithoutWait']}/{sp['frames']} frames not complete without GPU wait; render no-wait {s(sp['renderNoWaitMs'])} ms, with wait {s(sp['renderThenGpuFinishedMs'])} ms")
    play('playback, no GPU wait', d['playbackNoGpuWait'])
    print('  engine', {k: d['engineInfo'][k] for k in ('adapter', 'metalRegistryID', 'openMs', 'firstFrameMs')}, '| flutter', d['gpuFlutterSide'])
print('  picture', [c['rgba'] for c in d['pictureAtT1']['windowCaptures']])
PY
done
