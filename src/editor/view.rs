//! The editor's screen (decision 0045): the note's
//! name on the top row, the text below, a key line at the bottom.
//!
//! The text is drawn as written, never rendered, except in live mode
//! (`edit` of a Markdown note, steps LE1 to LE7, LR1, LI2): there the
//! text is drawn as `live::parse` says, its markup hidden (zero columns)
//! or replaced by a fixed string, its text styled, except the elements
//! the cursor touches or the selection overlaps, drawn as written; each row starts
//! with the viewer's prefix for its line (`live::layout`), which stands
//! in for the line's leading markup unless the cursor is in it, and a
//! code line ends in its block's gray box; every grapheme shown still goes through the checks below. The
//! runs are made again on every frame, so a note over `LIVE_MAX` is drawn
//! as written. It wraps by grapheme: a
//! row ends where the next grapheme would not fit, or at a line break.
//! One column on the right stays free for the cursor at a row's end. A tab
//! advances to the next multiple of 4 columns. A control or BiDi character,
//! a grapheme of no width, or one that carries an invisible character
//! (`hides_something`) is drawn spelled out as a dimmed `<U+XXXX>`
//! (decision 0037): nothing hidden reaches the
//! terminal or disguises the text, and every cursor position is visible.
//! The terminal's own cursor stays hidden; the cursor is a reversed,
//! underlined cell, and the selection is reversed; a cursor just outside
//! the selection is only underlined.
//!
//! A gutter left of the text shows the line numbers the viewer shows
//! (`model::lines`, decision 0055): dim, right-aligned, on the first row
//! of each line with text; none on blank lines or wrapped rows. It is as
//! wide as the last number, and left out if fewer than `MIN_TEXT` columns
//! would stay for the text, and in live mode, as in the viewer. Its width and first number cost a pass over
//! the text and one over the text above the screen per frame: under 1 ms
//! for 8 MiB of long lines, about 18 ms each for 8 MiB of the shortest
//! (measured in a release build). Accepted, as above: real notes are far
//! smaller, and a kept count would need keeping in step with every edit.
//!
//! The list of link suggestions is drawn over the frame after it
//! (`suggestions.rs`), and so is the block menu (`menu.rs`, decision
//! 0085), which opens only where a block may go (`View::menu_allowed`).
//!
//! The mouse (decision 0073) finds the grapheme drawn at a cell by
//! walking the rows of the last frame again (`View::position_at`), the
//! same walk drawing does: no map of cells is kept.
//!
//! The last column holds a scrollbar (`widgets::Bar`) while the text is
//! longer than the screen, kept free while it is not. It measures in
//! rows, as the viewer does, so the thumb keeps its length and stays
//! under the mouse while the screen scrolls (bytes did not: each screen
//! holds a different number, and the thumb shook). The rows' starts are
//! walked once per layout and kept (`scroll::Measure`): again after an
//! edit or a new width, and in live mode after the cursor moves, about
//! 50 ms per MiB in a release build (on top of live mode's parse). A note
//! over `LIVE_MAX` gets no bar: walking it after every edit would cost
//! too much.
//!
//! Scrolling works from the first row shown, so a key costs the rows on
//! screen and the logical line around the cursor, not the whole note. The
//! cursor's line is walked from its start on every key: linear in that
//! line, so typing in one line of megabytes is slow. Accepted: a cache of
//! row starts would fix it at the cost of state kept in step with every
//! edit, and real notes have short lines.
//!
//! Its parts, one job each (steps RF1 to RF5): `glyph` one grapheme (its
//! width, the escapes of decision 0037); `rows` the row walk every
//! drawing, scroll and click goes through; `look` live mode's look of a
//! frame; `fold` folded sections; `table` boxed tables; `suggestions` the
//! link list; `menu` the block menu. This file keeps `View`: the state between frames, drawing
//! a frame, scrolling, and the mouse.

use std::ops::Range;

mod draw;
mod fold;
mod glyph;
mod look;
mod menu;
mod mouse;
mod rows;
mod scroll;
mod suggestions;
mod table;

pub(super) use table::measurable;

use fold::shift;
use look::{Drawn, Editing, Look};
use rows::{Row, RowStart, line_start, row_start, rows, top_for};
use scroll::{Layout, Measure};
use table::draw_boxed;

use crate::ui::grid::{Color, Mods, Style};
use crate::ui::layout::Rect;
use crate::ui::widgets::Bar;

/// The title bar: the note's name in bold on the terminal's background.
const TITLE: Style = Style::PLAIN.mods(Mods::BOLD);
const HINT: Style = Style::PLAIN.mods(Mods::DIM);
/// The selection's background: a Dracula purple-gray (256-color 60,
/// `#5f5f87`) under each character's own color and look; Alucard's on a
/// light theme (decision 0079).
const SELECTED_BG: Color = Color::Indexed(60);
/// Text in the terminal's own color turns Dracula's foreground (255) on
/// it; colored text keeps its color.
const SELECTED_FG: Color = Color::Indexed(255);

/// `style` selected: on the selection color, in its foreground if it had
/// the terminal's color.
fn selected(style: Style) -> Style {
    let style = style.bg(SELECTED_BG);
    if style.fg == Color::Default {
        style.fg(SELECTED_FG)
    } else {
        style
    }
}
const CURSOR: Style = Style::PLAIN.mods(Mods::REVERSED.union(Mods::UNDERLINED));
/// The cursor just outside a selection (at its end after a drag, a double
/// or a triple click): underlined only, so the cell after the selection
/// does not look selected (decision 0073).
const CURSOR_BESIDE: Style = Style::PLAIN.mods(Mods::UNDERLINED);
const HINTS: &str = "Ctrl+S save · Ctrl+Q close · Ctrl+E view · Ctrl+C/X/V copy, cut, \
                     paste · Ctrl+Z/Y undo, redo";
/// The key line while a list of link suggestions is open: what it lists
/// and its keys (decisions 0045, 0075).
const NOTE_HINTS: &str = "Notes · Up/Down, wheel: choose · Enter, Tab, click: link · Esc close";
const HEADING_HINTS: &str =
    "Headings · Up/Down, wheel: choose · Enter, Tab, click: link · Esc close";
const BLOCK_HINTS: &str = "Blocks · Up/Down, wheel: choose · Enter, Tab, click: link (an ^id \
                           is added if missing) · Esc close";
/// Live mode draws a note only up to this size: the whole note is parsed
/// on every frame, about 62 ms for 1 MiB in a release build (before the
/// line layout, 370 ms for 8 MiB). A larger note is drawn as written.
pub const LIVE_MAX: usize = 1 << 20;
/// Line numbers are shown only if this many columns stay for the text, as
/// in the viewer.
const MIN_TEXT: u16 = 20;
/// What a mouse event in live mode was for (steps LF2, LF3).
#[derive(Debug, PartialEq, Eq)]
pub enum Click {
    /// The view took it: a heading's marker, or the mouse moving.
    Taken,
    /// A heading's marker folded the section the cursor or the selection
    /// is in: the cursor goes to the heading line's end, the selection
    /// dropped, so the fold stays (as in Obsidian).
    Fold { cursor: usize },
    /// A press on a link not drawn as written: its target, where it is
    /// written in the text, whether it is a web link, and whether a
    /// Markdown link to a note (its target a percent-encoded path, LK4).
    Link {
        target: Range<usize>,
        web: bool,
        markdown: bool,
    },
    /// A press on a footnote's number (MD7): the cursor goes to its
    /// definition's text, or back to its first reference.
    Jump { cursor: usize },
    /// A press on a task's box (MD21): the byte between its brackets,
    /// for the editor to toggle.
    Task { at: usize },
    /// The editor's: the cursor, a selection, the wheel.
    Editor,
}

/// Rows one step of the mouse wheel scrolls, as in the viewer (decision
/// 0073); the cursor stays.
const WHEEL_ROWS: usize = 3;

/// Indents are slices of this.
const SPACES: &str = "                                                                ";

/// The editor's scroll position.
#[derive(Default)]
pub struct View {
    /// Where the first row shown starts.
    top: RowStart,
    /// Where the last frame drew the text (right of the gutter); `None`
    /// before the first frame or when the screen had no room for it.
    area: Option<Rect>,
    /// The cell the last frame drew the cursor in, for the suggestion
    /// list; `None` when it was not drawn.
    cursor: Option<(u16, u16)>,
    /// Where the last frame drew the suggestion list, and the list entry
    /// on its first row, for the mouse; `None` when it was not drawn.
    list: Option<(Rect, usize)>,
    /// Where the last frame drew the block menu, for the mouse; `None`
    /// when it was not drawn.
    menu: Option<menu::Shown>,
    /// Live mode: markup styled on lines away from the cursor (steps
    /// LE1 to LE7).
    live: bool,
    /// Live mode's runs, from the last frame; empty when not live.
    look: Look,
    /// Folded headings and callouts, by their line's start (step LF1).
    folds: Vec<usize>,
    /// The first frame folded the `[!type]-` callouts (MD10).
    callouts_folded: bool,
    /// The heading the mouse is over, by its line's start (step LF2).
    hover: Option<usize>,
    /// The section headings the last frame drew: their row and line
    /// start, for the mouse.
    heading_rows: Vec<(u16, usize)>,
    /// The last press was the view's (a marker, a link): its drag and
    /// release are too.
    pressed: bool,
    /// Where the next frame starts (`place`): a line's start and its row.
    place: Option<(usize, usize)>,
    /// Scrolled away from the cursor (the wheel, `place`): the cursor and
    /// selection then. Frames keep `top` until they, or the text, change.
    free: Option<(usize, Option<Range<usize>>)>,
    /// The mouse's column at the last press and at the last press or
    /// drag, and the cursor the next frame found: the selection's band
    /// starts and ends where the mouse did, also right of the text, until
    /// the cursor moves. Columns only: the rows are the selection's ends',
    /// as live mode may lay the rows out anew after the press.
    pointer: Option<(u16, u16, Option<usize>)>,
    /// The scrollbar as last drawn, in rows of the text, for the mouse;
    /// `None` when not drawn.
    bar: Option<Bar>,
    /// A drag of the scrollbar's thumb: the row of the thumb it holds.
    grab: Option<u16>,
    /// The bar's measure: every row's start, kept while the layout holds.
    measure: Measure,
}

impl View {
    /// A view in live mode (a Markdown note's editor).
    pub fn live() -> Self {
        Self {
            live: true,
            ..Self::default()
        }
    }

    /// Folds the section of the heading whose line starts at `heading`,
    /// or unfolds it (step LF1). Takes effect on the next frame, which
    /// drops it if no heading with lines to hide is there, or opens it if
    /// the cursor is inside.
    pub fn toggle_fold(&mut self, heading: usize) {
        match self.folds.iter().position(|&fold| fold == heading) {
            Some(i) => {
                self.folds.remove(i);
            }
            None => self.folds.push(heading),
        }
    }

    /// Whether this view was opened live (a Markdown note).
    pub fn is_live(&self) -> bool {
        self.live
    }

    /// Whether a right click at `at` in `text` may open the block menu
    /// (decision 0085): only in live mode, for a note live mode draws
    /// (`LIVE_MAX`), and not on a line of a fenced or indented code
    /// block, a table, the frontmatter, a callout or display math over
    /// several lines, where a block would land inside it. Parsed afresh from the text, not taken from the
    /// last frame, which may be a key behind.
    pub fn menu_allowed(&self, text: &str, at: usize) -> bool {
        use pulldown_cmark::{Event, Tag};
        if !self.live || text.len() > LIVE_MAX || at > text.len() {
            return false;
        }
        let bytes = text.as_bytes();
        let start = bytes[..at]
            .iter()
            .rposition(|&b| b == b'\n')
            .map_or(0, |i| i + 1);
        let end = bytes[at..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(bytes.len(), |i| at + i);
        // A block's range without its last line break: the line after it
        // is not in it.
        let on_line = |r: &Range<usize>| {
            let block_end = if bytes.get(r.end.wrapping_sub(1)) == Some(&b'\n') {
                r.end - 1
            } else {
                r.end
            };
            r.start <= end && start <= block_end
        };
        if crate::md::frontmatter(text).is_some_and(|f| on_line(&f.all)) {
            return false;
        }
        !crate::md::events(text).any(|(event, range)| match event {
            Event::Start(Tag::CodeBlock(_) | Tag::Table(_)) => on_line(&range),
            // `$$` on lines of their own; one inside a line is no block.
            Event::DisplayMath(_) => {
                on_line(&range) && text.get(range.clone()).is_some_and(|m| m.contains('\n'))
            }
            Event::Start(Tag::BlockQuote(_)) => {
                on_line(&range) && crate::md::callout::callout(text, range.start).is_some()
            }
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests;
