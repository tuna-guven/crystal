//! What an edit may do to a table in live mode (decision 0086, steps
//! TF2 to TF6), where the pipes are hidden and a key could break a table
//! without it showing. Pure: the text, the range an edit replaces and
//! what it inserts in, a verdict out; the editor asks before every edit
//! a key makes (`Editor::replace_selection`), never for its own (Tab's
//! new cells and rows, padding, deleting an empty row).
//!
//! An edit is allowed when it touches no table; when it covers a whole
//! table (Ctrl+A and typing, say), which then goes; when it deletes whole
//! body rows; and when, made inside one table, it keeps the table's
//! shape: every line keeps its count of unescaped pipes, and the table
//! still parses as one table of as many rows. Text typed into a short
//! row's missing last cell (a row written without its closing pipe)
//! fills it, as Tab's cells do: that is no change of shape. Anything else is refused, with a
//! notice saying why; the editor changes nothing then. A line break never
//! goes into a table's line, and line breaks alone added right after a
//! table's last line or right before its first are outside it. Lines
//! typed under a table, with no blank line between, are rows of it as
//! Markdown reads them: that is not this check's to stop.
//!
//! An edit on lines with no `|` costs a scan of those lines; one on a
//! table's lines reads the editor's kept parse of the note (as
//! `Cells::around_in` does, step PT4) and parses the table twice, before
//! and after. A copy of the table's text, edited,
//! is wiped when dropped.

use std::ops::Range;
use std::rc::Rc;

use pulldown_cmark::{Event, Tag};
use zeroize::Zeroizing;

#[cfg(test)]
use super::super::live;
use super::super::live::{Parsed, line_end};

/// A selection over parts of cells, rows or the table's edge.
pub const CROSSES: &str =
    "Not changed: the selection crosses table cells. Select whole rows or the whole table.";
/// A line break into a table's line (a paste of several lines).
pub const ONE_LINE: &str = "Not changed: a table cell holds one line.";
/// Any other edit that would change the table's shape.
pub const BREAKS: &str = "Not changed: it would break the table.";

/// One table, as the checks need it: its first line's start, its last
/// line's end (before the line break), and each body row's line, start
/// to end (before the line break).
struct Span {
    start: usize,
    end: usize,
    body: Vec<Range<usize>>,
}

/// The note's tables, from `parsed`, `text`'s parse (as the view boxes
/// them).
fn spans(text: &str, parsed: &Parsed) -> Vec<Span> {
    let layout = &parsed.layout;
    let line_start = |i: usize| layout.lines.get(i).map_or(text.len(), |l| l.markup.start);
    layout
        .tables
        .iter()
        .filter_map(|table| {
            let start = line_start(table.lines.start);
            let end = line_end(text, line_start(table.lines.end.checked_sub(1)?));
            // `rows` holds the header first; the body after it.
            let body = table
                .rows
                .iter()
                .skip(1)
                .map(|&(line, _)| {
                    let start = line_start(line);
                    start..line_end(text, start)
                })
                .collect();
            Some(Span { start, end, body })
        })
        .collect()
}

/// Whether replacing `range` of `text` with `insert` keeps every table
/// whole (see the module comment); `Err` holds the notice to show. A
/// range past the text or not on char boundaries is refused.
#[cfg(test)]
pub fn check(text: &str, range: Range<usize>, insert: &str) -> Result<(), &'static str> {
    check_in(text, range, insert, || Rc::new(live::parse(text, true)))
}

/// `check`, with `parse` giving `text`'s parse, asked for only when the
/// lines the edit touches hold a `|`.
pub fn check_in(
    text: &str,
    range: Range<usize>,
    insert: &str,
    parse: impl FnOnce() -> Rc<Parsed>,
) -> Result<(), &'static str> {
    if range.start > range.end
        || !text.is_char_boundary(range.start)
        || !text.is_char_boundary(range.end)
    {
        return Err(BREAKS);
    }
    // The lines the edit touches: without a `|`, no table is there.
    let first = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let last = text[..range.end].rfind('\n').map_or(0, |i| i + 1);
    if !text[first..line_end(text, last)].contains('|') {
        return Ok(());
    }
    for table in spans(text, &parse()) {
        if range.end < table.start || range.start > table.end {
            continue;
        }
        // The whole table: it goes, whatever replaces it.
        if range.start <= table.start && range.end >= table.end {
            continue;
        }
        // Only line breaks added at its edge: lines outside it (text
        // after them would be a row, as Markdown continues a table).
        let breaks = !insert.is_empty() && insert.chars().all(|c| matches!(c, '\n' | '\r'));
        let at_edge = range.start == table.end || range.end == table.start;
        if range.is_empty() && breaks && at_edge {
            continue;
        }
        if insert.is_empty() && whole_rows(text, &table, &range) {
            continue;
        }
        if range.start < table.start || range.end > table.end {
            return Err(CROSSES);
        }
        if insert.contains(['\n', '\r']) {
            return Err(ONE_LINE);
        }
        if !keeps_shape(text, &table, &range, insert) {
            // A selection over a pipe or a line break, not one of them
            // deleted alone (Backspace or Delete on it).
            let taken = &text[range];
            let crosses = taken.chars().nth(1).is_some() && taken.contains(['|', '\n']);
            return Err(if crosses { CROSSES } else { BREAKS });
        }
    }
    Ok(())
}

/// Whether `range` is whole body rows of `table`: from a row's line
/// start to a later row's line start, or to the table's end (and its line
/// break, if any); or from the line break before a row to the table's
/// end. The header and the `|---|` line are never in it.
fn whole_rows(text: &str, table: &Span, range: &Range<usize>) -> bool {
    let after = if text[table.end..].starts_with("\r\n") {
        2
    } else {
        usize::from(text[table.end..].starts_with('\n'))
    };
    let to_end = |end: usize| (table.end..=table.end + after).contains(&end);
    table.body.iter().enumerate().any(|(i, row)| {
        let break_before = row
            .start
            .checked_sub(1)
            .map(|b| b - usize::from(text[..b].ends_with('\r')));
        let from_start = range.start == row.start
            && (to_end(range.end) || table.body[i + 1..].iter().any(|r| r.start == range.end));
        let from_break = Some(range.start) == break_before && range.end == table.end;
        from_start || from_break
    })
}

/// Whether `table` keeps its shape with `range` (inside it) replaced by
/// `insert`: the same lines, each with as many unescaped pipes, and as
/// many rows when parsed alone. A table indented four spaces or more (in
/// a nested list) is no table alone, before or after: its pipes guard it.
fn keeps_shape(text: &str, table: &Span, range: &Range<usize>, insert: &str) -> bool {
    let before = &text[table.start..table.end];
    let (from, to) = (range.start - table.start, range.end - table.start);
    let mut after = Zeroizing::new(String::with_capacity(
        before.len() - (to - from) + insert.len(),
    ));
    after.push_str(&before[..from]);
    after.push_str(insert);
    after.push_str(&before[to..]);
    let lines = |s: &str| s.split('\n').map(pipes).collect::<Vec<_>>();
    lines(before) == lines(&after) && rows(before) == rows(&after)
}

/// A line's pipes not after a `\` (GitHub's escaped pipe; pulldown-cmark
/// takes `\\|` as escaped too).
fn pipes(line: &str) -> usize {
    let bytes = line.as_bytes();
    (0..bytes.len())
        .filter(|&i| bytes[i] == b'|' && (i == 0 || bytes[i - 1] != b'\\'))
        .count()
}

/// The rows of the only table in `s`, header included; `None` unless
/// it parses as exactly one table.
fn rows(s: &str) -> Option<usize> {
    let (mut tables, mut rows) = (0, 0);
    for (event, _) in crate::md::events(s) {
        match event {
            Event::Start(Tag::Table(_)) => tables += 1,
            Event::Start(Tag::TableHead | Tag::TableRow) => rows += 1,
            _ => {}
        }
    }
    (tables == 1).then_some(rows)
}

/// `insert` with each `|` that is not after a `\` written `\|`, GitHub's
/// escaped pipe, shown as `|`; `before` is the character before where it
/// goes. `None` when there is nothing to escape. Sized first, so the
/// copy of what may be pasted note text never grows, and wiped when
/// dropped.
pub fn escape_pipes(insert: &str, before: Option<char>) -> Option<Zeroizing<String>> {
    let escaped = |previous: Option<char>, c: char| c == '|' && previous != Some('\\');
    let mut previous = before;
    let mut count = 0;
    for c in insert.chars() {
        count += usize::from(escaped(previous, c));
        previous = Some(c);
    }
    if count == 0 {
        return None;
    }
    let mut out = Zeroizing::new(String::with_capacity(insert.len() + count));
    let mut previous = before;
    for c in insert.chars() {
        if escaped(previous, c) {
            out.push('\\');
        }
        out.push(c);
        previous = Some(c);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const TABLE: &str = "before\n\n| ab | cd |\n| --- | --- |\n| ef | gh |\n| ij | kl |\n\nafter";

    fn at(s: &str) -> usize {
        TABLE.find(s).unwrap()
    }

    #[test]
    fn edits_inside_one_cell_and_away_from_tables_pass() {
        // Typing, deleting and replacing inside a cell's text.
        assert_eq!(check(TABLE, at("ab") + 1..at("ab") + 1, "x"), Ok(()));
        assert_eq!(check(TABLE, at("ab")..at("ab") + 2, ""), Ok(()));
        assert_eq!(check(TABLE, at("cd")..at("cd") + 1, "zz"), Ok(()));
        assert_eq!(check(TABLE, at("ef |")..at("ef |") + 1, "\\|"), Ok(()));
        // Padding spaces may go: the pipes stay.
        assert_eq!(check(TABLE, at("ab") - 1..at("ab"), ""), Ok(()));
        // Text and line breaks elsewhere.
        assert_eq!(check(TABLE, 0..3, "x\ny"), Ok(()));
        assert_eq!(check(TABLE, TABLE.len()..TABLE.len(), "\n|"), Ok(()));
        // A line break right after the last line or before the first.
        let end = at("| ij | kl |") + "| ij | kl |".len();
        assert_eq!(check(TABLE, end..end, "\n"), Ok(()));
        // Text after the line break would be a row: refused.
        assert_eq!(check(TABLE, end..end, "\na"), Err(ONE_LINE));
        assert_eq!(check(TABLE, at("| ab")..at("| ab"), "\n"), Ok(()));
    }

    #[test]
    fn edits_that_would_break_the_table_are_refused() {
        let cases = [
            // A pipe, typed or pasted, unescaped.
            (at("ab") + 1..at("ab") + 1, "|", BREAKS),
            (at("ef |")..at("ef |"), "x|y", BREAKS),
            // A backslash before a closing pipe escapes it.
            (at("ab") + 3..at("ab") + 3, "\\", BREAKS),
            // Backspace on a pipe, Delete on one.
            (at("| cd")..at("| cd") + 1, "", BREAKS),
            // A line break into a cell: Enter, a paste.
            (at("ab") + 1..at("ab") + 1, "\n", ONE_LINE),
            (at("gh")..at("gh"), "a\nb", ONE_LINE),
            // A selection over two cells, over two rows, out of the table.
            (at("ab") + 1..at("cd") + 1, "", CROSSES),
            (at("ef |")..at("kl"), "z", CROSSES),
            (at("before") + 2..at("cd"), "", CROSSES),
            (at("kl")..TABLE.len(), "", CROSSES),
            // The header or the `|---|` line, whole.
            (at("| ab")..at("| ---"), "", CROSSES),
            // Text before the first pipe: a list, not a table.
            (at("| ab")..at("| ab"), "- ", BREAKS),
        ];
        for (range, insert, notice) in cases {
            assert_eq!(
                check(TABLE, range.clone(), insert),
                Err(notice),
                "{range:?} {insert:?}"
            );
        }
    }

    #[test]
    fn whole_rows_and_whole_tables_may_go() {
        let row = |s: &str| at(s);
        let ef = row("| ef");
        let ij = row("| ij");
        let end = ij + "| ij | kl |".len();
        // A row with its line break, both rows, the last row with or
        // without its line break, or with the break before it.
        for range in [
            ef..ij,
            ef..end,
            ef..end + 1,
            ij..end,
            ij - 1..end,
            ef - 1..end,
        ] {
            assert_eq!(check(TABLE, range.clone(), ""), Ok(()), "{range:?}");
        }
        // Not replaced by text, and not the header's row.
        assert_eq!(check(TABLE, ef..ij, "x"), Err(CROSSES));
        assert_eq!(check(TABLE, row("| ab")..row("| ---"), ""), Err(CROSSES));
        // The whole table, or more: deleted or replaced.
        assert_eq!(check(TABLE, row("| ab")..end, ""), Ok(()));
        assert_eq!(check(TABLE, 0..TABLE.len(), "z"), Ok(()));
    }

    #[test]
    fn tables_in_quotes_and_crlf_lines() {
        let quoted = "> | a | b |\n> | --- | --- |\n> | c | d |";
        let c = quoted.find('c').unwrap();
        assert_eq!(check(quoted, c..c + 1, "x"), Ok(()));
        assert_eq!(check(quoted, c..c, "|"), Err(BREAKS));
        let crlf = "| a | b |\r\n| --- | --- |\r\n| c | d |\r\n| e | f |\r\n";
        let (c, e) = (crlf.find("| c").unwrap(), crlf.find("| e").unwrap());
        assert_eq!(check(crlf, c..e, ""), Ok(()));
        assert_eq!(check(crlf, c - 2..crlf.len() - 2, ""), Ok(()));
        assert_eq!(check(crlf, c + 2..c + 2, "\r\n"), Err(ONE_LINE));
    }

    /// A table in a nested list, four spaces in: typing in its cells is
    /// allowed, a pipe or a line break is not.
    #[test]
    fn indented_tables_are_guarded_by_their_pipes() {
        let nested = "- a\n  - b\n\n    | x | y |\n    | --- | --- |\n    | 1 | 2 |";
        let one = nested.find('1').unwrap();
        assert_eq!(check(nested, one..one, "z"), Ok(()));
        assert_eq!(check(nested, one..one + 1, ""), Ok(()));
        assert_eq!(check(nested, one..one, "|"), Err(BREAKS));
        assert_eq!(check(nested, one..one, "\n"), Err(ONE_LINE));
    }

    #[test]
    fn pipes_are_escaped_unless_already() {
        let escaped = |s: &str, before| escape_pipes(s, before).map(|e| e.to_string());
        assert_eq!(escaped("a|b", None).as_deref(), Some("a\\|b"));
        assert_eq!(escaped("||", Some('x')).as_deref(), Some("\\|\\|"));
        assert_eq!(escaped("|", Some('\\')), None);
        assert_eq!(escaped("a\\|b", None), None);
        assert_eq!(escaped("plain", None), None);
        // Sized exactly: never grown.
        let out = escape_pipes("a|b|c", None).unwrap();
        assert_eq!((out.len(), out.capacity()), (7, 7));
    }

    /// Each table's rows and each row's cells, as the view boxes them.
    fn tables_of(text: &str) -> Vec<Vec<usize>> {
        live::parse(text, true)
            .layout
            .tables
            .iter()
            .map(|t| t.rows.iter().map(|(_, cells)| cells.len()).collect())
            .collect()
    }

    proptest! {
        /// Any edit on or beside a table: one the check allows that is not
        /// a whole table's or whole rows' deletion leaves every table with
        /// as many rows and cells per row, as the view's own parse counts
        /// them; one on lines without a `|` is always allowed.
        #[test]
        fn allowed_edits_keep_every_table(
            from in 0..TABLE.len(),
            len in 0..12usize,
            insert in "[a |\\\\\n>#-]{0,4}",
        ) {
            // From two bytes before the table to two after its end.
            let span = &spans(TABLE, &live::parse(TABLE, true))[0];
            let mut start = span.start - 2 + from % (span.end - span.start + 5);
            while !TABLE.is_char_boundary(start) {
                start -= 1;
            }
            let end = (start + len).min(TABLE.len());
            let range = start..end;
            let mut after = TABLE[..start].to_owned();
            after.push_str(&insert);
            after.push_str(&TABLE[end..]);
            let lines = |r: &Range<usize>| {
                let first = TABLE[..r.start].rfind('\n').map_or(0, |i| i + 1);
                let last = TABLE[r.end..].find('\n').map_or(TABLE.len(), |i| r.end + i);
                TABLE[first..last].to_owned()
            };
            if !lines(&range).contains('|') {
                prop_assert_eq!(check(TABLE, range.clone(), &insert), Ok(()));
            }
            let whole = start <= span.start && end >= span.end;
            // Edits away from the table: lines typed under it join it, as
            // Markdown reads them; not this check's.
            if end < span.start || start > span.end {
                return Ok(());
            }
            if check(TABLE, range.clone(), &insert).is_ok() && !whole && !insert.is_empty() {
                prop_assert_eq!(tables_of(&after), tables_of(TABLE), "{:?}", after);
            }
            if check(TABLE, range.clone(), &insert).is_ok() && insert.is_empty() && !whole {
                // Deleting: the table stays, with its header, maybe fewer rows.
                let got = tables_of(&after);
                prop_assert_eq!(got.len(), 1, "{:?}", after);
                prop_assert!(!got[0].is_empty() && got[0].len() <= 3);
                prop_assert!(got[0].iter().all(|&cells| cells == 2), "{:?}", after);
            }
        }
    }
}
