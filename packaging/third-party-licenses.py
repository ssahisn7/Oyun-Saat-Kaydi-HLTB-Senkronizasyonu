#!/usr/bin/env python3
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"
STATIC = ROOT / "packaging/licenses"
TARGETS = ["x86_64-unknown-linux-gnu", "x86_64-pc-windows-gnu", "x86_64-pc-windows-msvc"]
LINE = "=" * 78


def cargo(*args):
    return subprocess.run(["cargo", *args], cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True).stdout


def shipped():
    found = set()
    for target in TARGETS:
        tree = cargo("tree", "--locked", "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}")
        for line in tree.splitlines():
            if line.strip():
                name, version = line.split()[:2]
                found.add((name, version.removeprefix("v")))
    return found


def license_files(folder):
    files = [p for p in folder.iterdir() if p.is_file()]
    names = {p.name.upper(): p for p in files}
    mit = [p for n, p in names.items() if n.startswith("LICENSE-MIT")]
    main = mit or [p for n, p in names.items() if n in ("LICENSE", "LICENSE.TXT", "LICENSE.MD")]
    extra = [p for n, p in names.items() if n.startswith(("COPYRIGHT", "NOTICE", "LICENSE-UNICODE"))]
    return sorted(main), sorted(extra)


def read(path):
    return "\n".join(l.rstrip() for l in path.read_text(encoding="utf-8").strip().splitlines())


def build():
    wanted = shipped()
    groups = {}
    for p in json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]:
        key = (p["name"], p["version"])
        if key not in wanted or p["source"] is None:
            continue
        main, extra = license_files(Path(p["manifest_path"]).parent)
        if not main:
            sys.exit(f"Lisans dosyası bulunamadı: {key[0]} {key[1]}")
        text = "\n\n".join(read(f) for f in main + extra)
        groups.setdefault(text, []).append(f"{key[0]} {key[1]} ({p['license']})")
    parts = ["Oyun Saat - üçüncü taraf lisansları\n\n"
             "Dağıtılan programlar aşağıdaki bileşenleri içerir. MIT seçeneği sunan\n"
             "çift lisanslı paketlerde MIT seçildi."]

    def section(title, text):
        parts.append(f"{LINE}\n{title}\n{LINE}\n\n{text}")

    for text, names in sorted(groups.items(), key=lambda g: sorted(g[1])):
        section("\n".join(sorted(names)), text)
    section("Rust standart kütüphanesi (MIT OR Apache-2.0)\nCopyright (c) The Rust Project Developers\n"
            "https://github.com/rust-lang/rust", read(STATIC / "rust-LICENSE-MIT.txt"))
    section("Yalnız Windows: Microsoft Edge WebView2 (WebView2Loader.dll)",
            read(STATIC / "webview2-LICENSE.txt") + "\n\n" + read(STATIC / "webview2-NOTICE.txt"))
    section("Yalnız MinGW ile derlenen Windows sürümü: mingw-w64", read(STATIC / "mingw-w64-copyright.txt"))
    section("Yalnız MinGW ile derlenen Windows sürümü: libgcc\n"
            "(GPL-3.0-or-later WITH GCC-exception-3.1; GPL metni LICENSE dosyasında)",
            read(STATIC / "gcc-runtime-exception.txt"))
    return "\n\n".join(parts) + "\n"


text = build()
if sys.argv[1:] == ["--check"]:
    if not OUT.exists() or OUT.read_text(encoding="utf-8") != text:
        sys.exit("THIRD-PARTY-LICENSES.txt eski. Çalıştır: python3 packaging/third-party-licenses.py")
else:
    OUT.write_text(text, encoding="utf-8", newline="\n")
