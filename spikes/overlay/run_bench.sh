#!/bin/sh
# Usage: ./run_bench.sh <bench args...>   Tags each run with machine load and WindowServer CPU.
cd "$(dirname "$0")"
ws() { ps -o %cpu= -p "$(pgrep -x WindowServer | head -1)"; }
echo "pre: load=$(sysctl -n vm.loadavg) WindowServer%cpu=$(ws)"
.build/release/overlayspike bench "$@" 2>&1 | grep -v '^JSON'
echo "post: load=$(sysctl -n vm.loadavg) WindowServer%cpu=$(ws)"
