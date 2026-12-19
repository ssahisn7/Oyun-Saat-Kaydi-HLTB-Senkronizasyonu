#!/bin/bash
set -euo pipefail
cd -- "$(dirname -- "$0")"
id=io.github.ssahisn7.OyunSaat
prefix="$HOME/.local"
install -Dm755 oyun-saat "$prefix/bin/oyun-saat"
install -Dm644 "$id.png" "$prefix/share/icons/hicolor/256x256/apps/$id.png"
apps="$prefix/share/applications"
mkdir -p "$apps"
# Exec is not expanded by a shell. Quote the absolute user-specific path.
path="$prefix/bin/oyun-saat"
exec_path=$(printf '%s' "$path" | sed 's/[%]/%%/g;s/["$`\\]/\\&/g;s/\\/\\\\/g')
while IFS= read -r line; do
    if [[ $line == Exec=* ]]; then
        printf 'Exec="%s"\n' "$exec_path"
    else
        printf '%s\n' "$line"
    fi
done < "$id.desktop" > "$apps/$id.desktop"
if command -v update-desktop-database >/dev/null; then
    update-desktop-database "$apps"
fi
printf 'Oyun Saat kuruldu. %s\n' "$path"
