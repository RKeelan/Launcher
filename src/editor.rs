//! The state of the input line: a program name followed by its arguments,
//! one segment each, with the suggestion list for the segment being edited.
//!
//! The caret is always at the end of the current segment. Tab accepts the
//! segment, taking the selected suggestion if there is one, and moves to the
//! next; Shift+Tab, or Backspace in an empty segment, goes back one. Enter
//! gives the program and its arguments as they stand.
//!
//! A path argument's suggestions are its history, then the entries of the
//! directory typed so far, once its listing has been given with
//! [`Editor::set_listing`].

use std::borrow::Cow;

use crate::history::History;
use crate::listing::{self, Listing};
use crate::matching::{self, Found};
use crate::settings::{Kind, Program};

/// The most suggestions the list shows.
pub const ROWS: usize = 8;

/// One row of the suggestion list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row<'a> {
    /// The suggestion.
    pub text: Cow<'a, str>,
    /// The byte range of the typed text in the suggestion.
    pub matched: (usize, usize),
    /// Extra detail shown at the right, such as a program's argument names.
    pub note: String,
}

/// The input line and its suggestions.
pub struct Editor<'a> {
    programs: &'a [Program],
    history: &'a History,
    /// The programs' names, most recently started first.
    names: Vec<&'a str>,
    /// The index in `programs` of each name in `names`.
    order: Vec<usize>,
    /// The program whose arguments the later segments hold, once one has
    /// been accepted.
    program: Option<usize>,
    /// The history of each of that program's arguments, most recent first.
    values: Vec<Vec<&'a str>>,
    /// The program name, then one entry per argument.
    segments: Vec<String>,
    current: usize,
    /// The selected row of the suggestion list.
    selected: usize,
    /// Whether the selection was moved with Up or Down since the last edit,
    /// which makes Tab take it even if it doesn't start with the typed text.
    navigated: bool,
    /// The last directory listed for a path argument.
    listing: Option<Listing>,
}

impl<'a> Editor<'a> {
    /// An empty line for choosing among `programs`, with suggestions from
    /// `history`.
    pub fn new(programs: &'a [Program], history: &'a History) -> Self {
        let order = history.order(programs);
        Editor {
            programs,
            history,
            names: order.iter().map(|&i| programs[i].name.as_str()).collect(),
            order,
            program: None,
            values: Vec::new(),
            segments: vec![String::new()],
            current: 0,
            selected: 0,
            navigated: false,
            listing: None,
        }
    }

    /// The segments' text, program name first.
    pub fn segments(&self) -> &[String] {
        &self.segments
    }

    /// The index of the segment being edited.
    pub fn current(&self) -> usize {
        self.current
    }

    /// The segments to draw: those up to the current one, and any later
    /// ones that have text.
    pub fn visible(&self) -> usize {
        let last_filled = self.segments.iter().rposition(|s| !s.is_empty());
        last_filled.unwrap_or(0).max(self.current) + 1
    }

    /// Whether segment `index` holds a path.
    pub fn is_path(&self, index: usize) -> bool {
        index > 0 && self.slot_kind(index).is_some_and(|kind| kind == Kind::Path)
    }

    fn slot_kind(&self, index: usize) -> Option<Kind> {
        let program = &self.programs[self.program?];
        program.arguments.get(index - 1).map(|a| a.kind)
    }

    fn candidates(&self) -> &[&'a str] {
        match (self.current, self.program) {
            (0, _) | (_, None) => &self.names,
            (n, Some(_)) => &self.values[n - 1],
        }
    }

    fn found(&self) -> (&[&'a str], Vec<Found>) {
        let candidates = self.candidates();
        let found = matching::rank(&self.segments[self.current], candidates, ROWS);
        (candidates, found)
    }

    /// The directory the current segment names, as typed, if it is a path
    /// argument whose text looks like a path.
    pub fn directory(&self) -> Option<&str> {
        if !self.is_path(self.current) {
            return None;
        }
        listing::split(&self.segments[self.current]).map(|(directory, _)| directory)
    }

    /// The directory to list for the current segment, if it hasn't been.
    pub fn unlisted(&self) -> Option<&str> {
        let directory = self.directory()?;
        let listed = self.listing.as_ref().map(|l| l.directory.as_str());
        (listed != Some(directory)).then_some(directory)
    }

    /// Keeps `listing` for completing the current segment, if it is of the
    /// directory the segment names; a listing of a directory the user has
    /// moved past is dropped. Returns whether it was kept.
    pub fn set_listing(&mut self, listing: Listing) -> bool {
        if self.directory() != Some(listing.directory.as_str()) {
            return false;
        }
        self.listing = Some(listing);
        true
    }

    /// The listing of the directory the current segment names, with the
    /// directory and the start of the name as typed.
    fn listed(&self) -> Option<(&str, &str, &Listing)> {
        if !self.is_path(self.current) {
            return None;
        }
        let (directory, name) = listing::split(&self.segments[self.current])?;
        let listing = self.listing.as_ref()?;
        (listing.directory == directory).then_some((directory, name, listing))
    }

    /// The suggestion list: the history's matches, then, for a path, the
    /// matching entries of the directory typed so far that aren't already
    /// in the list.
    pub fn rows(&self) -> Vec<Row<'_>> {
        let (candidates, found) = self.found();
        let mut rows: Vec<Row<'_>> = found
            .into_iter()
            .map(|f| Row {
                text: Cow::Borrowed(candidates[f.index]),
                matched: (f.start, f.end),
                note: if self.current == 0 {
                    let arguments = self.programs[self.order[f.index]].arguments.iter();
                    let names: Vec<&str> = arguments.map(|a| a.name.as_str()).collect();
                    names.join(", ")
                } else {
                    String::new()
                },
            })
            .collect();
        if rows.len() < ROWS
            && let Some((directory, name, listing)) = self.listed()
        {
            // Each history row can hide at most one entry, so this many
            // entries fill the list.
            for f in matching::rank(name, &listing.names, ROWS) {
                let entry = &listing.names[f.index];
                let text = listing::join(directory, entry);
                if rows.iter().any(|row| listing::same_path(&row.text, &text)) {
                    continue;
                }
                let offset = text.len() - entry.len();
                rows.push(Row {
                    text: Cow::Owned(text),
                    matched: (offset + f.start, offset + f.end),
                    note: String::new(),
                });
                if rows.len() == ROWS {
                    break;
                }
            }
        }
        rows
    }

    /// The row Tab would take, if any: the selected row, if it starts with
    /// the typed text or was chosen with Up or Down. Any program name that
    /// matches will do.
    pub fn chosen(&self) -> Option<usize> {
        let rows = self.rows();
        let row = rows.get(self.selected)?;
        let typed = &self.segments[self.current];
        let usable =
            self.current == 0 || self.navigated || matching::prefix_end(&row.text, typed).is_some();
        usable.then_some(self.selected)
    }

    /// The selected row's index, whether or not Tab would take it.
    #[cfg(test)]
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The grey completion after the caret: the rest of the selected
    /// suggestion, if it starts with the typed text.
    pub fn ghost(&self) -> String {
        let rows = self.rows();
        rows.get(self.selected)
            .and_then(|row| matching::ghost(&self.segments[self.current], &row.text))
            .map_or_else(String::new, str::to_owned)
    }

    /// The heading above the suggestion list.
    pub fn heading(&self) -> String {
        match self.program {
            Some(p) if self.current > 0 => {
                let arguments = &self.programs[p].arguments;
                format!(
                    "{}, argument {} of {}",
                    arguments[self.current - 1].name,
                    self.current,
                    arguments.len()
                )
            }
            _ => "Programs".to_owned(),
        }
    }

    /// What the list shows when nothing matches.
    pub fn empty_text(&self) -> &'static str {
        if self.programs.is_empty() {
            "No programs. Add them to settings.json."
        } else if self.current == 0 {
            "No matching program"
        } else {
            "No matches"
        }
    }

    /// What the field shows when the current segment is empty and there is
    /// no completion.
    pub fn placeholder(&self) -> &'static str {
        if self.current == 0 {
            "Type a program name"
        } else {
            "Type a value"
        }
    }

    fn edited(&mut self) {
        self.selected = 0;
        self.navigated = false;
    }

    /// Types `c` at the caret. Control characters are ignored.
    pub fn type_char(&mut self, c: char) -> bool {
        if c.is_control() {
            return false;
        }
        self.segments[self.current].push(c);
        self.edited();
        true
    }

    /// Pastes `text` at the caret, as if it were typed. The field holds one
    /// line, so only the first line that isn't blank is taken, without its
    /// control characters, such as tabs. In a path argument, the spaces
    /// around a path and the quotes Explorer's "Copy as path" puts around it
    /// are dropped.
    pub fn paste(&mut self, text: &str) -> bool {
        let Some(mut line) = text.lines().find(|l| !l.trim().is_empty()) else {
            return false;
        };
        if self.is_path(self.current) {
            line = line.trim();
            if let Some(inner) = line.strip_prefix('"').and_then(|l| l.strip_suffix('"')) {
                line = inner;
            }
        }
        let before = self.segments[self.current].len();
        let segment = &mut self.segments[self.current];
        segment.extend(line.chars().filter(|c| !c.is_control()));
        if segment.len() == before {
            return false;
        }
        self.edited();
        true
    }

    /// Deletes the character before the caret, or goes back a segment if the
    /// current one is empty.
    pub fn backspace(&mut self) -> bool {
        if self.segments[self.current].pop().is_some() {
            self.edited();
            true
        } else {
            self.back()
        }
    }

    /// Deletes the word before the caret, with any separators after it, or
    /// goes back a segment if the current one is empty.
    pub fn delete_word(&mut self) -> bool {
        let text = &mut self.segments[self.current];
        if text.is_empty() {
            return self.back();
        }
        let separator = |c: char| c.is_whitespace() || c == '\\' || c == '/';
        let end = text.trim_end_matches(separator).len();
        let start = text[..end].trim_end_matches(|c| !separator(c)).len();
        text.truncate(start);
        self.edited();
        true
    }

    /// Goes back to the previous segment.
    pub fn back(&mut self) -> bool {
        if self.current == 0 {
            return false;
        }
        self.current -= 1;
        self.edited();
        true
    }

    /// The text of the row Tab would take, if any.
    fn chosen_text(&self) -> Option<String> {
        let index = self.chosen()?;
        Some(self.rows()[index].text.to_string())
    }

    /// Puts `chosen` into the current segment. In the program segment, a
    /// program must be chosen, and choosing a different one clears the
    /// arguments.
    fn accept(&mut self, chosen: Option<String>) -> bool {
        if self.current == 0 {
            let Some(name) = chosen else {
                return false;
            };
            let position = self
                .names
                .iter()
                .position(|&n| n == name)
                .expect("program rows come from the program list");
            let index = self.order[position];
            if self.program != Some(index) {
                self.program = Some(index);
                let program = &self.programs[index];
                self.values = program
                    .arguments
                    .iter()
                    .map(|a| self.history.values(&program.name, &a.name))
                    .collect();
                self.segments.truncate(1);
                self.segments
                    .resize(1 + program.arguments.len(), String::new());
            }
            self.segments[0] = name;
        } else if let Some(text) = chosen {
            self.segments[self.current] = text;
        }
        true
    }

    /// Accepts the current segment, taking the chosen suggestion if there is
    /// one, and moves to the next segment if the program has one.
    pub fn tab(&mut self) -> bool {
        if !self.accept(self.chosen_text()) {
            return false;
        }
        if self.current + 1 < self.segments.len() {
            self.current += 1;
        }
        self.edited();
        true
    }

    /// The program to start and its arguments, one per argument, or `None`
    /// if no program matches. In the program segment this takes the chosen
    /// program, as Tab does; in an argument segment it takes a suggestion
    /// only if it was selected with Up or Down, and otherwise the text as
    /// typed.
    pub fn enter(&mut self) -> Option<(usize, Vec<String>)> {
        let chosen = if self.current == 0 || self.navigated {
            self.chosen_text()
        } else {
            None
        };
        if !self.accept(chosen) {
            return None;
        }
        Some((self.program?, self.segments[1..].to_vec()))
    }

    /// Takes the grey completion into the current segment.
    pub fn complete(&mut self) -> bool {
        let ghost = self.ghost();
        if ghost.is_empty() {
            return false;
        }
        let rows = self.rows();
        let text = rows[self.selected].text.to_string();
        self.segments[self.current] = text;
        self.edited();
        true
    }

    /// Moves the selection by `step` rows, wrapping at either end. The first
    /// move from a row Tab wouldn't take starts at the top or bottom.
    pub fn select(&mut self, step: isize) -> bool {
        let count = self.rows().len();
        if count == 0 {
            return false;
        }
        self.selected = if self.chosen().is_some() {
            (self.selected as isize + step).rem_euclid(count as isize) as usize
        } else if step > 0 {
            0
        } else {
            count - 1
        };
        self.navigated = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use std::sync::OnceLock;

    /// An editor over three programs, started most recently first, each
    /// with a short history.
    fn fixture() -> Editor<'static> {
        static DATA: OnceLock<(Settings, History)> = OnceLock::new();
        let (settings, history) = DATA.get_or_init(|| {
            let settings = Settings::parse(
                r#"{"programs": [
                    {"name": "Notepad", "path": "notepad.exe",
                     "arguments": [{"name": "File", "kind": "path"}]},
                    {"name": "ssh", "path": "ssh.exe", "arguments": [
                        {"name": "Host", "kind": "text"}, {"name": "Command", "kind": "text"}]},
                    {"name": "Code", "path": "code.exe",
                     "arguments": [{"name": "Folder", "kind": "path"}]}
                ]}"#,
            )
            .unwrap();
            let [notepad, ssh, code] = &settings.programs[..] else {
                unreachable!()
            };
            let mut history = History::default();
            history.record(notepad, &[r"C:\todo.txt".into()], 1);
            history.record(ssh, &["admin@nas".into(), "df -h".into()], 2);
            history.record(ssh, &["build01".into(), "htop".into()], 3);
            history.record(code, &[r"D:\Notes".into()], 4);
            history.record(code, &[r"C:\Src\launcher".into()], 5);
            history.record(code, &[r"C:\Src\website".into()], 6);
            (settings, history)
        });
        Editor::new(&settings.programs, history)
    }

    fn samples() -> Editor<'static> {
        let (settings, history) = crate::samples::load();
        Editor::new(&settings.programs, history)
    }

    fn typed(editor: &mut Editor, text: &str) {
        for c in text.chars() {
            assert!(editor.type_char(c));
        }
    }

    #[test]
    fn an_empty_line_lists_every_program_and_completes_the_first() {
        let editor = fixture();
        let rows = editor.rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1].note, "Host, Command");
        assert_eq!(editor.ghost(), "Code");
        assert_eq!(editor.heading(), "Programs");
        assert_eq!(editor.visible(), 1);
        assert_eq!(editor.placeholder(), "Type a program name");
        assert_eq!(editor.empty_text(), "No matching program");
        assert!(!editor.is_path(0));
    }

    #[test]
    fn typing_filters_and_completes() {
        let mut editor = fixture();
        typed(&mut editor, "no");
        assert_eq!(editor.ghost(), "tepad");
        assert_eq!(editor.rows()[0].matched, (0, 2));
        assert!(!editor.type_char('\u{8}'));
        assert!(editor.backspace());
        assert_eq!(editor.segments()[0], "n");
        // "ssh" contains no "n"; "Notepad" starts with it.
        assert_eq!(editor.rows().len(), 1);
    }

    #[test]
    fn tab_accepts_a_program_and_moves_to_its_first_argument() {
        let mut editor = fixture();
        typed(&mut editor, "sh");
        assert_eq!(editor.ghost(), "", "a substring match has no completion");
        assert!(editor.tab(), "but Tab still takes it");
        assert_eq!(editor.segments(), ["ssh", "", ""]);
        assert_eq!(editor.current(), 1);
        assert_eq!(editor.heading(), "Host, argument 1 of 2");
        assert_eq!(editor.placeholder(), "Type a value");
        assert_eq!(editor.empty_text(), "No matches");
        assert_eq!(editor.ghost(), "build01");

        typed(&mut editor, "adm");
        assert!(editor.tab());
        assert_eq!(editor.segments(), ["ssh", "admin@nas", ""]);
        assert_eq!(editor.current(), 2);
        assert!(editor.tab(), "Tab in the last slot accepts it and stays");
        assert_eq!(editor.segments(), ["ssh", "admin@nas", "htop"]);
        assert_eq!(editor.current(), 2);
        assert_eq!(editor.visible(), 3);
    }

    #[test]
    fn tab_keeps_typed_text_that_matches_nothing() {
        let mut editor = fixture();
        assert!(editor.tab());
        assert!(editor.is_path(1));
        typed(&mut editor, r"E:\New");
        assert!(editor.rows().is_empty());
        assert!(!editor.select(1));
        assert!(!editor.complete());
        assert!(editor.tab());
        assert_eq!(editor.segments()[1], r"E:\New");

        let mut editor = fixture();
        typed(&mut editor, "xyz");
        assert!(!editor.tab(), "a program must match");
    }

    #[test]
    fn a_substring_match_is_taken_only_once_selected() {
        let mut editor = fixture();
        editor.tab();
        typed(&mut editor, "launch");
        assert_eq!(editor.rows()[0].text, r"C:\Src\launcher");
        assert_eq!(editor.chosen(), None);
        assert!(editor.select(1), "the first Down selects the top row");
        assert_eq!(editor.selected(), 0);
        assert_eq!(editor.chosen(), Some(0));
        editor.tab();
        assert_eq!(editor.segments()[1], r"C:\Src\launcher");
    }

    #[test]
    fn up_and_down_wrap() {
        let mut editor = fixture();
        assert!(editor.select(-1));
        assert_eq!(editor.selected(), 2);
        assert!(editor.select(1));
        assert_eq!(editor.selected(), 0);
        editor.select(1);
        assert_eq!(editor.ghost(), "ssh");
        assert!(editor.tab());
        assert_eq!(editor.segments()[0], "ssh");

        let mut editor = fixture();
        editor.tab();
        typed(&mut editor, "o");
        // No row starts with "o", so the first Up goes to the bottom.
        assert!(editor.select(-1));
        assert_eq!(editor.selected(), editor.rows().len() - 1);
    }

    #[test]
    fn right_takes_the_completion() {
        let mut editor = fixture();
        typed(&mut editor, "co");
        assert!(editor.complete());
        assert_eq!(editor.segments()[0], "Code");
        assert!(!editor.complete(), "nothing is left to complete");
    }

    #[test]
    fn going_back_keeps_later_segments_until_the_program_changes() {
        let mut editor = fixture();
        editor.tab();
        editor.tab();
        assert_eq!(editor.segments(), ["Code", r"C:\Src\website"]);
        assert!(editor.back());
        assert_eq!(editor.current(), 0);
        assert_eq!(editor.visible(), 2);
        assert!(!editor.back());
        editor.tab();
        assert_eq!(
            editor.segments(),
            ["Code", r"C:\Src\website"],
            "the same program keeps its arguments"
        );

        editor.back();
        for _ in 0..4 {
            editor.backspace();
        }
        typed(&mut editor, "note");
        editor.tab();
        assert_eq!(editor.segments(), ["Notepad", ""]);
    }

    #[test]
    fn backspace_in_an_empty_segment_goes_back() {
        let mut editor = fixture();
        editor.tab();
        assert!(editor.backspace());
        assert_eq!(editor.current(), 0);
        assert!(editor.backspace());
        assert_eq!(editor.segments()[0], "Cod");
        editor.tab();
        assert!(editor.delete_word());
        assert_eq!(editor.current(), 0);
    }

    #[test]
    fn with_no_programs_the_list_says_where_to_add_them() {
        let history = History::default();
        let mut editor = Editor::new(&[], &history);
        assert!(editor.rows().is_empty());
        assert_eq!(editor.ghost(), "");
        assert_eq!(
            editor.empty_text(),
            "No programs. Add them to settings.json."
        );
        assert!(!editor.tab());
        assert_eq!(editor.enter(), None);
    }

    #[test]
    fn ctrl_backspace_deletes_a_word_or_path_component() {
        let mut editor = fixture();
        editor.tab();
        typed(&mut editor, r"C:\Src\web");
        assert!(editor.delete_word());
        assert_eq!(editor.segments()[1], r"C:\Src\");
        editor.delete_word();
        assert_eq!(editor.segments()[1], r"C:\");
        editor.delete_word();
        assert_eq!(editor.segments()[1], "");

        let mut editor = fixture();
        typed(&mut editor, "hello world  ");
        editor.delete_word();
        assert_eq!(editor.segments()[0], "hello ");
    }

    #[test]
    fn the_sample_programs_can_be_completed() {
        let mut editor = samples();
        typed(&mut editor, "rob");
        editor.tab();
        assert_eq!(editor.segments().len(), 4);
        assert_eq!(editor.rows().len(), ROWS);
    }

    #[test]
    fn paste_types_the_first_line() {
        let mut editor = fixture();
        assert!(editor.paste("co\r\nsecond line"));
        assert_eq!(editor.segments()[0], "co");
        assert_eq!(editor.ghost(), "de", "pasting completes as typing does");
        assert!(!editor.paste(""));
        assert!(!editor.paste("\r\n  \n"));
        assert!(!editor.paste("\t"), "control characters are dropped");

        let mut editor = fixture();
        typed(&mut editor, "ssh");
        editor.tab();
        assert!(editor.paste("\n\"a b\"\tc\nd"));
        assert_eq!(editor.segments()[1], "\"a b\"c", "text is pasted as it is");

        let mut editor = fixture();
        editor.tab();
        assert!(editor.paste(" \"C:\\Program Files\\App\" \r\n"));
        assert_eq!(
            editor.segments()[1],
            r"C:\Program Files\App",
            "a path loses its quotes and spaces"
        );
    }

    fn listing(directory: &str, names: &[&str]) -> Listing {
        Listing {
            directory: directory.to_owned(),
            names: names.iter().map(|&n| n.to_owned()).collect(),
        }
    }

    #[test]
    fn a_path_lists_the_directory_typed_so_far() {
        let mut editor = fixture();
        assert_eq!(editor.directory(), None, "the program segment isn't a path");
        editor.tab();
        typed(&mut editor, "Src");
        assert_eq!(editor.directory(), None, "nor is text with no separator");
        editor.delete_word();
        typed(&mut editor, r"C:\Src\");
        assert_eq!(editor.directory(), Some(r"C:\Src\"));
        assert_eq!(editor.unlisted(), Some(r"C:\Src\"));

        let mut editor = fixture();
        typed(&mut editor, "ssh");
        editor.tab();
        typed(&mut editor, r"C:\");
        assert_eq!(editor.directory(), None, "a text argument isn't a path");
        assert!(!editor.set_listing(listing(r"C:\", &["Src"])));
    }

    #[test]
    fn entries_follow_the_history_without_repeating_it() {
        let mut editor = fixture();
        editor.tab();
        typed(&mut editor, r"C:\Src\");
        assert!(
            !editor.set_listing(listing(r"C:\", &["Src"])),
            "a listing of another directory is stale"
        );
        let names = ["Launcher", "notes", "website", "zeta"];
        assert!(editor.set_listing(listing(r"C:\Src\", &names)));
        assert_eq!(editor.unlisted(), None);
        let texts = |editor: &Editor| -> Vec<String> {
            editor.rows().iter().map(|r| r.text.to_string()).collect()
        };
        assert_eq!(
            texts(&editor),
            [
                r"C:\Src\website",
                r"C:\Src\launcher",
                r"C:\Src\notes",
                r"C:\Src\zeta"
            ]
        );

        typed(&mut editor, "ot");
        assert_eq!(texts(&editor), [r"C:\Src\notes"]);
        assert_eq!(editor.rows()[0].matched, (8, 10), "the name is matched");
        editor.backspace();
        editor.backspace();
        typed(&mut editor, "N");
        assert_eq!(editor.ghost(), "otes");
        assert!(editor.complete());
        assert_eq!(editor.segments()[1], r"C:\Src\notes");

        editor.delete_word();
        editor.delete_word();
        assert_eq!(editor.unlisted(), Some(r"C:\"), "another directory");
        assert_eq!(texts(&editor), [r"C:\Src\website", r"C:\Src\launcher"]);
    }

    #[test]
    fn a_lone_tilde_lists_its_folder() {
        let mut editor = fixture();
        editor.tab();
        typed(&mut editor, "~");
        assert!(editor.set_listing(listing("~", &["Src", "AppData"])));
        assert_eq!(editor.rows()[0].text, r"~\Src");
        assert_eq!(editor.ghost(), r"\Src");
        assert_eq!(editor.rows()[1].matched, (2, 2));
    }

    #[test]
    fn entries_fill_the_list_to_its_length() {
        let mut editor = fixture();
        editor.tab();
        typed(&mut editor, r"D:\");
        let names: Vec<String> = (0..20).map(|i| format!("folder {i:02}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        assert!(editor.set_listing(listing(r"D:\", &names)));
        let rows = editor.rows();
        assert_eq!(rows.len(), ROWS);
        assert_eq!(rows[0].text, r"D:\Notes", "the history comes first");
        assert_eq!(rows[ROWS - 1].text, r"D:\folder 06");
    }

    #[test]
    fn enter_gives_the_program_and_its_arguments() {
        let mut editor = fixture();
        typed(&mut editor, "xyz");
        assert_eq!(editor.enter(), None, "a program must match");

        let mut editor = fixture();
        typed(&mut editor, "co");
        assert_eq!(editor.enter(), Some((2, vec![String::new()])));
        assert_eq!(editor.segments()[0], "Code");

        let mut editor = fixture();
        typed(&mut editor, "ssh");
        editor.tab();
        typed(&mut editor, "bu");
        assert_eq!(
            editor.enter(),
            Some((1, vec!["bu".to_owned(), String::new()])),
            "the completion is not taken"
        );
        editor.select(1);
        assert_eq!(
            editor.enter(),
            Some((1, vec!["build01".to_owned(), String::new()])),
            "a selected suggestion is"
        );
    }
}
