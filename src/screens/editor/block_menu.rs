//! The right-click block menu's keys and clicks in the editor
//! (decision 0085): opening it where a block may go, and inserting the
//! block it makes. The menu itself is `menu`.

use zeroize::Zeroizing;

use super::buffer::EditError;
use super::*;
use crate::screens::shell::keys::{Key, MouseEvent};

impl Editor {
    /// A right click in live mode on the text at `at` (decision 0085),
    /// drawn at `cell`: the cursor goes there as a click puts it, and the
    /// block menu opens at `cell`. The view checked that a block may go
    /// there (`View::menu_allowed`). Nothing in a plain-text note or the
    /// plain editor, or at an offset not a char boundary.
    pub fn open_menu(&mut self, at: usize, cell: (u16, u16)) {
        if !self.live || !self.markdown || !self.text().is_char_boundary(at) {
            return;
        }
        self.close_list();
        self.notice = None;
        self.copied = None;
        self.quit_armed = false;
        self.last_press = None;
        self.pressed = false;
        self.buffer.commit();
        let before = self.table_here();
        let at = self.snap(at);
        self.move_to(self.clicked(at), false);
        self.pad_left(before);
        self.menu = Some(menu::Menu::new(cell));
    }

    /// The open block menu, for the view.
    pub fn menu(&self) -> Option<&menu::Menu> {
        self.menu.as_ref()
    }

    /// A key while the block menu is open: `None` when the menu passed
    /// it on (it is closed then, and the key acts as always). A key the
    /// menu takes ends a typing run, clears the notice and disarms
    /// Ctrl+Q, like any key that is not typing.
    pub(super) fn menu_key(&mut self, key: &Key) -> Option<EditorAction> {
        let action = self.menu.as_mut()?.key(key);
        self.menu_did(action).then_some(EditorAction::Stay)
    }

    /// The mouse while the block menu is open, `hit` where it is over the
    /// menu as drawn (`View::menu_at`): false when the menu passed it on
    /// (it is closed then, and the event goes on), or none was open.
    pub fn menu_mouse(&mut self, event: MouseEvent, hit: Option<menu::Hit>) -> bool {
        let Some(open) = self.menu.as_mut() else {
            return false;
        };
        let action = open.mouse(event, hit);
        // Moving the mouse is not a key: the notice stays.
        if event == MouseEvent::Move && action == menu::Action::Stay {
            return true;
        }
        self.menu_did(action)
    }

    /// Does what the menu said; false for `Pass`. Cleared first, as
    /// inserting can leave a notice.
    pub(super) fn menu_did(&mut self, action: menu::Action) -> bool {
        if action == menu::Action::Pass {
            self.menu = None;
            return false;
        }
        self.notice = None;
        self.copied = None;
        self.quit_armed = false;
        self.last_press = None;
        self.pressed = false;
        self.buffer.commit();
        match action {
            menu::Action::Stay | menu::Action::Pass => {}
            menu::Action::Close => self.menu = None,
            menu::Action::Insert(block) => {
                self.menu = None;
                self.insert_made(block.text, block.cursor);
            }
            // A table of the size picked on the grid (steps TF7 to TF9).
            menu::Action::Table { columns, rows } => {
                self.menu = None;
                let (table, cursor) = menu::table(columns, rows);
                self.insert_made(&table, cursor);
            }
        }
        true
    }

    /// Inserts a block from the menu, `block` (fixed text, or a table made
    /// from its size), where `menu::place` says, as one undo step, the
    /// cursor `in_block` bytes into it; the text around it is never
    /// changed. A note at its size limit says so and stays as it was.
    pub(super) fn insert_made(&mut self, block: &str, in_block: usize) {
        let placed = menu::place::place(self.text(), self.cursor, in_block);
        // Fixed text only, but it becomes the note's: wiped all the same.
        let mut text = Zeroizing::new(String::with_capacity(placed.len(block.len())));
        text.push_str(placed.before);
        text.push_str(block);
        text.push_str(placed.after);
        self.buffer.commit();
        match self.buffer.replace(placed.at..placed.at, &text) {
            Ok(()) => {
                self.dirty = true;
                self.collapse(placed.cursor);
            }
            Err(EditError::Full) => self.notice = Some(FULL),
            Err(EditError::NotABoundary) => {}
        }
        self.buffer.commit();
    }
}
