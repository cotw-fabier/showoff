#!/bin/zsh
# usage: killtest.sh <record|screc> <out file> <kill after seconds> [extra key=value args]
# Starts the recorder, kill -9s it mid-recording, then reports what is readable.
B=${CAPTURE_SPIKE_BIN:-$HOME/.cargo-target/release/capture-spike}
mode=$1; out=$2; after=$3; shift 3
rm -f "$out" "$out.span"
if [ "$mode" = record ]; then extra="sidecar=$out.span"; else extra=""; fi
$B $mode out=$out secs=60 $extra "$@" > "$out.log" 2>&1 &
pid=$!
sleep $after
kill -9 $pid
wait $pid 2>/dev/null
echo "killed pid $pid after ${after}s; file bytes: $(stat -f %z "$out" 2>/dev/null)"
grep -E "^t=" "$out.log" | tail -1
if [ -f "$out.span" ]; then
  read span frames < "$out.span"
  echo "appended before kill: span_s=$(printf '%.3f' $((span/1e9))) frames=$frames"
fi
echo "ffprobe: $(/opt/homebrew/bin/ffprobe -v error -count_frames -select_streams v:0 -show_entries stream=nb_read_frames,duration:format=duration -of default=nw=1 "$out" 2>&1 | tr '\n' ' ')"
echo "ffmpeg full decode: video errors=[$(/opt/homebrew/bin/ffmpeg -v error -i "$out" -map 0:v -vf scale=64:36 -f rawvideo -y /dev/null 2>&1 | head -3 | tr '\n' ' ')] audio errors=[$(/opt/homebrew/bin/ffmpeg -v error -i "$out" -vn -f null - 2>&1 | head -3 | tr '\n' ' ')]"
echo "last decodable video pts: $(/opt/homebrew/bin/ffprobe -v error -select_streams v:0 -show_entries packet=pts_time -of csv=p=0 "$out" 2>/dev/null | tail -1)"
echo "streams: $(/opt/homebrew/bin/ffprobe -v error -show_entries stream=codec_type,codec_name,duration -of csv=p=0 "$out" 2>&1 | tr '\n' ' ')"
echo "boxes: $(/opt/homebrew/bin/ffprobe -v trace "$out" 2>&1 | grep -oE "type:'(ftyp|moov|moof|mdat|mfra|sidx|free|wide|styp)' parent:'root'" | sed -E "s/type:'([a-z]+)'.*/\1/" | uniq -c | tr '\n' ' ')"
