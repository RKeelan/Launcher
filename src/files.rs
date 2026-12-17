//! Where the settings and history files are.

use std::ffi::OsString;
use std::path::PathBuf;

/// The environment variable naming a folder that holds both files instead,
/// as for testing and measuring with sample data.
pub const VARIABLE: &str = "LAUNCHER_DATA";

#[derive(Debug, PartialEq, Eq)]
pub struct Files {
    pub settings: PathBuf,
    pub history: PathBuf,
}

impl Files {
    /// The files: `%APPDATA%\Launcher\settings.json` and
    /// `%LOCALAPPDATA%\Launcher\history.json`, unless `LAUNCHER_DATA` names
    /// a folder.
    pub fn from_env() -> Self {
        Self::new(&|name| std::env::var_os(name))
    }

    fn new(variable: &dyn Fn(&str) -> Option<OsString>) -> Self {
        if let Some(folder) = variable(VARIABLE) {
            let folder = PathBuf::from(folder);
            return Files {
                settings: folder.join("settings.json"),
                history: folder.join("history.json"),
            };
        }
        let folder = |name| {
            let base = variable(name).map(PathBuf::from).unwrap_or_default();
            base.join("Launcher")
        };
        Files {
            settings: folder("APPDATA").join("settings.json"),
            history: folder("LOCALAPPDATA").join("history.json"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_are_in_the_users_app_data() {
        let files = Files::new(&|name| match name {
            "APPDATA" => Some(r"C:\Users\A\AppData\Roaming".into()),
            "LOCALAPPDATA" => Some(r"C:\Users\A\AppData\Local".into()),
            _ => None,
        });
        assert_eq!(
            files.settings,
            PathBuf::from(r"C:\Users\A\AppData\Roaming\Launcher\settings.json")
        );
        assert_eq!(
            files.history,
            PathBuf::from(r"C:\Users\A\AppData\Local\Launcher\history.json")
        );
    }

    #[test]
    fn launcher_data_names_one_folder_for_both() {
        let files = Files::new(&|name| (name == VARIABLE).then(|| r"D:\Samples".into()));
        assert_eq!(files.settings, PathBuf::from(r"D:\Samples\settings.json"));
        assert_eq!(files.history, PathBuf::from(r"D:\Samples\history.json"));
        assert!(Files::from_env().settings.ends_with("settings.json"));
    }
}
