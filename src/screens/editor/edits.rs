//! Changing the text: replacing the selection, deleting, typing a `|`
//! in a table, toggling a task box, copying and undo, each kept from
//! breaking a live table (decision 0086). Every change goes through the
//! buffer, so its undo log and wiping cover it.

use std::ops::Range;

use zeroize::Zeroizing;

use super::buffer::EditError;
use super::*;
use crate::ui::clipboard::Clipboard;

impl Editor {
    /// After a mouse release (step S3): a selection the editor's own press
    /// made (a drag, a double or triple click) goes into Crystal's
    /// clipboard as the note's text, replacing what it held; `copied`
    /// says how many characters.
    pub fn copy_released(&mut self, clipboard: &mut Clipboard) {
        if self.last_press.is_none() {
            return;
        }
        if let Some(range) = self.selection() {
            let text = self.copy_of(range);
            clipboard.set(&text);
            self.copied = Some(text.chars().count());
        }
    }

    /// The selection as a copy takes it (`cells::copied`): a table's rows
    /// whole, its header in front. Sized first, so growing leaves no
    /// unwiped copy behind. The kept parse only where live mode draws the
    /// note; a larger note's parse is dropped at once, not kept until the
    /// next edit.
    pub(super) fn copy_of(&self, range: Range<usize>) -> Zeroizing<String> {
        let parse = || match self.guards_tables() {
            true => self.parsed_any(),
            false => std::rc::Rc::new(live::parse(self.text(), true)),
        };
        let (head, copy) = cells::copied_in(self.text(), range, parse);
        let head = head.map_or("", |h| &self.text()[h]);
        let copy = &self.text()[copy];
        let mut text = Zeroizing::new(String::with_capacity(head.len() + copy.len()));
        text.push_str(head);
        text.push_str(copy);
        text
    }

    /// Toggles the task box whose inner byte is at `at` (`md::task_box`,
    /// MD21): `[ ]` to `[x]`, `[x]` or `[X]` to `[ ]`, that one byte, as
    /// an undo step of its own; the cursor and the selection stay. False
    /// if no task's box is there.
    pub fn toggle_task(&mut self, at: usize) -> bool {
        if !self.markdown || crate::md::task_box(self.text(), at) != Some(at) {
            return false;
        }
        let mark = if self.text().as_bytes()[at] == b' ' {
            "x"
        } else {
            " "
        };
        self.buffer.commit();
        if self.buffer.replace(at..at + 1, mark).is_err() {
            return false;
        }
        self.buffer.commit();
        self.dirty = true;
        self.notice = None;
        self.quit_armed = false;
        true
    }

    /// Replaces the selection, or inserts at the cursor, and leaves the
    /// cursor after the new text; true if the text went in. A refusal
    /// leaves everything as it was. In live mode, an edit that would break
    /// a table is refused with a notice (`cells::guard`, decision 0086);
    /// Tab's and Enter's new cells and rows do not come here.
    pub(super) fn replace_selection(&mut self, text: &str) -> bool {
        let range = self.selection().unwrap_or(self.cursor..self.cursor);
        if range.is_empty() && text.is_empty() {
            return false;
        }
        if self.breaks_table(range.clone(), text) {
            return false;
        }
        match self.buffer.replace(range.clone(), text) {
            Ok(()) => {
                self.dirty = true;
                self.collapse(range.start + text.len());
                true
            }
            Err(EditError::Full) => {
                self.notice = Some(FULL);
                false
            }
            Err(EditError::NotABoundary) => false,
        }
    }

    /// Whether replacing `range` with `text` would break a table in live
    /// mode (`cells::guard`, decision 0086): if so, says why. Every edit a
    /// key makes asks this first (`replace_selection`, `wrap`), on the
    /// kept parse (step PT7).
    pub(super) fn breaks_table(&mut self, range: Range<usize>, text: &str) -> bool {
        if !self.guards_tables() {
            return false;
        }
        match cells::guard::check_in(self.text(), range, text, || self.parsed_any()) {
            Ok(()) => false,
            Err(notice) => {
                self.notice = Some(notice);
                true
            }
        }
    }

    /// Whether live tables are guarded here: live mode, a Markdown note
    /// live mode draws (`view::LIVE_MAX`).
    pub(super) fn guards_tables(&self) -> bool {
        self.live && self.markdown && self.text().len() <= view::LIVE_MAX
    }

    /// Backspace and Delete: the selection, or one grapheme before or
    /// after the cursor.
    /// Backspace in an empty pair, `(|)`, takes the closer too. In a live
    /// table, one grapheme only inside its cell, up to the spaces after
    /// its text: at a cell's edge nothing happens (decision 0086). A
    /// refusal leaves the cursor and the selection as they were.
    pub(super) fn delete(&mut self, forward: bool) {
        if self.selection().is_some() {
            self.replace_selection("");
            return;
        }
        let other = if forward {
            self.buffer.next_grapheme(self.cursor)
        } else {
            self.buffer.prev_grapheme(self.cursor)
        };
        if let Some(cells) = self.cells_at(self.cursor) {
            let (low, high) = (other.min(self.cursor), other.max(self.cursor));
            let inside = cells.cell_at(self.cursor).is_some_and(|cell| {
                cell.start <= low && high <= live::cell_reach(self.text(), cell)
            });
            if !inside {
                return;
            }
        }
        let (cursor, anchor) = (self.cursor, self.anchor);
        if !forward && self.in_empty_pair() {
            self.cursor = self.buffer.next_grapheme(self.cursor);
        }
        self.anchor = Some(other);
        if !self.replace_selection("") {
            self.cursor = cursor;
            self.anchor = anchor;
        }
    }

    /// `|` typed in a live table's cell: `\|`, unless after a `\`; in a
    /// `[[link` being typed, refused with a notice (`TABLE_ALIAS`).
    pub(super) fn type_pipe(&mut self) {
        if suggest::target(self.text(), self.cursor).is_some() {
            self.notice = Some(TABLE_ALIAS);
            return;
        }
        let escaped = self.in_table("|");
        self.replace_selection(escaped.as_ref().map_or("|", |e| e.as_str()));
    }

    /// Pasted or typed `text` as it goes in at the cursor or the
    /// selection, if it changes: in a live table, its `|`s escaped
    /// (`guard::escape_pipes`, decision 0086), wiped when dropped; `None`
    /// elsewhere, or with nothing to escape.
    pub(super) fn in_table(&self, text: &str) -> Option<Zeroizing<String>> {
        self.cells_at(self.cursor)?;
        let start = self.selection().map_or(self.cursor, |range| range.start);
        let before = self.text()[..start].chars().next_back();
        cells::guard::escape_pipes(text, before)
    }

    /// Copies the selection into Crystal's clipboard, with `rows` a
    /// table's rows whole (`copy_of`); false if nothing is selected.
    pub(super) fn copy(&mut self, clipboard: &mut Clipboard, rows: bool) -> bool {
        let Some(range) = self.selection() else {
            self.notice = Some("Nothing is selected.");
            return false;
        };
        if rows {
            clipboard.set(&self.copy_of(range));
        } else {
            clipboard.set(&self.text()[range]);
        }
        self.notice = Some("Copied to Crystal's clipboard.");
        true
    }

    pub(super) fn undo_redo(&mut self, undo: bool) {
        let at = if undo {
            self.buffer.undo()
        } else {
            self.buffer.redo()
        };
        match at {
            Some(at) => {
                self.dirty = true;
                self.collapse(at.min(self.text().len()));
            }
            None if undo => self.notice = Some("Nothing to undo."),
            None => self.notice = Some("Nothing to redo."),
        }
    }
}
