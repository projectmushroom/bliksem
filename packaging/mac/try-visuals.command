#!/bin/bash
# Build a test copy alongside the installed player. Never open a DI.fm stream.
set -euo pipefail
cd "$(dirname "$0")/../.."
if [[ $(uname -s) != Darwin ]]; then
  echo "Run this on a Mac with Rust (rustup) and Xcode Command Line Tools."
  exit 1
fi
export PATH="$HOME/.cargo/bin:$PATH"
if ! command -v rustup >/dev/null || ! xcrun --find swift >/dev/null; then
  echo "Install rustup and Xcode Command Line Tools to build BLIKSEM."
  exit 1
fi
echo "1  Night Drive (silent demo)"
echo "2  System audio (macOS 14.2 or later)"
read -r -p "Choose 1 or 2 [1] " mode
case "${mode:-1}" in
  1) args=(--demo --night-drive) ;;
  2) args=(--system) ;;
  *) exit 1 ;;
esac
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1) packaging/mac/build.sh
codesign --verify --deep --strict target/BLIKSEM.app
lipo target/BLIKSEM.app/Contents/MacOS/Bliksem -verify_arch arm64 x86_64
open -n "$PWD/target/BLIKSEM.app" --args "${args[@]}"
