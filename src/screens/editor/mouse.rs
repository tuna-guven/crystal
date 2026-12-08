//! The mouse in the editor (decision 0073): a press places the cursor,
//! a drag selects, a double click selects a word and a triple click a
//! line, timed on the monotonic clock; in a live table, only inside the
//! clicked cell.

use std::time::Instant;

use super::*;
use crate::screens::shell::keys::MouseEvent;

impl Editor {
    /// The mouse (decision 0073), its cell already turned into a byte
    /// offset by the view (`View::position_at`); `at` is `None` for a press
    /// outside the text; `now` is when it arrived. A press puts the cursor
    /// there and drops the selection; a drag after it selects from there;
    /// a second press at the same place within `MULTI_CLICK` selects the
    /// word there, a third the whole line with its line break, a fourth
    /// starts over; the wheel never moves the cursor: it scrolls the view
    /// (`View::mouse`), so it seldom comes here. Like a
    /// key, it ends a run of typing for undo, clears the notice and
    /// disarms Ctrl+Q; it closes the list of link suggestions.
    pub fn mouse(&mut self, event: MouseEvent, at: Option<usize>, now: Instant) {
        // Only the viewer's mode reports it (decision 0076); a right
        // click is the block menu's (`open_menu`).
        if matches!(event, MouseEvent::Move | MouseEvent::RightPress) {
            return;
        }
        self.close_list();
        self.menu = None;
        self.notice = None;
        self.copied = None;
        self.quit_armed = false;
        self.buffer.commit();
        // The view gives char boundaries; anything else is ignored.
        let at = at
            .map(|at| at.min(self.text().len()))
            .filter(|&at| self.text().is_char_boundary(at))
            .map(|at| self.snap(at));
        // A click may take the cursor out of a table: padded then (step
        // TP3).
        let before = (event == MouseEvent::Press)
            .then(|| self.table_here())
            .flatten();
        match (event, at) {
            (MouseEvent::Press, Some(at)) => {
                let count = match self.last_press {
                    Some((then, place, count))
                        if place == at
                            && count < 3
                            && now.saturating_duration_since(then) < MULTI_CLICK =>
                    {
                        count + 1
                    }
                    _ => 1,
                };
                self.last_press = Some((now, at, count));
                // Only a single click starts a drag: one that moved while
                // double-clicking would undo the word.
                self.pressed = count == 1;
                match count {
                    1 => self.move_to(self.clicked(at), false),
                    2 => self.select(self.clicked_range(at, false)),
                    _ => self.select(self.clicked_range(at, true)),
                }
            }
            (MouseEvent::Drag, Some(at)) if self.pressed => self.move_to(self.clicked(at), true),
            // A press off the text is no press of the editor's: its
            // release copies nothing (step S3).
            (MouseEvent::Press, None) => {
                self.pressed = false;
                self.last_press = None;
            }
            (MouseEvent::Release, _) => self.pressed = false,
            (
                MouseEvent::Drag
                | MouseEvent::Move
                | MouseEvent::WheelUp
                | MouseEvent::WheelDown
                | MouseEvent::RightPress,
                _,
            ) => {}
        }
        self.pad_left(before);
    }
}
