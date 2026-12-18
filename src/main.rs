//! Launcher: a keyboard launcher for Windows. See docs/design.md.

// A GUI-subsystem program, so starting it never opens a console window.
#![windows_subsystem = "windows"]

mod editor;
mod files;
mod history;
mod install;
mod launch;
mod listen;
mod listing;
mod matching;
mod render;
#[cfg(test)]
mod samples;
mod settings;
mod shorten;
mod timing;
mod ui;
mod window;

fn main() {
    // Only these three words are recognised, so no argument parser is loaded.
    match std::env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|a| a.to_str())
    {
        Some("install") => install::run_install(),
        Some("uninstall") => install::run_uninstall(),
        Some("listen") => listen::run(),
        _ => window::run(timing::Timing::from_env()),
    }
}
