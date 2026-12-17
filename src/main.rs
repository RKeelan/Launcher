//! Launcher: a keyboard launcher for Windows. See docs/design.md.

// A GUI-subsystem program, so starting it never opens a console window.
#![windows_subsystem = "windows"]

mod editor;
mod matching;
mod render;
mod samples;
mod shorten;
mod timing;
mod ui;
mod window;

fn main() {
    window::run(timing::Timing::from_env());
}
