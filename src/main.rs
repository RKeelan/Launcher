//! Launcher: a keyboard launcher for Windows. See docs/design.md.

// A GUI-subsystem program, so starting it never opens a console window.
#![windows_subsystem = "windows"]

/// The name of the app, as the window and the Start-menu shortcut show it.
const APP_NAME: &str = "Launcher";

fn main() {
    let _ = APP_NAME;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_name_is_launcher() {
        assert_eq!(APP_NAME, "Launcher");
    }
}
