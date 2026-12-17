//! What the window draws, in terms of a few drawing operations that each
//! renderer provides (see [`Canvas`]).
//!
//! Sizes are given in device-independent pixels (DIPs) and scaled to the
//! window's DPI; the canvas works in physical pixels.

use crate::editor::{Editor, ROWS};
use crate::shorten::shorten;

/// A colour as red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour(pub u8, pub u8, pub u8);

/// A rectangle in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Rect {
    pub fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The rectangle shrunk by `by` on every side.
    pub fn inset(self, by: f32) -> Self {
        Rect::new(
            self.left + by,
            self.top + by,
            self.right - by,
            self.bottom - by,
        )
    }

    pub fn centre_y(self) -> f32 {
        (self.top + self.bottom) / 2.0
    }
}

/// A font: Segoe UI at a size in physical pixels, regular or semibold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Font {
    pub size: f32,
    pub bold: bool,
}

impl Font {
    /// A key for caching the renderer's font objects.
    pub fn key(self) -> (u32, bool) {
        ((self.size * 100.0).round() as u32, self.bold)
    }
}

/// The drawing operations a renderer provides.
pub trait Canvas {
    /// Fills the whole surface.
    fn clear(&mut self, colour: Colour);
    /// Fills a rectangle.
    fn fill(&mut self, rect: Rect, colour: Colour);
    /// Fills a rectangle with rounded corners.
    fn fill_rounded(&mut self, rect: Rect, radius: f32, colour: Colour);
    /// The width of `text` in `font`.
    fn measure(&mut self, text: &str, font: Font) -> f32;
    /// Draws `text` on one line starting at `rect.left`, centred vertically
    /// in `rect` and clipped to it.
    fn text(&mut self, text: &str, rect: Rect, font: Font, colour: Colour);
}

/// The colours of the light or dark theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub panel: Colour,
    pub field: Colour,
    pub edge: Colour,
    pub ink: Colour,
    pub sub: Colour,
    pub ghost: Colour,
    pub accent: Colour,
    pub selection: Colour,
    pub divider: Colour,
}

impl Theme {
    pub fn new(dark: bool) -> Self {
        if dark {
            Theme {
                panel: Colour(0x20, 0x20, 0x20),
                field: Colour(0x1c, 0x1c, 0x1c),
                edge: Colour(0x2b, 0x2b, 0x2b),
                ink: Colour(0xff, 0xff, 0xff),
                sub: Colour(0xc8, 0xc8, 0xc8),
                ghost: Colour(0x9e, 0x9e, 0x9e),
                accent: Colour(0x60, 0xcd, 0xff),
                selection: Colour(0x33, 0x33, 0x33),
                divider: Colour(0x95, 0x95, 0x95),
            }
        } else {
            Theme {
                panel: Colour(0xf3, 0xf3, 0xf3),
                field: Colour(0xff, 0xff, 0xff),
                edge: Colour(0xe0, 0xe0, 0xe0),
                ink: Colour(0x1b, 0x1b, 0x1b),
                sub: Colour(0x5d, 0x5d, 0x5d),
                ghost: Colour(0x76, 0x76, 0x76),
                accent: Colour(0x00, 0x5f, 0xb8),
                selection: Colour(0xe6, 0xe6, 0xe6),
                divider: Colour(0x8c, 0x8c, 0x8c),
            }
        }
    }
}

/// The window's width in DIPs.
pub const WIDTH: f32 = 640.0;
const PADDING: f32 = 12.0;
const FIELD_HEIGHT: f32 = 58.0;
const FIELD_INSET: f32 = 16.0;
const FIELD_FONT: f32 = 20.0;
const DIVIDER_MARGIN: f32 = 14.0;
const DIVIDER_HEIGHT: f32 = 28.0;
const GAP: f32 = 10.0;
const HEADING_HEIGHT: f32 = 22.0;
const HEADING_FONT: f32 = 13.0;
const ROW_HEIGHT: f32 = 38.0;
const ROW_GAP: f32 = 2.0;
const ROW_FONT: f32 = 15.0;
const NOTE_FONT: f32 = 13.0;

/// The window's height in DIPs, fixed so the window never resizes as the
/// list grows and shrinks.
pub const HEIGHT: f32 =
    PADDING + FIELD_HEIGHT + GAP + HEADING_HEIGHT + ROWS as f32 * (ROW_HEIGHT + ROW_GAP) + PADDING;

/// Draws the window's contents at `scale` physical pixels per DIP, `width`
/// physical pixels wide.
pub fn paint(editor: &Editor, theme: &Theme, scale: f32, width: f32, canvas: &mut dyn Canvas) {
    let s = |dips: f32| dips * scale;
    canvas.clear(theme.panel);

    let field = Rect::new(
        s(PADDING),
        s(PADDING),
        width - s(PADDING),
        s(PADDING + FIELD_HEIGHT),
    );
    paint_field(editor, theme, scale, field, canvas);

    let heading = Rect::new(
        field.left + s(10.0),
        field.bottom + s(GAP),
        field.right - s(10.0),
        field.bottom + s(GAP + HEADING_HEIGHT),
    );
    let small = Font {
        size: s(HEADING_FONT),
        bold: false,
    };
    canvas.text(&editor.heading(), heading, small, theme.sub);

    let rows = editor.rows();
    let chosen = editor.chosen();
    if rows.is_empty() {
        let rect = Rect::new(
            heading.left,
            heading.bottom,
            heading.right,
            heading.bottom + s(ROW_HEIGHT),
        );
        let font = Font {
            size: s(ROW_FONT),
            bold: false,
        };
        canvas.text(editor.empty_text(), rect, font, theme.sub);
    }
    for (i, row) in rows.iter().enumerate() {
        let top = heading.bottom + i as f32 * s(ROW_HEIGHT + ROW_GAP);
        let rect = Rect::new(field.left, top, field.right, top + s(ROW_HEIGHT));
        if chosen == Some(i) {
            canvas.fill_rounded(rect, s(4.0), theme.selection);
            let bar = Rect::new(
                rect.left,
                rect.centre_y() - s(8.0),
                rect.left + s(3.0),
                rect.centre_y() + s(8.0),
            );
            canvas.fill_rounded(bar, s(1.5), theme.accent);
        }
        let note_font = Font {
            size: s(NOTE_FONT),
            bold: false,
        };
        let mut right = rect.right - s(10.0);
        if !row.note.is_empty() {
            let width = canvas.measure(&row.note, note_font);
            let note = Rect::new(right - width, rect.top, right, rect.bottom);
            canvas.text(&row.note, note, note_font, theme.sub);
            right = note.left - s(10.0);
        }
        let regular = Font {
            size: s(ROW_FONT),
            bold: false,
        };
        let bold = Font {
            size: s(ROW_FONT),
            bold: true,
        };
        let (start, end) = row.matched;
        let runs = [
            (&row.text[..start], regular),
            (&row.text[start..end], bold),
            (&row.text[end..], regular),
        ];
        let mut x = rect.left + s(13.0);
        for (text, font) in runs {
            if text.is_empty() || x >= right {
                continue;
            }
            canvas.text(
                text,
                Rect::new(x, rect.top, right, rect.bottom),
                font,
                theme.ink,
            );
            x += canvas.measure(text, font);
        }
    }
}

/// Draws the input line: the program name, then each argument after a
/// divider, the caret at the end of the current segment and the grey
/// completion after it.
fn paint_field(editor: &Editor, theme: &Theme, scale: f32, field: Rect, canvas: &mut dyn Canvas) {
    let s = |dips: f32| dips * scale;
    canvas.fill_rounded(field, s(6.0), theme.edge);
    canvas.fill_rounded(field.inset(s(1.0).max(1.0)), s(5.0), theme.field);
    let underline = Rect::new(
        field.left + s(4.0),
        field.bottom - s(2.0),
        field.right - s(4.0),
        field.bottom,
    );
    canvas.fill(underline, theme.accent);

    let area = Rect::new(
        field.left + s(FIELD_INSET),
        field.top,
        field.right - s(FIELD_INSET),
        field.bottom,
    );
    let font_of = |i: usize| Font {
        size: s(FIELD_FONT),
        bold: i == 0,
    };
    let visible = editor.visible();
    let texts: Vec<&str> = editor.segments()[..visible]
        .iter()
        .map(String::as_str)
        .collect();
    let paths: Vec<bool> = (0..visible).map(|i| editor.is_path(i)).collect();
    let current = editor.current();
    let caret = s(4.0);
    let gap = s(2.0 * DIVIDER_MARGIN) + s(1.0).max(1.0).round();
    let shown = shorten(
        &texts,
        &paths,
        current,
        area.right - area.left - caret,
        gap,
        &mut |i, t| canvas.measure(t, font_of(i)),
    );

    let mut x = area.left;
    for (i, text) in shown.iter().enumerate() {
        if i > 0 {
            x += s(DIVIDER_MARGIN);
            let line = Rect::new(
                x.round(),
                area.centre_y() - s(DIVIDER_HEIGHT / 2.0),
                x.round() + s(1.0).max(1.0).round(),
                area.centre_y() + s(DIVIDER_HEIGHT / 2.0),
            );
            canvas.fill(line, theme.divider);
            x = line.right + s(DIVIDER_MARGIN);
        }
        let font = font_of(i);
        let colour = if i == 0 { theme.accent } else { theme.ink };
        if !text.is_empty() {
            canvas.text(
                text,
                Rect::new(x, area.top, area.right, area.bottom),
                font,
                colour,
            );
            x += canvas.measure(text, font);
        }
        if i == current {
            let height = s(FIELD_FONT * 1.15);
            let bar = Rect::new(
                x + s(1.0),
                area.centre_y() - height / 2.0,
                x + s(1.0) + s(2.0).max(2.0).round(),
                area.centre_y() + height / 2.0,
            );
            canvas.fill(bar, theme.accent);
            // The completion is shown only after the last segment, so it
            // never pushes the later ones along.
            if i + 1 == shown.len() {
                let ghost = editor.ghost();
                let hint = if ghost.is_empty() && text.is_empty() {
                    editor.placeholder()
                } else {
                    &ghost
                };
                if !hint.is_empty() {
                    let rect = Rect::new(x + caret, area.top, area.right, area.bottom);
                    canvas.text(hint, rect, font, theme.ghost);
                }
            }
            x += caret;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::samples;

    /// A canvas that records what is drawn, measuring text at half the font
    /// size per character.
    #[derive(Default)]
    pub struct Recorder {
        pub texts: Vec<(String, Rect, Font, Colour)>,
        pub fills: Vec<(Rect, Colour)>,
        pub cleared: Option<Colour>,
    }

    impl Canvas for Recorder {
        fn clear(&mut self, colour: Colour) {
            self.cleared = Some(colour);
        }
        fn fill(&mut self, rect: Rect, colour: Colour) {
            self.fills.push((rect, colour));
        }
        fn fill_rounded(&mut self, rect: Rect, _radius: f32, colour: Colour) {
            self.fills.push((rect, colour));
        }
        fn measure(&mut self, text: &str, font: Font) -> f32 {
            text.chars().count() as f32 * font.size / 2.0
        }
        fn text(&mut self, text: &str, rect: Rect, font: Font, colour: Colour) {
            self.texts.push((text.to_owned(), rect, font, colour));
        }
    }

    impl Recorder {
        fn text_in(&self, colour: Colour) -> Vec<&str> {
            self.texts
                .iter()
                .filter(|t| t.3 == colour)
                .map(|t| t.0.as_str())
                .collect()
        }
    }

    #[test]
    fn the_empty_line_shows_the_first_program_as_its_completion() {
        let editor = samples::editor();
        let theme = Theme::new(false);
        let mut canvas = Recorder::default();
        paint(&editor, &theme, 1.0, WIDTH, &mut canvas);
        assert_eq!(canvas.cleared, Some(theme.panel));
        assert_eq!(canvas.text_in(theme.ghost), ["Explorer"]);
        assert_eq!(canvas.text_in(theme.sub)[0], "Programs");
        // The top row is selected, with its match (nothing) in bold.
        assert!(canvas.fills.iter().any(|f| f.1 == theme.selection));
        let ink = canvas.text_in(theme.ink);
        assert_eq!(ink.len(), ROWS);
        assert_eq!(ink[0], "Explorer");
    }

    #[test]
    fn segments_are_drawn_with_dividers_and_the_match_in_bold() {
        let mut editor = samples::editor();
        for c in "rob".chars() {
            editor.type_char(c);
        }
        editor.tab();
        editor.tab();
        for c in "nas".chars() {
            editor.type_char(c);
        }
        let theme = Theme::new(true);
        let mut canvas = Recorder::default();
        paint(&editor, &theme, 1.5, WIDTH * 1.5, &mut canvas);

        let dividers = canvas.fills.iter().filter(|f| f.1 == theme.divider).count();
        assert_eq!(dividers, 2);
        assert_eq!(canvas.text_in(theme.accent), ["Robocopy"]);
        let bold: Vec<&str> = canvas
            .texts
            .iter()
            .filter(|t| t.2.bold && t.3 == theme.ink)
            .map(|t| t.0.as_str())
            .collect();
        assert!(
            bold.iter().all(|&t| t.eq_ignore_ascii_case("nas")),
            "{bold:?}"
        );
        assert_eq!(canvas.text_in(theme.sub)[0], "Destination, argument 2 of 3");
        // A substring match has no completion; "nas" matches nothing at the
        // start, so the top row is not selected.
        assert!(canvas.text_in(theme.ghost).is_empty());
        assert!(!canvas.fills.iter().any(|f| f.1 == theme.selection));
    }

    #[test]
    fn nothing_matching_says_so() {
        let mut editor = samples::editor();
        for c in "zzz".chars() {
            editor.type_char(c);
        }
        let theme = Theme::new(false);
        let mut canvas = Recorder::default();
        paint(&editor, &theme, 1.0, WIDTH, &mut canvas);
        assert!(canvas.text_in(theme.sub).contains(&"No matching program"));
        assert_eq!(canvas.text_in(theme.ghost), Vec::<&str>::new());
    }

    #[test]
    fn an_empty_argument_with_no_history_shows_a_placeholder() {
        use crate::history::History;
        use crate::settings::Settings;
        let settings = Settings::parse(
            r#"{"programs": [{"name": "Tool", "path": "tool.exe",
                "arguments": [{"name": "Value", "kind": "text"}]}]}"#,
        )
        .unwrap();
        let history = History::default();
        let mut editor = Editor::new(&settings.programs, &history);
        editor.tab();
        let theme = Theme::new(false);
        let mut canvas = Recorder::default();
        paint(&editor, &theme, 1.0, WIDTH, &mut canvas);
        assert_eq!(canvas.text_in(theme.ghost), ["Type a value"]);
        assert!(canvas.text_in(theme.sub).contains(&"No matches"));
    }

    #[test]
    fn long_lines_are_shortened_to_fit() {
        let mut editor = samples::editor();
        for c in "wi".chars() {
            editor.type_char(c);
        }
        editor.tab();
        for c in r"C:\Windows\System32\drivers\etc".chars() {
            editor.type_char(c);
        }
        editor.tab();
        for c in r"\\nas\backups\Documents\Some\Folder".chars() {
            editor.type_char(c);
        }
        let theme = Theme::new(false);
        let mut canvas = Recorder::default();
        paint(&editor, &theme, 1.0, WIDTH, &mut canvas);
        let field: Vec<&str> = canvas
            .texts
            .iter()
            .filter(|t| t.2.size == FIELD_FONT)
            .map(|t| t.0.as_str())
            .collect();
        assert_eq!(field[0], "WinMerge");
        assert_eq!(field[1], r"…\etc");
        assert_eq!(field[2], r"\\nas\backups\Documents\Some\Folder");
    }

    #[test]
    fn the_height_fits_the_list() {
        assert_eq!(HEIGHT, 12.0 + 58.0 + 10.0 + 22.0 + 8.0 * 40.0 + 12.0);
        assert_eq!(
            Rect::new(0.0, 0.0, 10.0, 20.0).inset(2.0),
            Rect::new(2.0, 2.0, 8.0, 18.0)
        );
        assert_eq!(
            Font {
                size: 1.5,
                bold: true
            }
            .key(),
            (150, true)
        );
    }
}
