#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(any(windows, test, feature = "check-win"))]
mod model;
#[cfg(any(windows, test, feature = "check-win"))]
mod hltb;
#[cfg(any(windows, feature = "check-win"))]
mod windows;

#[cfg(windows)]
fn main() {
    windows::run();
}

#[cfg(not(windows))]
fn main() {
    #[cfg(feature = "check-win")]
    let _ = windows::run as fn();
    eprintln!("Oyun Saat bu sürümde Windows için hazırlanmıştır.");
}
