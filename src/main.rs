#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod gui;

#[cfg(not(windows))]
fn main() {
    eprintln!("This GUI binary targets Windows (x86_64-pc-windows-gnu). Run `cargo test --lib` on Linux.");
}

#[cfg(windows)]
fn main() -> eframe::Result<()> {
    gui::run()
}
