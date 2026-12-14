#!/bin/bash
# Exercise the real CLI with two isolated libraries, optionally through a running player.
set -euo pipefail
B=${BLIKSEM_BIN:-"$(cd "$(dirname "$0")/.." && pwd)/target/debug/bliksem"}
tmp=$(mktemp -d)
export BLIKSEM_DATA=$tmp/receiver
cleanup() {
  if [[ -n ${pid:-} ]]; then "$B" quit >/dev/null 2>&1 || true; wait "$pid" || true; fi
  rm -rf "$tmp"
}
trap cleanup EXIT
mkdir "$tmp/sender" "$BLIKSEM_DATA"
python3 - "$tmp" <<'PY'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
song = dict(artist='Düsseldorf', title='Track', channel='Test', date=1234.5)
sender = dict(key='private-sender', seconds={'techno': 120}, likes=[dict(song, id=1)],
              heard=[dict(song, trackID=i) for i in range(5000)])
(root / 'sender/state.json').write_text(json.dumps(sender))
(root / 'receiver/state.json').write_text(json.dumps(dict(key='private-receiver', seconds={'techno': 60}, volume=35)))
PY
BLIKSEM_DATA=$tmp/sender "$B" export > "$tmp/library"
if grep -q 'private-' "$tmp/library"; then exit 1; fi
if [[ ${1:-} == --live ]]; then
  BLIKSEM_UPDATE_URL=http://127.0.0.1:9 "$B" --quit-after 30 >"$tmp/out" 2>&1 & pid=$!
  for _ in {1..50}; do [[ -S "$BLIKSEM_DATA/bliksem.sock" ]] && break; sleep .1; done
  "$B" status >/dev/null
fi
"$B" import < "$tmp/library"
"$B" import < "$tmp/library"
if "$B" import < "$tmp/sender/state.json" 2>/dev/null; then exit 1; fi
"$B" export > "$tmp/merged"
python3 - "$tmp" <<'PY'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
data = json.loads((root / 'receiver/state.json').read_text())
assert data['key'] == 'private-receiver' and data['volume'] == 35
assert data['seconds']['techno'] == 180
merged = json.loads((root / 'merged').read_text())
assert len(merged['likes']) == 1 and len(merged['heard']) == 5000
assert merged['likes'][0]['artist'] == 'Düsseldorf'
assert 'key' not in merged and 'volume' not in merged
PY
echo 'Library merge passed'
