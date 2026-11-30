#!/bin/zsh
# Idle cost with N windows. Usage: tool/idle.sh <windows>
here=${0:a:h:h}
bin=$here/build/macos/Build/Products/Release/flutter_windows.app/Contents/MacOS/flutter_windows
out=$(mktemp -t spike_idle)
env SPIKE_SCENARIO=idle SPIKE_WINDOWS=$1 SPIKE_SECONDS=22 SPIKE_OUT=$out $bin >/dev/null 2>&1 &
pid=$!
sleep 8
echo "== windows=$1 pid=$pid  $(uptime | sed 's/.*load averages:/load:/')"
echo "-- ps -o rss,%cpu,time"; ps -o rss=,%cpu=,time= -p $pid
echo "-- top -l 3 -s 2 (last sample: %CPU MEM THREADS)"; top -l 3 -s 2 -pid $pid -stats pid,cpu,mem,threads | tail -1
echo "-- footprint"; footprint $pid 2>&1 | grep -E "phys_footprint|Footprint:|TOTAL" | head -4
echo "-- footprint top categories"; footprint $pid 2>&1 | awk '/Dirty/{f=1} f' | head -12
wait $pid
python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print("-- app:", {k:d[k] for k in ("windows","framesBuiltDuringHold","dartRssMB")})' $out
rm -f $out
