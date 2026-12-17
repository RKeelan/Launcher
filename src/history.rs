//! The history file: when each program was last started, and the values used
//! for each of its arguments, each with when it was last used. See
//! docs/design.md for its format.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::settings::{Kind, Program};

/// The most values kept for one argument; the least recently used go first.
const KEEP: usize = 500;

/// Times are in seconds since 1970, in UTC.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    #[serde(default)]
    programs: BTreeMap<String, ProgramHistory>,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ProgramHistory {
    #[serde(default)]
    last_used: u64,
    /// For each argument, by name, each value and when it was last used.
    #[serde(default)]
    arguments: BTreeMap<String, BTreeMap<String, u64>>,
}

impl History {
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    /// Reads the history file at `path`. A missing file is an empty history.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// Writes the history to `path`, through a temporary file renamed over
    /// the old one, so a failure part way leaves the old history whole.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, text)?;
        std::fs::rename(&temporary, path)
    }

    /// The indices of `programs`, most recently started first. Programs never
    /// started follow, in the order the settings list them.
    pub fn order(&self, programs: &[Program]) -> Vec<usize> {
        let mut order: Vec<usize> = (0..programs.len()).collect();
        order.sort_by_key(|&i| {
            let used = find(&self.programs, &programs[i].name).map(|p| p.last_used);
            std::cmp::Reverse(used.unwrap_or(0))
        });
        order
    }

    /// The values used for one argument of one program, most recent first.
    pub fn values(&self, program: &str, argument: &str) -> Vec<&str> {
        let Some(entries) =
            find(&self.programs, program).and_then(|p| find(&p.arguments, argument))
        else {
            return Vec::new();
        };
        let mut values: Vec<(&str, u64)> = entries.iter().map(|(v, &t)| (v.as_str(), t)).collect();
        values.sort_by_key(|&(_, used)| std::cmp::Reverse(used));
        values.into_iter().map(|(v, _)| v).collect()
    }

    /// Records that `program` was started at `now` with `values`, one per
    /// argument. Empty values are not recorded. A path replaces any earlier
    /// entry that differs from it only in case.
    pub fn record(&mut self, program: &Program, values: &[String], now: u64) {
        let entry = entry(&mut self.programs, &program.name);
        entry.last_used = now;
        for (argument, value) in program.arguments.iter().zip(values) {
            if value.is_empty() {
                continue;
            }
            let entries = self::entry(&mut entry.arguments, &argument.name);
            if argument.kind == Kind::Path {
                let folded = value.to_lowercase();
                entries.retain(|v, _| v.to_lowercase() != folded);
            }
            entries.insert(value.clone(), now);
            while entries.len() > KEEP {
                let oldest = entries
                    .iter()
                    .min_by_key(|&(_, &used)| used)
                    .map(|(v, _)| v.clone());
                if let Some(oldest) = oldest {
                    entries.remove(&oldest);
                }
            }
        }
    }
}

/// The entry for `name`, ignoring case, as program and argument names are
/// matched.
fn find<'a, T>(map: &'a BTreeMap<String, T>, name: &str) -> Option<&'a T> {
    map.get(name).or_else(|| {
        map.iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    })
}

/// The entry for `name`, ignoring case, created if there is none, and filed
/// under `name` as spelt now, so a name whose case changed in the settings
/// keeps its history.
fn entry<'a, T: Default>(map: &'a mut BTreeMap<String, T>, name: &str) -> &'a mut T {
    let old = map
        .keys()
        .find(|key| *key != name && key.eq_ignore_ascii_case(name))
        .cloned();
    let value = old.and_then(|old| map.remove(&old)).unwrap_or_default();
    map.entry(name.to_owned()).or_insert(value)
}

/// The current time, in seconds since 1970.
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn settings() -> Settings {
        Settings::parse(
            r#"{"programs": [
                {"name": "Code", "path": "code.exe", "arguments": [{"name": "Folder", "kind": "path"}]},
                {"name": "ssh", "path": "ssh.exe", "arguments": [
                    {"name": "Host", "kind": "text"}, {"name": "Command", "kind": "text"}]},
                {"name": "Notepad", "path": "notepad.exe"}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn programs_are_ordered_by_when_they_were_last_started() {
        let settings = settings();
        let mut history = History::default();
        assert_eq!(history.order(&settings.programs), [0, 1, 2]);
        history.record(&settings.programs[2], &[], 10);
        history.record(&settings.programs[1], &[], 20);
        assert_eq!(history.order(&settings.programs), [1, 2, 0]);
    }

    #[test]
    fn values_are_listed_most_recent_first() {
        let settings = settings();
        let ssh = &settings.programs[1];
        let mut history = History::default();
        assert!(history.values("ssh", "Host").is_empty());
        history.record(ssh, &["nas".into(), "df -h".into()], 1);
        history.record(ssh, &["build01".into(), String::new()], 2);
        history.record(ssh, &["nas".into(), "htop".into()], 3);
        history.record(ssh, &["NAS".into()], 4);
        assert_eq!(history.values("ssh", "Host"), ["NAS", "nas", "build01"]);
        assert_eq!(history.values("ssh", "Command"), ["htop", "df -h"]);
        assert!(history.values("Code", "Folder").is_empty());
    }

    #[test]
    fn paths_differing_only_in_case_are_one_entry() {
        let settings = settings();
        let code = &settings.programs[0];
        let mut history = History::default();
        history.record(code, &[r"C:\Src\Launcher".into()], 1);
        history.record(code, &[r"D:\Notes".into()], 2);
        history.record(code, &[r"c:\src\launcher".into()], 3);
        assert_eq!(
            history.values("Code", "Folder"),
            [r"c:\src\launcher", r"D:\Notes"]
        );
    }

    #[test]
    fn a_name_whose_case_changed_keeps_its_history() {
        let mut history = History::default();
        history.record(&settings().programs[0], &[r"C:\Src".into()], 1);
        let renamed = Settings::parse(
            r#"{"programs": [{"name": "code", "path": "code.exe",
                "arguments": [{"name": "folder", "kind": "path"}]}]}"#,
        )
        .unwrap();
        let code = &renamed.programs[0];
        assert_eq!(history.values("code", "folder"), [r"C:\Src"]);
        history.record(code, &[r"D:\Notes".into()], 2);
        assert_eq!(history.values("code", "folder"), [r"D:\Notes", r"C:\Src"]);
        let text = serde_json::to_string(&history).unwrap();
        assert_eq!(
            text,
            r#"{"programs":{"code":{"lastUsed":2,"arguments":{"folder":{"C:\\Src":1,"D:\\Notes":2}}}}}"#
        );
    }

    #[test]
    fn the_oldest_values_are_dropped() {
        let settings = settings();
        let code = &settings.programs[0];
        let mut history = History::default();
        for i in 0..KEEP as u64 + 2 {
            history.record(code, &[format!(r"C:\{i}")], 100 + i);
        }
        let values = history.values("Code", "Folder");
        assert_eq!(values.len(), KEEP);
        assert_eq!(values.last(), Some(&r"C:\2"));
    }

    #[test]
    fn the_file_is_written_and_read_back() {
        let settings = settings();
        let folder = std::env::temp_dir().join(format!("launcher-history-{}", std::process::id()));
        let path = folder.join("history.json");
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(History::load(&path), Ok(History::default()));

        let mut history = History::default();
        history.record(&settings.programs[0], &[r"C:\Src".into()], 1_797_000_000);
        history.save(&path).unwrap();
        assert_eq!(History::load(&path), Ok(history));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(r#""lastUsed": 1797000000"#), "{text}");
        assert!(!folder.join("history.json.tmp").exists());

        std::fs::write(&path, "{").unwrap();
        assert!(History::load(&path).is_err());
        assert!(History::load(&folder).is_err(), "a folder can't be read");
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(now() > 1_700_000_000);
    }
}
