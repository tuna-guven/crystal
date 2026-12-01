//! The note editor (decision 0045): modeless, with
//! the keys most editors share.
//!
//! The cursor is a caret between graphemes (it may sit at the end of the
//! text). A selection runs from an anchor to the cursor; Shift with a
//! movement key starts or extends it, a movement key alone drops it, and
//! typing replaces it (an opening bracket wraps it instead). Only Ctrl+C
//! and Ctrl+X copy, into Crystal's own clipboard; selecting copies
//! nothing.
//!
//! The brackets `()`, `[]` and `{}` close as you type (`brackets`); the
//! cursor's moves are in `motion`.
//!
//! Inside `[[` it suggests notes to link (`suggest`): the session's keys
//! and mouse go through `key_in` and `mouse_in`, which wrap `key` and
//! `mouse`.
//!
//! A run of typing (text, Enter, Tab, Backspace, Delete) is one undo step;
//! any other key ends it. A paste is a step of its own.
//!
//! Like the pager, it is terminal-free: keys in, an action out. The view
//! draws it; the session saves, closes, or shows the viewer.
//!
//! Its parts, one job each (steps RF1 to RF8): this file holds the
//! editor's state and the key and mouse dispatch; `buffer` the text and
//! its undo log, wiped; `motion` where the cursor and the selection go;
//! `brackets` the closing pairs; `cells` a table's cells in live mode; `suggest` the link list (`query` what a
//! typed link matches, `ids` new block ids); `menu` the block menu of a
//! right click in live mode (`place` where a block goes); `live` live
//! mode's parse and line layout; `view` the screen.

mod brackets;
pub mod buffer;
mod cells;
pub mod live;
pub mod menu;
mod motion;
mod repad;
pub mod suggest;
pub mod view;

use std::ops::Range;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

use crate::shell::keys::{Key, MouseEvent};
use crate::ui::clipboard::Clipboard;
use brackets::pair_of;
use buffer::{Buffer, EditError};

/// What the session does after a key.
#[derive(Debug, PartialEq, Eq)]
pub enum EditorAction {
    Stay,
    /// Ctrl+S.
    Save,
    /// Ctrl+Q: close, discarding unsaved changes (none, or their save
    /// failed and Ctrl+Q came again).
    Close,
    /// Ctrl+Q with unsaved changes: save them, then close; if the save
    /// fails, stay (`UNSAVED`), and Ctrl+Q right after closes.
    SaveAndClose,
    /// Ctrl+E: show the current text in the viewer.
    View,
    /// A block of another note without an id was chosen: the session
    /// saves a new id into it, then writes the link
    /// (`Editor::take_block_request`, decision 0075).
    LinkBlock,
}

/// Presses at the same place closer together than this make a double or
/// triple click: GTK's default (decision 0073).
const MULTI_CLICK: Duration = Duration::from_millis(400);

/// Rows a page moves until the view sets the real height.
const DEFAULT_PAGE: usize = 20;

const FULL: &str = "The note is at its size limit (8 MiB).";
const PASTE_TOO_LARGE: &str = "Not pasted: it is larger than a note can hold (8 MiB).";
/// A `|` typed in a link in a live table's cell (decision 0086): it would
/// split the cell, and Crystal does not read Obsidian's `[[a\|b]]` yet.
const TABLE_ALIAS: &str = "Not typed: a | in a table cell would split it; an alias link cannot \
                           go in a table cell yet.";
/// After a paste the cleaning changed (decision 0047).
pub const PASTE_CLEANED: &str = "Untrusted input sanitized and pasted safely.";
/// Ctrl+Q's save failed: the editor stays, armed (the full error is in
/// the shell).
pub const UNSAVED: &str = "Not saved (why: in the shell after Ctrl+Q). Ctrl+Q again closes \
                           without saving.";

/// One note being edited. No Debug: it holds note text.
pub struct Editor {
    buffer: Buffer,
    /// A byte offset on a grapheme boundary.
    cursor: usize,
    /// The other end of the selection, if there is one.
    anchor: Option<usize>,
    /// The column Up and Down aim for, kept across short lines.
    goal: Option<usize>,
    dirty: bool,
    /// Ctrl+Q was pressed once with unsaved changes.
    quit_armed: bool,
    notice: Option<&'static str>,
    /// Characters a mouse selection just copied (step S3), shown at the
    /// bottom line's right end until the next key or mouse event.
    copied: Option<usize>,
    /// The address of the web link last clicked, shown with `WEB_LINK`.
    web: Option<Zeroizing<String>>,
    page: usize,
    /// The left button went down on the text and is not released yet:
    /// only then does a drag select.
    pressed: bool,
    /// The last press on the text: when, where, and its count (1 to 3),
    /// for double and triple clicks. Any key forgets it.
    last_press: Option<(Instant, usize, u8)>,
    /// The open list of link suggestions (`suggest`), if any.
    suggestions: Option<suggest::List>,
    /// The open block menu (`menu`, decision 0085), if any; never open
    /// with the list.
    menu: Option<menu::Menu>,
    /// The headings of the text, scanned for a list of them (`[[#`);
    /// empty otherwise.
    own_headings: Vec<zeroize::Zeroizing<String>>,
    /// Where the link starts whose list `own_headings` were scanned for:
    /// typing on in that link reuses them (`suggest`).
    own_headings_at: Option<usize>,
    /// The blocks a list of them points into, as ranges, and what they
    /// were parsed from (`suggest::BlocksFor`).
    blocks: Vec<crate::md::blocks::Block>,
    blocks_for: Option<suggest::BlocksFor>,
    /// Where new block ids' randomness comes from (`suggest::new_id`).
    random: suggest::Random,
    /// What `EditorAction::LinkBlock` asks of the session.
    block_request: Option<suggest::BlockRequest>,
    /// The note shown, if saved, and whether it is Markdown (`set_note`).
    own: Option<usize>,
    markdown: bool,
    /// Shown in live mode (`set_live`): in a table, keys move through
    /// its cells (`cells`).
    live: bool,
}

impl Editor {
    pub fn new(body: &str) -> Result<Self, EditError> {
        Ok(Self {
            buffer: Buffer::new(body)?,
            cursor: 0,
            anchor: None,
            goal: None,
            dirty: false,
            quit_armed: false,
            notice: None,
            copied: None,
            web: None,
            page: DEFAULT_PAGE,
            pressed: false,
            last_press: None,
            suggestions: None,
            menu: None,
            own_headings: Vec::new(),
            own_headings_at: None,
            blocks: Vec::new(),
            blocks_for: None,
            random: crate::crypto::fill_random,
            block_request: None,
            own: None,
            markdown: true,
            live: false,
        })
    }

    /// Whether the view shows this editor in live mode, where tables are
    /// boxed and keys move through their cells (steps TB2 to TB5). The
    /// session sets it on opening.
    pub fn set_live(&mut self, live: bool) {
        self.live = live;
    }

    /// The text's changes since the last call (offsets only), for the
    /// view's folds; the view takes them every frame.
    pub fn take_changes(&mut self) -> Vec<buffer::Change> {
        self.buffer.take_changes()
    }

    pub fn text(&self) -> &str {
        self.buffer.as_str()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The selected bytes, if anything is selected.
    pub fn selection(&self) -> Option<Range<usize>> {
        let anchor = self.anchor?;
        let range = anchor.min(self.cursor)..anchor.max(self.cursor);
        (!range.is_empty()).then_some(range)
    }

    pub fn notice(&self) -> Option<&'static str> {
        self.notice
    }

    /// Characters the last mouse selection copied (`copy_released`).
    pub fn copied(&self) -> Option<usize> {
        self.copied
    }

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
    /// unwiped copy behind.
    fn copy_of(&self, range: Range<usize>) -> Zeroizing<String> {
        let (head, copy) = cells::copied(self.text(), range);
        let head = head.map_or("", |h| &self.text()[h]);
        let copy = &self.text()[copy];
        let mut text = Zeroizing::new(String::with_capacity(head.len() + copy.len()));
        text.push_str(head);
        text.push_str(copy);
        text
    }

    /// The address of the web link last clicked (`tell_web`).
    pub fn web(&self) -> Option<&str> {
        self.web.as_deref().map(String::as_str)
    }

    /// Whether there are changes since opening or the last save.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// The session saved the text.
    pub fn saved(&mut self) {
        self.dirty = false;
    }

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
    fn menu_key(&mut self, key: &Key) -> Option<EditorAction> {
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
    fn menu_did(&mut self, action: menu::Action) -> bool {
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
    fn insert_made(&mut self, block: &str, in_block: usize) {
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

    /// Shows `notice` until the next key (the session's save results).
    pub fn tell(&mut self, notice: &'static str) {
        self.notice = Some(notice);
    }

    /// After a click on the web link at `target` in the text: shows its
    /// address with `WEB_LINK` until the next key (decision 0054).
    pub fn tell_web(&mut self, target: Range<usize>) {
        self.web = self
            .text()
            .get(target)
            .map(|url| Zeroizing::new(url.to_owned()));
        self.notice = Some(crate::pager::WEB_LINK);
    }

    /// Rows the view shows, for PgUp and PgDn.
    pub fn set_page(&mut self, rows: usize) {
        self.page = rows.max(1);
    }

    pub fn key(&mut self, key: Key, clipboard: &mut Clipboard) -> EditorAction {
        // Mouse reports go to `mouse`, never here (decision 0073).
        if matches!(key, Key::Mouse { .. }) {
            return EditorAction::Stay;
        }
        // A key between two presses: no double click.
        self.last_press = None;
        self.notice = None;
        self.copied = None;
        let quit_armed = std::mem::take(&mut self.quit_armed);
        // Tab and Shift+Tab in a live table go from cell to cell (step
        // TB4): a move, which ends a run of typing; elsewhere Tab types.
        let cells = match key {
            Key::Tab | Key::BackTab => self.cells_at(self.cursor),
            _ => None,
        };
        // A move without Shift may leave a table: padded then (step TP3).
        let leaving = matches!(
            key,
            Key::Left
                | Key::Right
                | Key::Up
                | Key::Down
                | Key::PageUp
                | Key::PageDown
                | Key::Home
                | Key::End
        )
        .then(|| self.table_here())
        .flatten();
        let typing = cells.is_none()
            && matches!(
                key,
                Key::Char(_) | Key::Enter | Key::Tab | Key::Backspace | Key::Delete
            );
        if !typing {
            self.buffer.commit();
        }
        if let Some(cells) = cells {
            self.tab_cell(&cells, key == Key::Tab);
            return EditorAction::Stay;
        }
        match key {
            // A `|` in a live table goes in as `\|` (decision 0086).
            Key::Char('|') if self.cells_at(self.cursor).is_some() => self.type_pipe(),
            // A closer typed before the same closer steps over it.
            Key::Char(c) if self.selection().is_none() && self.closer_follows(c) => {
                let next = self.buffer.next_grapheme(self.cursor);
                self.move_to(next, false);
            }
            Key::Char(c) => match (pair_of(c), self.selection()) {
                // An opening bracket wraps the selection...
                (Some(pair), Some(range)) => self.wrap(pair, range),
                // ...or brings its closer, the cursor between.
                (Some(pair), None) if self.closes_here() => {
                    if self.replace_selection(pair) {
                        self.cursor -= 1;
                    }
                }
                _ => {
                    let mut bytes = [0; 4];
                    self.replace_selection(c.encode_utf8(&mut bytes));
                }
            },
            // In a live table, a move down, never a line break in a row
            // (decision 0086).
            Key::Enter => match self.cells_at(self.cursor) {
                Some(cells) => self.enter_cell(&cells),
                None => {
                    self.replace_selection("\n");
                }
            },
            Key::Tab => {
                self.replace_selection("\t");
            }
            // An empty table row goes whole (step TD1).
            Key::Backspace if self.delete_empty_row() => {}
            Key::Backspace => self.delete(false),
            Key::Delete => self.delete(true),
            Key::Paste { text, cut, cleaned } => {
                // Longer than a note can hold: the decoder kept only its
                // start, which would look like the whole. Nothing is pasted.
                if cut {
                    self.notice = Some(PASTE_TOO_LARGE);
                // An empty paste (or one of dropped control characters
                // only) must not delete the selection.
                } else if !text.is_empty() {
                    let escaped = self.in_table(&text);
                    self.replace_selection(escaped.as_ref().map_or(&*text, |e| e.as_str()));
                    self.buffer.commit();
                    // Said only when the text went in (not when the note
                    // was full) and differs from what was copied.
                    if cleaned && self.notice.is_none() {
                        self.notice = Some(PASTE_CLEANED);
                    }
                }
            }
            Key::Left | Key::ShiftLeft => self.horizontal(false, key == Key::ShiftLeft),
            Key::Right | Key::ShiftRight => self.horizontal(true, key == Key::ShiftRight),
            Key::Up | Key::ShiftUp => self.vertical(false, 1, key == Key::ShiftUp),
            Key::Down | Key::ShiftDown => self.vertical(true, 1, key == Key::ShiftDown),
            Key::PageUp => self.vertical(false, self.page, false),
            Key::PageDown => self.vertical(true, self.page, false),
            Key::Home | Key::ShiftHome => self.home_end(false, key == Key::ShiftHome),
            Key::End | Key::ShiftEnd => self.home_end(true, key == Key::ShiftEnd),
            Key::Ctrl('a') => {
                self.anchor = Some(0);
                self.cursor = self.text().len();
                self.goal = None;
            }
            Key::Ctrl('c') => {
                self.copy(clipboard, true);
            }
            // A cut copies exactly what it removes; one a table refuses
            // (decision 0086) copies nothing.
            Key::Ctrl('x') => {
                let refused = match self.selection() {
                    Some(range) => self.breaks_table(range, ""),
                    None => false,
                };
                if !refused && self.copy(clipboard, false) {
                    self.replace_selection("");
                    self.buffer.commit();
                }
            }
            Key::Ctrl('v') => match clipboard.get().filter(|t| !t.is_empty()) {
                Some(text) => {
                    let escaped = self.in_table(text);
                    self.replace_selection(escaped.as_ref().map_or(text, |e| e.as_str()));
                    self.buffer.commit();
                }
                None => self.notice = Some("Crystal's clipboard is empty."),
            },
            Key::Ctrl('z') => self.undo_redo(true),
            Key::Ctrl('y') => self.undo_redo(false),
            Key::Ctrl('s') => return EditorAction::Save,
            Key::Ctrl('e') => return EditorAction::View,
            Key::Ctrl('q') if self.dirty && !quit_armed => {
                self.quit_armed = true;
                return EditorAction::SaveAndClose;
            }
            Key::Ctrl('q') => return EditorAction::Close,
            _ => {}
        }
        self.pad_left(leaving);
        EditorAction::Stay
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
    fn replace_selection(&mut self, text: &str) -> bool {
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
    /// key makes asks this first (`replace_selection`, `wrap`).
    fn breaks_table(&mut self, range: Range<usize>, text: &str) -> bool {
        if !self.guards_tables() {
            return false;
        }
        match cells::guard::check(self.text(), range, text) {
            Ok(()) => false,
            Err(notice) => {
                self.notice = Some(notice);
                true
            }
        }
    }

    /// Whether live tables are guarded here: live mode, a Markdown note
    /// live mode draws (`view::LIVE_MAX`).
    fn guards_tables(&self) -> bool {
        self.live && self.markdown && self.text().len() <= view::LIVE_MAX
    }

    /// Backspace and Delete: the selection, or one grapheme before or
    /// after the cursor.
    /// Backspace in an empty pair, `(|)`, takes the closer too. In a live
    /// table, one grapheme only inside its cell, up to the spaces after
    /// its text: at a cell's edge nothing happens (decision 0086). A
    /// refusal leaves the cursor and the selection as they were.
    fn delete(&mut self, forward: bool) {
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
    fn type_pipe(&mut self) {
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
    fn in_table(&self, text: &str) -> Option<Zeroizing<String>> {
        self.cells_at(self.cursor)?;
        let start = self.selection().map_or(self.cursor, |range| range.start);
        let before = self.text()[..start].chars().next_back();
        cells::guard::escape_pipes(text, before)
    }

    /// Copies the selection into Crystal's clipboard, with `rows` a
    /// table's rows whole (`copy_of`); false if nothing is selected.
    fn copy(&mut self, clipboard: &mut Clipboard, rows: bool) -> bool {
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

    fn undo_redo(&mut self, undo: bool) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use unicode_segmentation::UnicodeSegmentation;
    use zeroize::Zeroizing;

    pub(super) fn editor(text: &str) -> (Editor, Clipboard) {
        (Editor::new(text).unwrap(), Clipboard::default())
    }

    pub(super) fn typed(ed: &mut Editor, clip: &mut Clipboard, text: &str) {
        for c in text.chars() {
            ed.key(Key::Char(c), clip);
        }
    }

    pub(super) fn keys(ed: &mut Editor, clip: &mut Clipboard, keys: impl IntoIterator<Item = Key>) {
        for key in keys {
            ed.key(key, clip);
        }
    }

    pub(super) fn selected(ed: &Editor) -> &str {
        ed.selection().map_or("", |r| &ed.text()[r])
    }

    /// A task's box (MD21): toggled, that one byte, as an undo step of
    /// its own, the cursor where it was; nothing elsewhere or in a plain
    /// text note.
    #[test]
    fn task_boxes_toggle_and_undo() {
        let mut clip = Clipboard::default();
        let mut ed = Editor::new("- [ ] a\n- [X] b").unwrap();
        ed.jump_to(7);
        assert!(ed.toggle_task(3));
        assert_eq!(
            (ed.text(), ed.cursor(), ed.is_dirty()),
            ("- [x] a\n- [X] b", 7, true)
        );
        assert!(ed.toggle_task(11));
        assert_eq!(ed.text(), "- [x] a\n- [ ] b");
        assert!(!ed.toggle_task(2) && !ed.toggle_task(0));
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!(ed.text(), "- [x] a\n- [X] b");
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!(ed.text(), "- [ ] a\n- [X] b");
        ed.set_note(None, false);
        assert!(!ed.toggle_task(3));
    }

    #[test]
    fn a_run_of_typing_undoes_as_one_step() {
        let (mut ed, mut clip) = editor("");
        typed(&mut ed, &mut clip, "hello");
        keys(&mut ed, &mut clip, [Key::Enter, Key::Backspace]);
        assert_eq!(ed.text(), "hello");
        ed.key(Key::Left, &mut clip);
        typed(&mut ed, &mut clip, "!");
        assert_eq!(ed.text(), "hell!o");
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!(ed.text(), "hello");
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!(ed.text(), "");
        ed.key(Key::Ctrl('y'), &mut clip);
        assert_eq!(ed.text(), "hello");
        assert!(ed.is_dirty());
    }

    #[test]
    fn only_ctrl_c_and_ctrl_x_copy() {
        let (mut ed, mut clip) = editor("alpha beta");
        keys(&mut ed, &mut clip, [Key::ShiftEnd, Key::Ctrl('a')]);
        assert_eq!(clip.get(), None, "selecting copies nothing");
        ed.key(Key::Ctrl('c'), &mut clip);
        assert_eq!(clip.get(), Some("alpha beta"));
        keys(
            &mut ed,
            &mut clip,
            [Key::Home, Key::ShiftRight, Key::Ctrl('x')],
        );
        assert_eq!(clip.get(), Some("a"));
        assert_eq!(ed.text(), "lpha beta");
        keys(&mut ed, &mut clip, [Key::End, Key::Ctrl('v')]);
        assert_eq!(ed.text(), "lpha betaa");
        // Pasting replaces the selection, and is one undo step.
        keys(&mut ed, &mut clip, [Key::Ctrl('a'), Key::Ctrl('v')]);
        assert_eq!(ed.text(), "a");
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!(ed.text(), "lpha betaa");
        // Nothing selected: Ctrl+C and Ctrl+X leave the clipboard alone.
        keys(&mut ed, &mut clip, [Key::Ctrl('c'), Key::Ctrl('x')]);
        assert_eq!(clip.get(), Some("a"));
        assert_eq!(ed.text(), "lpha betaa");
    }

    /// The block menu (decision 0085): a right click opens it where the
    /// cursor goes, only in live mode for Markdown; keys choose, and the
    /// block goes in as one undo step; a key the menu does not take
    /// closes it and acts as always; the mouse chooses too.
    #[test]
    fn the_block_menu_inserts_blocks() {
        use menu::Hit;
        let (mut ed, mut clip) = editor("a\nb");
        ed.open_menu(0, (1, 1));
        assert!(ed.menu().is_none(), "not live");
        ed.set_live(true);
        ed.set_note(None, false);
        ed.open_menu(0, (1, 1));
        assert!(ed.menu().is_none(), "plain text");
        ed.set_note(None, true);
        ed.open_menu(0, (1, 1));
        assert_eq!(ed.menu().map(|m| m.at), Some((1, 1)));
        assert_eq!(ed.cursor(), 0);
        // Heading ▸ H2: below the line, a blank line around it.
        ed.menu_key(&Key::Right);
        ed.menu_key(&Key::Down);
        assert_eq!(ed.menu_key(&Key::Enter), Some(EditorAction::Stay));
        assert!(ed.menu().is_none());
        assert_eq!((ed.text(), ed.cursor()), ("a\n\n## \n\nb", 6));
        assert!(ed.is_dirty());
        typed(&mut ed, &mut clip, "x");
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!(ed.text(), "a\n\n## \n\nb");
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!(ed.text(), "a\nb", "one undo step");
        // A key the menu passes on closes it and types.
        ed.open_menu(3, (0, 0));
        assert_eq!(ed.cursor(), 3);
        assert_eq!(ed.menu_key(&Key::Char('z')), None);
        assert!(ed.menu().is_none());
        // The mouse: hover Callout, click Warning.
        ed.open_menu(3, (0, 0));
        assert!(ed.menu_mouse(MouseEvent::Move, Some(Hit::Main(3))));
        assert!(ed.menu_mouse(MouseEvent::Press, Some(Hit::Sub(7))));
        assert_eq!(ed.text(), "a\nb\n\n> [!warning]\n> ");
        assert_eq!(ed.cursor(), ed.text().len());
        // A click off it closes it, a right click off it passes.
        ed.open_menu(0, (0, 0));
        assert!(ed.menu_mouse(MouseEvent::Press, None));
        assert!(ed.menu().is_none());
        ed.open_menu(0, (0, 0));
        assert!(!ed.menu_mouse(MouseEvent::RightPress, None));
        assert!(!ed.menu_mouse(MouseEvent::Press, None), "none open");
        // A full note: nothing goes in.
        use crate::vault::codec::MAX_BODY_BYTES;
        let mut full = Editor::new(&"x".repeat(MAX_BODY_BYTES - 1)).unwrap();
        full.set_live(true);
        full.open_menu(0, (0, 0));
        full.menu_key(&Key::Down);
        full.menu_key(&Key::Down);
        // Table: Enter opens the grid, Enter again inserts its 1 × 1.
        full.menu_key(&Key::Enter);
        full.menu_key(&Key::Enter);
        assert_eq!(full.notice(), Some(FULL));
        assert_eq!(full.text().len(), MAX_BODY_BYTES - 1);
    }

    /// The mouse (decision 0073): a press moves the cursor and drops the
    /// selection, a drag after it selects from the press, a release ends
    /// that; a drag without a press on the text, or after a press outside
    /// it, does nothing; the wheel moves three lines. Each ends a typing
    /// run for undo and disarms Ctrl+Q.
    #[test]
    fn mouse_presses_drags_and_wheels() {
        let (mut ed, mut clip) = editor("one\ntwo\nthree\nfour\nfive");
        ed.mouse(MouseEvent::Drag, Some(6), Instant::now());
        assert_eq!((ed.cursor(), ed.selection()), (0, None), "no press yet");
        ed.mouse(MouseEvent::Press, Some(5), Instant::now());
        ed.mouse(MouseEvent::Drag, Some(9), Instant::now());
        ed.mouse(MouseEvent::Drag, Some(10), Instant::now());
        assert_eq!(selected(&ed), "wo\nth");
        ed.mouse(MouseEvent::Release, Some(10), Instant::now());
        ed.mouse(MouseEvent::Drag, Some(2), Instant::now());
        assert_eq!(selected(&ed), "wo\nth", "released");
        ed.mouse(MouseEvent::Press, None, Instant::now());
        ed.mouse(MouseEvent::Drag, Some(2), Instant::now());
        assert_eq!(selected(&ed), "wo\nth", "pressed outside the text");
        ed.mouse(MouseEvent::Press, Some(1), Instant::now());
        assert_eq!((ed.cursor(), ed.selection()), (1, None));
        // The wheel scrolls the view, never the cursor.
        ed.mouse(MouseEvent::WheelDown, None, Instant::now());
        assert_eq!((ed.cursor(), ed.selection()), (1, None));
        // Past the end, and inside a grapheme: snapped.
        let (mut accent, _) = editor("e\u{301}x");
        accent.mouse(MouseEvent::Press, Some(99), Instant::now());
        assert_eq!(accent.cursor(), 4);
        accent.mouse(MouseEvent::Press, Some(1), Instant::now());
        assert_eq!(accent.cursor(), 3);
        // A typing run ends at a click; Ctrl+Q is disarmed.
        typed(&mut ed, &mut clip, "ab");
        ed.mouse(MouseEvent::Press, Some(0), Instant::now());
        typed(&mut ed, &mut clip, "c");
        keys(&mut ed, &mut clip, [Key::Ctrl('z')]);
        assert!(ed.text().starts_with("oab"), "only the c undone");
        keys(&mut ed, &mut clip, [Key::Ctrl('q')]);
        ed.mouse(MouseEvent::WheelDown, None, Instant::now());
        assert_eq!(
            ed.key(Key::Ctrl('q'), &mut clip),
            EditorAction::SaveAndClose
        );
    }

    /// A mouse release copies (step S3): after a drag or a double click,
    /// the selected text, as written, into Crystal's clipboard with its
    /// count; never after a plain click, a Shift+arrow selection or a
    /// press off the text; the next key or mouse event drops the count.
    #[test]
    fn a_mouse_selection_is_copied_on_release() {
        let (mut ed, mut clip) = editor("**bé** two\nthree");
        let now = Instant::now();
        let release = |ed: &mut Editor, clip: &mut Clipboard, at| {
            ed.mouse(MouseEvent::Release, at, now);
            ed.copy_released(clip);
        };
        // A plain click: nothing.
        ed.mouse(MouseEvent::Press, Some(1), now);
        release(&mut ed, &mut clip, Some(1));
        assert_eq!((clip.get(), ed.copied()), (None, None));
        // A drag: the source, markup included.
        ed.mouse(MouseEvent::Press, Some(1), now + MULTI_CLICK);
        ed.mouse(MouseEvent::Drag, Some(9), now + MULTI_CLICK);
        release(&mut ed, &mut clip, Some(9));
        assert_eq!((clip.get(), ed.copied()), (Some("*bé** t"), Some(7)));
        ed.key(Key::Right, &mut clip);
        assert_eq!(ed.copied(), None, "a key drops it");
        // A double click: the word.
        let later = now + MULTI_CLICK * 2;
        ed.mouse(MouseEvent::Press, Some(13), later);
        ed.mouse(MouseEvent::Release, Some(13), later);
        ed.mouse(MouseEvent::Press, Some(13), later);
        ed.mouse(MouseEvent::Release, Some(13), later);
        ed.copy_released(&mut clip);
        assert_eq!((clip.get(), ed.copied()), (Some("three"), Some(5)));
        // Shift+arrows, then a press off the text: nothing copied.
        clip.set("kept");
        keys(&mut ed, &mut clip, [Key::Home, Key::ShiftRight]);
        release(&mut ed, &mut clip, None);
        ed.mouse(MouseEvent::Press, None, later);
        release(&mut ed, &mut clip, None);
        assert_eq!((clip.get(), ed.copied()), (Some("kept"), None));
    }

    /// A copy reaching across a table's cells takes its rows whole, the
    /// header in front: on release and with Ctrl+C; Ctrl+X copies exactly
    /// what it removes.
    #[test]
    fn copies_keep_table_rows_whole() {
        let text = "| a | b |\n|---|---|\n| one | 1 |\n| two | 2 |";
        let whole = "| a | b |\n|---|---|\n| one | 1 |\n| two | 2 |";
        let (mut ed, mut clip) = editor(text);
        let (from, to) = (text.find("ne").unwrap(), text.find("wo").unwrap());
        let now = Instant::now();
        ed.mouse(MouseEvent::Press, Some(from), now);
        ed.mouse(MouseEvent::Drag, Some(to), now);
        ed.mouse(MouseEvent::Release, Some(to), now);
        ed.copy_released(&mut clip);
        assert_eq!(clip.get(), Some(whole));
        assert_eq!(ed.copied(), Some(whole.chars().count()));
        clip.set("");
        keys(&mut ed, &mut clip, [Key::Ctrl('c')]);
        assert_eq!(clip.get(), Some(whole));
        keys(&mut ed, &mut clip, [Key::Ctrl('x')]);
        assert_eq!(clip.get(), Some("ne | 1 |\n| t"));
        assert_eq!(ed.text(), "| a | b |\n|---|---|\n| owo | 2 |");
    }

    /// Double and triple clicks (decision 0073): a second press at the
    /// same place within 400 ms selects the word, a third the line with
    /// its break, a fourth is a single click again. A later press, one
    /// elsewhere, or a key in between starts over; a drag after a double
    /// click changes nothing.
    #[test]
    fn double_clicks_select_words_and_triple_clicks_lines() {
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        let (mut ed, mut clip) = editor("one two\nthree, four\n");
        let press = |ed: &mut Editor, at, t| ed.mouse(MouseEvent::Press, Some(at), t);
        press(&mut ed, 5, ms(0));
        assert_eq!((ed.cursor(), ed.selection()), (5, None));
        press(&mut ed, 5, ms(100));
        assert_eq!(selected(&ed), "two");
        ed.mouse(MouseEvent::Drag, Some(0), ms(150));
        assert_eq!(selected(&ed), "two", "no drag after a double click");
        press(&mut ed, 5, ms(200));
        assert_eq!(selected(&ed), "one two\n");
        press(&mut ed, 5, ms(300));
        assert_eq!((ed.cursor(), ed.selection()), (5, None), "fourth: single");
        // Too late, elsewhere, or a key between: single clicks.
        press(&mut ed, 5, ms(1000));
        press(&mut ed, 5, ms(1400));
        assert_eq!(ed.selection(), None, "400 ms apart");
        press(&mut ed, 5, ms(2000));
        press(&mut ed, 6, ms(2100));
        assert_eq!((ed.cursor(), ed.selection()), (6, None), "elsewhere");
        press(&mut ed, 6, ms(3000));
        keys(&mut ed, &mut clip, [Key::Esc]);
        press(&mut ed, 6, ms(3100));
        assert_eq!(ed.selection(), None, "a key between");
        // A space run and a punctuation mark are words; past the line's
        // end there is none.
        let double = |ed: &mut Editor, at, t: u64| {
            press(ed, at, ms(t));
            press(ed, at, ms(t + 1));
        };
        double(&mut ed, 3, 5000);
        assert_eq!(selected(&ed), " ");
        double(&mut ed, 13, 6000);
        assert_eq!(selected(&ed), ",");
        double(&mut ed, 7, 7000);
        assert_eq!((ed.cursor(), ed.selection()), (7, None));
        // Typing replaces the word.
        double(&mut ed, 8, 8000);
        typed(&mut ed, &mut clip, "3");
        assert_eq!(ed.text(), "one two\n3, four\n");
        // The last line has no break; `\r\n` is taken whole; accents stay
        // with their letter.
        let (mut ed, _) = editor("ab\r\ncd\ne\u{301}x");
        for t in 0..3 {
            press(&mut ed, 0, ms(t));
        }
        assert_eq!(selected(&ed), "ab\r\n");
        // Byte 8 starts the accent, inside the grapheme `e\u{301}`.
        for t in 10..13 {
            press(&mut ed, 8, ms(t));
        }
        assert_eq!(selected(&ed), "e\u{301}x");
        double(&mut ed, 8, 100);
        assert_eq!(selected(&ed), "e\u{301}x");
        // Not a char boundary (inside the accent's two bytes): ignored.
        press(&mut ed, 4, ms(200));
        press(&mut ed, 9, ms(1000));
        assert_eq!((ed.cursor(), ed.selection()), (4, None));
    }

    /// Found by the property test: a redo that replaced `a` by `é` put
    /// the cursor at a position from before the change, inside the `é`.
    #[test]
    fn undo_and_redo_leave_the_cursor_on_a_boundary() {
        let (mut ed, mut clip) = editor("");
        typed(&mut ed, &mut clip, "\na");
        ed.key(Key::Ctrl('c'), &mut clip);
        typed(&mut ed, &mut clip, "\u{301}");
        ed.key(Key::Backspace, &mut clip);
        typed(&mut ed, &mut clip, "é");
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!((ed.text(), ed.cursor()), ("\na", 2));
        ed.key(Key::Ctrl('y'), &mut clip);
        assert_eq!((ed.text(), ed.cursor()), ("\né", 3));
    }

    #[test]
    fn save_view_and_close_guard_unsaved_changes() {
        let (mut ed, mut clip) = editor("x");
        assert_eq!(ed.key(Key::Ctrl('e'), &mut clip), EditorAction::View);
        assert_eq!(ed.key(Key::Ctrl('q'), &mut clip), EditorAction::Close);
        // Unsaved: Ctrl+Q saves first; if that fails, Ctrl+Q right after
        // closes.
        typed(&mut ed, &mut clip, "y");
        assert_eq!(
            ed.key(Key::Ctrl('q'), &mut clip),
            EditorAction::SaveAndClose
        );
        // Any other key disarms it.
        ed.key(Key::Left, &mut clip);
        assert_eq!(
            ed.key(Key::Ctrl('q'), &mut clip),
            EditorAction::SaveAndClose
        );
        assert_eq!(ed.key(Key::Ctrl('q'), &mut clip), EditorAction::Close);
        assert_eq!(ed.key(Key::Ctrl('s'), &mut clip), EditorAction::Save);
        ed.saved();
        assert_eq!(ed.key(Key::Ctrl('q'), &mut clip), EditorAction::Close);
    }

    #[test]
    fn refusals_and_too_large_pastes_say_so() {
        let (mut ed, mut clip) = editor("");
        let paste = |text: &str, cut| Key::Paste {
            text: Zeroizing::new(text.into()),
            cut,
            cleaned: false,
        };
        // A paste the decoder had to cut is refused whole.
        ed.key(paste("start of a huge paste", true), &mut clip);
        assert_eq!(ed.text(), "");
        assert_eq!(ed.notice(), Some(PASTE_TOO_LARGE));
        assert!(!ed.is_dirty());
        ed.key(paste("a\n\tb", false), &mut clip);
        assert_eq!(ed.text(), "a\n\tb");
        // Found by review: an empty paste deleted the selection.
        ed.key(Key::Ctrl('a'), &mut clip);
        let empty = Key::Paste {
            text: Zeroizing::new(String::new()),
            cut: false,
            cleaned: false,
        };
        ed.key(empty, &mut clip);
        assert_eq!(ed.text(), "a\n\tb");

        let full = "a".repeat(crate::vault::codec::MAX_BODY_BYTES);
        let (mut ed, mut clip) = editor(&full);
        typed(&mut ed, &mut clip, "b");
        assert_eq!(ed.text().len(), full.len());
        assert_eq!(ed.notice(), Some(FULL));
        assert!(!ed.is_dirty());
    }

    /// A cleaned paste goes in and says so until the next key; a clean
    /// one says nothing; a cleaned paste into a full note says only that
    /// the note is full; Ctrl+Z takes the paste back whole.
    #[test]
    fn cleaned_pastes_say_so() {
        let paste = |text: &str, cleaned| Key::Paste {
            text: Zeroizing::new(text.into()),
            cut: false,
            cleaned,
        };
        let (mut ed, mut clip) = editor("x");
        ed.key(paste("plain", false), &mut clip);
        assert_eq!(ed.notice(), None);
        ed.key(paste("ab", true), &mut clip);
        assert_eq!(ed.text(), "plainabx");
        assert_eq!(ed.notice(), Some(PASTE_CLEANED));
        ed.key(Key::Ctrl('z'), &mut clip);
        assert_eq!(ed.text(), "plainx");
        assert_eq!(ed.notice(), None);

        let full = "a".repeat(crate::vault::codec::MAX_BODY_BYTES);
        let (mut ed, mut clip) = editor(&full);
        ed.key(paste("b", true), &mut clip);
        assert_eq!(ed.notice(), Some(FULL));
    }

    fn any_key() -> impl Strategy<Value = Key> {
        prop_oneof![
            prop::sample::select(
                &[
                    'a', 'p', 'é', ' ', '😀', '\u{301}', '(', ')', '[', ']', '#', '^'
                ][..]
            )
            .prop_map(Key::Char),
            prop::sample::select(&['a', 'c', 'x', 'v', 'z', 'y', 'q', 's', 'e'][..])
                .prop_map(Key::Ctrl),
            prop::sample::select(
                &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17][..]
            )
            .prop_map(|i| match i {
                0 => Key::Left,
                1 => Key::Right,
                2 => Key::Up,
                3 => Key::Down,
                4 => Key::Home,
                5 => Key::End,
                6 => Key::PageUp,
                7 => Key::PageDown,
                8 => Key::ShiftLeft,
                9 => Key::ShiftRight,
                10 => Key::ShiftUp,
                11 => Key::ShiftDown,
                12 => Key::ShiftHome,
                13 => Key::Enter,
                14 => Key::Backspace,
                15 => Key::Tab,
                16 => Key::Esc,
                _ => Key::Delete,
            }),
        ]
    }

    /// A key, or a mouse event on a text position (picked among the
    /// text's graphemes) and maybe on a row of the list.
    #[derive(Debug)]
    enum Input {
        Key(Key),
        Mouse(MouseEvent, usize, Option<usize>),
    }

    fn any_input() -> impl Strategy<Value = Input> {
        let event = prop::sample::select(
            &[
                MouseEvent::Press,
                MouseEvent::Drag,
                MouseEvent::Release,
                MouseEvent::WheelUp,
                MouseEvent::WheelDown,
                MouseEvent::Move,
            ][..],
        );
        prop_oneof![
            4 => any_key().prop_map(Input::Key),
            1 => (event, any::<usize>(), prop::option::of(0..10usize))
                .prop_map(|(event, at, row)| Input::Mouse(event, at, row)),
        ]
    }

    proptest! {
        /// Any keys and mouse events on any text, through `key_in` and
        /// `mouse_in` with link suggestions (on every kind of list):
        /// no panic, the cursor and selection ends stay inside the text on
        /// grapheme boundaries, and an open list is valid (brackets
        /// included: they pair, step over, delete in pairs and wrap).
        #[test]
        fn any_keys_keep_cursor_and_selection_valid(
            text in "[ab \r\n.é😀\u{301}()\\[\\]]{0,30}",
            inputs in prop::collection::vec(any_input(), 0..60),
            prefix in prop::sample::select(vec!["", "[[", "[[#", "[[#^", "[[pa#", "[[pa#^"]),
        ) {
            // A heading and blocks of its own, for `[[#` and `[[#^`.
            let text = format!("{text}\n\n# Own head\n\nown para ^o1\n\nown plain\n");
            let (mut ed, mut clip) = editor(&text);
            // More notes than the list shows, some starting with `p`.
            let names = ["pa", "pb", "a/pc", "b/pa", "pe", "pf", "pg", "ph", "pi", "x"];
            let notes = crate::notes::tests::notes(
                names
                    .iter()
                    .zip(1u8..)
                    .map(|(name, id)| {
                        let (folder, title) = name.rsplit_once('/').unwrap_or(("", name));
                        // Headings to list after `[[pa#`, one that cannot
                        // be linked (`]`).
                        crate::notes::tests::note(
                            id,
                            folder,
                            title,
                            "# pa\n## a p\n# x]y\n\npara ^p1\n\nplain a\n",
                        )
                    })
                    .collect(),
            );
            // Often into a heading or block list first: random keys alone
            // seldom type `[[#^`.
            let inputs = prefix.chars().map(|c| Input::Key(Key::Char(c))).chain(inputs);
            for input in inputs {
                // Up, Down and Esc, and the wheel over an open list,
                // never change the text.
                let open = ed.suggestions().map_or(0, |list| list.entries.len());
                let moves_list = open > 0
                    && match &input {
                        Input::Key(key) => matches!(key, Key::Up | Key::Down | Key::Esc),
                        Input::Mouse(event, _, row) => {
                            row.is_some_and(|row| row < open)
                                && matches!(event, MouseEvent::WheelUp | MouseEvent::WheelDown)
                        }
                    };
                let before = ed.text().to_owned();
                match input {
                    Input::Key(key) => {
                        ed.key_in(key, &mut clip, &notes);
                    }
                    Input::Mouse(event, at, row) => {
                        let starts: Vec<usize> = ed
                            .text()
                            .grapheme_indices(true)
                            .map(|(i, _)| i)
                            .chain([ed.text().len()])
                            .collect();
                        let at = starts[at % starts.len()];
                        ed.mouse_in(event, Some(at), row, Instant::now(), &notes);
                    }
                }
                if moves_list {
                    prop_assert_eq!(ed.text(), before.as_str());
                }
                if let Some(list) = ed.suggestions() {
                    prop_assert!(!list.entries.is_empty());
                    prop_assert!(list.highlight < list.entries.len());
                    prop_assert!(list.top <= list.highlight);
                    prop_assert!(list.highlight < list.top + suggest::ROWS);
                    // The edited text's blocks, kept and moved while typing
                    // in the link, are those a fresh parse finds.
                    if matches!(list.source, suggest::Source::Blocks(None)) {
                        let kept: Vec<_> =
                            ed.blocks.iter().map(|b| (b.text.clone(), b.id.clone())).collect();
                        let fresh: Vec<_> = crate::md::blocks::blocks(ed.text())
                            .into_iter()
                            .map(|b| (b.text, b.id))
                            .collect();
                        prop_assert_eq!(kept, fresh);
                    }
                    // Every entry has its text: a note, heading or block.
                    prop_assert!((0..list.entries.len()).all(|i| ed.suggestion_label(i, &notes).is_some()));
                    prop_assert!(suggest::target(ed.text(), ed.cursor()).is_some());
                }
                let len = ed.text().len();
                prop_assert!(ed.cursor() <= len && ed.text().is_char_boundary(ed.cursor()));
                let on_grapheme = |at: usize| {
                    at == len || ed.text().grapheme_indices(true).any(|(i, _)| i == at)
                };
                prop_assert!(on_grapheme(ed.cursor()), "cursor inside a grapheme");
                if let Some(range) = ed.selection() {
                    prop_assert!(range.end <= len);
                    prop_assert!(on_grapheme(range.start), "selection starts inside a grapheme");
                    prop_assert!(on_grapheme(range.end), "selection ends inside a grapheme");
                }
            }
        }
    }

    /// What the block menu's test does: a key, a right click at an
    /// offset (snapped to a grapheme), or a mouse event on a menu entry
    /// or off the menu.
    #[derive(Debug)]
    enum MenuInput {
        Key(Key),
        Open(usize),
        Mouse(MouseEvent, Option<menu::Hit>),
    }

    fn any_menu_input() -> impl Strategy<Value = MenuInput> {
        let event = prop::sample::select(
            &[
                MouseEvent::Press,
                MouseEvent::Drag,
                MouseEvent::Release,
                MouseEvent::WheelUp,
                MouseEvent::WheelDown,
                MouseEvent::Move,
                MouseEvent::RightPress,
            ][..],
        );
        // Past the entries too: the menu must refuse those.
        let hit = prop::option::of(prop_oneof![
            (0..10usize).prop_map(menu::Hit::Main),
            (0..16usize).prop_map(menu::Hit::Sub),
            (0..8usize, 0..8usize).prop_map(|(c, r)| menu::Hit::Grid(c, r)),
        ]);
        prop_oneof![
            3 => any_key().prop_map(MenuInput::Key),
            1 => any::<usize>().prop_map(MenuInput::Open),
            3 => (event, hit).prop_map(|(event, hit)| MenuInput::Mouse(event, hit)),
        ]
    }

    proptest! {
        /// The block menu (decision 0085) under any keys, right clicks
        /// and mouse events on any live note: no panic; the menu and the
        /// link list are never open together; the menu's indexes stay in
        /// its entries; whatever the menu itself takes only inserts text
        /// (every byte before it kept, in order, around one insertion);
        /// the cursor stays on a grapheme boundary.
        #[test]
        fn the_block_menu_only_inserts(
            text in "[ab \r\n|#>`$é\u{301}-]{0,40}",
            inputs in prop::collection::vec(any_menu_input(), 0..60),
        ) {
            let (mut ed, mut clip) = editor(&text);
            ed.set_live(true);
            let notes = crate::notes::tests::notes(Vec::new());
            for input in inputs {
                let before = ed.text().to_owned();
                let taken = match input {
                    // As `key_in` does: the menu first.
                    MenuInput::Key(key) => {
                        if ed.menu_key(&key).is_some() {
                            true
                        } else {
                            ed.key_in(key, &mut clip, &notes);
                            false
                        }
                    }
                    MenuInput::Open(at) => {
                        let starts: Vec<usize> = ed
                            .text()
                            .grapheme_indices(true)
                            .map(|(i, _)| i)
                            .chain([ed.text().len()])
                            .collect();
                        ed.open_menu(starts[at % starts.len()], (0, 0));
                        false
                    }
                    MenuInput::Mouse(event, hit) => ed.menu_mouse(event, hit),
                };
                let after = ed.text();
                if taken {
                    let kept_start = before
                        .bytes()
                        .zip(after.bytes())
                        .take_while(|(a, b)| a == b)
                        .count();
                    let kept_end = before
                        .bytes()
                        .rev()
                        .zip(after.bytes().rev())
                        .take_while(|(a, b)| a == b)
                        .count()
                        .min(before.len() - kept_start);
                    prop_assert_eq!(kept_start + kept_end, before.len(), "{:?} to {:?}", before, after);
                }
                prop_assert!(ed.menu().is_none() || ed.suggestions().is_none());
                if let Some(open) = ed.menu() {
                    prop_assert!(open.main < menu::MAIN.len());
                    if let Some(i) = open.sub {
                        prop_assert!(open.submenu().is_some_and(|entries| i < entries.len()));
                    }
                }
                let len = after.len();
                prop_assert!(ed.cursor() <= len && after.is_char_boundary(ed.cursor()));
                let on_grapheme = |at: usize| {
                    at == len || after.grapheme_indices(true).any(|(i, _)| i == at)
                };
                prop_assert!(on_grapheme(ed.cursor()), "cursor inside a grapheme");
            }
        }
    }

    /// Each table's rows and each row's cells, as the view boxes them.
    fn table_shapes(text: &str) -> Vec<Vec<usize>> {
        live::parse(text, true)
            .layout
            .tables
            .iter()
            .map(|t| t.rows.iter().map(|(_, cells)| cells.len()).collect())
            .collect()
    }

    /// The keys that broke live tables (decision 0086, step TF6), at the
    /// start, inside and at the end of every cell: none changes the
    /// table's rows or cells now. A `|` goes in as `\|`, Enter moves to
    /// the cell below (a new row from the last), Backspace and Delete at a
    /// cell's edge do nothing, a paste of lines and an edit over cells are
    /// refused with a notice, and whole rows may still be deleted.
    #[test]
    fn keys_never_break_a_live_table() {
        let table = "before\n\n| ab | cd |\n| --- | --- |\n| ef | gh |\n\nafter";
        let want = table_shapes(table);
        let paste = |t: &str| Key::Paste {
            text: Zeroizing::new(t.to_owned()),
            cut: false,
            cleaned: false,
        };
        let ops = || -> Vec<Vec<Key>> {
            vec![
                vec![Key::Enter],
                vec![Key::Backspace, Key::Backspace, Key::Backspace],
                vec![Key::Delete, Key::Delete, Key::Delete],
                vec![Key::Char('|')],
                vec![Key::Char('\\'), Key::Char('|')],
                vec![paste("a\nb")],
                vec![paste("x|y")],
                vec![Key::ShiftEnd, Key::Delete],
                vec![Key::ShiftDown, Key::Delete],
                vec![
                    Key::ShiftRight,
                    Key::ShiftRight,
                    Key::ShiftRight,
                    Key::ShiftRight,
                    Key::Char('z'),
                ],
                vec![Key::ShiftUp, Key::Ctrl('x')],
            ]
        };
        let cells: Vec<usize> = ["ab |", "cd |", "ef |", "gh |"]
            .iter()
            .map(|c| table.find(c).unwrap())
            .collect();
        for n in 0..ops().len() {
            for &cell in &cells {
                for at in [cell, cell + 1, cell + 2] {
                    let (mut ed, mut clip) = editor(table);
                    ed.set_live(true);
                    ed.jump_to(at);
                    for key in ops().swap_remove(n) {
                        ed.key(key, &mut clip);
                    }
                    let got = table_shapes(ed.text());
                    // Enter from the last row adds a full row.
                    let grown = got.len() == 1
                        && got[0].len() == want[0].len() + 1
                        && got[0][..want[0].len()] == want[0][..];
                    assert!(got == want || grown, "op {n} at {at}: {:?}", ed.text());
                }
            }
        }
        let (mut ed, mut clip) = editor(table);
        ed.set_live(true);
        let ab = table.find("ab").unwrap();
        // `|` escaped; Enter to the cell below, at its text's end.
        ed.jump_to(ab + 1);
        ed.key(Key::Char('|'), &mut clip);
        assert!(ed.text().contains("| a\\|b | cd |"));
        ed.key(Key::Enter, &mut clip);
        assert_eq!(ed.cursor(), ed.text().find("ef |").unwrap() + 2);
        // A paste of lines: refused, said.
        ed.key(paste("1\n2"), &mut clip);
        assert_eq!(ed.notice(), Some(cells::guard::ONE_LINE));
        // A selection over two cells: refused, said; the selection stays.
        ed.jump_to(ed.text().find("ef |").unwrap());
        keys(&mut ed, &mut clip, (0..5).map(|_| Key::ShiftRight));
        let selected_before = ed.selection();
        ed.key(Key::Delete, &mut clip);
        assert_eq!(ed.notice(), Some(cells::guard::CROSSES));
        assert_eq!(ed.selection(), selected_before);
        // A cut over two cells: refused, and nothing copied.
        clip.set("kept");
        ed.key(Key::Ctrl('x'), &mut clip);
        assert_eq!(
            (ed.notice(), clip.get()),
            (Some(cells::guard::CROSSES), Some("kept"))
        );
        // Backspace at a cell's start: nothing, no notice.
        let text = ed.text().to_owned();
        ed.jump_to(text.find("cd").unwrap());
        ed.key(Key::Backspace, &mut clip);
        assert_eq!((ed.text(), ed.notice()), (text.as_str(), None));
        // A whole row with its line break, selected: deleted.
        let row = text.find("| ef").unwrap();
        ed.select(row..text.find("\n\nafter").unwrap() + 1);
        ed.key(Key::Delete, &mut clip);
        assert_eq!(table_shapes(ed.text()), [vec![2]]);
        // In a link being typed, `|` is refused: it would split the cell.
        let (mut ed, mut clip) = editor(table);
        ed.set_live(true);
        ed.jump_to(table.find("cd").unwrap() + 2);
        typed(&mut ed, &mut clip, "[[pl");
        ed.key(Key::Char('|'), &mut clip);
        assert_eq!(ed.notice(), Some(TABLE_ALIAS));
        assert!(ed.text().contains("| cd[[pl]] |"));
    }

    /// Keys for `live_tables_survive_any_keys`: moves, selections, cut,
    /// copy and paste, Tab, Enter, undo, risky characters and pastes.
    fn any_table_key() -> impl Strategy<Value = Key> {
        let fixed = |i: usize| match i {
            0 => Key::Enter,
            1 => Key::Tab,
            2 => Key::BackTab,
            3 => Key::Backspace,
            4 => Key::Delete,
            5 => Key::Left,
            6 => Key::Right,
            7 => Key::Up,
            8 => Key::Down,
            9 => Key::Home,
            10 => Key::End,
            11 => Key::ShiftLeft,
            12 => Key::ShiftRight,
            13 => Key::ShiftUp,
            14 => Key::ShiftDown,
            15 => Key::ShiftHome,
            16 => Key::ShiftEnd,
            17 => Key::Ctrl('c'),
            18 => Key::Ctrl('x'),
            19 => Key::Ctrl('v'),
            20 => Key::Ctrl('z'),
            _ => Key::Ctrl('y'),
        };
        const CHARS: [char; 10] = ['a', ' ', '|', '\\', '-', '#', '>', '`', '[', ']'];
        prop_oneof![
            4 => (0..22usize).prop_map(fixed),
            3 => (0..CHARS.len()).prop_map(|i| Key::Char(CHARS[i])),
            1 => "[a|\\\\\n -]{1,4}".prop_map(|t| Key::Paste {
                text: Zeroizing::new(t),
                cut: false,
                cleaned: false,
            }),
        ]
    }

    proptest! {
        /// Any keys in a live table (selections, cut, paste, Tab, Enter,
        /// undo included), while the cursor is in it: unless a selection
        /// held the whole table, it stays one table, every row as wide as
        /// the header, as the view counts cells.
        #[test]
        fn live_tables_survive_any_keys(
            table in prop::sample::select(vec![
                "| ab | cd |\n| --- | --- |\n| ef | gh |",
                "| a | b | c |\n| :-- | :-: | --: |\n| d | e | f |\n| g | h | i |",
                "> | ab | cd |\n> | --- | --- |\n> | ef | gh |",
            ]),
            start in 0..8usize,
            inputs in prop::collection::vec(any_table_key(), 0..40),
        ) {
            let text = format!("before\n\n{table}\n\nafter");
            let columns = table_shapes(&text)[0][0];
            let (mut ed, mut clip) = editor(&text);
            ed.set_live(true);
            // Into one of its cells first.
            let cells: Vec<usize> = text.match_indices(|c: char| c.is_ascii_lowercase()).map(|(i, _)| i).filter(|&i| text[..i].contains('|')).collect();
            ed.jump_to(cells[start % cells.len()]);
            for key in inputs {
                // Out of the table: lines typed under it join it, as
                // Markdown reads them; not the guards' to stop.
                if cells::Cells::around(ed.text(), ed.cursor()).is_none() {
                    return Ok(());
                }
                // A selection holding the whole table: it may go.
                let span = {
                    let t = ed.text();
                    let first = t.find('|').unwrap_or(0);
                    let first = t[..first].rfind('\n').map_or(0, |i| i + 1);
                    let last = t.rfind('|').unwrap_or(t.len());
                    first..last
                };
                if ed.selection().is_some_and(|s| s.start <= span.start && s.end > span.end) {
                    return Ok(());
                }
                ed.key(key, &mut clip);
                let shapes = table_shapes(ed.text());
                prop_assert_eq!(shapes.len(), 1, "{:?}", ed.text());
                prop_assert!(
                    shapes[0].iter().all(|&cells| cells == columns),
                    "{:?}: {:?}", shapes, ed.text()
                );
            }
        }
    }
}
