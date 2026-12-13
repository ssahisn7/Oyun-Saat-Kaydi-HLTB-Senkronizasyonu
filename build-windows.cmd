@echo off
setlocal
cd /d "%~dp0"
where cargo >nul 2>&1
if errorlevel 1 (
    echo Rust Cargo bulunamadi. Derleme icin rustup.rs uzerinden Rust kurulu olmali.
    exit /b 1
)
cargo build --release --locked --target x86_64-pc-windows-msvc
if errorlevel 1 exit /b 1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0package-windows.ps1" -ExePath "target\x86_64-pc-windows-msvc\release\oyun-saat.exe"
if errorlevel 1 exit /b 1
