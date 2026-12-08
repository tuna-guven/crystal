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
//!
//! Live mode's parse of the text is kept until the text changes
//! (`parsed`, step PT2): tables, their guard, re-padding and the screen
//! share it, so a key that moves the cursor parses nothing and an edit
//! parses once.

mod brackets;
pub mod buffer;
mod cells;
pub mod live;
pub mod menu;
mod motion;
mod repad;
pub mod suggest;
pub mod view;

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

use crate::screens::shell::keys::Key;
use crate::ui::clipboard::Clipboard;
use brackets::pair_of;
use buffer::{Buffer, EditError};

/// Live mode's parse of the text (`live::parse`), with the text's version
/// and the indent it was made at (step PT2). Offsets and styles only,
/// never note text.
struct Kept {
    version: u64,
    indent: bool,
    parsed: Rc<live::Parsed>,
}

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
    /// The last parse (`parsed`), while its version is the text's. A
    /// `Cell`, taken and put back, so a lookup through `&self` can never
    /// fail on a borrow.
    kept: Cell<Option<Kept>>,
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
            random: crate::storage::crypto::fill_random,
            block_request: None,
            own: None,
            markdown: true,
            live: false,
            kept: Cell::new(None),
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

    /// The text parsed for live mode, its sections indented or not
    /// (`live::parse`): the kept parse while the text is unchanged, else
    /// a new one, kept (step PT2).
    pub fn parsed(&self, indent: bool) -> Rc<live::Parsed> {
        self.kept_parse(Some(indent))
    }

    /// The kept parse, whatever its indent: tables, their guard and
    /// re-padding read only offsets and cells, which the indent never
    /// changes (it only sets columns).
    pub(crate) fn parsed_any(&self) -> Rc<live::Parsed> {
        self.kept_parse(None)
    }

    fn kept_parse(&self, indent: Option<bool>) -> Rc<live::Parsed> {
        let version = self.buffer.version();
        let kept = self.kept.take();
        let wanted = indent.or(kept.as_ref().map(|k| k.indent)).unwrap_or(true);
        let parsed = match kept {
            Some(k) if k.version == version && k.indent == wanted => k.parsed,
            _ => Rc::new(live::parse(self.text(), wanted)),
        };
        self.kept.set(Some(Kept {
            version,
            indent: wanted,
            parsed: Rc::clone(&parsed),
        }));
        parsed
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
        self.notice = Some(crate::screens::pager::WEB_LINK);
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
}

mod block_menu;
mod edits;
mod mouse;
#[cfg(test)]
mod tests;
