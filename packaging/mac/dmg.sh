#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."
V=${1:?version}
[[ "$V" == "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)" ]] || exit 1
VERSION="$V" packaging/mac/build.sh
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
cp -R target/BLIKSEM.app "$STAGE/"
ln -s /Applications "$STAGE/Applications"
DMG="target/BLIKSEM-$V.dmg"
rm -f "$DMG"
hdiutil create -quiet -volname "BLIKSEM $V" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
codesign --verify --deep --strict target/BLIKSEM.app
mkdir "$STAGE/check"
cp "$DMG" "$STAGE/check/update.dmg"
if bash packaging/mac/stage-update.sh "$STAGE/check" "$V" invalid; then
  echo "Updater accepted a mismatched digest" >&2
  exit 1
fi
cp "$DMG" "$STAGE/check/update.dmg"
bash packaging/mac/stage-update.sh "$STAGE/check" "$V" "$(shasum -a 256 "$DMG" | cut -d' ' -f1)"
lipo "$STAGE/check/BLIKSEM.app/Contents/MacOS/Bliksem" -verify_arch x86_64 arm64
