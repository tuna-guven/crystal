//! The mouse in the editor (decision 0073): a press, a drag, a double
//! and a triple click, and the grapheme drawn at a cell, found by walking
//! the last frame's rows again (`position_at`), never from a stored map
//! of cells.

use unicode_segmentation::UnicodeSegmentation;

use super::*;
use crate::editor::Editor;
use crate::editor::live;
use crate::shell::keys::MouseEvent;
use crate::ui::widgets::Hit;

impl View {
    /// The mouse, before the editor sees it: in both modes the wheel
    /// scrolls the screen, the cursor left where it is, even off screen
    /// (not over the list of link suggestions), and so does the
    /// scrollbar: a press on an arrow as the wheel, on the track a
    /// screen; a press on the thumb holds it until the release, and a
    /// drag moves the screen with it. In live mode (steps LF2,
    /// LF3), a motion report over a section heading's row shows its marker; a
    /// press in the gutter of that row folds or unfolds it; a press on a
    /// link not drawn as written is for the caller to follow. Anything
    /// else is the editor's.
    pub fn mouse(&mut self, editor: &Editor, event: MouseEvent, column: u16, row: u16) -> Click {
        // The wheel scrolls the screen, never the cursor, in both modes;
        // over the list of link suggestions it is the list's.
        let wheel = matches!(event, MouseEvent::WheelUp | MouseEvent::WheelDown);
        match (event, self.pointer) {
            (MouseEvent::Press, _) => self.pointer = Some((column, column, None)),
            (MouseEvent::Drag, Some((press, _, _))) => self.pointer = Some((press, column, None)),
            _ => {}
        }
        let hit = self
            .bar
            .and_then(|bar| bar.hit(column, row))
            .filter(|_| self.suggestion_at(column, row).is_none());
        let text = editor.text();
        // Only a press on the thumb holds it.
        if event == MouseEvent::Press {
            self.grab = None;
        }
        let taken = match (event, hit, self.grab, self.bar) {
            (MouseEvent::Press, Some(Hit::Up | Hit::Down), _, _) => {
                self.wheel(text, hit == Some(Hit::Down));
                true
            }
            (MouseEvent::Press, Some(Hit::PageUp | Hit::PageDown), _, _) => {
                self.page(text, hit == Some(Hit::PageDown));
                true
            }
            (MouseEvent::Press, Some(Hit::Thumb(grab)), _, _) => {
                self.grab = Some(grab);
                true
            }
            (MouseEvent::Drag, _, Some(grab), Some(bar)) => {
                // At the track's bottom: the text's end, however many
                // bytes the last screen holds.
                let at = bar.first_at(row, grab);
                self.scroll_to(text, if bar.at_end(at) { text.len() } else { at });
                true
            }
            (MouseEvent::Release, _, Some(_), _) => {
                self.grab = None;
                true
            }
            _ => false,
        };
        if taken {
            self.pointer = None;
            self.free = Some((editor.cursor(), editor.selection()));
            return Click::Taken;
        }
        if wheel && self.suggestion_at(column, row).is_none() {
            self.pointer = None;
            self.wheel(editor.text(), event == MouseEvent::WheelDown);
            self.free = Some((editor.cursor(), editor.selection()));
            return Click::Taken;
        }
        // A press on a task's box drawn on screen (not under a secret's
        // fixed line) toggles it, in both modes (MD21).
        if event == MouseEvent::Press && editor.is_markdown() {
            let text = editor.text();
            let at = self.position_at(text, column, row, false);
            let shown = at.filter(|&at| !self.live || !self.look.covers(at));
            if let Some(at) = shown.and_then(|at| crate::md::task_box(text, at)) {
                self.pressed = self.live;
                return Click::Task { at };
            }
        }
        if !self.live {
            return Click::Editor;
        }
        let heading = self
            .heading_rows
            .iter()
            .find(|&&(y, _)| y == row)
            .map(|&(_, start)| start);
        match event {
            MouseEvent::Move => {
                self.hover = heading;
                Click::Taken
            }
            MouseEvent::Press => {
                let click = self.press(editor, heading, column, row);
                self.pressed = click != Click::Editor;
                click
            }
            // The drag and release of a press the view took are its own,
            // so the editor neither selects nor clears the notice a link
            // left.
            MouseEvent::Drag | MouseEvent::Release if self.pressed => {
                self.pressed = event == MouseEvent::Drag;
                Click::Taken
            }
            _ => Click::Editor,
        }
    }

    /// A press: on a heading row's gutter it folds (or unfolds); on a
    /// link's text (not past its end, the row's end) it is the link's.
    /// Folding the section the cursor or the selection is in moves the
    /// cursor to the heading line's end first, or the next frame would
    /// open the fold again (`fold::folds`).
    pub(super) fn press(
        &mut self,
        editor: &Editor,
        heading: Option<usize>,
        column: u16,
        row: u16,
    ) -> Click {
        let text = editor.text();
        let in_gutter = self.area.is_some_and(|area| column < area.x);
        if let Some(start) = heading.filter(|_| in_gutter) {
            let folding = !self.folds.contains(&start);
            self.toggle_fold(start);
            let cursor = editor.cursor();
            let selection = editor.selection().unwrap_or(cursor..cursor);
            let editing = Editing {
                cursor,
                selection: &selection,
            };
            return match fold::section(&self.look.layout, text, start) {
                Some(fold) if folding && fold::entered(&fold, text, editing) => {
                    Click::Fold { cursor: fold.end }
                }
                _ => Click::Taken,
            };
        }
        let at = self.position_at(text, column, row, false);
        match at.and_then(|at| self.look.link(at)) {
            Some(live::Link {
                jump: Some(cursor), ..
            }) => Click::Jump { cursor: *cursor },
            Some(link) => Click::Link {
                target: link.target.clone(),
                web: link.web,
                markdown: link.markdown,
            },
            None => Click::Editor,
        }
    }

    /// Where the grapheme drawn at the cell (`column`, `row`) in the last
    /// frame starts in `text`, for the mouse (decision 0073): left of the
    /// text (the gutter) is its row's start; right of it, the row's end
    /// (on a wrapped row, its last grapheme, so the cursor stays on that
    /// row); below the text, the text's end. A row above or below the text
    /// area (the title and key lines) is `None`, unless `clamp`, which
    /// takes the first or last row shown: a drag stops at the screen's
    /// edge. `None` before the first frame. Always a char boundary in
    /// `text`, even when `text` changed since that frame.
    pub fn position_at(&self, text: &str, column: u16, row: u16, clamp: bool) -> Option<usize> {
        let area = self.area?;
        if !clamp && !(area.y..area.bottom()).contains(&row) {
            return None;
        }
        let y = row.clamp(area.y, area.bottom() - 1);
        let width = usize::from(area.width);
        let top = if text.is_char_boundary(self.top.line()) {
            row_start(text, self.top, width, &self.look)
        } else {
            RowStart::text(0)
        };
        // The row `y` is on; past the text's last row, the text's end.
        let Some((start, row)) = rows(text, top, width, &self.look).nth(usize::from(y - area.y))
        else {
            return Some(text.len());
        };
        // A boxed table's line: the cell under the click (step LW2).
        let x = usize::from(column.saturating_sub(area.x));
        if let Some(boxed) = self.look.boxed_at(row.range.start).filter(|_| !row.drawn) {
            return Some(self.look.click_boxed(text, boxed, 0, x));
        }
        // A wrapped table row's other rows (step LW3).
        if let Some(&Drawn::Cells { boxed, row }) = self.look.drawn_row(start) {
            return Some(self.look.click_boxed(text, &self.look.boxed[boxed], row, x));
        }
        // Live mode's prefix: a click there lands on the row's first
        // grapheme shown.
        let target = usize::from(column.saturating_sub(area.x)).saturating_sub(row.indent);
        // The column kept free on the right: the line's end, where the
        // cursor is drawn there.
        if target >= width - row.indent && row.ends_line {
            return Some(row.range.end);
        }
        let mut column = 0;
        let mut last = row.range.start;
        for (i, grapheme) in text[row.range.clone()].grapheme_indices(true) {
            last = row.range.start + i;
            column += self.look.width(last, grapheme, column);
            if target < column {
                return Some(last);
            }
        }
        Some(if row.ends_line { row.range.end } else { last })
    }
}
