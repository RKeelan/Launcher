//! Shortening the segments of the input line so they fit the field.
//!
//! The segment being edited keeps its full text while there is room for it.
//! The others are shortened first: a path to its last component, then any
//! text to its end, each behind a leading ellipsis. Only when the others are
//! down to an ellipsis is the current segment shortened, again keeping its
//! end, where the caret is.

/// The character that stands for removed text.
pub const ELLIPSIS: char = '…';

/// A path's last component behind an ellipsis, such as `…\Notes` for
/// `D:\Projects\Notes`, or `None` if the text has no separator before its
/// last component.
pub fn last_component(text: &str) -> Option<String> {
    let trimmed = text.trim_end_matches(['\\', '/']);
    let cut = trimmed.rfind(['\\', '/'])?;
    let separator = &trimmed[cut..=cut];
    let name = &trimmed[cut + 1..];
    if name.is_empty() {
        return None;
    }
    Some(format!("{ELLIPSIS}{separator}{name}"))
}

/// The last `keep` characters of `text` behind an ellipsis, or `text` itself
/// if it has no more than `keep` characters.
pub fn tail(text: &str, keep: usize) -> String {
    let count = text.chars().count();
    if count <= keep {
        return text.to_owned();
    }
    let start = text
        .char_indices()
        .nth(count - keep)
        .map_or(text.len(), |(at, _)| at);
    format!("{ELLIPSIS}{}", &text[start..])
}

/// The longest tail of `text` (see [`tail`]) no wider than `room`, by
/// `measure`. Gives the bare ellipsis if no tail fits.
fn fit_tail(text: &str, room: f32, measure: &mut dyn FnMut(&str) -> f32) -> String {
    if measure(text) <= room {
        return text.to_owned();
    }
    // Binary search on the characters kept; the measure grows with them.
    let (mut low, mut high) = (0, text.chars().count());
    while low < high {
        let mid = (low + high).div_ceil(2);
        if measure(&tail(text, mid)) <= room {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    tail(text, low)
}

/// The text to show for each segment so that, with `gap` between each pair,
/// they fit in `available`. `current` is the index of the segment being
/// edited, `paths` says which segments hold paths, and `measure` gives the
/// width of a segment's text by its index.
pub fn shorten(
    texts: &[&str],
    paths: &[bool],
    current: usize,
    available: f32,
    gap: f32,
    measure: &mut dyn FnMut(usize, &str) -> f32,
) -> Vec<String> {
    let mut out: Vec<String> = texts.iter().map(|&t| t.to_owned()).collect();
    let gaps = gap * texts.len().saturating_sub(1) as f32;
    let mut widths: Vec<f32> = out.iter().enumerate().map(|(i, t)| measure(i, t)).collect();
    let fits = |widths: &[f32]| widths.iter().sum::<f32>() + gaps <= available;
    if fits(&widths) {
        return out;
    }

    let others: Vec<usize> = (0..texts.len()).filter(|&i| i != current).collect();
    for &i in &others {
        if !paths.get(i).copied().unwrap_or(false) {
            continue;
        }
        if let Some(short) = last_component(texts[i]) {
            widths[i] = measure(i, &short);
            out[i] = short;
            if fits(&widths) {
                return out;
            }
        }
    }

    // Share the room left by the current segment evenly among the others,
    // giving any share a segment doesn't need to those after it.
    let current_width = widths.get(current).copied().unwrap_or(0.0);
    let mut room = available - gaps - current_width;
    let mut by_width = others.clone();
    by_width.sort_by(|&a, &b| widths[a].total_cmp(&widths[b]));
    for (k, &i) in by_width.iter().enumerate() {
        let share = room / (by_width.len() - k) as f32;
        if widths[i] > share {
            out[i] = fit_tail(&out[i], share, &mut |t| measure(i, t));
            widths[i] = measure(i, &out[i]);
        }
        room -= widths[i];
    }
    if fits(&widths) {
        return out;
    }

    if let Some(text) = out.get(current).cloned() {
        let room = available - gaps - others.iter().map(|&i| widths[i]).sum::<f32>();
        out[current] = fit_tail(&text, room, &mut |t| measure(current, t));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One unit per character.
    fn chars(_: usize, text: &str) -> f32 {
        text.chars().count() as f32
    }

    #[test]
    fn last_components() {
        assert_eq!(
            last_component(r"D:\Projects\Notes").as_deref(),
            Some(r"…\Notes")
        );
        assert_eq!(last_component(r"C:\Src\").as_deref(), Some(r"…\Src"));
        assert_eq!(last_component("a/b/c").as_deref(), Some("…/c"));
        assert_eq!(last_component("plain text"), None);
        assert_eq!(last_component(r"\"), None);
    }

    #[test]
    fn tails() {
        assert_eq!(tail("abcdef", 3), "…def");
        assert_eq!(tail("abc", 3), "abc");
        assert_eq!(tail("abc", 0), "…");
        assert_eq!(tail("ééé", 2), "…éé");
    }

    #[test]
    fn text_that_fits_is_unchanged() {
        let out = shorten(
            &["Code", r"C:\Src\web"],
            &[false, true],
            1,
            40.0,
            3.0,
            &mut chars,
        );
        assert_eq!(out, ["Code", r"C:\Src\web"]);
    }

    #[test]
    fn earlier_paths_are_shortened_to_their_last_component_first() {
        let texts = ["Robocopy", r"C:\Users\Public\Documents", r"D:\Backup\Doc"];
        // 8 + 25 + 13 + 2 gaps of 3 = 52.
        let out = shorten(&texts, &[false, true, true], 2, 40.0, 3.0, &mut chars);
        assert_eq!(out, ["Robocopy", r"…\Documents", r"D:\Backup\Doc"]);
    }

    #[test]
    fn other_segments_are_trimmed_to_their_ends_before_the_current_one() {
        let texts = ["Robocopy", r"C:\Users\Public\Documents", r"D:\Backup\Doc"];
        let out = shorten(&texts, &[false, true, true], 2, 30.0, 3.0, &mut chars);
        assert_eq!(
            out[2], r"D:\Backup\Doc",
            "the current segment keeps its text"
        );
        let total: f32 = out.iter().map(|t| chars(0, t)).sum::<f32>() + 6.0;
        assert!(total <= 30.0, "{out:?} is {total} wide");
        assert!(out[0].starts_with(ELLIPSIS) && out[0].ends_with("copy"));
        assert!(out[1].ends_with("ments"));
    }

    #[test]
    fn text_is_not_shortened_as_a_path() {
        let texts = ["Robocopy", "/MIR /R:1 /W:1", "x"];
        let out = shorten(&texts, &[false, false, false], 2, 20.0, 3.0, &mut chars);
        assert!(out[1].ends_with("W:1") && out[1].starts_with(ELLIPSIS));
        assert!(!out[1].contains("…/"));
    }

    #[test]
    fn short_segments_give_their_share_to_longer_ones() {
        let texts = ["ssh", "a-very-long-host-name.example", "x"];
        let out = shorten(&texts, &[false, false, false], 2, 24.0, 2.0, &mut chars);
        // 19 units are left after the current segment and the gaps; "ssh"
        // needs 3 of its 9.5, so the host name gets 16.
        assert_eq!(out[0], "ssh");
        assert_eq!(out[1], tail(texts[1], 15));
        assert_eq!(out[2], "x");
    }

    #[test]
    fn the_current_segment_keeps_its_end_when_nothing_else_is_left() {
        let texts = ["Code", r"C:\Users\Public\Documents\Projects\Website"];
        let out = shorten(&texts, &[false, true], 1, 20.0, 3.0, &mut chars);
        assert_eq!(out[0], "…");
        assert_eq!(out[1], tail(texts[1], 15));
        assert!(out.iter().map(|t| chars(0, t)).sum::<f32>() + 3.0 <= 20.0);
    }

    #[test]
    fn an_empty_line_is_unchanged() {
        assert!(shorten(&[], &[], 0, 10.0, 3.0, &mut chars).is_empty());
        assert_eq!(shorten(&[""], &[false], 0, 10.0, 3.0, &mut chars), [""]);
    }
}
