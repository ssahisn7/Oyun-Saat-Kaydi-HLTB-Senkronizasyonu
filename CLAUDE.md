# Oyun Saat

Windows oyun süresi takipçisi (Rust). Kod Codex ile yazıldı.

## Linux'tan Windows exe derleme

Root gerekmez. mingw-w64 Ubuntu paketleri `~/.local/opt/mingw-w64/root` altına açıldı (`apt-get download` + `dpkg -x`), Rust hedefi `x86_64-pc-windows-gnu`.

```bash
R=$HOME/.local/opt/mingw-w64/root/usr; export PATH=$R/bin:$PATH
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
  cargo build --release --locked --target x86_64-pc-windows-gnu
cp target/x86_64-pc-windows-gnu/release/oyun-saat.exe dist/OyunSaat.exe
```

Exe yalnız Windows sistem DLL'lerine bağlı, tek dosya.

Güncel sayaç: 0_03

## Yapılanlar
- 0_01: Linux'ta mingw-w64 ile Windows için çapraz derleme yapıldı, dist/OyunSaat.exe üretildi (cargo test 5/5 geçti; Windows'ta henüz çalıştırılmadı).
- 0_02: GitHub'da gizli ssahisn7/oyun-saat deposu açıldı, kod pushlandı, OyunSaat.exe v0.1.0 Release'e eklendi.
- 0_03: Kullanıcının isteğiyle GitHub deposu herkese açık yapıldı.
