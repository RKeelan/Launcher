//! Matching typed text against candidates.
//!
//! Matching ignores case. Candidates that start with the query come first,
//! then those that contain it elsewhere, and each group keeps the candidates'
//! own order, which is most recent first.

/// Where the query was found in one candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    /// The candidate's index in the list searched.
    pub index: usize,
    /// The byte offset of the match in the candidate.
    pub start: usize,
    /// The byte offset just past the match.
    pub end: usize,
}

/// Whether two characters are the same, ignoring case.
fn same(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// If `text` starts with `prefix`, ignoring case, the byte offset in `text`
/// just past the prefix.
pub fn prefix_end(text: &str, prefix: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    let mut end = 0;
    for wanted in prefix.chars() {
        let (at, found) = chars.next()?;
        if !same(wanted, found) {
            return None;
        }
        end = at + found.len_utf8();
    }
    Some(end)
}

/// The byte range of the first place `text` contains `query`, ignoring case.
pub fn find(text: &str, query: &str) -> Option<(usize, usize)> {
    text.char_indices()
        .map(|(at, _)| at)
        .chain(std::iter::once(text.len()))
        .find_map(|at| prefix_end(&text[at..], query).map(|end| (at, at + end)))
}

/// The best `limit` matches for `query` among `candidates`: those that start
/// with it, then those that contain it elsewhere.
pub fn rank<S: AsRef<str>>(query: &str, candidates: &[S], limit: usize) -> Vec<Found> {
    let mut prefixes = Vec::new();
    let mut others = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        let candidate = candidate.as_ref();
        if let Some(end) = prefix_end(candidate, query) {
            prefixes.push(Found {
                index,
                start: 0,
                end,
            });
            if prefixes.len() == limit {
                break;
            }
        } else if others.len() < limit
            && let Some((start, end)) = find(candidate, query)
        {
            others.push(Found { index, start, end });
        }
    }
    prefixes.extend(others);
    prefixes.truncate(limit);
    prefixes
}

/// The rest of `candidate` after `typed`, if the candidate starts with it,
/// ignoring case: the grey completion shown after the caret.
pub fn ghost<'a>(typed: &str, candidate: &'a str) -> Option<&'a str> {
    prefix_end(candidate, typed).map(|end| &candidate[end..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_ignore_case() {
        assert_eq!(prefix_end("Robocopy", "rob"), Some(3));
        assert_eq!(prefix_end("Robocopy", ""), Some(0));
        assert_eq!(prefix_end("Robocopy", "copy"), None);
        assert_eq!(prefix_end("Rob", "Robocopy"), None);
        assert_eq!(prefix_end("Évian", "év"), Some(3));
    }

    #[test]
    fn find_gives_the_first_byte_range() {
        assert_eq!(find(r"D:\Projects\Notes", "notes"), Some((12, 17)));
        assert_eq!(find("abcabc", "C"), Some((2, 3)));
        assert_eq!(find("abc", "x"), None);
        assert_eq!(find("", ""), Some((0, 0)));
        assert_eq!(find("café menu", "MENU"), Some((6, 10)));
    }

    #[test]
    fn prefix_matches_come_before_substring_matches() {
        let candidates = ["Notepad", "Code", "Explorer", "WinMerge", "Notepad++"];
        let found = rank("o", &candidates, 8);
        let names: Vec<&str> = found.iter().map(|f| candidates[f.index]).collect();
        assert_eq!(names, ["Notepad", "Code", "Explorer", "Notepad++"]);

        let found = rank("NOTE", &candidates, 8);
        let names: Vec<&str> = found.iter().map(|f| candidates[f.index]).collect();
        assert_eq!(names, ["Notepad", "Notepad++"]);
        assert_eq!((found[0].start, found[0].end), (0, 4));

        let found = rank("e", &candidates, 8);
        let names: Vec<&str> = found.iter().map(|f| candidates[f.index]).collect();
        assert_eq!(
            names,
            ["Explorer", "Notepad", "Code", "WinMerge", "Notepad++"]
        );
        assert_eq!((found[1].start, found[1].end), (3, 4));
    }

    #[test]
    fn ranking_stops_at_the_limit() {
        let candidates: Vec<String> = (0..50).map(|i| format!("item {i}")).collect();
        let found = rank("item", &candidates, 8);
        assert_eq!(found.len(), 8);
        assert_eq!(found[7].index, 7);
        assert!(rank("x", &candidates, 8).is_empty());
        assert_eq!(rank("", &candidates, 3).len(), 3);

        let mixed = ["b1", "b2", "ab", "b3"];
        let found = rank("b", &mixed, 2);
        assert_eq!(
            found.iter().map(|f| f.index).collect::<Vec<_>>(),
            [0, 1],
            "prefix matches fill the list before substring matches"
        );
    }

    #[test]
    fn ghost_is_the_rest_of_a_prefix_match() {
        assert_eq!(ghost("rob", "Robocopy"), Some("ocopy"));
        assert_eq!(ghost("", "Code"), Some("Code"));
        assert_eq!(ghost("Code", "Code"), Some(""));
        assert_eq!(ghost("ode", "Code"), None);
    }
}
