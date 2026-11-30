#!/bin/zsh
# Builds an ad-hoc signed .app around the spike binary and launches it through
# LaunchServices, so TCC attributes it to the bundle itself instead of the
# terminal. Default arguments call only the CGPreflight* functions (no prompt).
#   ./permprobe.sh                      # preflight only, never prompts
#   ./permprobe.sh perm request=1 taps=1   # WILL show the system prompts
B=${CAPTURE_SPIKE_BIN:-$HOME/.cargo-target/release/capture-spike}
app=out/PermProbe.app
rm -rf $app; mkdir -p $app/Contents/MacOS
cp $B $app/Contents/MacOS/PermProbe
cat > $app/Contents/Info.plist <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.spike.capture.permprobe</string>
<key>CFBundleName</key><string>PermProbe</string>
<key>CFBundleExecutable</key><string>PermProbe</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
<key>NSMicrophoneUsageDescription</key><string>Spike: records the microphone as a separate track.</string>
</dict></plist>
PL
codesign --force --sign - $app 2>&1 | tail -1
[ $# -eq 0 ] && set -- perm
rm -f out/permprobe.out
open -W -n $app --stdout $PWD/out/permprobe.out --stderr $PWD/out/permprobe.out --args "$@"
cat out/permprobe.out
