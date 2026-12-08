//! Where the editor's cursor and selection go (its own file since step
//! RF6): the moves of the keys and the mouse, by grapheme, word, line and
//! page, and the snapping that keeps the cursor on a grapheme boundary.
//!
//! The rule all of it keeps: the cursor and the selection's anchor are
//! always on a grapheme boundary of the text (`snap` after any edit), so
//! no edit splits a character and the view always has a cell to draw the
//! cursor in. A `\r\n` is one grapheme: the cursor stops before it,
//! never between its bytes. Up and Down keep a goal column in graphemes
//! (`goal`), dropped by any other move.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::Editor;
use super::buffer::EditError;
use super::cells::{Cells, Step, Tab};
use super::repad::repad_in;
use super::view::LIVE_MAX;

impl Editor {
    /// Puts the cursor at `at` with nothing selected. After an edit, `at`
    /// can be inside a grapheme (a letter typed before a combining accent
    /// joins it); the cursor then goes to that grapheme's end.
    pub(super) fn collapse(&mut self, at: usize) {
        self.cursor = self.snap(at);
        self.anchor = None;
        self.goal = None;
    }

    /// `at` if it is on a grapheme boundary, else the end of the grapheme
    /// it is inside.
    pub(super) fn snap(&self, at: usize) -> usize {
        if at == 0 {
            0
        } else {
            let start = self.buffer.prev_grapheme(at);
            self.buffer.next_grapheme(start).max(at)
        }
    }

    /// Moves the cursor; with Shift the selection grows from where it
    /// started, without it the selection is dropped.
    pub(super) fn move_to(&mut self, at: usize, select: bool) {
        if select {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = at;
        self.goal = None;
    }

    /// Puts the cursor at `at` (on a grapheme's start), the selection
    /// dropped: where a link followed in live mode leads (step LF3).
    pub fn jump_to(&mut self, at: usize) {
        let at = self.snap(at.min(self.text().len()));
        self.move_to(at, false);
    }

    /// Selects `range`, the cursor at its end; an empty one only moves
    /// the cursor.
    pub(super) fn select(&mut self, range: Range<usize>) {
        let (start, end) = (self.snap(range.start), self.snap(range.end));
        self.move_to(start, false);
        if end > start {
            self.move_to(end, true);
        }
    }

    /// The word around `at` in its line, by Unicode word boundaries (a
    /// run of spaces or one punctuation mark counts as a word too); empty
    /// at the line's end.
    pub(super) fn word_at(&self, at: usize) -> Range<usize> {
        let (start, end) = (self.line_start(at), self.line_end(at));
        self.text()
            .get(start..end)
            .unwrap_or("")
            .split_word_bound_indices()
            .map(|(i, word)| start + i..start + i + word.len())
            .find(|word| word.contains(&at))
            .unwrap_or(at..at)
    }

    /// The line around `at`, with its line break if it has one.
    pub(super) fn line_at(&self, at: usize) -> Range<usize> {
        let end = self.line_end(at);
        let end = if end < self.text().len() {
            self.buffer.next_grapheme(end)
        } else {
            end
        };
        self.line_start(at)..end
    }

    pub(super) fn line_start(&self, at: usize) -> usize {
        self.text()
            .get(..at)
            .and_then(|head| head.rfind('\n'))
            .map_or(0, |i| i + 1)
    }

    /// Where the line's break is: its `\n`, or the `\r` of a `\r\n` (one
    /// grapheme, which the cursor never splits); or the end of the text.
    pub(super) fn line_end(&self, at: usize) -> usize {
        let text = self.text();
        match text.get(at..).and_then(|tail| tail.find('\n')) {
            Some(i) if text[..at + i].ends_with('\r') && i > 0 => at + i - 1,
            Some(i) => at + i,
            None => text.len(),
        }
    }

    /// The table whose lines hold `at`, in live mode (step TB3), as the
    /// view boxes it: none above `LIVE_MAX`, where the view draws the
    /// text as written. From the kept parse (step PT6): moving through a
    /// table parses nothing.
    pub(super) fn cells_at(&self, at: usize) -> Option<Cells> {
        if !self.live || self.text().len() > LIVE_MAX {
            return None;
        }
        Cells::around_in(self.text(), at, || self.parsed_any())
    }

    /// Left and Right: one grapheme; in a table in live mode, through its
    /// cells' text (`Cells::step`), never onto a hidden pipe or the padding.
    /// Out of the table's first or last cell, the line above's end or the
    /// line below's start; at the text's start or end, it stays.
    pub(super) fn horizontal(&mut self, forward: bool, select: bool) {
        let grapheme = |ed: &Self, at: usize| {
            if forward {
                ed.buffer.next_grapheme(at)
            } else {
                ed.buffer.prev_grapheme(at)
            }
        };
        let at = match self.cells_at(self.cursor) {
            None => grapheme(self, self.cursor),
            Some(cells) => match cells.step(self.cursor, forward) {
                Step::Grapheme => grapheme(self, self.cursor),
                Step::To(at) => self.snap(at),
                Step::Leave if forward && cells.end < self.text().len() => {
                    grapheme(self, cells.end)
                }
                Step::Leave if !forward && cells.start > 0 => grapheme(self, cells.start),
                Step::Leave => self.cursor,
            },
        };
        // Entering a table from the line above or below lands on its
        // first or last hidden pipe.
        let at = self.in_cell(at, forward);
        self.move_to(at, select);
    }

    /// `at`, unless in live mode it is on a table's hidden pipe, padding
    /// or `|---|` line (steps TB3 to TB6): then the nearest cell's text on
    /// its line (`Cells::nearest`), else the nearest cell `forward` or
    /// back (`Cells::cell_toward`). Every move ends here, so no key leaves
    /// the cursor where the box hides it, wherever it started.
    fn in_cell(&self, at: usize, forward: bool) -> usize {
        match self.cells_at(at) {
            Some(cells) if cells.cell_at(at).is_none() => cells
                .nearest(self.text(), at)
                .or_else(|| cells.cell_toward(at, forward))
                .map_or(at, |to| self.snap(to)),
            _ => at,
        }
    }

    /// Tab and Shift+Tab in a table in live mode (step TB4): to the next
    /// or the previous cell's start (`Cells::tab`), the selection dropped;
    /// before the first cell nothing happens (from a pipe or the padding,
    /// the cursor goes into the nearest cell), so a table never gets a tab
    /// character from them. Tab's missing cells or new row (step TC1) go
    /// in, then the cursor into the first new cell; then the table is
    /// padded (step TP2). All of it is one undo step. If the edit fails,
    /// nothing changes and the cursor stays (a full note cannot get here:
    /// live mode ends at `LIVE_MAX`, far below the size limit).
    pub(super) fn tab_cell(&mut self, cells: &Cells, forward: bool) {
        match cells.tab(self.text(), self.cursor, forward) {
            Some(Tab::To(at)) => {
                let at = self.snap(at);
                self.move_to(at, false);
            }
            Some(Tab::Add { at, text, cursor }) => {
                if !self.add_cells(at, &text, cursor) {
                    return;
                }
            }
            // From a pipe or the padding with no cell that way: to the
            // nearest cell, as every move ends (step TD2's property test).
            None => {
                let at = self.in_cell(self.cursor, forward);
                self.move_to(at, false);
                return;
            }
        }
        self.pad_table(self.cursor);
        self.buffer.commit();
    }

    /// Enter in a table in live mode (step TF3, decision 0086): a move to
    /// the cell below (`Cells::enter`), never a line break in a row; in
    /// the last row a new row first, then the cursor into it, the table
    /// padded, all one undo step, as Tab's new row. The selection is
    /// dropped. Outside a cell nothing happens.
    pub(super) fn enter_cell(&mut self, cells: &Cells) {
        self.buffer.commit();
        match cells.enter(self.text(), self.cursor) {
            Some(Tab::To(at)) => {
                let at = self.snap(at);
                self.move_to(at, false);
                return;
            }
            Some(Tab::Add { at, text, cursor }) => {
                if !self.add_cells(at, &text, cursor) {
                    return;
                }
            }
            None => return,
        }
        self.pad_table(self.cursor);
        self.buffer.commit();
    }

    /// Inserts Tab's or Enter's new cells or row, `text` (pipes, spaces,
    /// a line break and a copy of the line's lead) at `at`, and puts the
    /// cursor at `cursor` in the edited text; false, nothing changed, if
    /// the note is full. Straight into the buffer: these are the edits
    /// that change a table's shape on purpose, which `guard` refuses for
    /// typed keys.
    fn add_cells(&mut self, at: usize, text: &str, cursor: usize) -> bool {
        match self.buffer.replace(at..at, text) {
            Ok(()) => {
                self.dirty = true;
                self.collapse(cursor);
                true
            }
            Err(EditError::Full) => {
                self.notice = Some(super::FULL);
                false
            }
            Err(EditError::NotABoundary) => false,
        }
    }

    /// Pads the live table whose lines hold `at` (`repad`, steps TP1 to
    /// TP3), the cursor kept at its offset in its cell or where it was
    /// around the table; not committed, so the caller decides the undo
    /// step. Nothing happens for a table refused or already padded, or if
    /// the padding would overfill the note.
    pub(super) fn pad_table(&mut self, at: usize) {
        if !self.live || self.text().len() > LIVE_MAX {
            return;
        }
        let Some(pad) = repad_in(self.text(), at, &self.parsed_any()) else {
            return;
        };
        let cursor = pad.map(self.cursor);
        if self.buffer.replace(pad.range.clone(), &pad.text).is_ok() {
            self.dirty = true;
            self.collapse(cursor);
        }
    }

    /// The live table the cursor is in, by its first line's start: noted
    /// before a move, to pad it if the move leaves it (step TP3).
    pub(super) fn table_here(&self) -> Option<usize> {
        self.cells_at(self.cursor).map(|cells| cells.start)
    }

    /// After a move from the table starting at `before` (`table_here`):
    /// if the cursor is out of it and selects nothing, the table is
    /// padded, its own undo step, the goal column kept. Only moves call
    /// this, never undo, so Ctrl+Z can always go back past a padding.
    pub(super) fn pad_left(&mut self, before: Option<usize>) {
        let Some(start) = before else {
            return;
        };
        if self.anchor.is_some() || self.table_here() == Some(start) {
            return;
        }
        let goal = self.goal;
        self.pad_table(start);
        self.buffer.commit();
        self.goal = goal;
    }

    /// Backspace in a live table's body row of empty cells (step TD1):
    /// deletes the row and its line break, the cursor to the end of the
    /// row above's last cell; its own undo step. False elsewhere (with a
    /// selection too), for Backspace to delete as always.
    pub(super) fn delete_empty_row(&mut self) -> bool {
        if self.selection().is_some() {
            return false;
        }
        let Some((range, cursor)) = self
            .cells_at(self.cursor)
            .and_then(|cells| cells.empty_row(self.text(), self.cursor))
        else {
            return false;
        };
        self.buffer.commit();
        if self.buffer.replace(range, "").is_ok() {
            self.dirty = true;
            self.collapse(cursor);
        }
        self.buffer.commit();
        true
    }

    /// Where a click or a drag at `at` puts the cursor (step TD2): in a
    /// live table, in a cell, as every key does (`in_cell`), never on a
    /// hidden pipe, the padding or the `|---|` line (a click on a border
    /// row lands on the line below's start, its first pipe).
    pub(super) fn clicked(&self, at: usize) -> usize {
        self.in_cell(at, true)
    }

    /// What a double click (the word) or a triple click (`line`, the
    /// line) at `at` selects. In a live table, inside the cell the click
    /// lands in (`clicked`): the word, cut to the cell's text, or the
    /// cell's whole text, as in Obsidian; never a hidden pipe or the
    /// padding, which would draw the table as written.
    pub(super) fn clicked_range(&self, at: usize, line: bool) -> Range<usize> {
        let inside = self.clicked(at);
        let cell = self
            .cells_at(inside)
            .and_then(|cells| cells.cell_at(inside).cloned());
        match (cell, line) {
            (None, false) => self.word_at(at),
            (None, true) => self.line_at(at),
            (Some(cell), true) => cell,
            (Some(cell), false) => {
                // In the padding after the text: its last word.
                let at = if inside >= cell.end && cell.start < cell.end {
                    self.buffer.prev_grapheme(cell.end)
                } else {
                    inside
                };
                let word = self.word_at(at);
                let start = word.start.max(cell.start);
                start..word.end.min(cell.end).max(start)
            }
        }
    }

    /// Home and End: the line's start or end; in a table's cell in live
    /// mode, the cell's (step TB3), as the line's own are hidden pipes.
    pub(super) fn home_end(&mut self, end: bool, select: bool) {
        let cell = self
            .cells_at(self.cursor)
            .and_then(|cells| cells.cell_at(self.cursor).cloned());
        let at = match (cell, end) {
            (Some(cell), false) => self.snap(cell.start),
            (Some(cell), true) => self.snap(cell.end),
            (None, false) => self.line_start(self.cursor),
            (None, true) => self.line_end(self.cursor),
        };
        let at = self.in_cell(at, end);
        self.move_to(at, select);
    }

    /// Up, Down, PgUp and PgDn: `count` lines, to the goal column (in
    /// graphemes) or the end of a shorter line. In a table's cell in live
    /// mode, Up and Down go row by row (`Cells::vertical`), the goal the
    /// offset in the cell; out of its first or last row, by line again,
    /// with that goal. A move by line that lands on a table's hidden pipe
    /// or padding (entering it, or by pages) goes on to the nearest cell
    /// on that line (`Cells::nearest`), its goal dropped, so the cursor is
    /// never where the box hides it (step TB5).
    pub(super) fn vertical(&mut self, down: bool, count: usize, select: bool) {
        if count == 1 {
            let cells = self.cells_at(self.cursor);
            let row =
                cells.and_then(|cells| cells.vertical(self.text(), self.cursor, down, self.goal));
            if let Some((at, goal)) = row {
                let at = self.snap(at);
                self.move_to(at, select);
                self.goal = Some(goal);
                return;
            }
        }
        let start = self.line_start(self.cursor);
        let goal = self.goal.unwrap_or_else(|| {
            self.text()
                .get(start..self.cursor)
                .map_or(0, |part| part.graphemes(true).count())
        });
        let mut at = self.cursor;
        for _ in 0..count {
            if down {
                let end = self.line_end(at);
                if end >= self.text().len() {
                    break;
                }
                // Past the whole line break, `\n` or `\r\n`.
                at = self.buffer.next_grapheme(end);
            } else {
                let line = self.line_start(at);
                if line == 0 {
                    break;
                }
                // The previous line's start: `line - 1` itself can be the
                // `\n` inside a `\r\n`.
                at = self.line_start(line - 1);
            }
        }
        let line = self.line_start(at);
        let text = self.text().get(line..self.line_end(at)).unwrap_or("");
        let offset: usize = text.graphemes(true).take(goal).map(str::len).sum();
        self.move_to(line + offset, select);
        self.goal = Some(goal);
        let to = self.in_cell(self.cursor, down);
        if to != self.cursor {
            self.move_to(to, select);
        }
    }
}

#[cfg(test)]
mod tests;
