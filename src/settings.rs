//! The settings file, which lists the programs the launcher can start and
//! the arguments each takes. See docs/design.md for its format.

use std::path::Path;

use serde::Deserialize;

/// What an argument holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A file or folder.
    Path,
    /// Anything else, passed as typed.
    Text,
}

/// One argument a program takes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Argument {
    /// The name shown above the suggestion list and used in the command
    /// line template.
    pub name: String,
    pub kind: Kind,
}

/// A program the launcher can start.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Program {
    pub name: String,
    /// The executable, document or URL, which may contain environment
    /// variables such as `%LOCALAPPDATA%`.
    pub path: String,
    /// The arguments, in the order they are typed.
    #[serde(default)]
    pub arguments: Vec<Argument>,
    /// The command line template, in which each `{name}` stands for that
    /// argument. Without one, the arguments are passed in order.
    #[serde(default)]
    command_line: Option<String>,
    /// Whether to start the program with `ShellExecuteExW` rather than
    /// `CreateProcessW`, for documents, URLs and Store apps.
    #[serde(default)]
    pub shell: bool,
}

impl Program {
    /// The command line template.
    pub fn command_line(&self) -> String {
        match &self.command_line {
            Some(template) => template.clone(),
            None => self
                .arguments
                .iter()
                .map(|a| format!("{{{}}}", a.name))
                .collect::<Vec<_>>()
                .join(" "),
        }
    }
}

/// The contents of the settings file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub programs: Vec<Program>,
}

/// The settings written on first run: no programs, for the user to add.
pub const DEFAULT: &str = "{\n  \"programs\": []\n}\n";

impl Settings {
    /// Reads settings from JSON, checking that program names are unique and
    /// so are each program's argument names.
    pub fn parse(text: &str) -> Result<Self, String> {
        let settings: Settings = serde_json::from_str(text).map_err(|e| e.to_string())?;
        for (i, program) in settings.programs.iter().enumerate() {
            if program.name.trim().is_empty() {
                return Err(format!("Program {} has no name.", i + 1));
            }
            let earlier = &settings.programs[..i];
            if earlier
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case(&program.name))
            {
                return Err(format!("More than one program is named {}.", program.name));
            }
            for (j, argument) in program.arguments.iter().enumerate() {
                if argument.name.trim().is_empty() {
                    return Err(format!(
                        "Argument {} of {} has no name.",
                        j + 1,
                        program.name
                    ));
                }
                if program.arguments[..j]
                    .iter()
                    .any(|a| a.name.eq_ignore_ascii_case(&argument.name))
                {
                    return Err(format!(
                        "{} has more than one argument named {}.",
                        program.name, argument.name
                    ));
                }
            }
        }
        Ok(settings)
    }

    /// Reads the settings file at `path`, first creating it with the
    /// default settings if it doesn't exist.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // If the file can't be written, the defaults still apply to
                // this run.
                if let Some(folder) = path.parent() {
                    let _ = std::fs::create_dir_all(folder);
                }
                let _ = std::fs::write(path, DEFAULT);
                DEFAULT.to_owned()
            }
            Err(e) => return Err(e.to_string()),
        };
        // A byte order mark, as Notepad once wrote, is not JSON.
        Self::parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_read_with_its_arguments() {
        assert!(Settings::parse(DEFAULT).unwrap().programs.is_empty());
        let settings = Settings::parse(
            r#"{"programs": [{"name": "code",
                "path": "%LOCALAPPDATA%\\Programs\\Microsoft VS Code\\Code.exe",
                "arguments": [{"name": "Folder", "kind": "path"}],
                "commandLine": "{Folder}"}]}"#,
        )
        .unwrap();
        let code = &settings.programs[0];
        assert_eq!(code.name, "code");
        assert_eq!(code.arguments[0].name, "Folder");
        assert_eq!(code.arguments[0].kind, Kind::Path);
        assert_eq!(code.command_line(), "{Folder}");
        assert!(!code.shell);
    }

    #[test]
    fn the_command_line_defaults_to_the_arguments_in_order() {
        let settings = Settings::parse(
            r#"{"programs": [
                {"name": "ssh", "path": "ssh.exe", "arguments": [
                    {"name": "Host", "kind": "text"},
                    {"name": "Command", "kind": "text"}
                ]},
                {"name": "Calculator", "path": "calc.exe", "shell": true}
            ]}"#,
        )
        .unwrap();
        assert_eq!(settings.programs[0].command_line(), "{Host} {Command}");
        assert_eq!(settings.programs[1].command_line(), "");
        assert!(settings.programs[1].shell);
    }

    #[test]
    fn mistakes_are_reported() {
        let error = |text: &str| Settings::parse(text).unwrap_err();
        assert!(error("{").contains("EOF"));
        assert!(
            error(r#"{"programs": [{"name": "A", "path": "a", "colour": 1}]}"#).contains("colour")
        );
        assert!(
            error(r#"{"programs": [{"name": "A", "path": "a", "arguments": [{"name": "B", "kind": "number"}]}]}"#)
                .contains("number")
        );
        assert_eq!(
            error(r#"{"programs": [{"name": " ", "path": "a"}]}"#),
            "Program 1 has no name."
        );
        assert_eq!(
            error(
                r#"{"programs": [{"name": "Code", "path": "a"}, {"name": "code", "path": "b"}]}"#
            ),
            "More than one program is named code."
        );
        assert_eq!(
            error(
                r#"{"programs": [{"name": "A", "path": "a", "arguments": [{"name": "", "kind": "text"}]}]}"#
            ),
            "Argument 1 of A has no name."
        );
        assert_eq!(
            error(
                r#"{"programs": [{"name": "A", "path": "a", "arguments": [
                    {"name": "X", "kind": "text"}, {"name": "x", "kind": "path"}]}]}"#
            ),
            "A has more than one argument named x."
        );
    }

    #[test]
    fn a_missing_file_is_created_with_the_defaults() {
        let folder = std::env::temp_dir().join(format!("launcher-settings-{}", std::process::id()));
        let path = folder.join("settings.json");
        let _ = std::fs::remove_dir_all(&folder);
        let settings = Settings::load(&path).unwrap();
        assert!(settings.programs.is_empty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT);

        std::fs::write(&path, format!("\u{feff}{DEFAULT}")).unwrap();
        assert!(
            Settings::load(&path).is_ok(),
            "a byte order mark is skipped"
        );
        std::fs::write(&path, "[]").unwrap();
        assert!(Settings::load(&path).is_err());
        assert!(Settings::load(&folder).is_err(), "a folder can't be read");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
