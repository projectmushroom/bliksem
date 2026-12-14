#!/bin/bash
# Run on Omarchy with BLIKSEM_BIN set to the build to measure. No user data or real radio.
set -euo pipefail
cd "$(dirname "$0")/.."
B=${BLIKSEM_BIN:-"$PWD/target/release/bliksem"}
export XDG_RUNTIME_DIR=/run/user/$(id -u) WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-wayland-1}
export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus
export HYPRLAND_INSTANCE_SIGNATURE=$(ls "$XDG_RUNTIME_DIR/hypr" | head -1)
if pgrep -x bliksem >/dev/null; then echo "Another player is running"; exit 1; fi
export BLIKSEM_DATA=$(mktemp -d) PIPEWIRE_NODE=bliksem_bench_$$
export BLIKSEM_UPDATE_URL=http://127.0.0.1:9
unset LISTENBRAINZ_TOKEN
port=$((20000 + $$ % 20000))
cleanup() {
  "$B" quit >/dev/null 2>&1 || true
  if [[ -n ${fake:-} ]]; then kill "$fake" 2>/dev/null || true; fi
  if [[ -n ${sink:-} ]]; then pactl unload-module "$sink" || true; fi
  rm -rf "$BLIKSEM_DATA"
}
trap cleanup EXIT
sink=$(pactl load-module module-null-sink sink_name="$PIPEWIRE_NODE")
ffmpeg -loglevel error -f lavfi -i anullsrc=r=44100:cl=stereo -t 65 -b:a 128k -write_xing 0 -id3v2_version 0 "$BLIKSEM_DATA/silence.mp3"
python3 dev/fake-icecast.py "$BLIKSEM_DATA/silence.mp3" "$port" & fake=$!
echo '{"channels":[{"id":36,"name":"Techno","key":"techno","asset_url":null}]}' > "$BLIKSEM_DATA/state.json"
"$B" window drawer --stream "http://127.0.0.1:$port/test" --quit-after 80 >"$BLIKSEM_DATA/out" 2>&1 & pid=$!
sleep 4
"$B" next >/dev/null
sleep 5
address() {
  hyprctl -j clients | python3 -c 'import json,sys; print(next((c["address"] for c in json.load(sys.stdin) if c["pid"] == int(sys.argv[1])), ""))' "$pid"
}
addr=$(address)
if [[ -n $addr ]]; then
  hyprctl eval "hl.dispatch(hl.dsp.window.close({ window = 'address:$addr' }))" >/dev/null
  sleep 2
fi
[[ -z $(address) ]]
"$B" status | grep -q '"playing":true'
python3 - "$pid" <<'PY'
import os, sys, time
def cpu():
    fields = open('/proc/' + sys.argv[1] + '/stat').read().split()
    return (int(fields[13]) + int(fields[14])) / os.sysconf('SC_CLK_TCK')
before, start = cpu(), time.monotonic()
time.sleep(30)
print("Hidden player CPU %.2f%% over 30 s" % (100 * (cpu() - before) / (time.monotonic() - start)))
PY
"$B" status | grep -q '"playing":true'
grep '"audio_health"' "$BLIKSEM_DATA/bliksem.log" || true
