//! The viewer: a note, rendered full screen (decision 0033). It opens
//! only from the editor, with Ctrl+E (decision 0087 removed `view NAME`).
//!
//! The title on the top row, the note below, a key line at the bottom.
//! There is no cursor (decision 0076): j/k and the arrows scroll a row,
//! Space and PgDn/PgUp a screen, g/G or Home/End to the ends. n and N
//! select the next and previous `[[link]]` and scroll it into view,
//! Enter follows it (to a note, a heading or a `^block`), Backspace goes
//! back. Tab folds the section the top row is in (hides the lines up to
//! the next heading of its level or higher) or unfolds it; a folded
//! heading ends in ` …`. A callout written `[!type]-` or `[!type]+` folds
//! the same way, by its title; `-` starts folded (MD9). Folds last while the note is shown and are never
//! saved; a jump or a link selected inside a fold opens it. b lists the
//! notes linking here. y copies the first note line shown, as written
//! (Markdown included), into Crystal's own clipboard, Y the whole note
//! (decision 0041); the editor's Ctrl+V
//! pastes it. q or Esc
//! returns to the shell, or to the editor first while it holds unsaved
//! changes (`app.rs`).
//!
//! What it shows is a preview: the editor's current text, unsaved
//! changes included, rendered in place of the saved note and marked
//! "preview" on the top row. Ctrl+E goes back to the editor, at the line
//! being read. Notes reached by following a link show their saved text,
//! and Ctrl+E there edits that note (once the editor's changes are
//! saved; decision 0045). Links resolve against the saved notes.
//!
//! Like the shell, it is terminal-free: keys in, frames out. A page is
//! rendered for the current width and again after a resize.

use zeroize::Zeroizing;

use crate::md::render::{Clickable, Page};
use crate::notes::index::Notes;
use crate::screens::shell::keys::Key;
use crate::ui::grid::{Color, Mods, Style};
use crate::ui::layout::Rect;
use crate::ui::widgets::Bar;

/// The title bar: the note's name in bold on the terminal's background.
const TITLE: Style = Style::PLAIN.mods(Mods::BOLD);
const HINT: Style = Style::PLAIN.mods(Mods::DIM);
pub const NOTICE: Style = Style::PLAIN.fg(Color::Yellow);
const SELECTED: Style = Style::PLAIN.mods(Mods::REVERSED);
/// Columns left of the note: a heading's marker and a space. The
/// editor's live mode leaves the same columns, so lines start where the
/// viewer draws them.
pub const GUTTER: u16 = 2;

/// 1 when `column` reaches the right edge of `screen`, else 0: the text
/// then ends one column short of the edge, so the viewer and the editor's
/// live mode wrap at the same width; the editor draws its cursor after a
/// full row in that column, or right of the column when there is room.
pub fn kept_column(screen: Rect, column: Rect) -> u16 {
    u16::from(column.right() >= screen.right())
}
/// A heading's marker in the gutter, shown only while the mouse is over
/// it: `v` for an open section, `>` for a folded one; a click folds or
/// unfolds it. Bold orange (256-color 208), to find at a glance
/// (decision 0076). The editor's live mode draws the same.
pub const MARKER: Style = Style::PLAIN.fg(Color::Indexed(215)).mods(Mods::BOLD);
/// Shown on a click on a web link, after its address: the terminal opens
/// it, never Crystal (decisions 0054, 0076).
pub const WEB_LINK: &str = "Web links open with Ctrl+click: the terminal opens them, not Crystal.";
/// Rows one step of the mouse wheel scrolls (as in the editor, 0073).
const WHEEL_ROWS: usize = 3;
const HINTS: &str = "q shell · j/k scroll · Tab fold · n/N links · Enter follow · \
                     Backspace previous · b backlinks · y/Y copy line/note · Ctrl+E edit";

/// After a key: stay, or go back to the shell.
#[derive(Debug, PartialEq, Eq)]
pub enum PagerAction {
    Stay,
    Close,
    /// Copy this note into Crystal's own clipboard.
    Copy(usize),
    /// Copy this line (numbered as `model::lines` does) of this note into
    /// Crystal's own clipboard.
    CopyLine(usize, u32),
    /// Ctrl+E: edit this note (or go back to the editor it previews).
    Edit(usize),
}

/// Where to scroll once the page is rendered.
enum Jump {
    Heading(Zeroizing<String>),
    Block(Zeroizing<String>),
    /// The first row showing this note line or a later one, put on this
    /// screen row of the note (negative: above the screen), so the
    /// editor's Ctrl+E shows its cursor's line where it was.
    Line(usize, isize),
}

/// The list `b` shows: the notes linking here, and which is selected.
struct Backlinks {
    notes: Vec<usize>,
    selected: usize,
}

/// Where a note left by following a link was: the viewer's scroll, or,
/// left in the editor, the note line on its top row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Scroll(usize),
    Line(u32),
}

/// The notes left by following links, last last: one history for the
/// viewer and the editor, kept across Ctrl+E, so Backspace goes back
/// however a note was reached.
pub type History = Vec<(usize, Spot)>;

pub struct Pager {
    note: usize,
    history: History,
    page: Option<Page>,
    /// The text's width the page was rendered for, gutter and kept
    /// column (`kept_column`) left out.
    width: u16,
    /// Whether the page was rendered with indented sections (only when
    /// the readable column is off).
    indented: bool,
    /// The shown line on the top row.
    scroll: usize,
    /// Folded sections, as indices into the page's sections, in order
    /// (step VF1): whether one is folded is a binary search.
    folded: Vec<usize>,
    /// The lines the folds hide, as runs in order, overlapping ones
    /// merged (`refold`): made again whenever `folded` or the page
    /// changes, so stepping over folds reads them by binary search
    /// instead of checking every fold on every line.
    runs: Vec<std::ops::Range<usize>>,
    /// The `[!secret]` callouts shown (MD11), by number; hidden again when
    /// the note is left (Ctrl+E and lock drop the pager).
    secrets: Vec<usize>,
    /// The page is drawn anew on the next frame (a secret shown).
    stale: bool,
    /// Rows the note had when last drawn.
    rows: usize,
    /// The shown line on each row of the note as last drawn, from
    /// `top_row` down: what a mouse report's row points at.
    drawn: Vec<usize>,
    top_row: u16,
    /// The screen row whose heading marker the mouse is over.
    hover: Option<u16>,
    /// The links as last drawn, for clicks.
    clickable: Vec<Clickable>,
    selected: Option<usize>,
    jump: Option<Jump>,
    backlinks: Option<Backlinks>,
    notice: Option<&'static str>,
    /// The address of the web link last clicked, shown with `WEB_LINK`.
    web: Option<Zeroizing<String>>,
    /// The note whose text comes from the editor, not from the vault.
    preview: Option<usize>,
    /// The scrollbar as last drawn, for clicks; `None` when not drawn.
    bar: Option<Bar>,
    /// A drag of the scrollbar's thumb: the row of the thumb it holds.
    grab: Option<u16>,
}

impl Pager {
    pub fn open(note: usize) -> Self {
        Self {
            note,
            history: Vec::new(),
            page: None,
            width: 0,
            indented: false,
            scroll: 0,
            folded: Vec::new(),
            runs: Vec::new(),
            secrets: Vec::new(),
            stale: false,
            rows: 1,
            drawn: Vec::new(),
            top_row: 0,
            hover: None,
            clickable: Vec::new(),
            selected: None,
            jump: None,
            backlinks: None,
            notice: None,
            web: None,
            preview: None,
            bar: None,
            grab: None,
        }
    }

    /// From the editor: shows `note` with the text `draw` is given, the
    /// editor's, instead of the saved one.
    /// The editor's preview of `note`, its note line `line` (from 1) on
    /// screen row `row` of the note, or as near as the page's ends allow.
    pub fn preview(note: usize, line: usize, row: isize) -> Self {
        Self {
            preview: Some(note),
            jump: Some(Jump::Line(line, row)),
            ..Self::open(note)
        }
    }

    /// The first note line (from 1) that starts on a row shown, and that
    /// row (from 0, below the title): where Ctrl+E puts the editor's
    /// screen, so it shows what was being read (no jump). `None` before
    /// the first frame or with no note line shown.
    pub fn top_line(&self) -> Option<(u32, usize)> {
        let page = self.page.as_ref()?;
        self.drawn
            .iter()
            .enumerate()
            .find_map(|(row, &index)| Some((page.number(index)?, row)))
    }

    /// The history this viewer goes back through (from the editor).
    pub fn with_history(mut self, history: History) -> Self {
        self.history = history;
        self
    }

    /// The history as it is now (for the editor Ctrl+E opens).
    pub fn history(&self) -> &History {
        &self.history
    }

    fn lines(&self) -> usize {
        self.page.as_ref().map_or(0, Page::line_count)
    }

    pub fn key(&mut self, key: Key, notes: &Notes) -> PagerAction {
        // Mouse reports (decision 0076).
        if let Key::Mouse { event, column, row } = key {
            return self.mouse(event, column, row, notes);
        }
        let key = key.without_shift();
        self.notice = None;
        self.web = None;
        if let Some(list) = &mut self.backlinks {
            match key {
                Key::Up | Key::Char('k') => list.selected = list.selected.saturating_sub(1),
                Key::Down | Key::Char('j') => {
                    list.selected = (list.selected + 1).min(list.notes.len().saturating_sub(1));
                }
                Key::Enter => {
                    if let Some(&note) = list.notes.get(list.selected) {
                        self.backlinks = None;
                        self.go(note, None);
                    }
                }
                Key::Esc | Key::Char('b' | 'q') => self.backlinks = None,
                _ => {}
            }
            return PagerAction::Stay;
        }
        let page = self.rows.max(1);
        match key {
            Key::Char('q') | Key::Esc => return PagerAction::Close,
            Key::Char('y') => {
                let page = self.page.as_ref();
                match page.and_then(|p| self.on_screen().find_map(|line| p.note_line(line))) {
                    Some(line) => return PagerAction::CopyLine(self.note, line),
                    None => self.notice = Some("No line here to copy."),
                }
            }
            Key::Char('Y') => return PagerAction::Copy(self.note),
            Key::Ctrl('e') => return PagerAction::Edit(self.note),
            Key::Char('j') | Key::Down => self.scroll_by(1, true),
            Key::Char('k') | Key::Up => self.scroll_by(1, false),
            Key::Char(' ') | Key::PageDown => self.scroll_by(page, true),
            Key::PageUp => self.scroll_by(page, false),
            Key::Char('g') | Key::Home => self.scroll = 0,
            Key::Char('G') | Key::End => self.scroll = self.max_scroll(),
            Key::Tab => self.fold(),
            Key::Char('n') => self.select(true),
            Key::Char('N') => self.select(false),
            Key::Enter => self.follow(notes),
            Key::Backspace | Key::Left | Key::Char('h') => self.back(),
            Key::Char('b') => {
                let list = notes.backlinks(self.note);
                if list.is_empty() {
                    self.notice = Some("No note links here.");
                } else {
                    self.backlinks = Some(Backlinks {
                        notes: list,
                        selected: 0,
                    });
                }
            }
            _ => {}
        }
        PagerAction::Stay
    }

    /// Shows `notice` on the bottom line until the next key.
    pub fn tell(&mut self, notice: &'static str) {
        self.notice = Some(notice);
    }
}

mod draw;

pub use draw::put_notice;
mod links;
mod scroll;
#[cfg(test)]
mod tests;
