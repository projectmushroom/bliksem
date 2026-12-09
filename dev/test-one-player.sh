#!/bin/bash
# One player, whatever happens: three launches at once, a player that is alive and not answering, a dead one's socket left behind.
# The real program in its own data folder with no key, so it never connects and makes no sound. Windows open for a moment.
# BLIKSEM_BIN picks what to run: a build, or the Omarchy launcher.
# Over ssh on Omarchy, set the session's environment first, as dev/e2e-omarchy.sh does.
B=${BLIKSEM_BIN:-$(cd "$(dirname "$0")/.." && pwd)/target/release/bliksem}
export BLIKSEM_DATA=$(mktemp -d); PIDS=; FAILED=0
# The launcher would tell the desktop about the players this test freezes and kills.
mkdir "$BLIKSEM_DATA/quiet"; printf '#!/bin/sh\n' > "$BLIKSEM_DATA/quiet/notify-send"; chmod +x "$BLIKSEM_DATA/quiet/notify-send"; export PATH="$BLIKSEM_DATA/quiet:$PATH"
check() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1: got '$2', wanted '$3'"; FAILED=1; fi; }
open() { "$B" window >/dev/null 2>>"$BLIKSEM_DATA/stderr" & PIDS="$PIDS $!"; }
alive() { n=0; for p in $PIDS; do kill -0 "$p" 2>/dev/null && n=$((n + 1)); done; echo $n; }
owner() { cat "$BLIKSEM_DATA/bliksem.lock"; }
answers() { "$B" status 2>/dev/null | grep -c '"playing"'; }
trap 'kill -CONT $(owner) 2>/dev/null; kill -9 $(owner) $PIDS 2>/dev/null; rm -rf "$BLIKSEM_DATA"' EXIT

open; open; open; sleep 6
check "three launches at once leave one player" "$(alive)" 1
check "and it answers" "$(answers)" 1
first=$(owner)

kill -STOP "$first"
"$B" window >/dev/null 2>>"$BLIKSEM_DATA/stderr"; code=$?
check "opening a stuck player fails" "$([ $code != 0 ] && echo yes)" yes
check "and starts nothing" "$(alive)" 1
check "and the log names the stuck one" "$(grep -c "\"not_answering\".*\"owner\":\"$first\"" "$BLIKSEM_DATA/bliksem.log")" 1
check "and any other word says it is stuck, not gone" "$("$B" status 2>&1 | grep -c "running and not answering")" 1
kill -CONT "$first"; sleep 1
check "it answers again once it can" "$(answers)" 1

kill -9 "$first"; sleep 1
check "a killed player leaves its socket" "$([ -S "$BLIKSEM_DATA/bliksem.sock" ] && echo yes)" yes
open; sleep 5
check "the next launch takes over" "$(alive)" 1
check "as a new player" "$([ "$(owner)" != "$first" ] && answers)" 1

"$B" quit >/dev/null; sleep 2
check "quit leaves nothing" "$(alive)" 0
open; sleep 5
check "and it opens again after a real exit" "$(answers)" 1
"$B" quit >/dev/null; sleep 1
[ $FAILED = 0 ] && echo "ALL GOOD"; exit $FAILED
