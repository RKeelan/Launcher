//! The sample settings and history in `samples/`, for tests.

use std::sync::OnceLock;

use crate::editor::Editor;
use crate::history::History;
use crate::settings::Settings;

/// The sample settings and history, read once.
pub fn load() -> &'static (Settings, History) {
    static SAMPLES: OnceLock<(Settings, History)> = OnceLock::new();
    SAMPLES.get_or_init(|| {
        let settings = Settings::parse(include_str!("../samples/settings.json")).unwrap();
        let history = History::parse(include_str!("../samples/history.json")).unwrap();
        (settings, history)
    })
}

/// An empty line over the sample programs.
pub fn editor() -> Editor<'static> {
    let (settings, history) = load();
    Editor::new(&settings.programs, history)
}

#[test]
fn every_program_with_a_history_is_in_the_settings() {
    let (settings, history) = load();
    let order = history.order(&settings.programs);
    let names: Vec<&str> = order
        .iter()
        .map(|&i| settings.programs[i].name.as_str())
        .collect();
    assert_eq!(names[..3], ["Explorer", "Code", "ssh"]);
    for program in &settings.programs[..8] {
        for argument in &program.arguments {
            let values = history.values(&program.name, &argument.name);
            assert!(values.len() >= 10, "{}: {}", program.name, argument.name);
        }
    }
    assert_eq!(history.values("Explorer", "Folder").len(), 50);
}
