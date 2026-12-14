#!/bin/bash
# Usage: packaging/mac/release.sh 1.0.0 builds target/BLIKSEM-1.0.0.dmg, tags v1.0.0 and publishes a GitHub release.
# Packaging and publication now run in the tag workflow.
set -eo pipefail
cd "$(dirname "$0")/../.."
V=${1:?version, e.g. 1.0.0}
[ "$V" = "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)" ] || { echo "Cargo.toml doesn't say version $V"; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "commit first, working tree is dirty"; exit 1; }
git tag -a "v$V" -m "BLIKSEM $V"
git push -q origin "v$V"
echo "Pushed v$V. GitHub Actions will test, package and publish the release."
