#!/bin/zsh
# Usage: tool/run.sh <scenario> [KEY=VALUE ...]   (run from spikes/flutter_windows)
# Launches the built .app binary directly, prints the JSON result, never
# leaves the process behind.
set -u
here=${0:a:h:h}
mode=${SPIKE_MODE:-Release}
bin=$here/build/macos/Build/Products/$mode/flutter_windows.app/Contents/MacOS/flutter_windows
scenario=$1; shift
out=$(mktemp -t spike_out)
env SPIKE_SCENARIO=$scenario SPIKE_OUT=$out "$@" $bin >/dev/null 2>${SPIKE_STDERR:-/dev/null} &
pid=$!
wait $pid
echo "exit=$? pid=$pid" >&2
cat $out; rm -f $out
