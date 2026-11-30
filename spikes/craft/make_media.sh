#!/bin/sh
# Generates the spike's test media under out/media (ignored by git). Needs ffmpeg and python3.
set -eu
cd "$(dirname "$0")"
F="${FFMPEG:-/opt/homebrew/bin/ffmpeg}"
mkdir -p out/media && cd out/media
FRAG="-movflags +frag_keyframe+empty_moov+default_base_moof -g 60"
"$F" -v error -y -f lavfi -i testsrc2=size=3840x2160:rate=60 -t 5 -c:v hevc_videotoolbox -b:v 20M -tag:v hvc1 $FRAG frag_hevc_4k60.mp4
"$F" -v error -y -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 5 -c:v hevc_videotoolbox -b:v 8M -tag:v hvc1 $FRAG frag_hevc_1080p60.mp4
"$F" -v error -y -f lavfi -i "gradients=size=3840x2160:c0=0x203060:c1=0x60a0d0:x0=0:y0=0:x1=3840:y1=2160" -frames:v 1 still_4k.png
# A crash mid-write: cut the file in the middle of the 4th fragment's mdat.
python3 - <<'PY'
import struct
d = open('frag_hevc_4k60.mp4', 'rb').read()
o, boxes = 0, []
while o + 8 <= len(d):
    s, t = struct.unpack('>I4s', d[o:o + 8])
    if s == 1: s = struct.unpack('>Q', d[o + 8:o + 16])[0]
    if s == 0: s = len(d) - o
    boxes.append((t.decode(), o, s)); o += s
m = [b for b in boxes if b[0] == 'mdat'][3]
cut = m[1] + m[2] // 2
open('frag_hevc_4k60_truncated.mp4', 'wb').write(d[:cut])
print('moof fragments:', sum(1 for b in boxes if b[0] == 'moof'), '; truncated at byte', cut, 'inside mdat #4')
PY
