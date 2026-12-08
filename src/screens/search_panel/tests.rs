//! Tests of `search::screen` (`super`), in a file of their own so the
//! code file stays short (step AR10).

use super::*;
use crate::notes::index::tests::{note, notes, sample};

fn typed(screen: &mut Screen, n: &Notes, text: &str) {
    for c in text.chars() {
        screen.key(Key::Char(c), n);
    }
}

fn field(screen: &Screen, kind: Kind) -> &str {
    screen.fields[slot(kind)].as_str()
}

/// The panel's rows, drawn at the bottom of a `width`×`height`
/// screen as the app draws it; the rows above it stay empty.
fn panel(screen: &mut Screen, n: &Notes, width: u16, height: u16) -> Vec<String> {
    let mut grid = Grid::new(width, height);
    let (above, area) = grid.area().split_bottom(screen.height(height));
    screen.draw(&mut grid, area, n);
    let text: Vec<String> = (0..height)
        .map(|y| {
            (0..width)
                .map(|x| grid.cell(x, y).unwrap().symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect();
    let above = usize::from(above.height);
    assert!(text[..above].iter().all(String::is_empty), "{text:?}");
    text[above..].to_vec()
}

/// The rows of results: the panel without its frame.
fn results(screen: &mut Screen, n: &Notes) -> Vec<String> {
    let rows = panel(screen, n, 60, 40);
    rows[6..rows.len() - 2].to_vec()
}

/// The notes listed, in order.
fn listed(screen: &Screen) -> Vec<usize> {
    screen
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Note(note) => Some(*note),
            _ => None,
        })
        .collect()
}

#[test]
fn text_search_draws_names_and_lines() {
    let n = sample();
    let mut s = Screen::new();
    let rule = "─".repeat(60);
    assert_eq!(
        panel(&mut s, &n, 60, 24),
        [
            rule.as_str(),
            " Search",
            " ❯ Text",
            "   Tags",
            "   Linked",
            &rule,
            "   Type to search names and note text.",
            &rule,
            " ↑/↓ choose · Enter opens or picks · Tab field · Esc back",
        ]
    );
    typed(&mut s, &n, "IDEAS");
    let shown = panel(&mut s, &n, 60, 24);
    assert_eq!(shown[2], " ❯ Text    IDEAS");
    assert_eq!(
        shown[6..11],
        [
            " ❯ home/ideas · markdown",
            "       Other ideas, #Home.",
            "   ideas · markdown",
            "   work/projects/Roadmap · markdown",
            "       See [[ideas]].",
        ],
        "by shown name"
    );
    // The match is marked, the rest of the line plain.
    let mut grid = Grid::new(60, 24);
    let (_, area) = grid.area().split_bottom(s.height(24));
    s.draw(&mut grid, area, &n);
    let y = area.y + 7;
    assert_eq!(grid.cell(13, y).unwrap().style(), MATCH_STYLE);
    assert_eq!(grid.cell(12, y).unwrap().style(), Style::PLAIN);
    typed(&mut s, &n, "zzz");
    assert_eq!(results(&mut s, &n), ["   Nothing found."]);
}

/// As tall as its rows, from the bottom up to the whole screen.
#[test]
fn the_panel_grows_from_the_bottom() {
    let many: Vec<_> = (0..30u8)
        .map(|i| note(i, "", &format!("n{i:02}"), "word"))
        .collect();
    let n = notes(many);
    let mut s = Screen::new();
    assert_eq!(s.height(40), FRAME_ROWS + 1);
    assert_eq!(s.height(5), 5);
    typed(&mut s, &n, "n0");
    assert_eq!(s.height(40), FRAME_ROWS + 10);
    assert_eq!(panel(&mut s, &n, 40, 40).len(), 18);
    s.key(Key::Ctrl('u'), &n);
    typed(&mut s, &n, "word");
    assert_eq!(s.height(80), FRAME_ROWS + 60, "30 names, 30 lines");
    assert_eq!(s.height(40), 40, "the whole screen, then it scrolls");
}

#[test]
fn arrows_choose_and_enter_opens() {
    let n = sample();
    let mut s = Screen::new();
    typed(&mut s, &n, "ideas");
    assert_eq!(s.key(Key::Up, &n), Action::Stay, "no wrapping");
    assert_eq!(s.key(Key::Enter, &n), Action::Edit(3));
    s.key(Key::Down, &n);
    assert_eq!(s.key(Key::Enter, &n), Action::Edit(2), "lines are skipped");
    s.key(Key::Down, &n);
    s.key(Key::Down, &n);
    assert_eq!(s.key(Key::Enter, &n), Action::Edit(0), "no wrapping");
    // PgUp moves by the rows last drawn.
    panel(&mut s, &n, 60, 12);
    s.key(Key::PageUp, &n);
    assert_eq!(s.key(Key::Enter, &n), Action::Edit(3));
    for close in [Key::Esc, Key::Ctrl('c'), Key::Ctrl('q')] {
        assert_eq!(s.key(close, &n), Action::Close);
    }
    // Editing the field keeps it and finds again.
    s.key(Key::Backspace, &n);
    assert_eq!(field(&s, Kind::Text), "idea");
    s.key(Key::Ctrl('u'), &n);
    assert!(field(&s, Kind::Text).is_empty());
    assert_eq!(s.key(Key::Enter, &n), Action::Stay, "nothing to open");
}

#[test]
fn tags_pick_then_list_notes() {
    let n = sample();
    let mut s = Screen::new();
    s.key(Key::Tab, &n);
    assert_eq!(s.focus, Kind::Tags);
    assert_eq!(panel(&mut s, &n, 60, 40)[3], " ❯ Tags");
    assert_eq!(
        results(&mut s, &n),
        [
            " ❯ #crystal  1",
            "   #Home  1",
            "   #idea  1",
            "     #idea/sub  1",
            "   #Work  2"
        ]
    );
    typed(&mut s, &n, "#wo");
    assert_eq!(results(&mut s, &n), [" ❯ #Work  2"]);
    // Enter on a tag: it fills Tags, its notes listed and the first
    // selected.
    assert_eq!(s.key(Key::Enter, &n), Action::Stay);
    assert_eq!(field(&s, Kind::Tags), "Work");
    assert_eq!(
        results(&mut s, &n),
        [
            "   #Work  2",
            "   Notes with this tag  2",
            " ❯ work/meeting 2026-11-07 · markdown",
            "   work/projects/Roadmap · markdown",
        ]
    );
    assert_eq!(s.key(Key::Enter, &n), Action::Edit(1));
    typed(&mut s, &n, "x");
    assert_eq!(results(&mut s, &n), ["   No such tag."]);
}

#[test]
fn linked_shows_both_ways() {
    let n = notes(vec![
        note(1, "", "hub", "[[a]] [b](b.md) [[gone]]"),
        note(2, "", "a", "[[hub]]"),
        note(3, "", "b", ""),
        note(4, "x", "c", "[back](../hub.md)"),
    ]);
    let mut s = Screen::new();
    s.key(Key::BackTab, &n);
    assert_eq!(s.focus, Kind::Linked);
    typed(&mut s, &n, "h");
    assert_eq!(results(&mut s, &n), [" ❯ hub · markdown"]);
    s.key(Key::Enter, &n);
    assert_eq!(field(&s, Kind::Linked), "hub");
    assert_eq!(
        results(&mut s, &n),
        [
            "   hub · markdown",
            "   Outgoing links  2",
            " ❯ a · markdown",
            "   b · markdown",
            "   Backlinks  2",
            "   a · markdown",
            "   x/c · markdown",
        ]
    );
    s.key(Key::Ctrl('u'), &n);
    typed(&mut s, &n, "b");
    assert_eq!(results(&mut s, &n)[2..4], ["   none", "   Backlinks  1"]);
    typed(&mut s, &n, "zz");
    assert_eq!(results(&mut s, &n), ["   No note with that name."]);
}

/// Every field filled in must match (decision 0092); a Tags or Linked
/// field being typed in lists what it could name, Enter picks.
#[test]
fn fields_combine() {
    let n = notes(vec![
        note(1, "", "hub", "[[a]] #work"),
        note(2, "", "a", "release #work/q1"),
        note(3, "", "b", "[[hub]] release #work"),
        note(4, "", "c", "release #home [[hub]]"),
        note(5, "", "d", "release #work"),
    ]);
    let mut s = Screen::new();
    typed(&mut s, &n, "release");
    assert_eq!(listed(&s), [1, 2, 3, 4]);
    s.key(Key::Tab, &n);
    typed(&mut s, &n, "wo");
    assert!(
        s.rows.iter().all(|r| matches!(r, Row::Tag(_))) && s.rows.len() == 2,
        "work and work/q1 to pick"
    );
    s.key(Key::Enter, &n);
    assert_eq!(field(&s, Kind::Tags), "work");
    assert_eq!(listed(&s), [1, 2, 4]);
    assert!(s.rows.iter().any(|r| matches!(r, Row::Snip(..))));
    s.key(Key::Tab, &n);
    typed(&mut s, &n, "hu");
    assert_eq!(s.rows, [Row::Name(0)]);
    s.key(Key::Enter, &n);
    assert_eq!(field(&s, Kind::Linked), "hub");
    assert_eq!(listed(&s), [1, 2]);
    // Text emptied: names only.
    s.key(Key::Tab, &n);
    assert_eq!(s.focus, Kind::Text);
    s.key(Key::Ctrl('u'), &n);
    assert_eq!(listed(&s), [1, 2]);
    assert!(!s.rows.iter().any(|r| matches!(r, Row::Snip(..))));
    assert_eq!(s.key(Key::Enter, &n), Action::Edit(1));
    // A tag that names nothing: nothing to pick while typed in, then
    // nothing found from another field.
    s.key(Key::BackTab, &n);
    s.key(Key::BackTab, &n);
    assert_eq!(s.focus, Kind::Tags);
    s.key(Key::Ctrl('u'), &n);
    typed(&mut s, &n, "zz");
    assert_eq!(s.rows, [Row::Quiet(NO_TAG)]);
    s.key(Key::Tab, &n);
    assert_eq!(s.rows, [Row::Quiet(NO_TAG)]);
    let shown = panel(&mut s, &n, 60, 40);
    assert_eq!(
        shown[2..5],
        ["   Text", "   Tags    zz", " ❯ Linked  hub"],
        "every field shows what was typed"
    );
}

/// The selected row stays on screen; a short screen keeps the field
/// typed in and the results, a tiny one draws nothing outside the
/// grid.
#[test]
fn scrolls_and_fits_small_screens() {
    let many: Vec<_> = (0..30u8)
        .map(|i| note(i, "", &format!("n{i:02}"), "word"))
        .collect();
    let n = notes(many);
    let mut s = Screen::new();
    typed(&mut s, &n, "word");
    for _ in 0..20 {
        s.key(Key::Down, &n);
    }
    let shown = panel(&mut s, &n, 40, 12);
    assert!(shown.iter().any(|r| r == " ❯ n20 · markdown"), "{shown:?}");
    for _ in 0..3 {
        s.key(Key::PageDown, &n);
    }
    let shown = panel(&mut s, &n, 40, 12);
    assert!(shown.iter().any(|r| r == " ❯ n29 · markdown"), "{shown:?}");
    assert_eq!(
        panel(&mut s, &n, 40, 3),
        [" ❯ Text    word", "       word", " ❯ n29 · markdown"],
        "no title, other fields, rules or keys"
    );
    for (w, h) in [(0, 0), (1, 5), (2, 1), (5, 5), (12, 9), (3, 30)] {
        panel(&mut s, &n, w, h);
    }
}

/// Names, tags and lines with control characters are spelled out,
/// never drawn raw; a paste is one line, a long one is cut and said.
#[test]
fn note_text_is_sanitized() {
    let n = notes(vec![note(
        1,
        "",
        "a\u{1b}[2Jb",
        "#t\u{202e}x hit \u{1b}]0;x\u{7} here",
    )]);
    let mut s = Screen::new();
    typed(&mut s, &n, "hit");
    let shown = panel(&mut s, &n, 80, 40).concat();
    assert!(!shown.contains('\u{1b}') && !shown.contains('\u{7}'));
    assert!(shown.contains("a<U+001B>[2Jb"), "{shown}");
    assert!(shown.contains("<U+001B>]0;x<U+0007> here"), "{shown}");
    s.key(Key::Tab, &n);
    let shown = panel(&mut s, &n, 80, 40).concat();
    assert!(!shown.contains('\u{202e}'), "{shown}");
    s.key(Key::BackTab, &n);
    let paste = |text: &str| Key::Paste {
        text: zeroize::Zeroizing::new(text.to_owned()),
        cut: false,
        cleaned: false,
    };
    s.key(Key::Ctrl('u'), &n);
    s.key(paste("hit\nhere"), &n);
    assert_eq!(field(&s, Kind::Text), "hit here");
    s.key(paste(&"x".repeat(5000)), &n);
    assert_eq!(s.notice, Some(PASTE_CUT));
    let shown = panel(&mut s, &n, 80, 40);
    assert_eq!(shown[shown.len() - 1], format!(" {PASTE_CUT}"));
    s.key(Key::Left, &n);
    assert_eq!(s.notice, None, "until the next key");
}
