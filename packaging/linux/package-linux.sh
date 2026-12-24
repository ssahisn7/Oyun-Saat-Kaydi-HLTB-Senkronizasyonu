#!/bin/bash
set -euo pipefail
cd -- "$(dirname -- "$0")/../.."
version=$(awk -F'"' '/^version *=/ {print $2;exit}' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9]+)?$ ]]
id=io.github.ssahisn7.OyunSaat
deb="oyun-saat_${version}_amd64.deb"
folder="OyunSaat-${version}-linux-x64"
archive="$folder.tar.gz"
mkdir -p dist
for name in "$deb" "$archive"; do
    if [[ -e dist/$name || -L dist/$name ]]; then
        echo "Mevcut dosya korunuyor. dist/$name" >&2
        exit 1
    fi
done
python3 packaging/third-party-licenses.py --check
L=$HOME/.local/opt/webkit-dev/root/usr/lib/x86_64-linux-gnu
export PKG_CONFIG_PATH=$L/pkgconfig RUSTFLAGS="-L native=$L"
cargo build --release --locked
work=$(mktemp -d dist/.linux.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
root="$work/pkg"
bin="${CARGO_TARGET_DIR:-target}/release/oyun-saat"
install -Dm755 "$bin" "$root/usr/bin/oyun-saat"
install -Dm644 "packaging/linux/$id.desktop" "$root/usr/share/applications/$id.desktop"
install -Dm644 "packaging/linux/$id.png" "$root/usr/share/icons/hicolor/256x256/apps/$id.png"
install -Dm644 NOTICE.txt "$root/usr/share/doc/oyun-saat/copyright"
install -m644 LICENSE THIRD-PARTY-LICENSES.txt "$root/usr/share/doc/oyun-saat/"
mkdir -p "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<CONTROL
Package: oyun-saat
Version: $version
Architecture: amd64
Section: games
Priority: optional
Maintainer: Oyun Saat <ssahisn7@users.noreply.github.com>
Depends: libgtk-4-1 (>= 4.10), libwebkitgtk-6.0-4, libsoup-3.0-0, libsecret-1-0
Description: Oyun sürelerini kaydeden masaüstü uygulaması
 Oyun oturumlarını takip eder ve HowLongToBeat ile eşitler.
CONTROL
dpkg-deb --build --root-owner-group "$root" "$work/$deb"
install -Dm755 "$bin" "$work/$folder/oyun-saat"
install -m755 packaging/linux/install.sh "$work/$folder/"
install -m644 "packaging/linux/$id.desktop" "packaging/linux/$id.png" "$work/$folder/"
install -m644 LICENSE NOTICE.txt THIRD-PARTY-LICENSES.txt "$work/$folder/"
tar --owner=0 --group=0 -C "$work" -czf "$work/$archive" "$folder"
# Hard links fail if an output appeared while compiling.
ln "$work/$deb" "dist/$deb"
ln "$work/$archive" "dist/$archive"
printf '%s\n' "dist/$deb" "dist/$archive"
