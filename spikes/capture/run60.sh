#!/bin/zsh
# usage: run60.sh <main|other> <out file> <secs> [extra key=value args]
# Records a display for <secs> with a refresh-rate motion source on it and
# samples the recorder's CPU and RSS from outside with ps.
B=${CAPTURE_SPIKE_BIN:-$HOME/.cargo-target/release/capture-spike}
disp=$1; out=$2; secs=$3; shift 3
$B motion display=$disp secs=$((secs+6)) > /dev/null 2>&1 &
mp=$!
sleep 1.5
$B record out=$out secs=$secs display=$disp "$@" > "$out.log" 2>&1 &
rp=$!
sleep 5
while kill -0 $rp 2>/dev/null; do
  echo "ps: $(ps -o %cpu=,rss= -p $rp | awk '{printf "cpu=%s%% rss_mb=%.1f", $1, $2/1024}')"
  sleep 10
done
wait $rp; wait $mp
grep -E "^display|ERROR|mux note" "$out.log"
sed -n '/--- result/,$p' "$out.log"
