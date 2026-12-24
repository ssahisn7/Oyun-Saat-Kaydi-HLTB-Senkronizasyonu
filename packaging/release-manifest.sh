#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1:?kullanım: packaging/release-manifest.sh <sürüm>}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(\.[0-9]+)?$ ]] || { echo 'Geçersiz sürüm.' >&2; exit 1; }
out="dist/update-$version"
for name in LICENSE.txt NOTICE.txt THIRD-PARTY-LICENSES.txt; do
    unzip -l "dist/OyunSaat-$version-windows-x64.zip" "$name" >/dev/null || { echo "Zip içinde $name yok." >&2; exit 1; }
done
mkdir -p "$out"
unzip -p "dist/OyunSaat-$version-windows-x64.zip" OyunSaat.exe > "$out/OyunSaat.exe"
unzip -p "dist/OyunSaat-$version-windows-x64.zip" WebView2Loader.dll > "$out/WebView2Loader.dll"
cp "dist/oyun-saat_${version}_amd64.deb" "$out/"
python3 - "$version" "$out" <<'PY'
import hashlib,json,sys
from pathlib import Path
version,folder=sys.argv[1:]
p=Path(folder)
def entry(name):
    data=(p/name).read_bytes()
    return dict(asset=name,sha256=hashlib.sha256(data).hexdigest(),size=len(data))
(p/'update-manifest.json').write_text(json.dumps(dict(version=version,windows=[entry('OyunSaat.exe'),entry('WebView2Loader.dll')],linux_deb=entry(f'oyun-saat_{version}_amd64.deb')),separators=(',',':'))+'\n')
PY
cargo run --offline --example update-sign -- sign "$HOME/KEYS/oyun-saat-guncelleme.key" "$out/update-manifest.json"
printf 'Release’e yüklenecek dosyalar:\n'
printf '%s\n' "$out/update-manifest.json" "$out/update-manifest.json.sig" "$out/OyunSaat.exe" "$out/WebView2Loader.dll"
printf '.deb zaten release’te: oyun-saat_%s_amd64.deb\n' "$version"
