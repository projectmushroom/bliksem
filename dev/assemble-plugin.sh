#!/bin/bash
# Assemble from the native release builds. The binaries and cargo metadata stay together.
set -euo pipefail
version=${1:?version}
dist=${2:?artifact directory}
out=${3:?output directory}
mkdir -p "$out/bin"
for arch in aarch64 x86_64; do
  mkdir -p "$out/bin/$arch"
  install -m 755 "$dist/bliksem-$arch" "$out/bin/$arch/bliksem"
done
install -m 755 packaging/omarchy/launcher "$out/bin/bliksem"
cp packaging/omarchy/projectmushroom.bliksem/* assets/FONT-LICENSE.txt "$out/"
python3 - "$version" "$out" "$dist" <<'PY'
import json, pathlib, sys
version, out, dist = sys.argv[1], pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
manifest = out / 'manifest.json'
data = json.loads(manifest.read_text())
data['version'] = version
manifest.write_text(json.dumps(data, indent=2) + '\n')
packages = set()
for arch in ('x86_64', 'aarch64'):
    for package in json.loads((dist / (arch + '.json')).read_text())['packages']:
        if package['name'] != 'bliksem':
            packages.add(f"{package['name']} {package['version']}: {package['license'] or 'see the package'}")
(out / 'THIRD-PARTY.txt').write_text('Packages from crates.io\n\n' + '\n'.join(sorted(packages)) + '\n')
PY
