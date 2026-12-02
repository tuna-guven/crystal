//! Measuring the editor's text as live mode draws it: where a line ends,
//! how far a table cell reaches (steps TB1 to TB6), and the columns a
//! range takes.

use std::ops::Range;

use super::*;
use crate::ui::grid::display_width;

/// Where the line starting at `start` ends: its line break (`\r\n`'s
/// `\r`) or the text's end.
pub fn line_end(text: &str, start: usize) -> usize {
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    if text[..end].ends_with('\r') {
        end - 1
    } else {
        end
    }
}

/// How far the cursor still counts as in a table cell whose text (without
/// the spaces around it) is `cell` (steps TB1 to TB6): up to the spaces
/// after the text, so a space typed at a cell's end leaves the cursor in
/// the cell, drawn right after its text, and the table boxed.
pub fn cell_reach(text: &str, cell: &Range<usize>) -> usize {
    let after = text.get(cell.end..).unwrap_or("");
    cell.end + after.bytes().take_while(|&b| b == b' ').count()
}

/// The columns `range` takes as `runs` draw it on one line: hidden bytes
/// none, a fixed string its own width.
pub fn drawn_width(text: &str, runs: &[Run], range: &Range<usize>) -> usize {
    let first = runs.partition_point(|run| run.range.end <= range.start);
    runs[first..]
        .iter()
        .take_while(|run| run.range.start < range.end)
        .map(|run| match run.show {
            Show::Text => {
                let part = run.range.start.max(range.start)..run.range.end.min(range.end);
                display_width(&text[part])
            }
            Show::Hidden => 0,
            show if run.range.start >= range.start => show.columns().unwrap_or(0),
            _ => 0,
        })
        .sum()
}
