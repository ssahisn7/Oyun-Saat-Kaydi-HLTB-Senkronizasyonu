#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
exe=${1:?kullanım: packaging/package-windows.sh <OyunSaat.exe> <WebView2Loader.dll>}
dll=${2:?kullanım: packaging/package-windows.sh <OyunSaat.exe> <WebView2Loader.dll>}
version=$(awk -F'"' '/^version *=/ {print $2;exit}' Cargo.toml)
zip="$PWD/dist/OyunSaat-$version-windows-x64.zip"
[[ ! -e $zip ]] || { echo "Mevcut dosya korunuyor. $zip" >&2; exit 1; }
python3 packaging/third-party-licenses.py --check
mkdir -p dist
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
install -m755 "$exe" "$work/OyunSaat.exe"
install -m644 "$dll" "$work/WebView2Loader.dll"
for name in LICENSE NOTICE THIRD-PARTY-LICENSES; do
    sed 's/$/\r/' "${name%.txt}$([[ $name == LICENSE ]] || echo .txt)" > "$work/$name.txt"
done
(cd "$work" && zip -qX "$zip" OyunSaat.exe WebView2Loader.dll LICENSE.txt NOTICE.txt THIRD-PARTY-LICENSES.txt)
printf '%s\n' "$zip"
