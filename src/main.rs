#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, target_os = "linux", test, feature = "check-win"))]
mod model;
#[cfg(any(windows, target_os = "linux", feature = "check-win"))]
mod storage;
#[cfg(any(windows, target_os = "linux", test, feature = "check-win"))]
mod hltb;
#[cfg(any(windows, feature = "check-win"))]
mod windows;

#[cfg(windows)]
fn main() {
    windows::run();
}

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "linux")]
fn main() {
    #[cfg(feature = "check-win")]
    let _ = windows::run as fn();
    linux::run();
}

#[cfg(not(any(windows, target_os = "linux")))]
fn main() {
    #[cfg(feature = "check-win")]
    let _ = windows::run as fn();
    eprintln!("Oyun Saat bu sürümde Windows için hazırlanmıştır.");
}

// Exercise the same geometry without linking Win32 on the host.
#[cfg(any(target_os = "linux", all(test, not(any(windows, feature = "check-win")))))]
#[path = "windows/gfx/layout.rs"]
mod layout;

mod update;
