#!/bin/bash
# Called with a private staging directory beside the installed app.
set -euo pipefail
cd "$1"
version=$2
expected=$3
image="$PWD/update.dmg"
mount="$PWD/mount"
bundle="$PWD/BLIKSEM.app"
trap 'if [[ -d "$mount" ]]; then /usr/bin/hdiutil detach -quiet "$mount" || true; fi; /bin/rm -f "$image"' EXIT
# The packaging test supplies the freshly built image in this private directory.
if [[ ! -f "$image" ]]; then
  /usr/bin/curl -q --proto '=https' --fail --silent --show-error --location --max-time 180 --max-filesize 268435456 \
    "https://github.com/projectmushroom/bliksem/releases/download/v$version/BLIKSEM-$version.dmg" -o "$image"
fi
actual=$(/usr/bin/shasum -a 256 "$image")
[[ ${actual%% *} == "$expected" ]] || exit 1
/usr/bin/hdiutil attach -quiet -readonly -nobrowse -noautoopen -mountpoint "$mount" "$image"
[[ -d "$mount/BLIKSEM.app" && ! -L "$mount/BLIKSEM.app" ]] || exit 1
/usr/bin/ditto "$mount/BLIKSEM.app" "$bundle"
/usr/bin/codesign --verify --deep --strict "$bundle"
plist="$bundle/Contents/Info.plist"
[[ $(/usr/bin/plutil -extract CFBundleIdentifier raw "$plist") == za.bliksem.app ]] || exit 1
[[ $(/usr/bin/plutil -extract CFBundleShortVersionString raw "$plist") == "$version" ]] || exit 1
[[ $(/usr/bin/plutil -extract CFBundleExecutable raw "$plist") == Bliksem ]] || exit 1
[[ -x "$bundle/Contents/MacOS/Bliksem" && ! -L "$bundle/Contents/MacOS/Bliksem" ]] || exit 1
/usr/bin/file -b "$bundle/Contents/MacOS/Bliksem" | /usr/bin/grep -q "$(/usr/bin/uname -m)"
