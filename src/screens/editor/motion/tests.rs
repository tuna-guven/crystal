//! Tests of `editor::motion` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use super::super::tests::{editor, keys, selected, typed};
use crate::screens::shell::keys::Key;

#[test]
fn shift_selects_and_typing_replaces_the_selection() {
    let (mut ed, mut clip) = editor("one two");
    keys(
        &mut ed,
        &mut clip,
        [Key::ShiftRight, Key::ShiftRight, Key::ShiftRight],
    );
    assert_eq!(selected(&ed), "one");
    typed(&mut ed, &mut clip, "1");
    assert_eq!(ed.text(), "1 two");
    keys(&mut ed, &mut clip, [Key::ShiftEnd]);
    assert_eq!(selected(&ed), " two");
    ed.key(Key::Backspace, &mut clip);
    assert_eq!(ed.text(), "1");
    // A movement without Shift drops the selection.
    keys(&mut ed, &mut clip, [Key::ShiftHome, Key::Right]);
    assert_eq!(ed.selection(), None);
}

#[test]
fn moves_by_lines_and_graphemes() {
    let (mut ed, mut clip) = editor("abcd\nx\nwxyz");
    keys(&mut ed, &mut clip, [Key::End, Key::Down]);
    assert_eq!(ed.cursor(), 6, "the end of the shorter line");
    ed.key(Key::Down, &mut clip);
    assert_eq!(ed.cursor(), 11, "the goal column comes back");
    keys(&mut ed, &mut clip, [Key::Home, Key::Up, Key::Up]);
    assert_eq!(ed.cursor(), 0);
    ed.key(Key::Up, &mut clip);
    assert_eq!(ed.cursor(), 0, "the first line stays");

    let (mut ed, mut clip) = editor("e\u{301}x");
    ed.key(Key::Right, &mut clip);
    assert_eq!(ed.cursor(), 3, "e and its accent are one step");
    ed.key(Key::Backspace, &mut clip);
    assert_eq!(ed.text(), "x");
}

#[test]
fn typing_before_a_combining_accent_keeps_the_cursor_on_a_grapheme() {
    let (mut ed, mut clip) = editor("\u{301}");
    typed(&mut ed, &mut clip, "e");
    assert_eq!(ed.text(), "e\u{301}");
    assert_eq!(ed.cursor(), 3, "after the joined grapheme, not inside it");
}

#[test]
fn lines_end_before_a_windows_line_break() {
    let (mut ed, mut clip) = editor("ab\r\ncd");
    keys(&mut ed, &mut clip, [Key::Down, Key::End, Key::Up]);
    assert_eq!(ed.cursor(), 2, "before the \\r\\n, not between them");
}

#[test]
fn pages_move_by_the_view_height() {
    let (mut ed, mut clip) = editor("0\n1\n2\n3\n4\n5");
    ed.set_page(2);
    ed.key(Key::PageDown, &mut clip);
    assert_eq!(ed.cursor(), 4);
    keys(&mut ed, &mut clip, [Key::PageDown, Key::PageDown]);
    assert_eq!(ed.cursor(), 10, "stops on the last line");
    ed.key(Key::PageUp, &mut clip);
    assert_eq!(ed.cursor(), 6);
}

/// Live tables (step TB3): Right and Left move through the cells'
/// text, cell to cell at their edges, never onto a pipe or padding,
/// entering from the lines around at the nearest cell and leaving at
/// the first and last; Home and End stay in the cell; Shift selects
/// across cells. Not live: one grapheme, as always.
#[test]
fn arrows_move_through_live_table_cells() {
    // A blank line ends the table: `after` right below it would be
    // one more row.
    // Padded already (step TP3 pads a table the cursor leaves).
    let text = "before\n| ab  | c   |\n| --- | --- |\n| d   | é   |\n\nafter";
    let at = |s: &str| text.find(s).unwrap();
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(at("before") + 6);
    let mut seen = Vec::new();
    for _ in 0..10 {
        ed.key(Key::Right, &mut clip);
        seen.push(ed.cursor());
    }
    let (ab, c, d, e) = (at("ab"), at("c "), at("d "), at("é"));
    let after = at("\n\nafter") + 1;
    let way = [ab, ab + 1, ab + 2, c, c + 1, d, d + 1, e, e + 2, after];
    assert_eq!(seen, way);
    let mut back = Vec::new();
    for _ in 0..10 {
        ed.key(Key::Left, &mut clip);
        back.push(ed.cursor());
    }
    let mut way_back: Vec<usize> = way[..9].iter().rev().copied().collect();
    way_back.push(at("before") + 6);
    assert_eq!(back, way_back);
    // Home and End: the cell's start and end.
    ed.jump_to(ab + 1);
    ed.key(Key::End, &mut clip);
    assert_eq!(ed.cursor(), ab + 2);
    ed.key(Key::Home, &mut clip);
    assert_eq!(ed.cursor(), ab);
    // Shift selects across cells.
    ed.jump_to(ab + 1);
    ed.key(Key::ShiftRight, &mut clip);
    ed.key(Key::ShiftRight, &mut clip);
    assert_eq!(selected(&ed), "b  | ");
    // Not live: graphemes and lines, pipes included.
    let (mut ed, mut clip) = editor(text);
    ed.jump_to(ab + 2);
    ed.key(Key::Right, &mut clip);
    assert_eq!(ed.cursor(), ab + 3);
    ed.key(Key::Home, &mut clip);
    assert_eq!(ed.cursor(), at("| ab"));
}

/// A table at the text's start or end: Left in its first cell and
/// Right in its last stay there.
#[test]
fn arrows_stay_at_a_live_table_at_the_texts_ends() {
    let text = "| a | b |\n|---|---|";
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(2);
    ed.key(Key::Left, &mut clip);
    assert_eq!(ed.cursor(), 2);
    ed.jump_to(7);
    ed.key(Key::Right, &mut clip);
    assert_eq!(ed.cursor(), 7);
}

/// Tab and Shift+Tab in a live table (step TB4): cell to cell, row to
/// row, Shift+Tab nothing at the first cell, and undo still takes
/// typing in a cell back on its own. Outside a table, and not live,
/// Tab types a tab; Shift+Tab does nothing there. (The table is
/// padded already, so Tab only moves.)
#[test]
fn tabs_move_between_live_table_cells() {
    let text = "| ab  | c   |\n| --- | --- |\n| d   | e   |\n\nafter";
    let at = |s: &str| text.find(s).unwrap();
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(at("ab") + 1);
    let mut seen = Vec::new();
    for _ in 0..3 {
        ed.key(Key::Tab, &mut clip);
        seen.push(ed.cursor());
    }
    assert_eq!(seen, [at("c "), at("d "), at("e ")]);
    for _ in 0..4 {
        ed.key(Key::BackTab, &mut clip);
    }
    assert_eq!(ed.cursor(), at("ab"));
    assert_eq!(ed.text(), text);
    // Typing, a Tab (which pads `xab` narrower), more typing: three
    // undo steps.
    typed(&mut ed, &mut clip, "x");
    ed.key(Key::Tab, &mut clip);
    typed(&mut ed, &mut clip, "y");
    let undo = |ed: &mut super::Editor, clip: &mut crate::ui::clipboard::Clipboard| {
        ed.key(Key::Ctrl('z'), clip);
        ed.text().to_owned()
    };
    assert_eq!(
        undo(&mut ed, &mut clip),
        text.replacen("| ab  |", "| xab |", 1)
    );
    assert_eq!(undo(&mut ed, &mut clip), text.replacen("ab", "xab", 1));
    assert_eq!(undo(&mut ed, &mut clip), text);
    // Outside the table: a tab; Shift+Tab nothing.
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(text.len());
    ed.key(Key::BackTab, &mut clip);
    assert_eq!((ed.text(), ed.cursor()), (text, text.len()));
    ed.key(Key::Tab, &mut clip);
    assert_eq!(ed.text(), format!("{text}\t"));
    // Not live: a tab in the cell.
    let (mut ed, mut clip) = editor(text);
    ed.jump_to(at("ab"));
    ed.key(Key::Tab, &mut clip);
    assert!(ed.text().starts_with("| \tab"));
}

/// As in Obsidian (step TC1): Tab in the last cell adds a row of
/// empty cells, the cursor after the first one's first space so
/// typing reads `| q |`; in a short row's last cell it adds the
/// missing cells first. Each Tab is one undo step with its padding.
#[test]
fn tab_in_the_last_cell_adds_a_row() {
    let text = "| ab  | c   |\n| --- | --- |\n| d   | e   |\n\nafter";
    let end = text.find("\n\nafter").unwrap();
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(text.find("e ").unwrap());
    ed.key(Key::Tab, &mut clip);
    let added = [&text[..end], "\n|     |     |", &text[end..]].concat();
    assert_eq!((ed.text(), ed.cursor()), (added.as_str(), end + 3));
    typed(&mut ed, &mut clip, "q");
    ed.key(Key::Tab, &mut clip);
    typed(&mut ed, &mut clip, "r");
    assert!(ed.text().contains("\n| q   | r"), "{:?}", ed.text());
    for _ in 0..4 {
        ed.key(Key::Ctrl('z'), &mut clip);
    }
    assert_eq!(ed.text(), text);

    // A short row, without its closing pipe: filled, then a new row.
    let text = "| a   | b   |\n| --- | --- |\n| d\n\nafter";
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(text.find('d').unwrap() + 1);
    ed.key(Key::Tab, &mut clip);
    let filled = text.replacen("| d\n", "| d   |     |\n", 1);
    assert_eq!(ed.text(), filled);
    assert_eq!(ed.cursor(), filled.find("| d   | ").unwrap() + 8);
    ed.key(Key::Tab, &mut clip);
    let added = filled.replacen("|     |\n", "|     |\n|     |     |\n", 1);
    assert_eq!(ed.text(), added);
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), filled);
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), text);
}

/// Leaving a table by a move pads it (step TP3), its own undo step,
/// the cursor where the move put it; moves inside, Shift+arrows out,
/// and undo do not pad. A click out pads too; a click in does not.
#[test]
fn leaving_a_table_pads_it() {
    use crate::screens::shell::keys::MouseEvent;
    let text = "|a|bb|\n|-|-|\n|c|d|\n\nafter";
    let padded = "| a   | bb  |\n| --- | --- |\n| c   | d   |\n\nafter";
    let blank = |t: &str| t.find("\n\nafter").unwrap() + 1;
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(1);
    keys(&mut ed, &mut clip, [Key::Right, Key::Right, Key::Down]);
    assert_eq!(ed.text(), text, "moves inside: as written");
    ed.key(Key::Down, &mut clip);
    assert_eq!((ed.text(), ed.cursor()), (padded, blank(padded)));
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), text, "undo: as written, and not padded again");

    // Selecting out of the table: as written.
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(text.find('c').unwrap());
    ed.key(Key::ShiftDown, &mut clip);
    assert_eq!((ed.text(), ed.cursor()), (text, blank(text)));

    // A click: in the table nothing, out of it padded.
    let (mut ed, _) = editor(text);
    ed.set_live(true);
    let now = std::time::Instant::now();
    ed.mouse(MouseEvent::Press, Some(1), now);
    ed.mouse(MouseEvent::Press, Some(text.find('d').unwrap()), now);
    assert_eq!(ed.text(), text);
    ed.mouse(MouseEvent::Press, Some(text.len()), now);
    assert_eq!((ed.text(), ed.cursor()), (padded, padded.len()));
}

/// Backspace in an empty body row deletes it (step TD1), the cursor at
/// the end of the row above, one undo step; in a row with text, or
/// not live, it deletes one character as always.
#[test]
fn backspace_deletes_an_empty_row() {
    let text = "| ab  | c   |\n| --- | --- |\n| d   | e   |\n|     |     |\n\nafter";
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    let empty = text.rfind("|     |").unwrap() + 2;
    ed.jump_to(empty);
    ed.key(Key::Backspace, &mut clip);
    let gone = text.replacen("\n|     |     |", "", 1);
    assert_eq!(
        (ed.text(), ed.cursor()),
        (gone.as_str(), text.find("e ").unwrap() + 1)
    );
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), text);
    // A row with text: one character.
    ed.jump_to(text.find("e ").unwrap() + 1);
    ed.key(Key::Backspace, &mut clip);
    assert_eq!(ed.text(), text.replacen("| e ", "|  ", 1));
    // Not live: one character.
    let (mut ed, mut clip) = editor(text);
    ed.jump_to(empty);
    ed.key(Key::Backspace, &mut clip);
    assert_eq!(ed.text().len(), text.len() - 1);
}

/// Clicks and drags in a live table land in a cell (step TD2): on a
/// row's first pipe (where a click on the border row above lands), at
/// the nearest cell; on the `|---|` line, at the next cell.
#[test]
fn clicks_land_in_cells() {
    use crate::screens::shell::keys::MouseEvent;
    let text = "| ab  | c   |\n| --- | --- |\n| d   | e   |\n\nafter";
    let at = |s: &str| text.find(s).unwrap();
    let (mut ed, _) = editor(text);
    ed.set_live(true);
    let now = std::time::Instant::now();
    ed.mouse(MouseEvent::Press, Some(at("| d")), now);
    assert_eq!(ed.cursor(), at("d "));
    ed.mouse(MouseEvent::Press, Some(at("| ---")), now);
    assert_eq!(ed.cursor(), at("d "));
    ed.mouse(MouseEvent::Press, Some(at("ab")), now);
    ed.mouse(MouseEvent::Drag, Some(at("| d")), now);
    assert_eq!(
        (ed.selection(), ed.cursor()),
        (Some(at("ab")..at("d ")), at("d "))
    );
    assert_eq!(ed.text(), text);
}

/// Double and triple clicks in a live table select inside the cell
/// the click lands in: the word, or the cell's text; never a pipe or
/// the padding, so the table stays boxed. A double click on a border
/// row lands on the line below, as a single click does. Outside the
/// table, words and lines as before.
#[test]
fn double_and_triple_clicks_stay_in_cells() {
    use crate::screens::editor::tests::selected;
    use crate::screens::shell::keys::MouseEvent;
    let text = "| ab cd | x   |\n| ----- | --- |\n| e     | f   |\n\nafter";
    let at = |s: &str| text.find(s).unwrap();
    let (mut ed, _) = editor(text);
    ed.set_live(true);
    let t0 = std::time::Instant::now();
    let mut t = 0;
    let mut clicks = |ed: &mut crate::screens::editor::Editor, place: usize, n: u64| {
        t += 5_000;
        for i in 0..n {
            let now = t0 + std::time::Duration::from_millis(t + i);
            ed.mouse(MouseEvent::Press, Some(place), now);
        }
    };
    let in_cells = |ed: &crate::screens::editor::Editor| {
        // In the cell's text, not its padding (drawn as written).
        let cursor = ed.cursor();
        let cells = ed.cells_at(cursor).unwrap();
        cells
            .cell_at(cursor)
            .is_some_and(|cell| cell.start <= cursor && cursor <= cell.end)
    };
    for (place, n, want) in [
        (at("| e"), 2, "e"),
        (at("| ---"), 2, "e"),
        (at("cd"), 2, "cd"),
        (at("x") + 2, 2, "x"),
        (at("| x") + 1, 2, "x"),
        (at("ab"), 3, "ab cd"),
        (at("| e"), 3, "e"),
    ] {
        clicks(&mut ed, place, n);
        assert_eq!(selected(&ed), want, "{n} clicks at {place}");
        assert!(in_cells(&ed), "{n} clicks at {place}");
    }
    clicks(&mut ed, at("after") + 1, 2);
    assert_eq!(selected(&ed), "after");
    clicks(&mut ed, at("after") + 1, 3);
    assert_eq!(selected(&ed), "after");
    assert_eq!(ed.text(), text);
}

/// Tab pads the table (step TP2): pipes lined up, the cursor in the
/// cell Tab went to; one Ctrl+Z gives the table back as written.
/// Not live: Tab types a tab, nothing is padded.
#[test]
fn tab_pads_the_table() {
    let text = "|a|bb|\n|-|-|\n|c|d|\n";
    let padded = "| a   | bb  |\n| --- | --- |\n| c   | d   |\n";
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(1);
    ed.key(Key::Tab, &mut clip);
    assert_eq!(
        (ed.text(), ed.cursor()),
        (padded, padded.find("bb").unwrap())
    );
    ed.key(Key::Ctrl('z'), &mut clip);
    assert_eq!(ed.text(), text);
    let (mut ed, mut clip) = editor(text);
    ed.jump_to(1);
    ed.key(Key::Tab, &mut clip);
    assert_eq!(ed.text(), "|\ta|bb|\n|-|-|\n|c|d|\n");
}

/// Up and Down in a live table (step TB5): the same column's cell a row
/// away (a short row's last cell when it has no such column), the
/// offset kept across a short cell; out of the first and last
/// rows by line, with that offset as the goal column; entering from a
/// line around, or by a page, at the nearest cell, never on a pipe.
/// Shift selects. Not live: by line, as always.
#[test]
fn up_and_down_move_through_live_table_rows() {
    let text = "before\n| ab | cde |\n|---|---|\n| f | g |\n| hij |\n\nafter";
    let at = |s: &str| text.find(s).unwrap();
    let (c, f, g, h) = (at("cde"), at("f |"), at("g |"), at("hij"));
    let (mut ed, mut clip) = editor(text);
    ed.set_live(true);
    ed.jump_to(c + 2);
    let mut seen = Vec::new();
    for key in [Key::Down, Key::Down, Key::Up, Key::Up, Key::Up] {
        ed.key(key, &mut clip);
        seen.push(ed.cursor());
    }
    // The short row's only cell is column 0, so Up from it goes to
    // `f`, then `ab`; the offset 2 is kept throughout.
    assert_eq!(seen, [g + 1, h + 2, f + 1, at("ab") + 2, 2]);
    // Leaving padded the table, its short row filled (step TP3): the
    // rest runs on the padded text.
    let text = "before\n| ab  | cde |\n| --- | --- |\n| f   | g   |\n| hij |     |\n\nafter";
    assert_eq!(ed.text(), text);
    let at = |s: &str| text.find(s).unwrap();
    let (f, h) = (at("f "), at("hij"));
    // Entering from above at column 0: the first cell, not the pipe.
    ed.jump_to(0);
    ed.key(Key::Down, &mut clip);
    assert_eq!(ed.cursor(), at("ab"));
    // Out of the last row, and back in from below.
    ed.jump_to(h + 1);
    ed.key(Key::Down, &mut clip);
    assert_eq!(ed.cursor(), at("\n\nafter") + 1);
    // Down and back up: the line's goal column brings it back.
    ed.key(Key::Down, &mut clip);
    ed.key(Key::Up, &mut clip);
    ed.key(Key::Up, &mut clip);
    assert_eq!(ed.cursor(), h + 1);
    // From below at column 0: on a pipe, so on to the nearest cell.
    ed.jump_to(at("after"));
    ed.key(Key::Up, &mut clip);
    ed.key(Key::Up, &mut clip);
    assert_eq!(ed.cursor(), h);
    // Shift selects across rows.
    ed.jump_to(at("ab"));
    ed.key(Key::ShiftDown, &mut clip);
    assert_eq!(selected(&ed), &text[at("ab")..f]);
    // A page landing in the table: in a cell.
    ed.set_page(2);
    ed.jump_to(0);
    ed.key(Key::PageDown, &mut clip);
    assert!(ed.cursor() == f, "{}", ed.cursor());
    // Not live: the line's start, a pipe.
    let (mut ed, mut clip) = editor(text);
    ed.key(Key::Down, &mut clip);
    assert_eq!(ed.cursor(), at("| ab"));
}
