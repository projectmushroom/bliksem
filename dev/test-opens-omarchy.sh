#!/bin/bash
# The four ways the bar can open the player, on a real Omarchy desktop: drawer, window, own workspace, fullscreen.
# Own data folder and no key, so no sound. It opens windows and changes workspace for a few seconds, then puts you back.
# Hands off while it runs: it checks where keyboard focus is. BLIKSEM_BIN picks the build. Over ssh, set the session up
# first as dev/e2e-omarchy.sh does.
# Start on a workspace that has a window: an empty one is already "a workspace of its own", and the checks after it go wrong.
B=${BLIKSEM_BIN:-$(cd "$(dirname "$0")/.." && pwd)/target/release/bliksem}
export BLIKSEM_DATA=$(mktemp -d); FAILED=0
check() { if [ "$2" = "$3" ]; then echo "ok    $1"; else echo "FAIL  $1: got '$2', wanted '$3'"; FAILED=1; fi; }
ws() { hyprctl -j activeworkspace | python3 -c 'import json,sys;print(json.load(sys.stdin)["id"])'; }
go() { hyprctl eval "hl.dispatch(hl.dsp.focus({ workspace = '$1' }))" >/dev/null; sleep 1; }
focus() { hyprctl -j activewindow | python3 -c 'import json,sys;print(json.load(sys.stdin).get("class",""))'; }
# One line about our window: how many, and for the first one whether it floats, its size, fullscreen and workspace.
win() { hyprctl -j clients | python3 -c 'import json,sys
c=[c for c in json.load(sys.stdin) if c["class"]=="bliksem"]
print(len(c), *([c[0]["floating"], "%dx%d" % tuple(c[0]["size"]), c[0]["fullscreen"], c[0]["workspace"]["id"]] if c else []))'; }
# Whether the drawer sits whole inside the screen and clear of the bar.
clear_of_bar() { python3 -c 'import json,sys,subprocess as s
j=lambda *a: json.loads(s.check_output(("hyprctl","-j")+a))
c=next(c for c in j("clients") if c["class"]=="bliksem"); m=next(m for m in j("monitors") if m["focused"])
l,t,r,b=m["reserved"]; x,y=c["at"][0]-m["x"],c["at"][1]-m["y"]; w,h=c["size"]
print(x>=l and y>=t and x+w<=m["width"]/m["scale"]-r and y+h<=m["height"]/m["scale"]-b)'; }
HOME_WS=$(ws)
trap '"$B" quit >/dev/null 2>&1; sleep .5; go "$HOME_WS"; rm -rf "$BLIKSEM_DATA"' EXIT

"$B" window drawer >/dev/null 2>&1 & sleep 3
check "the drawer floats at its own size, here" "$(win)" "1 True 880x660 0 $HOME_WS"
check "inside the screen and clear of the bar" "$(clear_of_bar)" True
check "and has the keyboard" "$(focus)" bliksem
"$B" window drawer >/dev/null; sleep 1
check "a second click puts it away" "$(win)" 0
check "the player stays" "$("$B" status | grep -c '"playing"')" 1
"$B" window drawer >/dev/null; sleep 2
check "a third brings it back" "$(win)" "1 True 880x660 0 $HOME_WS"
go empty; go "$HOME_WS"
check "looking elsewhere puts it away" "$(win)" 0

"$B" window workspace >/dev/null; sleep 2
OWN=$(ws)
check "a workspace of its own, and you go with it" "$([ "$OWN" != "$HOME_WS" ] && win)" "1 False $(win | cut -d' ' -f3) 0 $OWN"
go "$HOME_WS"; sleep 2
check "it still answers with its window out of sight" "$("$B" status 2>/dev/null | grep -c '"playing"')" 1
"$B" window fullscreen >/dev/null; sleep 2
check "asked another way, it opens that way: fullscreen here" "$(win | cut -d' ' -f1,2,4,5)" "1 False 2 $HOME_WS"
"$B" window >/dev/null; sleep 1
check "a click on it puts it away" "$(win)" 0
"$B" window >/dev/null; sleep 2
check "said nothing: the way set in the player, a drawer until you change it" "$(win)" "1 True 880x660 0 $HOME_WS"
check "hyprland took every placing" "$(grep '"place"' "$BLIKSEM_DATA/bliksem.log" | grep -vc '"said":"ok"')" 0
[ $FAILED = 0 ] && echo "ALL GOOD"; exit $FAILED
