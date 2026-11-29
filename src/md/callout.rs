//! Callouts (Obsidian, decision 0080; GitHub's alerts are the same
//! syntax): a quote whose first line is `> [!type] Title`, `[!type]-`
//! folded at first, `[!type]+` open. Read from the note's text, one rule
//! for the viewer and live mode.

use std::ops::Range;

use crate::ui::grid::{Color, Mods, Style};

/// What a callout's type looks like: its label, shown when it has no
/// title, its color, the title's, and its icon, drawn before the title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub label: Option<&'static str>,
    pub color: Color,
    pub icon: &'static str,
}

/// Obsidian's orange (warning), the heading marker's: `ui::frame`
/// writes it dark orange in light themes (decision 0079).
const ORANGE: Color = Color::Indexed(215);
/// Obsidian's gray (quote), the quote bar's comment color, olive in
/// light themes.
const GRAY: Color = Color::Indexed(61);

/// Obsidian's types and their aliases, their labels and colors; the
/// terminal's own colors follow its theme. GitHub's five alerts are among
/// them (`important` and `caution` as Obsidian reads them).
pub const TYPES: [(&str, &str, Color); 28] = [
    ("note", "Note", Color::Blue),
    ("abstract", "Abstract", Color::Cyan),
    ("summary", "Summary", Color::Cyan),
    ("tldr", "Tldr", Color::Cyan),
    ("info", "Info", Color::Blue),
    ("todo", "Todo", Color::Blue),
    ("tip", "Tip", Color::Cyan),
    ("hint", "Hint", Color::Cyan),
    ("important", "Important", Color::Cyan),
    ("success", "Success", Color::Green),
    ("check", "Check", Color::Green),
    ("done", "Done", Color::Green),
    ("question", "Question", Color::Yellow),
    ("help", "Help", Color::Yellow),
    ("faq", "Faq", Color::Yellow),
    ("warning", "Warning", ORANGE),
    ("caution", "Caution", ORANGE),
    ("attention", "Attention", ORANGE),
    ("failure", "Failure", Color::Red),
    ("fail", "Fail", Color::Red),
    ("missing", "Missing", Color::Red),
    ("danger", "Danger", Color::Red),
    ("error", "Error", Color::Red),
    ("bug", "Bug", Color::Red),
    ("example", "Example", Color::Magenta),
    ("quote", "Quote", GRAY),
    ("cite", "Cite", GRAY),
    // Crystal's (MD11): its body hidden until asked for; a plain callout
    // in Obsidian and on GitHub.
    ("secret", "Secret", Color::Magenta),
];

/// A callout's first line, as offsets into the note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Callout {
    /// `[!type]` and a `+` or `-` after it.
    pub marker: Range<usize>,
    /// The type, as written.
    pub kind: Range<usize>,
    /// The title, without the blanks around it; empty if none.
    pub title: Range<usize>,
    /// `-`: folded at first; `+`: open, foldable; none: not foldable.
    pub fold: Option<bool>,
    pub look: Look,
}

/// The callout the quote starting at `quote` (its `>`) opens, if its
/// first line is one.
pub fn callout(text: &str, quote: usize) -> Option<Callout> {
    // `>`, blanks and `[!` first, and only then the line's end: a quote
    // in a quote starts on the same line, so reading every quote's line
    // to its end took quadratic time on deep nesting (MD22).
    let after = text[quote..].strip_prefix('>')?;
    let blanks = after.len() - after.trim_start_matches([' ', '\t']).len();
    let start = quote + 1 + blanks;
    if !text[start..].starts_with("[!") {
        return None;
    }
    let line_end = text[start..]
        .find(['\n', '\r'])
        .map_or(text.len(), |i| start + i);
    let rest = text[start..line_end].strip_prefix("[!")?;
    let kind_len = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(rest.len());
    if kind_len == 0 || !rest[kind_len..].starts_with(']') {
        return None;
    }
    let kind = start + 2..start + 2 + kind_len;
    let mut marker_end = kind.end + 1;
    let fold = match text[marker_end..line_end].chars().next() {
        Some('-') => Some(false),
        Some('+') => Some(true),
        _ => None,
    };
    marker_end += usize::from(fold.is_some());
    let tail = &text[marker_end..line_end];
    let title_start = marker_end + (tail.len() - tail.trim_start().len());
    let title_end = marker_end + tail.trim_end().len();
    Some(Callout {
        marker: start..marker_end,
        kind: kind.clone(),
        title: title_start..title_end.max(title_start),
        fold,
        look: look(&text[kind]),
    })
}

/// What a `[!secret]` callout's hidden body is drawn as (MD11): the same
/// for any length, so its length does not show.
pub const SECRET_LINE: &str = "•••••••• (click to show)";

impl Callout {
    /// Whether it is a `[!secret]` (MD11), ignoring case.
    pub fn is_secret(&self, text: &str) -> bool {
        text[self.kind.clone()].eq_ignore_ascii_case("secret")
    }

    /// Its body, for a quote ending at `end`: its lines after the first,
    /// if one of them holds text (more than blanks and `>`s).
    pub fn body(&self, text: &str, end: usize) -> Option<Range<usize>> {
        let first_end = text[self.marker.start..end].find('\n')? + self.marker.start;
        let body = first_end + 1..end;
        let holds = text[body.clone()]
            .lines()
            .any(|line| !line.trim_start_matches([' ', '\t', '>']).trim().is_empty());
        holds.then_some(body)
    }
}

/// The bodies of the `[!secret]` callouts in `text`, a Markdown note
/// (MD11): where `search` shows `[secret]` for a hit.
pub fn secret_bodies(text: &str) -> Vec<Range<usize>> {
    super::events(text)
        .filter_map(|(event, range)| match event {
            pulldown_cmark::Event::Start(pulldown_cmark::Tag::BlockQuote(_)) => {
                let c = callout(text, range.start)?;
                c.is_secret(text).then(|| c.body(text, range.end))?
            }
            _ => None,
        })
        .collect()
}

/// The `[!secret]` bodies of `text`, merged where one holds another, in
/// order: whether an offset is in one is one search (`in_spans`, MD22).
pub fn secret_spans(text: &str) -> Vec<Range<usize>> {
    // Most notes have none: no parse for them.
    if !text.contains("[!") {
        return Vec::new();
    }
    let mut spans: Vec<Range<usize>> = Vec::new();
    for body in secret_bodies(text) {
        match spans.last_mut() {
            Some(last) if body.start <= last.end => last.end = last.end.max(body.end),
            _ => spans.push(body),
        }
    }
    spans
}

/// Whether `at` is in one of `spans` (`secret_spans`).
pub fn in_spans(spans: &[Range<usize>], at: usize) -> bool {
    let i = spans.partition_point(|s| s.end <= at);
    spans.get(i).is_some_and(|s| s.start <= at)
}

/// The look of type `kind`, ignoring case; an unknown type looks like
/// `note`, with no label of its own (its type is shown).
pub fn look(kind: &str) -> Look {
    TYPES
        .iter()
        .find(|(name, _, _)| name.eq_ignore_ascii_case(kind))
        .map_or(
            Look {
                label: None,
                color: Color::Blue,
                icon: icon("note"),
            },
            |&(name, label, color)| Look {
                label: Some(label),
                color,
                icon: icon(name),
            },
        )
}

/// The icon of type `name`, one of `TYPES`' names: Obsidian's (Lucide)
/// drawn as a text symbol one column wide, never an emoji, which takes
/// two in most terminals and would shift the viewer's columns from live
/// mode's.
fn icon(name: &str) -> &'static str {
    match name {
        "abstract" | "summary" | "tldr" => "▤",
        "info" => "ℹ",
        "todo" => "☑",
        "tip" | "hint" | "important" => "✦",
        "success" | "check" | "done" => "✓",
        "question" | "help" | "faq" => "?",
        "warning" | "caution" | "attention" => "⚠",
        "failure" | "fail" | "missing" => "✗",
        "danger" | "error" => "ϟ",
        "bug" => "✱",
        "example" => "≡",
        "quote" | "cite" => "❝",
        "secret" => "⚿",
        _ => "✎",
    }
}

impl Look {
    /// The background of the callout's rows, a dark shade of its color,
    /// as Obsidian tints a callout's box; `ui::frame` turns each for a
    /// light background (decision 0079). None of them is a background
    /// already in use (code's 236, a highlight's 58), so code or a
    /// highlight in a callout still stands out.
    #[cfg_attr(not(test), expect(dead_code, reason = "drawn from step CB3"))]
    pub fn tint(self) -> Color {
        Color::Indexed(match self.color {
            Color::Cyan => 23,
            Color::Green => 22,
            Color::Yellow => 94,
            ORANGE => 130,
            Color::Red => 52,
            Color::Magenta => 53,
            GRAY => 237,
            _ => 17,
        })
    }

    /// The bar's style.
    pub fn bar(self) -> Style {
        Style::PLAIN.fg(self.color)
    }

    /// The title's: bold, in the callout's color.
    pub fn title(self) -> Style {
        Style::PLAIN.fg(self.color).mods(Mods::BOLD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_lines_that_open_a_callout() {
        let text = "> [!Warning]- Mind *this*  \n> body";
        let c = callout(text, 0).unwrap();
        assert_eq!(&text[c.marker.clone()], "[!Warning]-");
        assert_eq!(&text[c.kind.clone()], "Warning");
        assert_eq!(&text[c.title.clone()], "Mind *this*");
        assert_eq!((c.fold, c.look.label), (Some(false), Some("Warning")));
        assert_eq!(c.look.color, ORANGE);
        let c = callout(">[!NOTE]", 0).unwrap();
        assert_eq!((c.title.is_empty(), c.fold), (true, None));
        assert_eq!(c.look, look("note"));
        let c = callout("> [!my-type]+\r\n", 0).unwrap();
        assert_eq!(
            (c.look.label, c.look.color, c.fold),
            (None, Color::Blue, Some(true))
        );
        for text in [
            "> [note] x",
            "> [!] x",
            "> [!a b] x",
            "> x [!note]",
            "[!note]",
            "> > [!note]",
        ] {
            assert_eq!(callout(text, 0), None, "{text:?}");
        }
        assert!(callout("> > [!tip]", 2).is_some());
    }

    /// A secret's body: its lines after the first, if one holds text.
    #[test]
    fn secret_bodies() {
        let text = "> [!SECRET] pin\n> 1234\n> > more\n";
        let c = callout(text, 0).unwrap();
        assert!(c.is_secret(text));
        assert_eq!(c.body(text, text.len()), Some(16..text.len()));
        let text = "> [!secret]\n>\n> >  \n";
        let c = callout(text, 0).unwrap();
        assert_eq!(c.body(text, text.len()), None);
        assert_eq!(
            callout("> [!secret] x", 0)
                .unwrap()
                .body("> [!secret] x", 13),
            None
        );
        assert!(!callout("> [!note]", 0).unwrap().is_secret("> [!note]"));
    }

    /// Every type's color is the terminal's own or one `ui::frame` turns
    /// for a light background (decision 0079), so each reads in both.
    #[test]
    fn every_type_reads_on_both_backgrounds() {
        for (name, label, color) in TYPES {
            assert!(label.eq_ignore_ascii_case(name), "{name}");
            let own = !matches!(color, Color::Indexed(_) | Color::Default);
            assert!(own || color == ORANGE || color == GRAY, "{name}");
        }
    }

    /// Every type has an icon one column wide, so the viewer and live
    /// mode keep the same columns; aliases share their type's icon and
    /// tint, and every color has a tint of its own.
    #[test]
    fn every_type_has_a_narrow_icon_and_its_own_tint() {
        use unicode_width::UnicodeWidthStr;
        for (name, _, _) in TYPES {
            assert_eq!(look(name).icon.width(), 1, "{name}");
        }
        assert_eq!(look("my-type").icon, look("note").icon);
        assert_eq!(
            look("Summary"),
            Look {
                label: Some("Summary"),
                ..look("abstract")
            }
        );
        assert_eq!(look("faq").icon, look("question").icon);
        // 8 colors, 8 different tints, none code's or a highlight's.
        let mut tints: Vec<Color> = Vec::new();
        for (name, _, _) in TYPES {
            let tint = look(name).tint();
            if !tints.contains(&tint) {
                tints.push(tint);
            }
        }
        assert_eq!(tints.len(), 8, "{tints:?}");
        assert!(!tints.contains(&Color::Indexed(236)) && !tints.contains(&Color::Indexed(58)));
    }
}
