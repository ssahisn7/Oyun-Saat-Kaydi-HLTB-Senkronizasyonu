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
if not exist dist mkdir dist
copy /y target\x86_64-pc-windows-msvc\release\oyun-saat.exe dist\OyunSaat.exe >nul
if errorlevel 1 exit /b 1
echo Hazir: dist\OyunSaat.exe
