//! Tests of `pager` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use super::*;
use crate::notes::index::Notes;
use crate::notes::index::tests::{note, notes};
use crate::notes::model::lines;
use crate::notes::settings::Settings;
use crate::screens::shell::keys::{Key, MouseEvent};
use crate::ui::grid::{Color, Grid, Mods, Style};

fn sample() -> Notes {
    let long: String = (1..=40).map(|i| format!("line {i}\n\n")).collect();
    notes(vec![
        note(
            1,
            "",
            "home",
            "Start at [[b]] or [[b#Second]] or [[b#^k]].\n\n[[gone]]",
        ),
        note(
            2,
            "",
            "b",
            &format!("# First\n\n{long}## Second\n\nLast. ^k"),
        ),
        note(3, "", "c", "Back to [[home]]."),
    ])
}

/// The readable column off: sections indented, the full width. Tests
/// of the column pass `Settings::default()` to `rows_with`.
pub(crate) const INDENTED: Settings = Settings { readable: None };

fn rows(pager: &mut Pager, notes: &Notes, width: u16, height: u16) -> Vec<String> {
    rows_with(pager, notes, width, height, INDENTED)
}

/// The rows drawn, the scrollbar's column (the last, between the title
/// and the key line) left out: `bar` shows it.
fn rows_with(
    pager: &mut Pager,
    notes: &Notes,
    width: u16,
    height: u16,
    settings: Settings,
) -> Vec<String> {
    let mut grid = Grid::new(width, height);
    pager.draw(&mut grid, notes, None, settings);
    (0..height)
        .map(|y| {
            let body = y > 0 && y + 1 < height;
            (0..width - u16::from(body))
                .map(|x| grid.cell(x, y).unwrap().symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

#[test]
fn shows_title_note_and_hints() {
    let n = sample();
    let mut p = Pager::open(0);
    let shown = rows(&mut p, &n, 60, 6);
    assert_eq!(shown[0], " home");
    assert_eq!(shown[1], "  Start at b or b#Second or b#^k.");
    assert!(shown[5].starts_with("q shell · j/k scroll · Tab fold"));
}

/// From the editor: its text, unsaved, in place of the saved note, and
/// only for that note; Ctrl+E goes back to editing.
#[test]
fn preview_shows_the_editors_text_for_its_note_only() {
    let n = sample();
    let draft = "# Draft\n\nNot saved yet, see [[c]].";
    let mut grid = Grid::new(60, 8);
    let mut p = Pager::preview(0, 1, 0);
    p.draw(&mut grid, &n, Some(draft), INDENTED);
    let shown =
        |grid: &Grid, y| -> String { (0..60).map(|x| grid.cell(x, y).unwrap().symbol()).collect() };
    assert!(shown(&grid, 0).starts_with(" home"));
    assert!(shown(&grid, 0).trim_end().ends_with("preview"));
    assert!((1..7).any(|y| shown(&grid, y).contains("Not saved yet")));
    // A followed link shows the saved note, not the draft.
    p.key(Key::Char('n'), &n);
    p.key(Key::Enter, &n);
    p.draw(&mut grid, &n, Some(draft), INDENTED);
    assert!(shown(&grid, 0).starts_with(" c"));
    assert!(!shown(&grid, 0).contains("preview"));
    assert!((1..7).any(|y| shown(&grid, y).contains("Back to home")));
    assert_eq!(p.key(Key::Ctrl('e'), &n), PagerAction::Edit(2));
    // A viewer opened on a saved note ignores any text it is handed.
    let mut p = Pager::open(0);
    p.draw(&mut grid, &n, Some(draft), INDENTED);
    assert!(!(1..7).any(|y| shown(&grid, y).contains("Not saved yet")));
    assert_eq!(p.key(Key::Ctrl('e'), &n), PagerAction::Edit(0));
}

/// The editor's Ctrl+E: the cursor's line on the screen row it had
/// in the editor; as near as the page's ends allow; past the last
/// line, the page's end.
#[test]
fn preview_keeps_the_line_on_its_row() {
    let n = sample();
    let draft: String = (1..=30).map(|i| format!("para {i}\n\n")).collect();
    // The note's rows (6), trimmed, the scrollbar's column left out.
    let rows = |line, row| -> Vec<String> {
        let mut grid = Grid::new(40, 8);
        let mut p = Pager::preview(0, line, row);
        p.draw(&mut grid, &n, Some(&draft), INDENTED);
        (1..7)
            .map(|y| {
                let row: String = (0..39).map(|x| grid.cell(x, y).unwrap().symbol()).collect();
                row.trim().to_owned()
            })
            .collect()
    };
    assert_eq!(rows(1, 0)[0], "para 1");
    assert_eq!(rows(12, 0)[0], "para 12");
    assert_eq!(rows(12, 4)[4], "para 12");
    // Above the screen: its rows hidden above the top.
    assert_eq!(rows(12, -2)[0], "para 13");
    // Near the start: the page cannot start before its first line.
    assert_eq!(rows(2, 5)[2], "para 2");
    // Past the last line: the last screen, full.
    let end = rows(99, 3);
    assert_eq!(end.last().map(String::as_str), Some("para 30"));
    assert!(!end.contains(&"para 27".to_owned()));
}

/// What Ctrl+E keeps: the first note line starting on a row shown, and
/// that row, past a blank row at the top.
#[test]
fn the_top_line_is_the_first_line_shown() {
    let n = sample();
    let draft: String = (1..=30).map(|i| format!("para {i}\n\n")).collect();
    let mut grid = Grid::new(40, 8);
    let mut p = Pager::preview(0, 12, 0);
    p.draw(&mut grid, &n, Some(&draft), INDENTED);
    assert_eq!(p.top_line(), Some((12, 0)));
    p.key(Key::Char('j'), &n);
    p.draw(&mut grid, &n, Some(&draft), INDENTED);
    assert_eq!(p.top_line(), Some((13, 1)));
}

/// Keys scroll the page, row by row or a screen at a time, never past
/// its ends; the last screen is full.
#[test]
fn scrolling_stays_in_bounds() {
    let n = sample();
    let mut p = Pager::open(1);
    rows(&mut p, &n, 40, 10);
    p.key(Key::End, &n);
    let bottom = p.scroll;
    assert_eq!(bottom, p.max_scroll());
    p.key(Key::Char('j'), &n);
    assert_eq!(p.scroll, bottom, "j stops at the last screen");
    p.key(Key::Char('g'), &n);
    assert_eq!(p.scroll, 0);
    p.key(Key::Char('k'), &n);
    assert_eq!(p.scroll, 0, "k stops at the top");
    p.key(Key::PageDown, &n);
    assert_eq!(p.scroll, 8);
    // j and k go a row, blank rows too.
    p.key(Key::Char('k'), &n);
    assert_eq!(p.scroll, 7);
    p.key(Key::Down, &n);
    p.key(Key::Down, &n);
    assert_eq!(p.scroll, 9);
    p.key(Key::Up, &n);
    assert_eq!(p.scroll, 8);
    p.key(Key::PageUp, &n);
    assert_eq!(p.scroll, 0);
}

/// No cursor (decision 0076): without the mouse over a heading the
/// gutter is blank, and the note keeps its own colors after it. j
/// scrolls the screen a row.
#[test]
fn no_cursor_is_drawn() {
    let n = sample();
    let mut p = Pager::open(1);
    let mut grid = Grid::new(40, 10);
    p.draw(&mut grid, &n, None, INDENTED);
    assert!((1..9).all(|y| grid.cell(0, y).unwrap().symbol() == " "));
    assert_eq!(grid.cell(1, 1).unwrap().symbol(), " ");
    assert_eq!(grid.cell(2, 1).unwrap().symbol(), "◉");
    assert_eq!(grid.cell(2, 1).unwrap().style().fg, Color::Yellow);
    assert_eq!(grid.cell(2, 1).unwrap().style().bg, Color::Default);
    p.key(Key::Char('j'), &n);
    let shown = rows(&mut p, &n, 40, 10);
    assert_eq!(p.scroll, 1);
    assert_eq!(shown[1], "");
    assert_eq!(shown[2], "    line 1");
}

/// n picks the first link at or after the top row, N the last at or
/// before the bottom row; a selected link off the screen is scrolled
/// into view, as little as needed.
#[test]
fn n_and_n_select_links_from_the_screen() {
    let n = sample();
    let mut p = Pager::open(0);
    rows(&mut p, &n, 60, 10);
    p.key(Key::Char('n'), &n);
    assert_eq!(p.selected, Some(0));
    let mut p = Pager::open(0);
    rows(&mut p, &n, 60, 10);
    p.key(Key::Char('N'), &n);
    assert_eq!(p.selected, Some(3), "[[gone]], on the last row shown");
    // A link far down: n scrolls it onto the bottom row.
    let body = format!("{}[[home]]", "x\n\n".repeat(20));
    let n = notes(vec![note(1, "", "home", &body)]);
    let mut p = Pager::open(0);
    rows(&mut p, &n, 30, 6);
    p.key(Key::Char('n'), &n);
    let line = p.page.as_ref().unwrap().link_line(0).unwrap();
    assert_eq!(p.scroll, line - 3, "four rows of note");
    assert_eq!(rows(&mut p, &n, 30, 6)[4], "  home");
}

/// A footnote's number (MD5): Enter on a reference goes to its
/// definition, on the definition's number back to the reference;
/// Backspace returns.
#[test]
fn footnotes_jump_within_the_page() {
    let long: String = (1..=30).map(|i| format!("line {i}\n\n")).collect();
    let n = notes(vec![note(
        1,
        "",
        "f",
        &format!("See[^1].\n\n{long}[^1]: The note."),
    )]);
    let mut p = Pager::open(0);
    rows(&mut p, &n, 60, 10);
    p.key(Key::Char('n'), &n);
    p.key(Key::Enter, &n);
    let shown = rows(&mut p, &n, 60, 10);
    assert!(shown.contains(&"  ¹ The note.".to_owned()), "{shown:?}");
    p.key(Key::Char('n'), &n);
    p.key(Key::Enter, &n);
    assert_eq!(rows(&mut p, &n, 60, 10)[1], "  See¹.");
    p.key(Key::Backspace, &n);
    let shown = rows(&mut p, &n, 60, 10);
    assert!(shown.contains(&"  ¹ The note.".to_owned()), "{shown:?}");
}

/// Callouts fold as headings do (MD9): `-` folded at first, `+`
/// open, a click on the title toggles it, Tab too at the top row;
/// one without a sign does not fold.
#[test]
fn callouts_fold_by_their_title() {
    let text = "> [!tip]- Hidden\n> secret line\n\n> [!note]+ Open\n> seen line\n\n\
                    > [!info] Fixed\n> stays\n\nend";
    let n = notes(vec![note(1, "", "c", text)]);
    let mut p = Pager::open(0);
    let shown = rows(&mut p, &n, 60, 14);
    assert_eq!(
        shown[1..10],
        [
            "    ✦ Hidden …",
            "",
            "    ✎ Open",
            "    seen line",
            "",
            "    ℹ Fixed",
            "    stays",
            "",
            "  end",
        ]
    );
    // The ` …` on the callout's tint, no gap in its box.
    let mut grid = Grid::new(60, 14);
    p.draw(&mut grid, &n, None, INDENTED);
    let tint = crate::md::callout::look("tip").tint();
    let bg = |x| grid.cell(x, 1).unwrap().style().bg;
    assert_eq!(grid.cell(13, 1).unwrap().symbol(), "…");
    assert_eq!((bg(11), bg(12), bg(13), bg(14)), (tint, tint, tint, tint));
    // A click on the folded title opens it, on the open one folds it.
    p.mouse(MouseEvent::Press, 4, 1, &n);
    let shown = rows(&mut p, &n, 60, 14);
    assert_eq!(shown[1..3], ["    ✦ Hidden", "    secret line"]);
    p.mouse(MouseEvent::Press, 4, 4, &n);
    assert_eq!(rows(&mut p, &n, 60, 14)[4], "    ✎ Open …");
    // No fold for a callout without a sign.
    p.mouse(MouseEvent::Press, 4, 6, &n);
    assert_eq!(rows(&mut p, &n, 60, 14)[6..8], ["    ℹ Fixed", "    stays"]);
    // Tab: the callout the top row is in.
    p.key(Key::Tab, &n);
    assert_eq!(rows(&mut p, &n, 60, 14)[1], "    ✦ Hidden …");
}

/// A `[!secret]` (MD11): its fixed line shows it, by a click or by n
/// and Enter, in place; leaving the note hides it again.
#[test]
fn secrets_show_on_a_click_until_the_note_is_left() {
    let n = notes(vec![
        note(1, "", "s", "> [!secret] PIN\n> 1234\n\n[[o]]"),
        note(2, "", "o", "other"),
    ]);
    let hidden = "    •••••••• (click to show)";
    let mut p = Pager::open(0);
    assert_eq!(rows(&mut p, &n, 40, 8)[1..3], ["    ⚿ PIN", hidden]);
    p.mouse(MouseEvent::Press, 6, 2, &n);
    assert_eq!(rows(&mut p, &n, 40, 8)[1..3], ["    ⚿ PIN", "    1234"]);
    // To the other note and back: hidden again.
    p.key(Key::Char('n'), &n);
    p.key(Key::Enter, &n);
    rows(&mut p, &n, 40, 8);
    p.key(Key::Backspace, &n);
    assert_eq!(rows(&mut p, &n, 40, 8)[2], hidden);
    // n selects the line, Enter shows it.
    p.key(Key::Char('n'), &n);
    p.key(Key::Enter, &n);
    assert_eq!(rows(&mut p, &n, 40, 8)[2], "    1234");
}

#[test]
fn links_are_selected_followed_and_left() {
    let n = sample();
    let mut p = Pager::open(0);
    rows(&mut p, &n, 60, 10);
    assert_eq!(p.key(Key::Enter, &n), PagerAction::Stay);
    assert_eq!(p.notice, Some("Select a link with n first."));
    p.key(Key::Char('n'), &n);
    p.key(Key::Char('n'), &n);
    assert_eq!(p.selected, Some(1));
    p.key(Key::Enter, &n);
    let shown = rows(&mut p, &n, 60, 10);
    assert_eq!(shown[0], " b");
    // Near the end the page cannot scroll further, so the heading is
    // shown lower down, not on the first row.
    assert!(
        shown.contains(&"    ○ Second".to_owned()),
        "jumped to the heading: {shown:?}"
    );
    assert_eq!(p.scroll, p.max_scroll());
    // Back: the note as it was left, scrolled to the top.
    p.key(Key::Backspace, &n);
    let shown = rows(&mut p, &n, 60, 10);
    assert_eq!(shown[0], " home");
    assert_eq!(p.scroll, 0);
    // The block link, the third.
    for _ in 0..3 {
        p.key(Key::Char('n'), &n);
    }
    assert_eq!(p.selected, Some(2));
    p.key(Key::Enter, &n);
    let shown = rows(&mut p, &n, 60, 10);
    assert!(
        shown.contains(&"      Last.".to_owned()),
        "jumped to the block, ^id hidden: {shown:?}"
    );
    // A broken link says why: N from the bottom row picks it.
    p.key(Key::Backspace, &n);
    rows(&mut p, &n, 60, 10);
    p.key(Key::Char('N'), &n);
    p.key(Key::Enter, &n);
    assert_eq!(p.notice, Some("no note with that name"));
    assert_eq!(p.key(Key::Char('Y'), &n), PagerAction::Copy(0));
    assert_eq!(p.key(Key::Char('q'), &n), PagerAction::Close);
}

/// Lines: A 0, a1 2, B 4, b1 6 (with a link), C 8, c1 10, D 12, d1
/// 14, blank lines between. A holds B and C; D is A's peer.
fn outline() -> Notes {
    notes(vec![note(
        1,
        "",
        "o",
        "# A\n\na1\n\n## B\n\nb1 [[#C]]\n\n## C\n\nc1\n\n# D\n\nd1",
    )])
}

/// Tab folds the innermost section the top row is in, up to the next
/// peer, and marks it ` …`; the top becomes its heading. Tab again
/// shows it. Above every heading, Tab takes the first one on the
/// screen; with none, it says so.
#[test]
fn tab_folds_the_section_at_the_top() {
    let n = outline();
    let mut p = Pager::open(0);
    rows(&mut p, &n, 40, 12);
    p.key(Key::Tab, &n);
    let shown = rows(&mut p, &n, 40, 12);
    assert_eq!(shown[1..5], ["  ◉ A …", "  ◉ D", "", "    d1"]);
    p.key(Key::Tab, &n);
    let shown = rows(&mut p, &n, 40, 12);
    assert_eq!(shown[1..4], ["  ◉ A", "", "    a1"]);
    // b1 at the top (two rows of note): inside B, inside A; B folds,
    // its heading on top.
    let mut p = Pager::open(0);
    rows(&mut p, &n, 40, 4);
    for _ in 0..6 {
        p.key(Key::Char('j'), &n);
    }
    assert_eq!(p.scroll, 6);
    p.key(Key::Tab, &n);
    assert_eq!(p.scroll, 4);
    let shown = rows(&mut p, &n, 40, 4);
    assert_eq!(shown[1..3], ["    ○ B …", "    ○ C"]);
    // Above every heading: the first on the screen.
    let n = notes(vec![note(1, "", "i", "intro\n\n# H\n\nx")]);
    let mut p = Pager::open(0);
    rows(&mut p, &n, 40, 12);
    p.key(Key::Tab, &n);
    assert_eq!(rows(&mut p, &n, 40, 12)[3], "  ◉ H …");
    let n = notes(vec![note(1, "", "p", "plain\n\ntext")]);
    let mut p = Pager::open(0);
    rows(&mut p, &n, 40, 12);
    p.key(Key::Tab, &n);
    assert_eq!(p.notice, Some("No heading here to fold."));
    assert!(p.folded.is_empty());
}

/// A fold inside a folded section stays folded when the outer one
/// opens; selecting a link inside folds opens them all, and so does a
/// jump to a heading inside one.
#[test]
fn folds_nest_and_open_for_links() {
    let n = outline();
    let mut p = Pager::open(0);
    rows(&mut p, &n, 40, 12);
    for _ in 0..4 {
        p.key(Key::Char('j'), &n);
    }
    assert_eq!(p.scroll, 4);
    p.key(Key::Tab, &n);
    p.key(Key::Home, &n);
    p.key(Key::Tab, &n);
    p.key(Key::Tab, &n);
    let shown = rows(&mut p, &n, 40, 12);
    assert_eq!(shown[1..6], ["  ◉ A", "", "    a1", "", "    ○ B …"]);
    assert_eq!(shown[6], "    ○ C");
    p.key(Key::Tab, &n);
    p.key(Key::Char('n'), &n);
    assert_eq!(p.selected, Some(0));
    assert!(p.folded.is_empty());
    assert!(p.on_screen().any(|line| line == 6), "b1 shown");
    // The link stays selected while A is folded over it; following
    // it jumps to C, inside A, which opens.
    p.key(Key::Home, &n);
    p.key(Key::Tab, &n);
    assert_eq!(p.folded.len(), 1);
    p.key(Key::Enter, &n);
    rows(&mut p, &n, 40, 12);
    assert!(p.folded.is_empty());
    assert_eq!(p.scroll, p.max_scroll(), "C as high as it goes");
    assert!(p.on_screen().any(|line| line == 8));
}

/// A mouse report at a cell (decision 0076).
fn at(event: MouseEvent, column: u16, row: u16) -> Key {
    Key::Mouse { event, column, row }
}

/// The scrollbar's column on the note's rows: `↑`, the track with its
/// thumb, `↓`; blank where no bar is drawn.
fn bar(pager: &mut Pager, notes: &Notes, grid: &mut Grid) -> String {
    grid.reset();
    pager.draw(grid, notes, None, INDENTED);
    let x = grid.width() - 1;
    (1..grid.height() - 1)
        .map(|y| grid.cell(x, y).unwrap().symbol())
        .collect()
}

/// A note longer than the screen shows a scrollbar in the last column;
/// one that fits, the backlinks list, or a fold that leaves it fitting
/// shows none, and the text never takes that column. A press on an
/// arrow scrolls as the wheel, on the track a screen; a drag of the
/// thumb moves the page with it, until the release.
#[test]
fn the_scrollbar_shows_and_takes_the_mouse() {
    let n = sample();
    let mut grid = Grid::new(40, 12);
    // Rows 1 to 10: `↑` on 1, the track on 2 to 9, `↓` on 10.
    let mut p = Pager::open(2);
    assert_eq!(bar(&mut p, &n, &mut grid), " ".repeat(10));
    // The text: 40 columns less the gutter, the kept column and the bar's.
    assert_eq!(p.width, 40 - GUTTER - 2);
    let mut p = Pager::open(1);
    let shown = bar(&mut p, &n, &mut grid);
    assert_eq!(p.width, 40 - GUTTER - 2);
    assert!(shown.starts_with("↑┃") && shown.ends_with("│↓"), "{shown}");
    assert_eq!(grid.cell(39, 2).unwrap().style(), Style::PLAIN);
    assert!(grid.cell(39, 1).unwrap().style().mods.contains(Mods::DIM));
    // The arrows: three lines, as the wheel.
    p.key(at(MouseEvent::Press, 39, 10), &n);
    assert_eq!(p.scroll, 3);
    p.key(at(MouseEvent::Press, 39, 1), &n);
    assert_eq!(p.scroll, 0);
    // The track below the thumb: a screen (10 rows); above it: back.
    bar(&mut p, &n, &mut grid);
    p.key(at(MouseEvent::Press, 39, 9), &n);
    assert_eq!(p.scroll, 10);
    let shown = bar(&mut p, &n, &mut grid);
    assert!(!shown.starts_with("↑┃"), "{shown}");
    p.key(at(MouseEvent::Press, 39, 2), &n);
    assert_eq!(p.scroll, 0);
    // A drag with no press on the thumb does nothing.
    p.key(at(MouseEvent::Drag, 39, 9), &n);
    assert_eq!(p.scroll, 0);
    // Held by its first row and dragged past the track's end: the page's
    // end; past its start: the top; after the release, nothing.
    bar(&mut p, &n, &mut grid);
    p.key(at(MouseEvent::Press, 39, 2), &n);
    p.key(at(MouseEvent::Drag, 39, 11), &n);
    assert_eq!(p.scroll, p.max_scroll());
    assert!(bar(&mut p, &n, &mut grid).ends_with("┃↓"));
    p.key(at(MouseEvent::Drag, 39, 0), &n);
    assert_eq!(p.scroll, 0);
    p.key(at(MouseEvent::Release, 39, 0), &n);
    p.key(at(MouseEvent::Drag, 39, 9), &n);
    assert_eq!(p.scroll, 0);
    // Halfway down the track: about halfway down the page.
    let (_, total) = p.shown_index();
    bar(&mut p, &n, &mut grid);
    p.key(at(MouseEvent::Press, 39, 2), &n);
    p.key(at(MouseEvent::Drag, 39, 6), &n);
    p.key(at(MouseEvent::Release, 39, 6), &n);
    let (first, _) = p.shown_index();
    assert!(
        first.abs_diff((total - 10) / 2) <= (total - 10) / 7,
        "{first} of {total}"
    );
    // The thumb held, its release lost: a press on an arrow lets it go,
    // so the next drag moves nothing.
    let shown = bar(&mut p, &n, &mut grid);
    let thumb = shown.chars().position(|c| c == '┃').unwrap();
    p.key(
        at(MouseEvent::Press, 39, u16::try_from(thumb).unwrap() + 1),
        &n,
    );
    p.key(at(MouseEvent::Press, 39, 10), &n);
    let scroll = p.scroll;
    p.key(at(MouseEvent::Drag, 39, 2), &n);
    assert_eq!(p.scroll, scroll);
    // The backlinks list: no bar.
    p.key(Key::Char('b'), &n);
    assert_eq!(bar(&mut p, &n, &mut grid), " ".repeat(10));
    p.key(Key::Esc, &n);
    // `# First` folded at the top hides the rest: nothing to scroll.
    p.key(Key::Char('g'), &n);
    p.key(Key::Tab, &n);
    assert_eq!(bar(&mut p, &n, &mut grid), " ".repeat(10));
}

/// The kept fold runs (step VF1) agree with what a fold hides by
/// definition (a line inside a folded section, below its heading), for
/// every set of folds of a nested outline: the shown lines `next_shown`
/// walks and `prev_shown` walks back, `shown_at` of every line (the
/// shown line at or above it), the scrollbar's measure at every top row,
/// and a drag to a shown line's place puts that line on top (within the
/// last screen).
#[test]
fn steps_and_the_measure_follow_the_folds() {
    let n = outline();
    let mut p = Pager::open(0);
    rows(&mut p, &n, 40, 6);
    let sections = p.page.as_ref().unwrap().sections().to_vec();
    let lines = p.page.as_ref().unwrap().line_count();
    for folds in 0u32..1 << sections.len() {
        p.folded = (0..sections.len())
            .filter(|i| folds & (1 << i) != 0)
            .collect();
        p.refold();
        let hidden = |line: usize| {
            sections
                .iter()
                .enumerate()
                .any(|(i, s)| folds & (1 << i) != 0 && s.line < line && line < s.end)
        };
        let shown: Vec<usize> = (0..lines).filter(|&line| !hidden(line)).collect();
        let walk: Vec<usize> = std::iter::successors(Some(0), |&l| p.next_shown(l)).collect();
        assert_eq!(walk, shown, "{folds:b}");
        let last = *shown.last().unwrap();
        let mut back: Vec<usize> =
            std::iter::successors(Some(last), |&l| p.prev_shown(l)).collect();
        back.reverse();
        assert_eq!(back, shown, "{folds:b}");
        for line in 0..lines {
            let at = shown.iter().rev().find(|&&s| s <= line).copied();
            assert_eq!(Some(p.shown_at(line)), at, "{folds:b} {line}");
        }
        for (index, &line) in walk.iter().enumerate() {
            p.scroll = line;
            assert_eq!(p.shown_index(), (index, walk.len()), "{folds:b} {line}");
            p.scroll_to_index(index);
            assert_eq!(p.scroll, line.min(p.max_scroll()), "{folds:b} {index}");
        }
    }
}

/// A heading's marker shows only while the mouse is over its gutter,
/// bold orange: `v` while its section is open, `>` once folded.
#[test]
fn heading_markers_show_on_hover() {
    let n = outline();
    let mut p = Pager::open(0);
    let mut grid = Grid::new(40, 12);
    let gutter = |p: &mut Pager, grid: &mut Grid| -> Vec<String> {
        grid.reset();
        p.draw(grid, &n, None, INDENTED);
        (1..11)
            .map(|y| grid.cell(0, y).unwrap().symbol().to_owned())
            .collect()
    };
    // Rows 1 to 10: lines 0 to 9; A 0, B 4, C 8. No mouse: no marker.
    assert!(gutter(&mut p, &mut grid).iter().all(|s| s == " "));
    // Over B's gutter: `v`, bold orange, there only.
    p.key(at(MouseEvent::Move, 0, 5), &n);
    let shown = gutter(&mut p, &mut grid);
    assert_eq!(shown[4], "v");
    assert_eq!(shown.iter().filter(|s| *s != " ").count(), 1);
    assert_eq!(grid.cell(0, 5).unwrap().style(), MARKER);
    assert_eq!(MARKER.fg, Color::Indexed(215));
    assert!(MARKER.mods.contains(Mods::BOLD));
    // Folded by a click: `>`; unfolded again: `v`.
    p.key(at(MouseEvent::Press, 0, 5), &n);
    assert_eq!(gutter(&mut p, &mut grid)[4], ">");
    p.key(at(MouseEvent::Press, 0, 5), &n);
    assert_eq!(gutter(&mut p, &mut grid)[4], "v");
    for (column, row) in [(4, 4), (0, 3), (0, 11), (0, 0)] {
        p.key(at(MouseEvent::Move, column, row), &n);
        assert_eq!(p.hover, None, "{column},{row}");
    }
    assert!(gutter(&mut p, &mut grid).iter().all(|s| s == " "));
    // Anywhere on the heading's row shows it: its text, the end.
    for column in [1, 6, 39] {
        p.key(at(MouseEvent::Move, column, 9), &n);
        assert_eq!(p.hover, Some(9), "{column}");
    }
    assert_eq!(gutter(&mut p, &mut grid)[8], "v");
}

/// A press on a heading's row, its marker or its text, folds its
/// section, another unfolds it; presses on other rows, drags and
/// releases change nothing. The wheel scrolls three rows.
#[test]
fn a_click_on_a_marker_folds_and_the_wheel_scrolls() {
    let n = outline();
    let mut p = Pager::open(0);
    rows(&mut p, &n, 40, 12);
    p.key(at(MouseEvent::Press, 0, 5), &n);
    let shown = rows(&mut p, &n, 40, 12);
    assert_eq!(shown[5..7], ["    ○ B …", "    ○ C"]);
    // On its text: unfolds; past its end: folds again.
    p.key(at(MouseEvent::Press, 6, 5), &n);
    assert!(p.folded.is_empty());
    p.key(at(MouseEvent::Press, 30, 5), &n);
    assert_eq!(p.folded.len(), 1);
    p.key(at(MouseEvent::Press, 0, 5), &n);
    assert!(p.folded.is_empty());
    for event in [MouseEvent::Press, MouseEvent::Drag, MouseEvent::Release] {
        for (column, row) in [(4, 2), (0, 3), (0, 0), (0, 11), (39, 4)] {
            p.key(at(event, column, row), &n);
        }
    }
    assert!(p.folded.is_empty());
    assert_eq!(p.scroll, 0);
    p.key(at(MouseEvent::WheelDown, 10, 3), &n);
    assert_eq!(p.scroll, 3);
    p.key(at(MouseEvent::WheelDown, 10, 3), &n);
    assert_eq!(p.scroll, p.max_scroll(), "stops at the last screen");
    p.key(at(MouseEvent::WheelUp, 10, 3), &n);
    assert_eq!(p.scroll, 2);
    // Scrolled: the marker on a row is that row's heading's. Row 3 is
    // line 4, B.
    rows(&mut p, &n, 40, 12);
    p.key(at(MouseEvent::Press, 0, 3), &n);
    assert_eq!(p.folded.len(), 1);
    assert_eq!(p.page.as_ref().unwrap().sections()[p.folded[0]].line, 4);
    // With the backlinks list open, the mouse does nothing.
    let n = sample();
    let mut p = Pager::open(0);
    rows(&mut p, &n, 60, 10);
    p.key(Key::Char('b'), &n);
    rows(&mut p, &n, 60, 10);
    p.key(at(MouseEvent::WheelDown, 5, 5), &n);
    p.key(at(MouseEvent::Press, 0, 1), &n);
    assert!(p.backlinks.is_some() && p.folded.is_empty());
}

/// Markdown links to notes (LK3): drawn as their text, address hidden;
/// n selects them, Enter and a click follow them to the note, heading
/// or block, from the note's folder; Backspace returns; a broken one
/// says why; one to another file type stays text with its address.
#[test]
fn markdown_links_are_followed() {
    let n = notes(vec![
        note(
            1,
            "work",
            "home",
            "See [plan](plan.md#Goals) or [top](../My%20top.md) and [pic](p.png).\n\n[gone](gone.md)",
        ),
        note(2, "work", "plan", "intro\n\n# Goals\n\ngoal"),
        note(3, "", "My top", "top body"),
    ]);
    let mut p = Pager::open(0);
    let shown = rows(&mut p, &n, 70, 10);
    assert_eq!(shown[1], "  See plan or top and pic (p.png).");
    p.key(Key::Char('n'), &n);
    p.key(Key::Enter, &n);
    let shown = rows(&mut p, &n, 70, 10);
    assert_eq!(shown[0], " work/plan");
    assert!(shown.contains(&"  ◉ Goals".to_owned()), "{shown:?}");
    p.key(Key::Backspace, &n);
    rows(&mut p, &n, 70, 10);
    // `top` at columns 14 to 16.
    p.key(at(MouseEvent::Press, 15, 1), &n);
    assert_eq!(rows(&mut p, &n, 70, 10)[0], " My top");
    p.key(Key::Backspace, &n);
    rows(&mut p, &n, 70, 10);
    p.key(at(MouseEvent::Press, 23, 1), &n);
    assert_eq!(p.note, 0, "a file is no link");
    p.key(at(MouseEvent::Press, 4, 3), &n);
    assert_eq!(p.notice, Some("no note with that name"));
}

/// A press on a `[[link]]` follows it as Enter does, a broken one
/// says why; on a web link it only says to Ctrl+click; next to a link,
/// nothing.
#[test]
fn a_click_follows_a_link() {
    let n = notes(vec![
        note(
            1,
            "",
            "home",
            "See [[b]] or [web](https://example.org).\n\n[[gone]]",
        ),
        note(2, "", "b", "# B\n\nbody"),
    ]);
    let mut p = Pager::open(0);
    let shown = rows(&mut p, &n, 60, 10);
    // `  See b or web.`: `b` at column 6, `web` from 11.
    assert_eq!(shown[1], "  See b or web.");
    for column in [5, 7] {
        p.key(at(MouseEvent::Press, column, 1), &n);
    }
    assert_eq!(p.note, 0, "beside the link");
    p.key(at(MouseEvent::Press, 11, 1), &n);
    assert_eq!((p.note, p.notice), (0, Some(WEB_LINK)));
    // The bottom line shows the link's address before the notice.
    let shown = rows(&mut p, &n, 60, 10);
    assert!(
        shown[9].starts_with("https://example.org  Web links"),
        "{}",
        shown[9]
    );
    p.key(at(MouseEvent::Press, 6, 1), &n);
    assert_eq!(rows(&mut p, &n, 60, 10)[0], " b");
    p.key(Key::Backspace, &n);
    rows(&mut p, &n, 60, 10);
    p.key(at(MouseEvent::Press, 4, 3), &n);
    assert_eq!(p.notice, Some("no note with that name"));
    assert_eq!(p.note, 0);
    // A link in a heading: on the link it follows, elsewhere on the
    // row the section folds.
    let n = notes(vec![
        note(1, "", "h", "# To [[b]]\n\ntext"),
        note(2, "", "b", "B"),
    ]);
    let mut p = Pager::open(0);
    assert_eq!(rows(&mut p, &n, 40, 8)[1], "  ◉ To b");
    p.key(at(MouseEvent::Press, 3, 1), &n);
    assert_eq!(p.folded.len(), 1);
    p.key(at(MouseEvent::Press, 7, 1), &n);
    assert_eq!(rows(&mut p, &n, 40, 8)[0], " b");
}

/// The viewer and live mode wrap a paragraph at the same width: on a
/// wide screen (the cursor's column right of the text column), on one
/// just the column's width and with the column off (the last column
/// kept free in both).
#[test]
fn the_viewer_and_live_mode_wrap_alike() {
    use crate::screens::editor::Editor;
    use crate::screens::editor::view::View;
    // Its first row is 105 columns to `only`.
    let text = "A release is one annotated tag on one commit. Two machines build \
                    it (CI and yours), and it is signed only if both give the same \
                    SHA-256. It is signed with a YubiKey and published as three \
                    files.\n\nend";
    let n = notes(vec![note(1, "", "home", text)]);
    let off = Settings { readable: None };
    for (width, settings) in [
        (140, Settings::default()),
        (107, Settings::default()),
        (60, off),
    ] {
        let viewer = rows_with(&mut Pager::open(0), &n, width, 12, settings);
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let mut grid = Grid::new(width, 12);
        View::live().draw(&mut grid, &mut ed, "home", settings);
        let live: Vec<String> = (1..8)
            .map(|y| {
                (0..width)
                    .map(|x| grid.cell(x, y).unwrap().symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect();
        assert_eq!(live, viewer[1..8], "{width}");
        assert!(viewer[1..8].iter().any(|r| r.ends_with("end")), "{width}");
    }
    let wide = rows_with(&mut Pager::open(0), &n, 140, 12, Settings::default());
    assert!(wide[1].ends_with("signed only"), "{wide:#?}");
}

/// On a wide screen the note is a centered column, 105 columns of text
/// after the gutter; the title and the key line keep the full width.
/// Clicks and the heading marker follow the column, and a narrower
/// screen gets the full width again.
#[test]
fn a_wide_screen_centers_the_text() {
    let n = notes(vec![
        note(1, "", "home", "# Top\n\nSee [[b]] here."),
        note(2, "", "b", "B"),
    ]);
    let mut p = Pager::open(0);
    // 140 columns: the column is 107 wide (2 + 105); its 105 columns
    // of text are centered, from 17 (the gutter from 15), 18 columns
    // right of them; the section's text too, not indented.
    let shown = rows_with(&mut p, &n, 140, 8, Settings::default());
    assert_eq!(shown[0], " home");
    assert_eq!(shown[1], format!("{}◉ Top", " ".repeat(17)));
    assert_eq!(shown[3], format!("{}See b here.", " ".repeat(17)));
    assert!(shown[7].starts_with(HINTS.get(..10).unwrap_or(HINTS)));
    let long = "word ".repeat(40);
    let wide = notes(vec![note(1, "", "w", &long)]);
    let mut q = Pager::open(0);
    let width = |row: &str| row.trim().chars().count();
    assert!(
        rows_with(&mut q, &wide, 140, 8, Settings::default())[1..4]
            .iter()
            .all(|r| width(r) <= 105)
    );
    // The marker shows in the gutter left of the text.
    p.key(at(MouseEvent::Move, 16, 1), &n);
    assert_eq!(
        rows_with(&mut p, &n, 140, 8, Settings::default())[1],
        format!("{}v ◉ Top", " ".repeat(15))
    );
    // Where `b` was at full width: nothing; on `b` in the column: followed.
    p.key(at(MouseEvent::Press, 8, 3), &n);
    assert_eq!(p.note, 0);
    p.key(at(MouseEvent::Press, 21, 3), &n);
    assert_eq!(rows_with(&mut p, &n, 140, 8, Settings::default())[0], " b");
    // A resize to 60 columns renders the page for the full width,
    // still without indents.
    p.key(Key::Backspace, &n);
    assert_eq!(
        rows_with(&mut p, &n, 60, 8, Settings::default())[3],
        "  See b here."
    );
}

/// With folds, paging and the ends count shown lines only, and the
/// last screen is full.
#[test]
fn paging_skips_folded_lines() {
    let n = outline();
    let mut p = Pager::open(0);
    // Three rows of note.
    rows(&mut p, &n, 40, 5);
    for _ in 0..4 {
        p.key(Key::Char('j'), &n);
    }
    p.key(Key::Tab, &n);
    p.key(Key::Home, &n);
    // Shown: 0 1 2 3 4(B…) 8 9 10 11 12 13 14.
    p.key(Key::PageDown, &n);
    assert_eq!(p.scroll, 3);
    p.key(Key::PageDown, &n);
    assert_eq!(p.scroll, 9);
    p.key(Key::End, &n);
    assert_eq!(p.scroll, 12);
    assert_eq!(p.max_scroll(), 12);
    p.key(Key::PageUp, &n);
    assert_eq!(p.scroll, 9);
    let shown = rows(&mut p, &n, 40, 5);
    assert_eq!(shown[1..4], ["", "      c1", ""]);
}

/// The title bar shows only the name, without `.txt` or the type, in
/// bold on the terminal's background (decision 0038).
#[test]
fn title_shows_only_the_name() {
    let n = notes(vec![note(1, "work", "todo.txt", "milk")]);
    let mut p = Pager::open(0);
    let shown = rows(&mut p, &n, 40, 4);
    assert_eq!(shown[0], " work/todo");
    let mut grid = Grid::new(40, 4);
    p.draw(&mut grid, &n, None, INDENTED);
    assert!((0..40).all(|x| grid.cell(x, 0).unwrap().style() == TITLE));
    assert!(!TITLE.mods.contains(Mods::REVERSED));
}

#[test]
fn backlinks_list_opens_a_note() {
    let n = sample();
    let mut p = Pager::open(0);
    rows(&mut p, &n, 60, 10);
    p.key(Key::Char('b'), &n);
    let shown = rows(&mut p, &n, 60, 10);
    assert!(shown[1].starts_with("Linked from"));
    assert_eq!(shown[2], " c · markdown");
    p.key(Key::Enter, &n);
    assert_eq!(rows(&mut p, &n, 60, 10)[0], " c");
    let mut p = Pager::open(2);
    rows(&mut p, &n, 60, 10);
    p.key(Key::Char('b'), &n);
    assert_eq!(p.notice, Some("No note links here."));
}

/// The gutter is blank (headings' markers aside): no line numbers,
/// however wide the screen (the editor shows them).
#[test]
fn gutter_shows_no_line_numbers() {
    let body: String = (1..=9).map(|i| format!("l{i}\n")).collect();
    let n = notes(vec![note(
        1,
        "",
        "w",
        &(body + "words words words words words"),
    )]);
    let mut p = Pager::open(0);
    let shown = rows(&mut p, &n, 30, 14);
    assert_eq!(shown[1], "  l1");
    assert_eq!(shown[9], "  l9");
    assert_eq!(shown[10], "  words words words words");
    assert_eq!(shown[11], "  words");
    let shown = rows(&mut p, &n, 80, 14);
    assert_eq!(shown[10], "  words words words words words");
}

/// y copies the first note line shown (the whole note line, from a
/// wrapped row too); with none on the screen it says so.
#[test]
fn y_copies_the_first_line_shown() {
    let n = notes(vec![note(
        1,
        "",
        "y",
        "# T\r\n\nwords words words words words",
    )]);
    let mut p = Pager::open(0);
    // One row of note: rows 0 `# T`, 1 blank, 2 and 3 the words.
    rows(&mut p, &n, 30, 3);
    assert_eq!(p.key(Key::Char('y'), &n), PagerAction::CopyLine(0, 1));
    p.key(Key::Char('j'), &n);
    assert_eq!(p.key(Key::Char('y'), &n), PagerAction::Stay);
    assert_eq!(p.notice, Some("No line here to copy."));
    p.key(Key::Char('j'), &n);
    assert_eq!(p.key(Key::Char('y'), &n), PagerAction::CopyLine(0, 2));
    p.key(Key::Char('j'), &n);
    assert_eq!(p.scroll, 3, "on the wrapped row");
    assert_eq!(p.key(Key::Char('y'), &n), PagerAction::CopyLine(0, 2));
    // Two rows: below a blank top, the first line with text.
    rows(&mut p, &n, 30, 4);
    p.key(Key::Char('g'), &n);
    p.key(Key::Char('j'), &n);
    assert_eq!(p.key(Key::Char('y'), &n), PagerAction::CopyLine(0, 2));
    let text = n.note(0).body.as_str();
    assert_eq!(lines::numbered(text, 1), "# T");
    assert_eq!(lines::numbered(text, 2), "words words words words words");
}

proptest::proptest! {
    /// Any keys and mouse events on any note and screen: the top row
    /// is a shown line of the page and the last screen full; a link n
    /// or N selects is on the screen; a marker shows only where the
    /// mouse is, on a heading, `v` or `>` by its fold.
    #[test]
    fn any_keys_keep_the_scroll_in_bounds(
        parts in proptest::collection::vec(0usize..8, 0..12),
        keys in proptest::collection::vec(0usize..19, 0..40),
        cells in proptest::collection::vec((0u16..4, 0u16..14), 40),
        width in 8u16..40,
        height in 3u16..12,
    ) {
        let pieces = [
            "# A".to_owned(),
            "## B".to_owned(),
            "text [[b]]".to_owned(),
            "[[b#H]] and [[b#^k]]".to_owned(),
            "word ".repeat(12),
            "| x |\n|-|\n| y |".to_owned(),
            "- item [[nope]]".to_owned(),
            "x".to_owned(),
        ];
        let body: Vec<&str> = parts.iter().map(|&i| pieces[i].as_str()).collect();
        let n = notes(vec![
            note(1, "", "a", &body.join("\n\n")),
            note(2, "", "b", "# H\n\nx ^k"),
        ]);
        let mut p = Pager::open(0);
        rows(&mut p, &n, width, height);
        for (k, (column, row)) in keys.into_iter().zip(cells) {
            let mouse = |event| Key::Mouse { event, column, row };
            let key = [
                Key::Char('j'), Key::Char('k'), Key::Char(' '), Key::PageUp,
                Key::PageDown, Key::Char('g'), Key::Char('G'), Key::Tab,
                Key::Char('n'), Key::Char('N'), Key::Enter, Key::Backspace,
                Key::Char('y'),
                mouse(MouseEvent::Press), mouse(MouseEvent::Move), mouse(MouseEvent::Drag),
                mouse(MouseEvent::Release), mouse(MouseEvent::WheelUp),
                mouse(MouseEvent::WheelDown),
            ]
            .into_iter()
            .nth(k)
            .unwrap();
            let selects = matches!(key, Key::Char('n' | 'N'));
            p.key(key, &n);
            if selects && let (Some(i), Some(page)) = (p.selected, &p.page) {
                let line = page.link_line(i);
                proptest::prop_assert!(line.is_none_or(|l| p.on_screen().any(|s| s == l)));
            }
            rows(&mut p, &n, width, height);
            proptest::prop_assert!(p.scroll <= p.max_scroll());
            proptest::prop_assert!(p.lines() == 0 || p.scroll < p.lines());
            proptest::prop_assert_eq!(p.shown_at(p.scroll), p.scroll);
            // A marker shows only on the row the mouse is over, on a
            // heading's row: `>` if its section is folded, else `v`.
            let mut grid = Grid::new(width, height);
            p.draw(&mut grid, &n, None, INDENTED);
            for y in 1..height.saturating_sub(1) {
                let symbol = grid.cell(0, y).unwrap().symbol();
                if symbol != " " && p.backlinks.is_none() {
                    proptest::prop_assert_eq!(p.hover, Some(y));
                    let line = y.checked_sub(p.top_row).and_then(|r| p.drawn.get(usize::from(r)));
                    let page = p.page.as_ref().unwrap();
                    let i = line.and_then(|&l| page.sections().iter().position(|s| s.line == l));
                    proptest::prop_assert!(i.is_some());
                    let folded = i.is_some_and(|i| p.folded.contains(&i));
                    proptest::prop_assert_eq!(symbol, if folded { ">" } else { "v" });
                }
            }
        }
    }
}

#[test]
fn resize_rerenders() {
    let n = sample();
    let mut p = Pager::open(0);
    let wide = rows(&mut p, &n, 60, 6);
    let narrow = rows(&mut p, &n, 12, 6);
    assert_ne!(wide[1], narrow[1]);
    assert!(narrow.iter().all(|r| r.chars().count() <= 12));
}

/// A key in the viewer costs the same however many headings or folds
/// the note has (step VF3): each row found its heading by a scan of
/// every section, and each step over folds checked every fold, so a
/// note of many `[!type]-` callouts (each starting folded) took 95 ms a
/// key at 8 MiB. Measured as growth, not against a clock: the same keys
/// on a note 8 times as long must take under 4 times as long (they took
/// 8 times as long before).
#[test]
fn viewer_keys_do_not_grow_with_the_note() {
    use std::time::{Duration, Instant};
    let keys = |kb: usize, unit: &str| -> Duration {
        let text = unit.repeat((kb << 10) / unit.len());
        let n = notes(vec![note(1, "", "n", &text)]);
        let mut p = Pager::open(0);
        let mut grid = Grid::new(80, 24);
        p.draw(&mut grid, &n, None, Settings { readable: None });
        (0..3)
            .map(|_| {
                let started = Instant::now();
                for key in [
                    || Key::Char('j'),
                    || Key::PageDown,
                    || Key::End,
                    || Key::Home,
                ] {
                    for _ in 0..5 {
                        let _ = p.key(key(), &n);
                        p.draw(&mut grid, &n, None, Settings { readable: None });
                    }
                }
                started.elapsed()
            })
            .min()
            .unwrap_or_default()
    };
    for unit in ["> [!note]- t\n> x\n\n", "# h\n"] {
        let small = keys(32, unit).max(Duration::from_millis(1));
        let large = keys(256, unit);
        let growth = large.as_secs_f64() / small.as_secs_f64();
        assert!(
            growth < 4.0,
            "{unit:?}: 8 times the note took {growth:.1} times as long ({large:?})"
        );
    }
}
