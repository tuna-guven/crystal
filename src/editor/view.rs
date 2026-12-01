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

use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroizing;

mod fold;
mod glyph;
mod look;
mod menu;
mod rows;
mod suggestions;
mod table;

pub(super) use table::measurable;

use fold::shift;
use look::{Drawn, Editing, Look};
use rows::{Row, RowStart, line_start, row_start, rows, top_for};
use table::draw_boxed;

use super::Editor;
use super::live;
use super::live::layout::on;
use super::suggest::Source;
use crate::md::render::CODE;
use crate::model::lines;
use crate::pager::{GUTTER, MARKER, NOTICE, kept_column, put_notice};
use crate::settings::Settings;
use crate::shell::keys::MouseEvent;
use crate::ui::grid::{Color, Grid, Mods, Style, display_width};
use crate::ui::layout::Rect;
use crate::ui::widgets::status_line;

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
}

impl View {
    /// A view in live mode (a Markdown note's editor).
    pub fn live() -> Self {
        Self {
            live: true,
            ..Self::default()
        }
    }

    /// The mouse, before the editor sees it: in both modes the wheel
    /// scrolls the screen, the cursor left where it is, even off screen
    /// (not over the list of link suggestions). In live mode (steps LF2,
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
    fn press(&mut self, editor: &Editor, heading: Option<usize>, column: u16, row: u16) -> Click {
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

    /// Draws `editor` on `grid`, with `name` on the top row, and tells the
    /// editor how many rows a page is. Live mode puts the text in the
    /// viewer's column (`settings`' readable line length); the plain
    /// editor keeps the full width.
    pub fn draw(&mut self, grid: &mut Grid, editor: &mut Editor, name: &str, settings: Settings) {
        let area = grid.area();
        let (title, rest) = area.split_top(1);
        let (body, bottom) = rest.split_bottom(1);
        let rows = usize::from(body.height);
        editor.set_page(rows);
        // Taken every frame, live or not, so they never pile up; the
        // folds move with them.
        let mut edited = false;
        for change in editor.take_changes() {
            shift(&mut self.folds, change);
            edited = true;
        }
        // Scrolled away: until the cursor, the selection or the text
        // changes.
        if let Some((cursor, selection)) = &self.free
            && (edited || *cursor != editor.cursor() || *selection != editor.selection())
        {
            self.free = None;
        }
        self.cursor = None;
        self.list = None;

        let live = self.live && editor.text().len() <= LIVE_MAX;
        // The viewer's column, sections unindented in it as there, so
        // Ctrl+E does not move the text sideways.
        let indented = settings.readable.is_none();
        let parsed = live.then(|| live::parse(editor.text(), indented));
        let body = match &parsed {
            Some(_) => settings.readable_column(body, GUTTER),
            None => body,
        };
        // The column right of the text, for the cursor after a full row:
        // the margin right of the readable column, or the text's last
        // column, kept free as in the viewer (`kept_column`).
        let kept = kept_column(rest, body);
        // `[+]` and `live` stay visible however long the name. Laid out as
        // the viewer's title (`pager.rs`): the name one column in, the
        // marker ending one column before the edge, as `preview ` does.
        let unsaved = match (live, editor.is_dirty()) {
            (true, true) => "live [+] ",
            (true, false) => "live ",
            (false, true) => "[+] ",
            (false, false) => "",
        };
        let title = Rect::new(title.x + 1, title.y, title.width.saturating_sub(1), 1);
        status_line(grid, title, name, unsaved, TITLE);
        let hints = match editor.suggestions().map(|list| list.source) {
            None => HINTS,
            Some(Source::Notes) => NOTE_HINTS,
            Some(Source::Headings(_)) => HEADING_HINTS,
            Some(Source::Blocks(_)) => BLOCK_HINTS,
        };
        // A mouse selection's copy (step S3) at the right end; the notice
        // or the keys left of it. Only the count is formatted.
        let copied = editor.copied().map(|n| match n {
            1 => "1 char copied to clipboard".to_owned(),
            n => format!("{n} chars copied to clipboard"),
        });
        let right = copied
            .as_deref()
            .map_or(0, |c| u16::try_from(c.len()).unwrap_or(u16::MAX));
        let left = Rect::new(
            bottom.x,
            bottom.y,
            bottom.width.saturating_sub(right + 1),
            1,
        );
        match editor.notice() {
            Some(notice) => put_notice(grid, left, notice, editor.web()),
            None => {
                grid.put_str(left.x, left.y, hints, HINT, left.width);
            }
        }
        if let Some(copied) = &copied {
            let x = bottom.right().saturating_sub(right).max(bottom.x);
            grid.put_str(x, bottom.y, copied, NOTICE, bottom.right() - x);
        }
        if rows == 0 || body.width < 2 {
            self.area = None;
            return;
        }

        let text = editor.text();
        // The gutter: the last number's digits and a space.
        let digits = lines::count(text).max(1).ilog10() + 1;
        let gutter = u16::try_from(digits).unwrap_or(u16::MAX).saturating_add(1);
        // Live mode shows no line numbers: it leaves the viewer's blank
        // gutter, so lines start in the viewer's columns.
        let gutter = if live {
            if body.width >= GUTTER.saturating_add(MIN_TEXT) {
                GUTTER
            } else {
                0
            }
        } else if body.width >= gutter.saturating_add(MIN_TEXT) {
            gutter
        } else {
            0
        };
        let columns = body.width - gutter - kept;
        let area = Rect::new(body.x + gutter, body.y, columns, body.height);
        let width = usize::from(area.width);
        self.area = Some(area);
        self.look = Look::default();
        if let Some(parsed) = parsed {
            // The note's `[!type]-` callouts start folded, as in the
            // viewer: once, on the first frame.
            if !std::mem::replace(&mut self.callouts_folded, true) {
                let callouts = parsed.layout.callouts.iter();
                self.folds.extend(callouts.filter(|c| c.2).map(|c| c.0));
            }
            let cursor = editor.cursor();
            let selection = editor.selection().unwrap_or(cursor..cursor);
            self.look = Look::new(parsed, text, cursor, &selection, &mut self.folds, width);
        }
        // Back from the viewer (Ctrl+E): its screen, the cursor left where
        // it is, on screen or not.
        if let Some((at, row)) = self.place.take()
            && text.is_char_boundary(at)
        {
            self.top = top_for(text, at, width, row + 1, &self.look);
            self.free = Some((editor.cursor(), editor.selection()));
        }
        self.scroll(text, editor.cursor(), width, rows);
        // The numbers given before the first row shown.
        let mut number = lines::count(&text[..line_start(text, self.top.line())]);
        self.heading_rows.clear();
        // Where each text row's text ends, for the selection's band.
        let mut ends = Vec::new();
        let shown = self::rows(text, self.top, width, &self.look);
        for (y, (next, row)) in (area.y..area.bottom()).zip(shown) {
            // The viewer's added blank row: nothing to draw; a table's
            // border: its pieces.
            if let Some(&Drawn::Cells { boxed, row }) = self.look.drawn_row(next) {
                let row_area = Rect::new(area.x, y, area.width, 1);
                let boxed = &self.look.boxed[boxed];
                if let Some(x) = draw_boxed(grid, row_area, editor, &self.look, boxed, row) {
                    self.cursor = Some((x, y));
                }
                continue;
            }
            if row.drawn {
                let mut x = area.x;
                let pieces = self.look.pieces(next);
                for (piece, style) in pieces {
                    x += grid.put_str(x, y, piece, *style, area.right().saturating_sub(x));
                }
                // A table's border in a callout: on its tint (its last
                // piece's) to the right edge, as the viewer's (CB15).
                if let Some(&(_, last)) = pieces.last()
                    && last.bg != Color::Default
                {
                    let room = area.right().saturating_sub(x);
                    grid.fill(Rect::new(x, y, room, 1), Style::PLAIN.bg(last.bg));
                }
                if let Some(Drawn::Gap) = self.look.drawn_row(next) {
                    draw_gap(grid, Rect::new(area.x, y, area.width, 1), &self.look, next);
                }
                continue;
            }
            let row_start = row.range.start;
            // A section heading's first row: its marker, while hovered.
            let layout = &self.look.layout;
            let callout = layout.callouts.iter().any(|c| c.0 == row_start);
            if callout
                || layout
                    .headings
                    .binary_search_by_key(&row_start, |&(line, _)| line)
                    .is_ok()
            {
                self.heading_rows.push((y, row_start));
                if gutter > 0 && self.hover == Some(row_start) {
                    let mark = if self.folds.contains(&row_start) {
                        ">"
                    } else {
                        "v"
                    };
                    grid.put_str(body.x, y, mark, MARKER, 1);
                }
            }
            let starts_line = row_start == 0 || text.as_bytes()[row_start - 1] == b'\n';
            let line = text[row_start..].split_inclusive('\n').next().unwrap_or("");
            if starts_line && !lines::is_blank(line) {
                number += 1;
                if gutter > 0 && !live {
                    let shown = format!("{number:>width$}", width = gutter as usize - 1);
                    grid.put_str(body.x, y, &shown, HINT, gutter - 1);
                }
            }
            let row_area = Rect::new(area.x, y, area.width, 1);
            let drew = draw_row(grid, row_area, editor, &row, &self.look);
            if let Some(x) = drew.cursor {
                self.cursor = Some((x, y));
            }
            if let Some(end) = drew.end {
                ends.push((y, end));
            }
        }
        self.pointer = match self.pointer {
            Some((press, now, None)) => Some((press, now, Some(editor.cursor()))),
            Some((_, _, Some(cursor))) if cursor != editor.cursor() => None,
            pointer => pointer.filter(|_| editor.selection().is_some()),
        };
        self.band(grid, editor, area, width, &ends);
    }

    /// The selection drawn as one band, as in Claude Code (only its look:
    /// what is copied is the selected text): blue edge to edge on a row it
    /// runs through, from its start to the right edge on its first row,
    /// from the left edge to its end on its last. Where the mouse pressed
    /// and is now, right of the text, the band starts and ends there.
    /// `ends`: where each text row's text ends.
    fn band(
        &self,
        grid: &mut Grid,
        editor: &Editor,
        area: Rect,
        width: usize,
        ends: &[(u16, u16)],
    ) {
        let Some(selection) = editor.selection() else {
            return;
        };
        // Through the cursor's column right of the text, as before it.
        let area = Rect::new(area.x, area.y, area.width + 1, area.height);
        let (start, end) = (selection.start, selection.end);
        let blue = |grid: &Grid, x: u16, y: u16| {
            grid.cell(x, y).is_some_and(|c| c.style().bg == SELECTED_BG)
        };
        // The cursor at the selection's start is in the band; at its end,
        // just after it.
        let cursor_at_start = self.cursor.filter(|_| editor.cursor() == start);
        // The mouse's columns at the selection's start and end: the
        // cursor's end is where it is now, the other where it pressed.
        let mouse = self.pointer.map(|(press, now, _)| {
            if editor.cursor() == end {
                (press, now)
            } else {
                (now, press)
            }
        });
        let shown = self::rows(editor.text(), self.top, width, &self.look);
        for (y, (next, row)) in (area.y..area.bottom()).zip(shown) {
            let (left, right) = if row.drawn {
                // A blank row or a border before a line: inside or not.
                let inside = start < next.line() && next.line() <= end;
                (inside, inside)
            } else {
                let range = &row.range;
                let left = start < range.start && end > range.start;
                let from_row = start < range.end || (row.ends_line && start == range.end);
                (left, end > range.end && from_row)
            };
            let text_end = ends.iter().find(|&&(at, _)| at == y).map(|&(_, x)| x);
            let mut cells = (area.x..area.right()).filter(|&x| blue(grid, x, y));
            let (first, last) = (cells.next(), cells.next_back());
            let last = last.or(first);
            let cursor = cursor_at_start.filter(|&(_, cy)| cy == y).map(|(x, _)| x);
            let first = match (first, cursor) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let mut from = if left {
                Some(area.x)
            } else {
                first.or(text_end.filter(|_| right))
            };
            let mut to = if right {
                Some(area.right())
            } else {
                last.map(|x| x + 1)
            };
            let holds = |at: usize| !row.drawn && row.contains(at);
            if let Some((sx, ex)) = mouse {
                if !left && holds(start) {
                    from = from.map(|x| x.max(sx.min(area.right())));
                }
                if !right && holds(end) {
                    to = to.map(|x| x.max(ex.saturating_add(1).min(area.right())));
                }
            }
            if let (Some(from), Some(to)) = (from, to)
                && from < to
            {
                // A reversed cursor keeps its own look, so it stays seen
                // (an underlined one is blue under its line).
                let cursor = self.cursor.filter(|&(_, cy)| cy == y);
                let kept = cursor
                    .and_then(|(x, _)| Some((x, grid.cell(x, y)?.style())))
                    .filter(|(_, style)| style.mods.contains(Mods::REVERSED))
                    .map(|(x, _)| x);
                for x in from..to {
                    if let Some(style) = grid.cell(x, y).map(|cell| cell.style())
                        && kept != Some(x)
                    {
                        grid.set_style(x, y, 1, selected(style));
                    }
                }
            }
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

    /// The screen row, from the text's first (0), the line holding `at`
    /// starts on as last drawn; negative when it starts above the screen
    /// (the cursor on a wrapped row of a long line). For Ctrl+E: the
    /// preview puts the line on the same row. `None` before the first
    /// frame or when the line is not on screen.
    pub fn line_row(&self, text: &str, at: usize) -> Option<isize> {
        let area = self.area?;
        let width = usize::from(area.width);
        if !text.is_char_boundary(self.top.line()) || !text.is_char_boundary(at) {
            return None;
        }
        let line = line_start(text, at);
        let height = usize::from(area.height);
        // On screen: the row the line starts on.
        let shown = rows(text, self.top, width, &self.look).take(height);
        if let Some(y) = shown
            .map(|(_, row)| row)
            .position(|row| !row.drawn && row.range.start == line)
        {
            return isize::try_from(y).ok();
        }
        // Above the screen: how many of its rows come before the first
        // one shown.
        rows(text, RowStart::text(line), width, &self.look)
            .take(height + 1)
            .position(|(start, _)| start == self.top)
            .filter(|&above| above > 0)
            .and_then(|above| isize::try_from(above).ok())
            .map(|above| -above)
    }

    /// The note line (from 1, as `model::lines` numbers them) the top row
    /// is on, or the next numbered one after a blank: where the viewer's
    /// Backspace comes back to.
    pub fn top_line(&self, text: &str) -> u32 {
        let start = line_start(text, self.top.line().min(text.len()));
        let before = text.get(..start).map_or(0, lines::count);
        u32::try_from(before + 1).unwrap_or(u32::MAX)
    }

    /// Shows the line starting at `at` on screen row `row` (from 0) in the
    /// next frame: where the viewer was, back from it with Ctrl+E.
    pub fn place(&mut self, at: usize, row: usize) {
        self.place = Some((at, row));
    }

    /// One step of the wheel: `top` moves `WHEEL_ROWS` rows down (not
    /// past the last screen) or up (not before the text's first row), as
    /// the last frame laid the rows out; the cursor stays where it is.
    fn wheel(&mut self, text: &str, down: bool) {
        let Some(area) = self.area else { return };
        if !text.is_char_boundary(self.top.line()) {
            return;
        }
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        let live = &self.look;
        let shown = self::rows(text, self.top, width, live);
        if down {
            let starts: Vec<RowStart> = shown.take(height + WHEEL_ROWS).map(|(s, _)| s).collect();
            let step = starts.len().saturating_sub(height).min(WHEEL_ROWS);
            if let Some(&top) = starts.get(step) {
                self.top = top;
            }
        } else {
            // The first text row from the top, and the drawn rows (a
            // table's border) before it.
            let Some((drawn, anchor)) = shown
                .take(height)
                .enumerate()
                .find(|(_, (_, row))| !row.drawn)
                .map(|(k, (_, row))| (k, row.range.start))
            else {
                return;
            };
            self.top = top_for(text, anchor, width, drawn + WHEEL_ROWS + 1, live);
        }
    }

    /// Moves `top` so the cursor's row is on screen.
    fn scroll(&mut self, text: &str, cursor: usize, width: usize, rows: usize) {
        if !text.is_char_boundary(self.top.line()) {
            self.top = RowStart::text(0);
        }
        // An edit or a new width may have moved the row starts. At the
        // text's start, the rows before its first line show (a table's
        // top border).
        let live = &self.look;
        self.top = row_start(text, self.top, width, live);
        if self.top == RowStart::text(0) {
            self.top = live.first_row(0);
        }
        if self.free.is_some() {
            return;
        }
        // On screen, or above the text's last row: nothing to do. The
        // first row shown may be a wrapped table row's further row, which
        // goes before the next line, so a cursor before `top`'s line can
        // still be on screen (step TB1).
        let above = cursor < self.top.line();
        for (start, row) in self::rows(text, self.top, width, live).take(rows) {
            if live.holds(start, &row, cursor) || (!above && row.next.is_none()) {
                return;
            }
        }
        if above {
            self.top = row_start(text, RowStart::text(cursor), width, live);
            return;
        }
        // Below the screen: the cursor's row becomes the last one shown.
        self.top = top_for(text, cursor, width, rows, live);
    }
}

/// Draws the grapheme at `at`, which starts `column` columns into its
/// row, as `live` says (`glyph::put`): its show and, on a web link, the
/// address the terminal opens. Returns the columns it took.
#[allow(clippy::too_many_arguments)]
fn put_grapheme(
    grid: &mut Grid,
    cell: (u16, u16, u16),
    text: &str,
    at: usize,
    grapheme: &str,
    column: usize,
    style: Style,
    live: &Look,
) -> usize {
    let link = live.link(at).filter(|link| link.web);
    let written = link.and_then(|link| text.get(link.target.clone()));
    // A bare `www.` link opens as `https://` (MD18).
    let https = link
        .filter(|link| link.www)
        .zip(written)
        .map(|(_, written)| {
            let mut https = Zeroizing::new(String::with_capacity(written.len() + 8));
            https.push_str("https://");
            https.push_str(written);
            https
        });
    let target = https.as_ref().map(|t| t.as_str()).or(written);
    glyph::put(grid, cell, grapheme, column, style, live.at(at).0, target)
}

/// The style of the grapheme at `at`: the cursor's, the selection's, or
/// as `live` draws it. The cursor just outside the selection is only
/// underlined.
fn drawn_style(editor: &Editor, live: &Look, at: usize) -> Style {
    let selection = editor.selection().unwrap_or(0..0);
    match (at == editor.cursor(), selection.contains(&at)) {
        (true, false) if !selection.is_empty() => CURSOR_BESIDE,
        (true, _) => CURSOR,
        (false, true) => selected(live.at(at).1),
        (false, false) => live.at(at).1,
    }
}

/// The viewer's blank row between two blocks (`Drawn::Gap`) before the
/// line at `next`: in a callout, its tint from the callout's column to
/// the right edge, as the viewer's blank rows in one (CB6b). Its prefix
/// pieces give their background only: no bar or marker. The tint is the
/// one around the line's block (`Look::gap_fill`, CB15): a callout the
/// line opens starts below the gap, its own tint replaced by the outer
/// one (none at the top level), as in the viewer.
fn draw_gap(grid: &mut Grid, area: Rect, live: &Look, next: RowStart) {
    let Some(tint) = live.gap_fill(next.line()) else {
        return;
    };
    let prefix = live.prefix(next.line());
    let mut x = area.x.saturating_add(prefix.spaces);
    for (piece, style) in prefix.pieces {
        // A code line's gray space, and the tint of a callout the line
        // opens, are the outer callout's tint here.
        let bg = if *style == CODE || Some(style.bg) == prefix.fill {
            tint
        } else {
            style.bg
        };
        let blank = &SPACES[..display_width(piece).min(SPACES.len())];
        let room = area.right().saturating_sub(x);
        x += grid.put_str(x, area.y, blank, Style::PLAIN.bg(bg), room);
    }
    let room = area.right().saturating_sub(x);
    grid.fill(Rect::new(x, area.y, room, 1), Style::PLAIN.bg(tint));
}

/// What `draw_row` drew: the cursor's column, if it is on the row, and
/// where the row's text ends (none for a boxed table's row).
struct Drew {
    cursor: Option<u16>,
    end: Option<u16>,
}

/// Draws one row: its graphemes, the selection, and the cursor (after the
/// last grapheme when it sits at the line's end), each grapheme as `live`
/// says. Returns the column the cursor was drawn at, if on this row.
fn draw_row(grid: &mut Grid, area: Rect, editor: &Editor, row: &Row, live: &Look) -> Drew {
    // A boxed table's line: its first screen row, drawn whole from its
    // cells, the cursor in it if there (step TB1).
    if let Some(boxed) = live.boxed_at(row.range.start).filter(|_| !row.drawn) {
        let cursor = draw_boxed(grid, area, editor, live, boxed, 0);
        return Drew { cursor, end: None };
    }
    // Live mode's prefix, then the text right of it; in a callout, on
    // its tint (CB6b).
    let prefix = live.prefix(row.range.start);
    let fill = prefix.fill.filter(|_| row.indent > 0);
    let code = if row.indent > 0 {
        let mut x = area.x;
        let spaces = &SPACES[..usize::from(prefix.spaces).min(SPACES.len())];
        x += grid.put_str(x, area.y, spaces, Style::PLAIN, area.width);
        for (piece, style) in prefix.pieces {
            x += grid.put_str(x, area.y, piece, *style, area.right().saturating_sub(x));
        }
        prefix.code
    } else {
        None
    };
    let indent = u16::try_from(row.indent).unwrap_or(u16::MAX);
    let area = Rect::new(area.x + indent, area.y, area.width - indent, area.height);
    let mut cursor = None;
    let text = editor.text();
    let style_at = |at: usize| drawn_style(editor, live, at);
    let mut column = 0;
    for (i, grapheme) in text[row.range.clone()].grapheme_indices(true) {
        let at = row.range.start + i;
        let style = on(style_at(at), fill);
        let x = area
            .x
            .saturating_add(u16::try_from(column).unwrap_or(u16::MAX));
        // Up to the column right of the area, kept for the cursor: a
        // space there stays at the row's end (`rows::row`).
        let room = (area.width + 1).saturating_sub(x - area.x);
        if at == editor.cursor() {
            cursor = Some(x);
        }
        let room = (x, area.y, room);
        column += put_grapheme(grid, room, text, at, grapheme, column, style, live);
    }
    // A code line's gray box, to one column past its block's widest line.
    if let Some(widest) = code {
        let end = usize::from(widest) + 1;
        if column < end && column < usize::from(area.width) {
            let x = area.x + u16::try_from(column).unwrap_or(u16::MAX);
            let fill = (end - column).min(usize::from(area.width) - column);
            let fill = u16::try_from(fill).unwrap_or(u16::MAX);
            grid.fill(Rect::new(x, area.y, fill, 1), CODE);
        }
    }
    // A callout's tint to the row's right edge, past a code box, as the
    // viewer fills it.
    if let Some(tint) = fill {
        let boxed = code.map_or(0, |widest| usize::from(widest) + 1);
        let from = column.max(boxed).min(usize::from(area.width));
        let x = area.x + u16::try_from(from).unwrap_or(u16::MAX);
        let room = area.width - u16::try_from(from).unwrap_or(u16::MAX);
        grid.fill(Rect::new(x, area.y, room, 1), Style::PLAIN.bg(tint));
    }
    // A folded heading: ` …` after it, as in the viewer; a folded
    // callout's on its tint.
    if row.ends_line && live.folded_end(row.range.end) {
        let x = area.x + u16::try_from(column).unwrap_or(u16::MAX);
        let room = area.right().saturating_sub(x);
        let style = on(Style::PLAIN.mods(Mods::DIM), fill);
        grid.put_str(x, area.y, " …", style, room);
    }
    // The line's end: the cursor there (a selected line break is the
    // band's, `View::band`).
    if row.ends_line {
        let style = style_at(row.range.end);
        if style == CURSOR || style == CURSOR_BESIDE {
            // The column right of the area holds it after a full row, or
            // after a single grapheme wider than the row: never off screen.
            let column = u16::try_from(column).unwrap_or(u16::MAX);
            let x = area.x + column.min(area.width);
            grid.put_str(x, area.y, " ", style, 1);
            cursor = Some(x);
        }
    }
    let column = u16::try_from(column).unwrap_or(u16::MAX);
    let end = area.x.saturating_add(column).min(area.right());
    Drew {
        cursor,
        end: Some(end),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::keys::{Key, MouseEvent};
    use crate::ui::clipboard::Clipboard;
    use crate::ui::grid::{is_invisible, is_pictographic};

    /// A selected cell in plain mode: white on the blue.
    const SELECTED: Style = Style::PLAIN.fg(SELECTED_FG).bg(SELECTED_BG);
    use proptest::prelude::*;

    pub(super) fn rows(grid: &Grid) -> Vec<String> {
        (0..grid.height())
            .map(|y| {
                let row: String = (0..grid.width())
                    .map(|x| grid.cell(x, y).unwrap().symbol())
                    .collect();
                row.trim_end().to_owned()
            })
            .collect()
    }

    /// Where the cursor is drawn: one run of underlined cells on one row
    /// (only the cursor is underlined; on a hidden character it covers
    /// the whole spelled-out `<U+XXXX>`, also dimmed). Its first cell, or
    /// `None` if it is missing or drawn in more than one place.
    pub(super) fn cursor_cell(grid: &Grid) -> Option<(u16, u16)> {
        let cells: Vec<(u16, u16)> = (0..grid.height())
            .flat_map(|y| (0..grid.width()).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let mods = grid.cell(x, y).unwrap().style().mods;
                mods.contains(Mods::UNDERLINED)
            })
            .collect();
        let &(x, y) = cells.first()?;
        let one_run = cells
            .iter()
            .enumerate()
            .all(|(i, &(cx, cy))| cy == y && usize::from(cx) == usize::from(x) + i);
        one_run.then_some((x, y))
    }

    /// Drawn with the readable column off: sections indented, the full
    /// width. Tests of the column use `drawn_with`.
    pub(super) fn drawn(ed: &mut Editor, view: &mut View, width: u16, height: u16) -> Grid {
        drawn_with(ed, view, width, height, Settings { readable: None })
    }

    fn drawn_with(
        ed: &mut Editor,
        view: &mut View,
        width: u16,
        height: u16,
        settings: Settings,
    ) -> Grid {
        let mut grid = Grid::new(width, height);
        view.draw(&mut grid, ed, "work/plan", settings);
        grid
    }

    /// The block menu opens on text and blank lines, in a list or a plain
    /// quote, but not on a line of a code block (its fences too), a
    /// table, the frontmatter or a callout; only in live mode.
    #[test]
    fn the_block_menu_opens_only_where_a_block_may_go() {
        let text = "---\ntags: a\n---\npara\n\n```\ncode\n```\n\n    indented\n\n\
                    | a | b |\n| --- | --- |\n| 1 | 2 |\n\n> [!note]\n> body\n\n> quote\n\n- item\n";
        let view = View::live();
        let at = |line: &str| text.find(line).unwrap();
        for line in ["para", "\n\n```", "> quote", "- item"] {
            assert!(view.menu_allowed(text, at(line)), "{line:?}");
        }
        assert!(view.menu_allowed(text, text.len()), "the end");
        for line in [
            "tags",
            "```\ncode",
            "code",
            "```\n\n ",
            "indented",
            "| a",
            "| ---",
            "| 1",
            "> [!note]",
            "> body",
        ] {
            assert!(!view.menu_allowed(text, at(line)), "{line:?}");
        }
        assert!(!view.menu_allowed(text, 0), "the frontmatter's fence");
        // Display math on its own lines is refused, inline math is not.
        let math = "$$\nx^2\n$$\n\nsee $$y$$ here\n";
        for (line, allowed) in [
            ("$$\nx", false),
            ("x^2", false),
            ("$$\n\n", false),
            ("see", true),
        ] {
            assert_eq!(
                view.menu_allowed(math, math.find(line).unwrap()),
                allowed,
                "{line:?}"
            );
        }
        assert!(!View::default().menu_allowed("para", 0), "not live");
        assert!(!view.menu_allowed("para", 5), "past the end");
    }

    /// Cells map back to the grapheme drawn there (decision 0073): the
    /// gutter to the row's start, a tab's or a wide character's every
    /// cell to it, a spelled-out character's every cell to it, past a
    /// line's end to its end, below the text to the text's end; the title
    /// and key lines to nothing unless clamped.
    #[test]
    fn cells_map_to_what_is_drawn_there() {
        let mut ed = Editor::new("a\tb\n日x\n\u{202e}z").unwrap();
        let mut view = View::default();
        assert_eq!(
            view.position_at(ed.text(), 2, 1, true),
            None,
            "no frame yet"
        );
        // 30 by 6: the title on row 0, text on rows 1 to 4 right of the
        // gutter's `1 `, the key line on row 5.
        drawn(&mut ed, &mut view, 30, 6);
        let at = |x, y| view.position_at(ed.text(), x, y, false);
        let cases = [
            ((0, 1), 0),  // gutter
            ((2, 1), 0),  // a
            ((3, 1), 1),  // tab, first cell
            ((5, 1), 1),  // tab, last cell
            ((6, 1), 2),  // b
            ((7, 1), 3),  // past the line's end
            ((3, 2), 4),  // 日, second cell
            ((4, 2), 7),  // x
            ((29, 2), 8), // the far right
            ((9, 2), 8),
            ((2, 3), 9),   // <U+202E>, first cell
            ((9, 3), 9),   // <U+202E>, last cell
            ((10, 3), 12), // z
            ((2, 4), 13),  // below the text
        ];
        for ((x, y), want) in cases {
            assert_eq!(at(x, y), Some(want), "cell {x},{y}");
        }
        assert_eq!(at(2, 0), None, "title");
        assert_eq!(at(2, 5), None, "key line");
        assert_eq!(view.position_at(ed.text(), 2, 0, true), Some(0));
        assert_eq!(view.position_at(ed.text(), 2, 5, true), Some(13));
    }

    /// Past a wrapped row's end is its last grapheme, so a click keeps the
    /// cursor on that row; past the last row's end is the text's end.
    #[test]
    fn past_a_wrapped_row_is_its_last_grapheme() {
        // 6 columns, no gutter: 5 for the text and one kept free.
        let mut ed = Editor::new("abcdef").unwrap();
        let mut view = View::default();
        drawn(&mut ed, &mut view, 6, 4);
        assert_eq!(rows(&drawn(&mut ed, &mut view, 6, 4))[1..3], ["abcde", "f"]);
        let at = |x, y| view.position_at(ed.text(), x, y, false);
        assert_eq!(at(4, 1), Some(4));
        assert_eq!(at(5, 1), Some(4));
        assert_eq!(at(1, 2), Some(6));
        assert_eq!(at(5, 2), Some(6));
    }

    /// The gutter: the viewer's numbers (blank lines neither numbered nor
    /// counted), right-aligned to the last one, none on a wrapped row;
    /// counted on from the text above when scrolled; left out when fewer
    /// than `MIN_TEXT` columns would stay for the text.
    #[test]
    fn gutter_shows_line_numbers() {
        let words = "word ".repeat(6);
        let text = format!("# T\n\n  \n{words}\n{}", "x\n".repeat(8));
        let mut ed = Editor::new(&text).unwrap();
        let mut view = View::default();
        let shown = rows(&drawn(&mut ed, &mut view, 24, 8));
        assert_eq!(
            shown[1..7],
            [
                " 1 # T",
                "",
                "",
                " 2 word word word word",
                "   word word",
                " 3 x"
            ]
        );
        // The cursor at the end: the screen shows the last rows, and their
        // numbers go on from the lines above it.
        let mut clip = Clipboard::default();
        for _ in 0..20 {
            ed.key(Key::Down, &mut clip);
        }
        let shown = rows(&drawn(&mut ed, &mut view, 24, 8));
        assert_eq!(shown[1..7], [" 6 x", " 7 x", " 8 x", " 9 x", "10 x", ""]);
        // 21 columns leave 18 for the text with the gutter: none.
        let mut ed = Editor::new(&text).unwrap();
        let shown = rows(&drawn(&mut ed, &mut View::default(), 21, 4));
        assert_eq!(shown[1], "# T");
    }

    #[test]
    fn wraps_by_grapheme_and_expands_tabs() {
        let mut ed = Editor::new("abcdef\n\tx\n日本語").unwrap();
        // 6 columns: 5 for text, one kept for the cursor.
        let grid = drawn(&mut ed, &mut View::default(), 6, 7);
        assert_eq!(
            rows(&grid)[..6],
            [" work/", "abcde", "f", "    x", "日本", "語"]
        );
        assert_eq!(cursor_cell(&grid), Some((0, 1)));
    }

    #[test]
    fn hidden_characters_are_spelled_out_dimmed() {
        let mut ed = Editor::new("a\u{202e}b\u{1b}[2J\u{200b}").unwrap();
        let grid = drawn(&mut ed, &mut View::default(), 40, 3);
        assert_eq!(rows(&grid)[1], "1 a<U+202E>b<U+001B>[2J<U+200B>");
        let dimmed = grid.cell(4, 1).unwrap().style().mods;
        assert!(dimmed.contains(Mods::DIM));
    }

    /// Invisible characters riding on a visible grapheme are spelled out
    /// with it; the joiners and selector that emoji need are not.
    #[test]
    fn invisible_characters_inside_a_grapheme_are_spelled_out() {
        let shown = |text: &str| {
            let mut ed = Editor::new(text).unwrap();
            let grid = drawn(&mut ed, &mut View::default(), 80, 3);
            // After the gutter's `1 `.
            rows(&grid)[1].strip_prefix("1 ").unwrap().to_owned()
        };
        // A tag character, a variation selector, a joiner after a letter,
        // the combining grapheme joiner, a trailing joiner after an emoji.
        assert_eq!(shown("a\u{E0041}"), "<U+0061><U+E0041>");
        assert_eq!(shown("x\u{FE01}"), "<U+0078><U+FE01>");
        assert_eq!(shown("x\u{FE0F}"), "<U+0078><U+FE0F>");
        assert_eq!(shown("a\u{200D}"), "<U+0061><U+200D>");
        assert_eq!(shown("e\u{34F}"), "<U+0065><U+034F>");
        assert_eq!(shown("😀\u{200D}"), "<U+1F600><U+200D>");
        // Hidden bytes in an emoji (variation selectors supplement).
        assert_eq!(shown("😀\u{E0101}"), "<U+1F600><U+E0101>");
        // A long payload is clipped at the row's end, not hidden.
        let long = format!("a{}", "\u{E0041}".repeat(1000));
        assert!(shown(&long).starts_with("<U+0061><U+E0041><U+E0041>"));
        // Hangul fillers draw as blanks: spelled out even alone.
        assert_eq!(shown("a\u{3164}b"), "a<U+3164>b");
        assert_eq!(shown("a\u{FFA0}b"), "a<U+FFA0>b");
        // Emoji stay emoji; accents stay accents.
        for kept in [
            "👨\u{200D}💻",
            "❤\u{FE0F}",
            "1\u{FE0F}\u{20E3}",
            "🏳\u{FE0F}\u{200D}🌈",
            "e\u{301}",
        ] {
            assert_eq!(shown(kept), kept, "{kept:?}");
        }
    }

    /// A selection keeps live mode's look (steps S1, S2): bold stays bold
    /// and a code span keeps its color under the blue background, the
    /// cursor's line stays styled; without the selection it is drawn as
    /// written again.
    #[test]
    fn a_live_selection_keeps_the_styled_look() {
        let mut clip = Clipboard::default();
        let text = "x\n**bo** `co`\nla **st**";
        let mut ed = Editor::new(text).unwrap();
        let mut view = View::live();
        let plain = drawn(&mut ed, &mut view, 30, 6);
        assert_eq!(rows(&plain)[2..4], ["  bo co", "  la st"]);
        let (bold, code) = (style_at(&plain, 2, 2), style_at(&plain, 5, 2));
        assert!(bold.mods.contains(Mods::BOLD));
        // From the start into the last line, the cursor on it.
        ed.key(Key::ShiftDown, &mut clip);
        ed.key(Key::ShiftDown, &mut clip);
        ed.key(Key::ShiftRight, &mut clip);
        let grid = drawn(&mut ed, &mut view, 30, 6);
        assert_eq!(rows(&grid)[2..4], ["  bo co", "  la st"]);
        // White on the blue, but code keeps its own color.
        assert_eq!(style_at(&grid, 2, 2), bold.fg(SELECTED_FG).bg(SELECTED_BG));
        assert_eq!(style_at(&grid, 5, 2), code.bg(SELECTED_BG));
        // The selection dropped, the cursor beside `**st**`: as written.
        ed.key(Key::End, &mut clip);
        let grid = drawn(&mut ed, &mut view, 30, 6);
        assert_eq!(rows(&grid)[3], "  la **st**");
    }

    /// A mouse selection's copy is counted at the bottom line's right end
    /// (step S3), the keys cut left of it.
    #[test]
    fn the_copied_count_is_at_the_bottom_right() {
        let mut ed = Editor::new("one two").unwrap();
        let mut clip = Clipboard::default();
        let now = std::time::Instant::now();
        ed.mouse(MouseEvent::Press, Some(0), now);
        ed.mouse(MouseEvent::Drag, Some(3), now);
        ed.mouse(MouseEvent::Release, Some(3), now);
        ed.copy_released(&mut clip);
        let shown = rows(&drawn(&mut ed, &mut View::default(), 60, 4));
        assert!(
            shown[3].ends_with(" 3 chars copied to clipboard"),
            "{}",
            shown[3]
        );
        assert!(shown[3].starts_with("Ctrl+"), "{}", shown[3]);
        assert_eq!(shown[3].chars().count(), 60, "at the right end");
    }

    /// On a wide screen live mode uses the viewer's centered column (105
    /// columns of text after the gutter), so Ctrl+E does not move the
    /// text; a click lands on the character drawn under it. The plain
    /// editor keeps the full width.
    #[test]
    fn live_mode_uses_the_readable_column() {
        let text = "intro\n\n# Top\n\nSee here.";
        let mut ed = Editor::new(text).unwrap();
        let mut view = View::live();
        // 140 columns: the column from 15, the text from 17, the
        // section's text too (no indent in the column), as in the viewer.
        let shown = rows(&drawn_with(
            &mut ed,
            &mut view,
            140,
            10,
            Settings::default(),
        ));
        let at = |row: &str, word: &str| row.find(word);
        let row = |word| shown.iter().find(|r| r.contains(word)).unwrap().as_str();
        assert_eq!(at(row("intro"), "intro"), Some(17));
        assert_eq!(at(row("Top"), "◉ Top"), Some(17));
        assert_eq!(at(row("See"), "See"), Some(17));
        let y = u16::try_from(shown.iter().position(|r| r.contains("See")).unwrap()).unwrap();
        // Column 19 is `See`'s second `e`; left of the text, its start.
        assert_eq!(view.position_at(ed.text(), 19, y, false), Some(16));
        assert_eq!(view.position_at(ed.text(), 5, y, false), Some(14));
        // Long text wraps at the column, not the screen.
        let long = "word ".repeat(40);
        let mut ed = Editor::new(&long).unwrap();
        let shown = rows(&drawn_with(
            &mut ed,
            &mut View::live(),
            140,
            10,
            Settings::default(),
        ));
        assert!(shown[1..4].iter().all(|r| r.trim().chars().count() <= 105));
        // The plain editor: numbers and text from the left edge.
        let mut ed = Editor::new(text).unwrap();
        let shown = rows(&drawn_with(
            &mut ed,
            &mut View::default(),
            140,
            10,
            Settings::default(),
        ));
        assert_eq!(shown[1], "1 intro");
    }

    /// In the readable column no section is indented: headings and their
    /// text start at the column's left edge, 105 columns of text centered
    /// in 140 (from 17), in the viewer and in live mode alike. With the
    /// column off, sections are indented two columns per level again.
    #[test]
    fn the_readable_column_does_not_indent_sections() {
        use crate::notes::tests::{note, notes};
        use crate::pager::Pager;
        let text = "# Title\n\n## A\n\none\n\ntwo\n\n## B\n\nthree\n\nfour";
        let col = |rows: &[String], word: &str| {
            let row = rows.iter().find(|r| r.contains(word)).unwrap();
            row.chars().position(|c| !c.is_whitespace())
        };
        let n = notes(vec![note(1, "", "n", text)]);
        let off = Settings { readable: None };
        for (settings, title, a, one) in [(Settings::default(), 17, 17, 17), (off, 2, 4, 6)] {
            let mut ed = Editor::new(text).unwrap();
            // The cursor on the last line, so no markup shows as written.
            ed.mouse(
                MouseEvent::Press,
                Some(text.len()),
                std::time::Instant::now(),
            );
            let mut grid = Grid::new(140, 20);
            View::live().draw(&mut grid, &mut ed, "n", settings);
            let live = rows(&grid);
            let mut grid = Grid::new(140, 20);
            Pager::open(0).draw(&mut grid, &n, None, settings);
            let viewer = rows(&grid);
            for shown in [&live, &viewer] {
                assert_eq!(col(shown, "Title"), Some(title), "{shown:?}");
                assert_eq!(col(shown, "○ A"), Some(a), "{shown:?}");
                assert_eq!(col(shown, "one"), Some(one), "{shown:?}");
            }
        }
    }

    /// A drag in a code block keeps the rows it started on: the fences
    /// shown by the press stay while the drag selects, so the text under
    /// the mouse does not move (it flickered).
    #[test]
    fn a_drag_in_a_code_block_keeps_its_rows() {
        let text = "a\n\n```\ncode\nmore\n```\n\nb";
        let mut ed = Editor::new(text).unwrap();
        let mut view = View::live();
        let now = std::time::Instant::now();
        drawn(&mut ed, &mut view, 30, 12);
        let row = |grid: &Grid, word| rows(grid).iter().position(|r| r.contains(word)).unwrap();
        let start = drawn(&mut ed, &mut view, 30, 12);
        let y = u16::try_from(row(&start, "code")).unwrap();
        let at = view.position_at(ed.text(), 3, y, false);
        ed.mouse(MouseEvent::Press, at, now);
        let pressed = rows(&drawn(&mut ed, &mut view, 30, 12));
        let y = u16::try_from(pressed.iter().position(|r| r.contains("more")).unwrap()).unwrap();
        for _ in 0..3 {
            let at = view.position_at(ed.text(), 4, y, true);
            ed.mouse(MouseEvent::Drag, at, now);
            assert_eq!(rows(&drawn(&mut ed, &mut view, 30, 12)), pressed);
        }
    }

    /// The selection is drawn as one band, as in Claude Code: its first
    /// row from its start to the right edge, a blank row it runs through
    /// edge to edge, its last row from the left edge to the cursor; with
    /// the mouse right of the text on the cursor's row, up to the mouse.
    /// Only the look: the selection itself is the same.
    #[test]
    fn the_selection_is_one_band() {
        let mut ed = Editor::new("ab\n\ncd ef\ngh").unwrap();
        let mut view = View::default();
        drawn(&mut ed, &mut view, 20, 6);
        // No line numbers this narrow: the text from column 0.
        let now = std::time::Instant::now();
        let press = view.position_at(ed.text(), 1, 1, false);
        view.mouse(&ed, MouseEvent::Press, 1, 1);
        ed.mouse(MouseEvent::Press, press, now);
        let drag = view.position_at(ed.text(), 3, 3, true);
        view.mouse(&ed, MouseEvent::Drag, 3, 3);
        ed.mouse(MouseEvent::Drag, drag, now);
        assert_eq!(ed.selection(), Some(1..7));
        let grid = drawn(&mut ed, &mut view, 20, 6);
        let blue = |y: u16| -> String {
            (0..20)
                .map(|x| {
                    if style_at(&grid, x, y).bg == SELECTED_BG {
                        '#'
                    } else {
                        '.'
                    }
                })
                .collect()
        };
        assert_eq!(blue(1), ".###################");
        assert_eq!(blue(2), "####################");
        // To the cursor's cell, `e`.
        assert_eq!(blue(3), "####................");
        assert_eq!(blue(4), "....................");
        // The mouse right of `cd ef`: the band reaches it, the selection
        // stops at the line's end.
        let drag = view.position_at(ed.text(), 12, 3, true);
        view.mouse(&ed, MouseEvent::Drag, 12, 3);
        ed.mouse(MouseEvent::Drag, drag, now);
        assert_eq!(ed.selection(), Some(1..9));
        let grid = drawn(&mut ed, &mut view, 20, 6);
        let blue: String = (0..20)
            .map(|x| {
                if style_at(&grid, x, 3).bg == SELECTED_BG {
                    '#'
                } else {
                    '.'
                }
            })
            .collect();
        assert_eq!(blue, "#############.......");
    }

    /// Dragged up from far right of one line to far right of another, in a
    /// code block in a list: the band starts where the mouse is and ends
    /// where it pressed, in live and plain mode, though live mode lays the
    /// rows out anew when the selection shows the block's fences.
    #[test]
    fn the_band_follows_the_mouse_right_of_the_text() {
        let text = "- Plug in:\n  ```sh\n  echo test \\\n    && verify\n  ```\n- Store it.\n\n## Checks\n\nRun.";
        for live in [true, false] {
            let mut ed = Editor::new(text).unwrap();
            let mut view = if live { View::live() } else { View::default() };
            let now = std::time::Instant::now();
            let shown = rows(&drawn(&mut ed, &mut view, 60, 14));
            let y = |rows: &[String], w: &str| rows.iter().position(|r| r.contains(w)).unwrap();
            let press_y = u16::try_from(y(&shown, "Checks")).unwrap();
            let press = view.position_at(ed.text(), 55, press_y, false);
            view.mouse(&ed, MouseEvent::Press, 55, press_y);
            ed.mouse(MouseEvent::Press, press, now);
            let shown = rows(&drawn(&mut ed, &mut view, 60, 14));
            let drag_y = u16::try_from(y(&shown, "echo")).unwrap();
            let drag = view.position_at(ed.text(), 50, drag_y, true);
            view.mouse(&ed, MouseEvent::Drag, 50, drag_y);
            ed.mouse(MouseEvent::Drag, drag, now);
            let grid = drawn(&mut ed, &mut view, 60, 14);
            let shown = rows(&grid);
            let blue = |row: usize| -> Vec<u16> {
                let row = u16::try_from(row).unwrap();
                (0..60)
                    .filter(|&x| style_at(&grid, x, row).bg == SELECTED_BG)
                    .collect()
            };
            let (first, last) = (blue(y(&shown, "echo")), blue(y(&shown, "Checks")));
            assert_eq!((first[0], first.last()), (50, Some(&59)), "{live}");
            assert_eq!(last.last(), Some(&55), "{live}");
        }
    }

    #[test]
    fn shows_the_selection_the_cursor_at_a_line_end_and_unsaved_changes() {
        let mut ed = Editor::new("ab\ncd").unwrap();
        let mut clip = Clipboard::default();
        for key in [Key::ShiftRight, Key::ShiftRight, Key::ShiftRight] {
            ed.key(key, &mut clip);
        }
        let grid = drawn(&mut ed, &mut View::default(), 10, 4);
        assert_eq!(grid.cell(0, 1).unwrap().style(), SELECTED);
        assert_eq!(
            grid.cell(2, 1).unwrap().style(),
            SELECTED,
            "the selected line break"
        );
        assert_eq!(cursor_cell(&grid), Some((0, 2)));
        // Just after the selection, the cursor is only underlined: `c`
        // does not look selected. At its start, inside it, it is the
        // selected, underlined cell.
        assert_eq!(grid.cell(0, 2).unwrap().style(), CURSOR_BESIDE);
        let mut back = Editor::new("ab\ncd").unwrap();
        for key in [Key::End, Key::ShiftLeft, Key::ShiftLeft] {
            back.key(key, &mut clip);
        }
        let grid = drawn(&mut back, &mut View::default(), 10, 4);
        assert_eq!(grid.cell(0, 1).unwrap().style(), CURSOR);
        assert_eq!(grid.cell(1, 1).unwrap().style(), SELECTED);
        ed.key(Key::End, &mut clip);
        ed.key(Key::Char('!'), &mut clip);
        let grid = drawn(&mut ed, &mut View::default(), 10, 4);
        assert_eq!(rows(&grid)[0], " work [+]", "[+] kept, the name cut");
        assert_eq!(cursor_cell(&grid), Some((3, 2)), "after the last character");
        // Live mode says so in the title (step LE1).
        let grid = drawn(&mut ed, &mut View::live(), 20, 4);
        assert_eq!(rows(&grid)[0], " work/plan live [+]");
    }

    #[test]
    fn scrolls_to_keep_the_cursor_on_screen() {
        let text: String = (0..50).map(|i| format!("line {i}\n")).collect();
        let mut ed = Editor::new(&text).unwrap();
        let mut clip = Clipboard::default();
        let mut view = View::default();
        // 3 text rows between the title and the key line.
        drawn(&mut ed, &mut view, 20, 5);
        for _ in 0..10 {
            ed.key(Key::Down, &mut clip);
        }
        let grid = drawn(&mut ed, &mut view, 20, 5);
        assert_eq!(rows(&grid)[1..4], ["line 8", "line 9", "line 10"]);
        assert_eq!(cursor_cell(&grid), Some((0, 3)));
        for _ in 0..9 {
            ed.key(Key::Up, &mut clip);
        }
        let grid = drawn(&mut ed, &mut view, 20, 5);
        assert_eq!(rows(&grid)[1], "line 1");
        assert_eq!(cursor_cell(&grid), Some((0, 1)));
    }

    #[test]
    fn notices_replace_the_key_line() {
        let mut ed = Editor::new("").unwrap();
        ed.key(Key::Ctrl('z'), &mut Clipboard::default());
        let grid = drawn(&mut ed, &mut View::default(), 40, 3);
        assert_eq!(rows(&grid)[2], "Nothing to undo.");
    }

    /// Found by review: End on a 256 KiB line took 7.7 s in a debug build
    /// (14 s on 8 MiB in release), as every screen row walked the line
    /// again. One walk takes well under a second; the bound leaves room
    /// for a slow machine and still fails the old way.
    #[test]
    fn scrolling_down_a_long_line_walks_it_once() {
        let mut ed = Editor::new(&"a".repeat(256 * 1024)).unwrap();
        let mut clip = Clipboard::default();
        let mut view = View::default();
        drawn(&mut ed, &mut view, 80, 52);
        let started = std::time::Instant::now();
        ed.key(Key::End, &mut clip);
        let grid = drawn(&mut ed, &mut view, 80, 52);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        // 77 characters a row: the gutter's `1 `, then one column kept
        // for the cursor.
        let column = u16::try_from(2 + 256 * 1024 % 77).unwrap();
        assert_eq!(
            cursor_cell(&grid),
            Some((column, 50)),
            "after the text, on the last text row"
        );
    }

    proptest! {
        /// Any text, any keys, any screen size: the cursor is drawn once and
        /// on a text row, and no cell holds a character the grid had to
        /// replace (everything hidden was spelled out first).
        #[test]
        fn the_cursor_is_always_drawn_once(
            text in "[ab\t\n\r\u{1b}\u{202e}\u{200b}\u{301}日😀]{0,60}",
            moves in prop::collection::vec(0u8..6, 0..40),
            width in 2u16..30,
            height in 3u16..12,
        ) {
            let mut ed = Editor::new(&text).unwrap();
            let mut clip = Clipboard::default();
            let mut view = View::default();
            for m in moves {
                let key = match m {
                    0 => Key::Left,
                    1 => Key::Right,
                    2 => Key::Up,
                    3 => Key::Down,
                    4 => Key::PageDown,
                    _ => Key::Char('x'),
                };
                ed.key(key, &mut clip);
                let grid = drawn(&mut ed, &mut view, width, height);
                let cell = cursor_cell(&grid);
                prop_assert!(cell.is_some_and(|(_, y)| y >= 1 && y < height - 1), "{cell:?}");
                for y in 1..height - 1 {
                    for x in 0..width {
                        prop_assert_ne!(grid.cell(x, y).unwrap().symbol(), "?");
                    }
                }
            }
        }

        /// Any text, screen size and scroll: every cell maps to a char
        /// boundary inside the text, a press there leaves the cursor on a
        /// grapheme boundary, and the cell the cursor is drawn on maps back
        /// to the cursor (decision 0073).
        #[test]
        fn every_cell_maps_inside_the_text(
            text in "[ab\t\n\r\u{1b}\u{202e}\u{200b}\u{301}日😀]{0,60}",
            downs in 0usize..20,
            width in 2u16..30,
            height in 3u16..12,
        ) {
            let mut ed = Editor::new(&text).unwrap();
            let mut clip = Clipboard::default();
            let mut view = View::default();
            for _ in 0..downs {
                ed.key(Key::Down, &mut clip);
            }
            let grid = drawn(&mut ed, &mut view, width, height);
            let (cx, cy) = cursor_cell(&grid).unwrap();
            prop_assert_eq!(view.position_at(&text, cx, cy, false), Some(ed.cursor()));
            let mut bounds: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
            bounds.push(text.len());
            for y in 0..height {
                for x in 0..width {
                    let Some(at) = view.position_at(&text, x, y, true) else {
                        prop_assert!(false, "a clamped cell maps");
                        continue;
                    };
                    prop_assert!(text.is_char_boundary(at), "{at}");
                    let mut ed = Editor::new(&text).unwrap();
                    ed.mouse(MouseEvent::Press, Some(at), std::time::Instant::now());
                    prop_assert!(bounds.contains(&ed.cursor()), "{}", ed.cursor());
                }
            }
        }

        /// Any presses (double and triple clicks too), drags, releases and
        /// wheel steps on any cells, also
        /// after the text changed under the last frame: the cursor stays on a
        /// grapheme boundary and the selection inside the text.
        #[test]
        fn any_mouse_keeps_cursor_and_selection_valid(
            text in "[ab\t\n\r\u{202e}\u{301}日😀]{0,60}",
            events in prop::collection::vec((0u8..6, 0u16..40, 0u16..14, 0u64..600), 0..40),
            width in 2u16..30,
            height in 3u16..12,
        ) {
            let mut ed = Editor::new(&text).unwrap();
            let mut clip = Clipboard::default();
            let mut view = View::default();
            drawn(&mut ed, &mut view, width, height);
            // Gaps of 0 to 600 ms: double and triple clicks happen.
            let mut now = std::time::Instant::now();
            for (kind, x, y, gap) in events {
                now += std::time::Duration::from_millis(gap);
                let event = match kind {
                    0 => MouseEvent::Press,
                    1 | 2 => MouseEvent::Drag,
                    3 => MouseEvent::Release,
                    4 => {
                        // The view's: it scrolls, the cursor stays.
                        let before = (ed.cursor(), ed.selection());
                        view.mouse(&ed, MouseEvent::WheelDown, x, y);
                        drawn(&mut ed, &mut view, width, height);
                        prop_assert_eq!((ed.cursor(), ed.selection()), before);
                        continue;
                    }
                    _ => {
                        // Typing between frames moves the text under them.
                        ed.key(Key::Char('日'), &mut clip);
                        continue;
                    }
                };
                let at = view.position_at(ed.text(), x, y, event != MouseEvent::Press);
                ed.mouse(event, at, now);
                let text = ed.text();
                let on_boundary = |at: usize| {
                    at == text.len() || text.grapheme_indices(true).any(|(i, _)| i == at)
                };
                prop_assert!(on_boundary(ed.cursor()));
                if let Some(range) = ed.selection() {
                    prop_assert!(range.end <= text.len());
                    prop_assert!(on_boundary(range.start) && on_boundary(range.end));
                }
                if kind == 2 {
                    drawn(&mut ed, &mut view, width, height);
                }
            }
        }

        /// No cell shows an invisible character: each is spelled out,
        /// except a joiner or U+FE0F inside a cell that starts an emoji
        /// (or is a keycap).
        #[test]
        fn no_cell_shows_an_invisible_character(
            text in "[ae\u{301}\u{E0041}\u{E0101}\u{200B}\u{200C}\u{200D}\u{FE01}\u{FE0F}\
                      \u{34F}\u{3164}\u{FFA0}\u{115F}\u{1160}\u{2060}\u{FEFF}1\u{20E3}\
                      😀👨💻❤\n]{0,40}",
        ) {
            let mut ed = Editor::new(&text).unwrap();
            // Wide and tall enough that every row of the text is shown.
            let grid = drawn(&mut ed, &mut View::default(), 120, 120);
            for y in 1..grid.height() - 1 {
                for x in 0..grid.width() {
                    let cell = grid.cell(x, y).unwrap().symbol();
                    let emoji = cell.starts_with(is_pictographic) || cell.ends_with('\u{20E3}');
                    for c in cell.chars().filter(|&c| is_invisible(c)) {
                        prop_assert!(
                            emoji && matches!(c, '\u{200D}' | '\u{FE0F}'),
                            "U+{:04X} shown in {:?}",
                            u32::from(c),
                            cell
                        );
                    }
                }
            }
        }
    }

    /// The style the cell (`x`, `y`) is drawn in.
    fn style_at(grid: &Grid, x: u16, y: u16) -> Style {
        grid.cell(x, y).unwrap().style()
    }

    /// Live mode (steps LE3, LR1): markup is hidden and styled except in
    /// the element the cursor is in (here `**bold**`, the cursor in its
    /// fourth column) and those a selection touches. No line numbers when
    /// live; as written, they are back.
    #[test]
    fn live_mode_styles_lines_away_from_the_cursor() {
        let mut clip = Clipboard::default();
        let mut ed = Editor::new("# Title\n**bold** and [[Note|alias]]\nlast").unwrap();
        for key in [Key::Down, Key::Down, Key::End] {
            ed.key(key, &mut clip);
        }
        let grid = drawn(&mut ed, &mut View::live(), 40, 6);
        let (icon, heading) = crate::md::render::heading_mark(pulldown_cmark::HeadingLevel::H1);
        // The viewer's blank row after the heading (step LV2).
        assert_eq!(
            rows(&grid)[1..5],
            [
                format!("  {icon}Title"),
                String::new(),
                "    bold and alias".into(),
                "    last".into()
            ]
        );
        assert_eq!(style_at(&grid, 4, 1), heading, "the heading's T");
        assert!(style_at(&grid, 4, 3).mods.contains(Mods::BOLD), "b");
        assert_eq!(
            style_at(&grid, 13, 3),
            crate::md::render::LINK,
            "a of alias"
        );
        // The cursor on the second line: it is drawn as written.
        ed.key(Key::Up, &mut clip);
        let grid = drawn(&mut ed, &mut View::live(), 40, 6);
        assert_eq!(rows(&grid)[3], "    **bold** and alias");
        assert_eq!(rows(&grid)[1], format!("  {icon}Title"));
        // A selection from there into the heading's text: all styled,
        // the cursor's line too (step S2).
        ed.key(Key::ShiftUp, &mut clip);
        let grid = drawn(&mut ed, &mut View::live(), 40, 6);
        assert_eq!(
            rows(&grid)[1..5],
            [
                format!("  {icon}Title"),
                String::new(),
                "    bold and alias".into(),
                "    last".into()
            ]
        );
        // Not live: everything as written.
        let grid = drawn(&mut ed, &mut View::default(), 40, 5);
        assert_eq!(rows(&grid)[3], "3 last");
        assert_eq!(rows(&grid)[1], "1 # Title");
    }

    /// Live rows wrap by the width shown, not the width written.
    #[test]
    fn live_rows_wrap_by_what_is_shown() {
        let mut clip = Clipboard::default();
        let mut ed = Editor::new("**aaaa** bbbb\nx").unwrap();
        ed.key(Key::Down, &mut clip);
        // 10 columns of text and the cursor's (too narrow for a gutter).
        let grid = drawn(&mut ed, &mut View::live(), 11, 5);
        assert_eq!(rows(&grid)[1..3], ["aaaa bbbb", "x"]);
        // As written, the first line needs two rows, broken between
        // words as in the viewer.
        let grid = drawn(&mut ed, &mut View::default(), 11, 5);
        assert_eq!(rows(&grid)[1..4], ["**aaaa**", "bbbb", "x"]);
    }

    proptest! {
        /// Live mode, any Markdown-ish text, cursor and screen: no panic,
        /// the cursor drawn exactly once, and no cell holds a control
        /// character.
        #[test]
        fn live_mode_always_draws_the_cursor(
            // Fences, blank-line runs and underlines too (step LV1);
            // tables and their `|---|` lines (step LT2).
            text in "([*_`#\\[\\]()|>~!\\\\ a\n\t-]|\r\n|é|日|\u{202e}|\u{0}|```\n|\n\n|==\n|\\|a\\|b\\|\n\\|-\\|-\\|\n|\\|---\\|\n){0,60}",
            width in 3u16..30,
            height in 3u16..8,
            moves in prop::collection::vec(0u8..7, 0..12),
        ) {
            let mut clip = Clipboard::default();
            let mut ed = Editor::new(&text).unwrap();
            // As the session opens a live editor: keys move through
            // table cells (steps TB3, TB4).
            ed.set_live(true);
            for m in moves {
                let key = match m {
                    0 => Key::Up,
                    1 => Key::Down,
                    2 => Key::Left,
                    3 => Key::Right,
                    4 => Key::ShiftDown,
                    5 => Key::Tab,
                    _ => Key::BackTab,
                };
                ed.key(key, &mut clip);
            }
            // Every section folded (step LF1): one the cursor is in opens.
            let mut view = View::live();
            for (heading, _) in live::parse(ed.text(), true).layout.headings {
                view.toggle_fold(heading);
            }
            drawn(&mut ed, &mut view, width, height);
            ed.key(Key::Up, &mut clip);
            let grid = drawn(&mut ed, &mut view, width, height);
            // The cursor: underlined cells in the default color, on one
            // row (a link is underlined too, but cyan).
            let cursor: Vec<(u16, u16)> = (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let style = grid.cell(x, y).unwrap().style();
                    style.mods.contains(Mods::UNDERLINED) && style.fg == Color::Default
                })
                .collect();
            prop_assert!(!cursor.is_empty());
            prop_assert!(cursor.iter().all(|&(_, y)| y == cursor[0].1));
            for y in 0..height {
                for x in 0..width {
                    let symbol = grid.cell(x, y).unwrap().symbol();
                    prop_assert!(!symbol.chars().any(char::is_control));
                }
            }
        }
    }

    /// Live mode (steps LE5, LR1): a click on a styled line lands on the
    /// grapheme drawn under it, and a heading's icon on the heading's
    /// start; a click beside an element leaves it styled.
    #[test]
    fn live_clicks_land_on_what_is_drawn() {
        let mut clip = Clipboard::default();
        let mut ed = Editor::new("# Title\n**bold** word\nlast").unwrap();
        for key in [Key::Down, Key::Down, Key::End] {
            ed.key(key, &mut clip);
        }
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 40, 6);
        // Row 2 is the viewer's blank row after the heading (step LV2).
        assert_eq!(rows(&grid)[2..4], ["", "    bold word"]);
        let at = |view: &View, x, y| view.position_at(ed.text(), x, y, false);
        // `w` of word, after the gutter, the section's indent and `bold `.
        assert_eq!(at(&view, 9, 3), Some(17));
        // `b` of bold, past the hidden `**`.
        assert_eq!(at(&view, 4, 3), Some(10));
        // The blank row: the start of the line below.
        assert_eq!(at(&view, 6, 2), Some(8));
        // The gutter and both cells of the icon: its first letter, past
        // the hidden `# `.
        assert_eq!(at(&view, 0, 1), Some(2));
        assert_eq!(at(&view, 2, 1), Some(2));
        assert_eq!(at(&view, 3, 1), Some(2));
        assert_eq!(at(&view, 5, 1), Some(3));
        ed.mouse(MouseEvent::Press, Some(17), std::time::Instant::now());
        assert_eq!(ed.cursor(), 17);
        let grid = drawn(&mut ed, &mut view, 40, 6);
        assert_eq!(rows(&grid)[3], "    bold word");
        assert_eq!(cursor_cell(&grid), Some((9, 3)));
        // On `bold`: that element is drawn as written.
        ed.mouse(MouseEvent::Press, Some(10), std::time::Instant::now());
        let grid = drawn(&mut ed, &mut view, 40, 6);
        assert_eq!(rows(&grid)[3], "    **bold** word");
    }

    /// Reveal by word (step LR1): the cursor just after `**b**` shows it as
    /// written; a space typed there styles it again. A heading stays
    /// styled while the cursor is in its text; its `## ` shows only while
    /// the cursor is in it, and its text stays green then too. A list
    /// marker shows when the cursor is on it.
    #[test]
    fn live_reveals_only_the_element_under_the_cursor() {
        let mut clip = Clipboard::default();
        let mut ed = Editor::new("").unwrap();
        let mut view = View::live();
        for c in "a **b**".chars() {
            ed.key(Key::Char(c), &mut clip);
        }
        assert_eq!(rows(&drawn(&mut ed, &mut view, 30, 4))[1], "  a **b**");
        ed.key(Key::Char(' '), &mut clip);
        assert_eq!(rows(&drawn(&mut ed, &mut view, 30, 4))[1], "  a b");
        // A heading, a list item: the cursor at the item's text.
        let mut ed = Editor::new("## Head\n- item").unwrap();
        for key in [Key::Down, Key::End] {
            ed.key(key, &mut clip);
        }
        let (icon, green) = crate::md::render::heading_mark(pulldown_cmark::HeadingLevel::H2);
        let grid = drawn(&mut ed, &mut view, 30, 5);
        // As in the viewer: the gutter, the heading 2 columns in, its
        // section 4, a blank row between them (step LV2).
        assert_eq!(
            rows(&grid)[1..4],
            [
                format!("    {icon}Head"),
                String::new(),
                "      • item".into()
            ]
        );
        // In the heading's text: still styled.
        ed.key(Key::Up, &mut clip);
        let grid = drawn(&mut ed, &mut view, 30, 5);
        assert_eq!(rows(&grid)[1], format!("    {icon}Head"));
        assert_eq!(style_at(&grid, 6, 1), green, "H");
        // In its `## `: shown as written, the text still green.
        ed.key(Key::Home, &mut clip);
        let grid = drawn(&mut ed, &mut view, 30, 5);
        assert_eq!(rows(&grid)[1], "    ## Head");
        assert_eq!(style_at(&grid, 7, 1), green, "H");
        // The cursor at the marker: `-` shows.
        for key in [Key::Down, Key::Home] {
            ed.key(key, &mut clip);
        }
        assert_eq!(rows(&drawn(&mut ed, &mut view, 30, 5))[3], "      - item");
        // Typing a heading: green as it is typed, its `## ` hidden.
        let mut ed = Editor::new("").unwrap();
        for c in "## Sub".chars() {
            ed.key(Key::Char(c), &mut clip);
        }
        let grid = drawn(&mut ed, &mut view, 30, 5);
        assert_eq!(rows(&grid)[1], format!("    {icon}Sub"));
        assert_eq!(style_at(&grid, 6, 1), green, "S");
    }

    /// Crystal's clipboard in live mode (step LE5): copying takes the
    /// Markdown as written, pasting puts it back unchanged.
    #[test]
    fn live_copy_and_paste_keep_the_markdown() {
        let text = "# Title\n**bold** [[Note|alias]]\n> quote\n";
        let mut clip = Clipboard::default();
        let mut ed = Editor::new(text).unwrap();
        let mut view = View::live();
        drawn(&mut ed, &mut view, 40, 6);
        for key in [Key::Down, Key::ShiftEnd, Key::Ctrl('c')] {
            ed.key(key, &mut clip);
        }
        assert_eq!(clip.get(), Some("**bold** [[Note|alias]]"));
        for key in [Key::Ctrl('a'), Key::Ctrl('c')] {
            ed.key(key, &mut clip);
        }
        assert_eq!(clip.get(), Some(text));
        let mut pasted = Editor::new("").unwrap();
        drawn(&mut pasted, &mut View::live(), 40, 6);
        pasted.key(Key::Ctrl('v'), &mut clip);
        assert_eq!(pasted.text(), text);
    }

    /// Above `LIVE_MAX` live mode draws as written and the title drops
    /// `live` (step LE5); at the limit it is still live.
    #[test]
    fn live_mode_stops_above_the_size_limit() {
        let mut clip = Clipboard::default();
        let mut text = "**b**\n".to_owned();
        text.push_str(&"x".repeat(LIVE_MAX - text.len()));
        let mut ed = Editor::new(&text).unwrap();
        ed.key(Key::Down, &mut clip);
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 40, 4);
        let shown = rows(&grid);
        assert!(shown[0].ends_with(" live"));
        assert_eq!(shown[1], "  b", "no line numbers when live: a blank gutter");
        ed.key(Key::Char('x'), &mut clip);
        let grid = drawn(&mut ed, &mut view, 40, 4);
        let shown = rows(&grid);
        assert!(shown[0].ends_with(" [+]") && !shown[0].contains("live"));
        assert_eq!(shown[1], "1 **b**");
    }

    /// The viewer's layout in live mode (step LI2): a quote's bar on its
    /// wrapped rows too, a bullet, a code block as a gray box as wide as
    /// its widest line plus a column each side (its fences without a row), and
    /// a click on a prefix landing on the row's first character.
    #[test]
    fn live_lines_are_laid_out_as_in_the_viewer() {
        let mut clip = Clipboard::default();
        let text = "> quote that wraps here\n- item\n\n```\ncode\nlonger\n```\nend";
        let mut ed = Editor::new(text).unwrap();
        for _ in 0..7 {
            ed.key(Key::Down, &mut clip);
        }
        let mut view = View::live();
        // 15 columns of text and the cursor's.
        let grid = drawn(&mut ed, &mut view, 16, 12);
        assert_eq!(
            rows(&grid)[1..11],
            [
                "│ quote that",
                "│ wraps here",
                // The viewer's blank rows between blocks (step LV2).
                "",
                "• item",
                "",
                " code",
                " longer",
                "",
                "end",
                ""
            ]
        );
        assert_eq!(style_at(&grid, 0, 2), crate::md::render::QUOTE_BAR);
        assert!(style_at(&grid, 0, 4).mods.contains(Mods::DIM), "• dimmed");
        // The box: columns 0 to 7 of the code's rows; its fences have no
        // row while the cursor is not in the block (step LV1).
        for y in 6..=7 {
            for x in 0..8 {
                let bg = style_at(&grid, x, y).bg;
                assert_eq!(bg, crate::md::render::CODE.bg, "({x}, {y})");
            }
            assert_eq!(style_at(&grid, 8, y).bg, Color::Default, "(8, {y})");
        }
        // A click on the bar: the quote's first letter.
        assert_eq!(view.position_at(ed.text(), 0, 1, false), Some(2));
        // The cursor in a line's markup shows it as written.
        ed.mouse(MouseEvent::Press, Some(24), std::time::Instant::now());
        let grid = drawn(&mut ed, &mut view, 16, 12);
        assert_eq!(rows(&grid)[4], "- item");
    }

    /// Inline code is styled as in the viewer, kept bold, crossed out or
    /// italic by an outer tag, as in Obsidian: every code span's cells
    /// have the viewer's style.
    #[test]
    fn live_inline_code_is_styled_as_in_the_viewer() {
        let text = "Plain `cp` and **bold `cb` end** and ~~gone `cs`~~ and *it `ci`*\n\nx";
        let page = crate::md::render::render(text, crate::md::render::Kind::Markdown, 70, true);
        let mut viewer = Grid::new(70, 6);
        page.draw(&mut viewer, Rect::new(0, 0, 70, 6), 0);
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let live = drawn(&mut ed, &mut View::live(), 73, 8);
        for word in ["cp", "cb", "cs", "ci"] {
            let (x, y) = find(&viewer, word).unwrap();
            let want = style_at(&viewer, x, y);
            assert_eq!(style_at(&live, x + GUTTER, y + 1), want, "{word}");
            assert_eq!(want.bg, crate::md::render::CODE.bg, "{word}");
        }
        let (x, y) = find(&viewer, "cb").unwrap();
        assert!(style_at(&viewer, x, y).mods.contains(Mods::BOLD));
    }

    /// A rule is drawn as the viewer's, to the text's width, in a quote
    /// after its bar too, the cursor away from it; as written with the
    /// cursor on it.
    #[test]
    fn live_rules_are_the_viewers() {
        for width in [24u16, 60] {
            let text = "a\n\n---\n\n> b\n>\n> ***\n\nc";
            let page =
                crate::md::render::render(text, crate::md::render::Kind::Markdown, width, true);
            let mut viewer = Grid::new(width, 12);
            page.draw(&mut viewer, Rect::new(0, 0, width, 12), 0);
            let mut ed = Editor::new(text).unwrap();
            ed.jump_to(text.len());
            let live = drawn(&mut ed, &mut View::live(), width + GUTTER + 1, 14);
            let shown = rows(&viewer);
            let rules: Vec<usize> = (0..shown.len())
                .filter(|&y| shown[y].contains('─'))
                .collect();
            assert_eq!(rules.len(), 2, "{shown:?}");
            for y in rules {
                let want = &shown[y];
                let got: String = rows(&live)[y + 1].chars().skip(2).collect();
                assert_eq!(&got, want, "width {width}, row {y}");
            }
        }
        // The cursor on the rule: as written.
        let mut ed = Editor::new("a\n\n---\n\nc").unwrap();
        ed.jump_to(4);
        let live = drawn(&mut ed, &mut View::live(), 40, 8);
        assert!(
            rows(&live).iter().any(|r| r.ends_with("---")),
            "{:?}",
            rows(&live)
        );
    }

    /// Where `word` starts on `grid`: its first cell, if drawn.
    fn find(grid: &Grid, word: &str) -> Option<(u16, u16)> {
        for y in 0..grid.height() {
            let mut row = String::new();
            let mut xs = Vec::new();
            for x in 0..grid.width() {
                let symbol = grid.cell(x, y).unwrap().symbol();
                xs.extend(std::iter::repeat_n(x, symbol.len()));
                row.push_str(symbol);
            }
            if let Some(i) = row.find(word) {
                return Some((xs[i], y));
            }
        }
        None
    }

    /// Same as the viewer (step LI3): every line of a note with headings,
    /// nested lists, a lazy line, quotes, a list in a quote, numbers and a
    /// code block starts its text in the column the viewer draws it in.
    /// Rows may differ (the editor keeps the note's own blank lines).
    #[test]
    fn live_lines_start_where_the_viewer_draws_them() {
        let text = "# Alpha\nbravo text\n## Charlie\ndelta para\n\n- echo item\n  - \
                    foxtrot nested\n    golf lazy\n\n> hotel quote\n> - india listed\n\n\
                    1. juliet first\n2. kilo second\n\n```\nlima code\n```\n\nmike end";
        let words = [
            "Alpha", "bravo", "Charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india",
            "juliet", "kilo", "lima", "mike",
        ];
        let page = crate::md::render::render(text, crate::md::render::Kind::Markdown, 60, true);
        let mut viewer = Grid::new(60, 40);
        page.draw(&mut viewer, Rect::new(0, 0, 60, 40), 0);
        // Live, the cursor at the end of the last line, plain text.
        let mut clip = Clipboard::default();
        let mut ed = Editor::new(text).unwrap();
        for _ in 0..30 {
            ed.key(Key::Down, &mut clip);
        }
        ed.key(Key::End, &mut clip);
        let live = drawn(&mut ed, &mut View::live(), 61, 40);
        for word in words {
            // The page drawn alone: the pager puts its gutter left of it.
            let seen = find(&viewer, word).map(|(x, _)| x + GUTTER);
            let shown = find(&live, word).map(|(x, _)| x);
            assert!(seen.is_some(), "{word} not in the viewer");
            assert_eq!(shown, seen, "{word}");
        }
    }

    /// Folds (step LF1): a folded section's lines are not drawn and its
    /// heading ends in ` …`; a section reaching the text's end folds too;
    /// a line typed above moves the fold; the cursor entering opens it.
    #[test]
    fn live_folds_hide_sections_until_the_cursor_enters() {
        let mut clip = Clipboard::default();
        let (h1, _) = crate::md::render::heading_mark(pulldown_cmark::HeadingLevel::H1);
        let mut ed = Editor::new("# A\nbody1\nbody2\n# B\nafter").unwrap();
        // The cursor in `A`'s text, so the heading stays styled.
        for key in [Key::Right, Key::Right] {
            ed.key(key, &mut clip);
        }
        let mut view = View::live();
        view.toggle_fold(0);
        let grid = drawn(&mut ed, &mut view, 30, 9);
        // As in the viewer: no blank row between a folded heading and the
        // next; one after `B` before its text (step LV2).
        assert_eq!(
            rows(&grid)[1..6],
            [
                format!("  {h1}A …"),
                format!("  {h1}B"),
                String::new(),
                "    after".into(),
                String::new()
            ]
        );
        // A line typed above the heading: the fold moves with it.
        for key in [
            Key::Home,
            Key::Char('z'),
            Key::Enter,
            Key::Right,
            Key::Right,
        ] {
            ed.key(key, &mut clip);
        }
        let grid = drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(
            rows(&grid)[1..4],
            ["  z".to_owned(), String::new(), format!("  {h1}A …")]
        );
        // Down into the section: it opens.
        ed.key(Key::Down, &mut clip);
        let grid = drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(
            rows(&grid)[3..7],
            [
                format!("  {h1}A"),
                String::new(),
                "    body1".into(),
                "    body2".into()
            ]
        );
        // The last section, reaching the text's end.
        let mut ed = Editor::new("# A\nx\n# B\ny\nz").unwrap();
        for key in [Key::Right, Key::Right] {
            ed.key(key, &mut clip);
        }
        let mut view = View::live();
        view.toggle_fold(6);
        let grid = drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(
            rows(&grid)[1..7],
            [
                format!("  {h1}A"),
                String::new(),
                "    x".into(),
                String::new(),
                format!("  {h1}B …"),
                String::new()
            ]
        );
    }

    /// Heading markers (step LF2): over a section heading's row the
    /// viewer's marker shows in the gutter, `v` open and `>` folded; a
    /// press on the gutter folds or unfolds; a press on the text is the
    /// editor's; the plain editor takes no mouse here.
    #[test]
    fn live_heading_markers_fold_by_click() {
        let mut clip = Clipboard::default();
        let (h1, _) = crate::md::render::heading_mark(pulldown_cmark::HeadingLevel::H1);
        let mut ed = Editor::new("# A\nx\n# B\ny").unwrap();
        for key in [Key::Right, Key::Right] {
            ed.key(key, &mut clip);
        }
        let mut view = View::live();
        drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(view.mouse(&ed, MouseEvent::Move, 9, 1), Click::Taken);
        let grid = drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(rows(&grid)[1], format!("v {h1}A"));
        assert_eq!(style_at(&grid, 0, 1), crate::pager::MARKER);
        // Off the heading: no marker.
        assert_eq!(view.mouse(&ed, MouseEvent::Move, 9, 2), Click::Taken);
        assert_eq!(
            rows(&drawn(&mut ed, &mut view, 30, 9))[1],
            format!("  {h1}A")
        );
        // A press on the gutter of `# B`'s row (row 5: blank rows as in
        // the viewer, step LV2) folds it.
        assert_eq!(view.mouse(&ed, MouseEvent::Move, 0, 5), Click::Taken);
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 0, 5), Click::Taken);
        let grid = drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(rows(&grid)[5..7], [format!("> {h1}B …"), String::new()]);
        // Again: unfolded.
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 1, 5), Click::Taken);
        let grid = drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(
            rows(&grid)[5..8],
            [format!("v {h1}B"), String::new(), "    y".into()]
        );
        // A press on the heading's text, or on a row without a heading:
        // the editor's.
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 5, 5), Click::Editor);
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 0, 2), Click::Editor);
        // Not live: nothing here.
        let mut plain = View::default();
        drawn(&mut ed, &mut plain, 30, 6);
        assert_eq!(plain.mouse(&ed, MouseEvent::Move, 0, 1), Click::Editor);
        assert_eq!(plain.mouse(&ed, MouseEvent::Press, 0, 1), Click::Editor);
    }

    /// A press on the marker of the section the cursor or the selection
    /// is in (the outermost heading, holding everything) folds it: the
    /// cursor goes to the heading line's end, so the fold stays; folding
    /// another section or unfolding leaves the cursor where it is.
    #[test]
    fn folding_the_cursors_section_moves_the_cursor_out() {
        let mut clip = Clipboard::default();
        let text = "# A\nx\n\n## B\ny\n";
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.find('y').unwrap());
        let mut view = View::live();
        drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(
            view.mouse(&ed, MouseEvent::Press, 0, 1),
            Click::Fold { cursor: 3 }
        );
        ed.jump_to(3);
        let shown = rows(&drawn(&mut ed, &mut view, 30, 9));
        assert!(shown[1].ends_with('…'), "{shown:?}");
        assert!(!shown.iter().any(|r| r.contains('y')), "{shown:?}");
        // Unfolding: the cursor stays.
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 0, 1), Click::Taken);
        let shown = rows(&drawn(&mut ed, &mut view, 30, 9));
        assert!(shown.iter().any(|r| r.contains('y')), "{shown:?}");
        // A selection in the section counts too.
        ed.jump_to(text.find('x').unwrap());
        ed.key(Key::ShiftRight, &mut clip);
        drawn(&mut ed, &mut view, 30, 9);
        assert_eq!(
            view.mouse(&ed, MouseEvent::Press, 0, 1),
            Click::Fold { cursor: 3 }
        );
        // The cursor outside `## B`'s section: folding it moves nothing.
        ed.jump_to(0);
        view.toggle_fold(0);
        let shown = rows(&drawn(&mut ed, &mut view, 30, 9));
        let b = shown.iter().position(|r| r.contains('B')).unwrap();
        let b = u16::try_from(b).unwrap();
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 0, b), Click::Taken);
    }

    /// Footnotes in live mode (MD7): every number and word in the
    /// viewer's row and column, the cursor away; a press on a
    /// reference's number puts the cursor at its definition's text, on
    /// the definition's number back at the reference.
    #[test]
    fn live_footnotes_are_the_viewers() {
        let text = "Alpha[^n] bravo^[charlie **delta**] echo[^m].\n\n\
                    [^n]: Foxtrot golf\n    hotel\nindia.\n\n- juliet[^m]\n\n\
                    [^m]: Kilo.\n[^z]: Lima.\n\nmike";
        let words = [
            "Alpha¹",
            "bravo²(charlie",
            "delta)",
            "echo³.",
            "¹ Foxtrot",
            "hotel",
            "india",
            "juliet³",
            "³ Kilo",
            "⁴ Lima",
            "mike",
        ];
        let page = crate::md::render::render(text, crate::md::render::Kind::Markdown, 70, true);
        let mut viewer = Grid::new(70, 20);
        page.draw(&mut viewer, Rect::new(0, 0, 70, 20), 0);
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let mut view = View::live();
        let live = drawn(&mut ed, &mut view, 73, 22);
        for word in words {
            let seen = find(&viewer, word).map(|(x, y)| (x + GUTTER, y + 1));
            assert!(
                seen.is_some(),
                "{word} not in the viewer: {:#?}",
                rows(&viewer)
            );
            assert_eq!(find(&live, word), seen, "{word}: {:#?}", rows(&live));
        }
        // The reference's `¹`, and the definition's.
        let (x, y) = find(&live, "Alpha¹").unwrap();
        let foxtrot = text.find("Foxtrot").unwrap();
        assert_eq!(
            view.mouse(&ed, MouseEvent::Press, x + 5, y),
            Click::Jump { cursor: foxtrot }
        );
        let (x, y) = find(&live, "¹ Foxtrot").unwrap();
        assert_eq!(
            view.mouse(&ed, MouseEvent::Press, x, y),
            Click::Jump { cursor: 5 }
        );
        // The unused definition's number leads nowhere.
        let (x, y) = find(&live, "⁴ Lima").unwrap();
        assert_eq!(view.mouse(&ed, MouseEvent::Press, x, y), Click::Editor);
    }

    /// Callouts in live mode (MD10, CB6b): every word in the viewer's
    /// row and column, the cursor away, and every cell on the viewer's
    /// background: the tinted box to the right edge, its blank and gap
    /// rows (the gap before a callout on the tint around it, CB15), code
    /// keeping its gray, a table in one tinted (CB14); the cursor on the
    /// first line shows its `[!type]`, still on the tint.
    #[test]
    fn live_callouts_are_the_viewers() {
        let text = "> [!tip] Use *alpha*\n> bravo\n\n> [!WARNING]\n> charlie\n\n> [!my_type]\n\n\
                    > > [!quote] delta\n> > echo\n\n> [!info]+ Open hotel\n> india\n\n\
                    > [!note] kilo\n> - lima\n>\n> ```\n> mike\n> ```\n\n\
                    november\n> [!tip] oscar\n> papa\n> > [!bug] quebec\n> > romeo\n\n\
                    > [!example] sierra\n> | a | b |\n> |---|---|\n> | tango | u |\n\njuliet";
        let words = [
            "Use",
            "alpha",
            "bravo",
            "Warning",
            "charlie",
            "my_type",
            "delta",
            "echo",
            "Open hotel",
            "india",
            "kilo",
            "lima",
            "mike",
            "november",
            "oscar",
            "papa",
            "quebec",
            "romeo",
            "sierra",
            "tango",
            "juliet",
        ];
        let page = crate::md::render::render(text, crate::md::render::Kind::Markdown, 70, true);
        let mut viewer = Grid::new(70, 48);
        page.draw(&mut viewer, Rect::new(0, 0, 70, 48), 0);
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let mut view = View::live();
        let live = drawn(&mut ed, &mut view, 73, 50);
        for word in words {
            let seen = find(&viewer, word).map(|(x, y)| (x + GUTTER, y + 1));
            assert!(
                seen.is_some(),
                "{word} not in the viewer: {:#?}",
                rows(&viewer)
            );
            assert_eq!(find(&live, word), seen, "{word}: {:#?}", rows(&live));
        }
        // Every cell on the viewer's background, up to `juliet`'s row
        // (the cursor's).
        let (_, last) = find(&viewer, "juliet").unwrap();
        for (x, y) in (0..last).flat_map(|y| (0..70).map(move |x| (x, y))) {
            assert_eq!(
                style_at(&live, x + GUTTER, y + 1).bg,
                style_at(&viewer, x, y).bg,
                "({x}, {y}): {:#?}",
                rows(&live)
            );
        }
        let tip = crate::md::callout::look("tip");
        assert_eq!(style_at(&live, 2, 1), Style::PLAIN.bg(tip.tint()), "no bar");
        let on_tip = |style: Style| style.bg(tip.tint());
        assert_eq!(live.cell(4, 1).unwrap().symbol(), tip.icon);
        assert_eq!(style_at(&live, 4, 1), on_tip(tip.title()), "the icon");
        assert_eq!(style_at(&live, 6, 1), on_tip(tip.title()), "the title");
        let (x, y) = find(&live, "alpha").unwrap();
        assert!(
            style_at(&live, x, y)
                .mods
                .contains(Mods::BOLD | Mods::ITALIC)
        );
        assert_eq!(style_at(&live, 4, 2), on_tip(Style::PLAIN), "the body");
        let (x, y) = find(&live, "delta").unwrap();
        assert_eq!(
            style_at(&live, 2, y),
            crate::md::render::QUOTE_BAR,
            "the outer quote"
        );
        let quote = crate::md::callout::look("quote");
        assert_eq!(style_at(&live, x, y), quote.title().bg(quote.tint()));
        // The cursor on the first line: its `[!tip]` as written, still on
        // the tint to the edge.
        ed.jump_to(3);
        let edited = drawn(&mut ed, &mut view, 73, 30);
        assert_eq!(
            rows(&edited)[1],
            "    [!tip] Use alpha",
            "the emphasis stays styled"
        );
        assert_eq!(style_at(&edited, 2, 1).bg, tip.tint());
        assert_eq!(style_at(&edited, 71, 1).bg, tip.tint());
    }

    /// Callouts fold in live mode as headings do (MD10): `[!type]-`
    /// folded on the first frame, `+` open; a press on the title row's
    /// gutter toggles it; the cursor going in opens it.
    #[test]
    fn live_callouts_fold() {
        let mut clip = Clipboard::default();
        let text = "start\n\n> [!tip]- Hidden\n> secret\n\n> [!note]+ Open\n> seen\n\nend";
        let mut ed = Editor::new(text).unwrap();
        let mut view = View::live();
        let shown = rows(&drawn(&mut ed, &mut view, 40, 12));
        assert_eq!(
            shown[1..8],
            [
                "  start",
                "",
                "    ✦ Hidden …",
                "",
                "    ✎ Open",
                "    seen",
                ""
            ]
        );
        // The ` …` on the folded callout's tint (CB6b).
        let grid = drawn(&mut ed, &mut view, 40, 12);
        let tint = crate::md::callout::look("tip").tint();
        assert_eq!(grid.cell(13, 3).unwrap().symbol(), "…");
        assert_eq!(
            (style_at(&grid, 12, 3).bg, style_at(&grid, 13, 3).bg),
            (tint, tint)
        );
        // The gutter of `Open`'s row folds it; of `Hidden`'s opens it.
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 0, 5), Click::Taken);
        let shown = rows(&drawn(&mut ed, &mut view, 40, 12));
        assert_eq!(shown[5], "    ✎ Open …");
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 0, 3), Click::Taken);
        let shown = rows(&drawn(&mut ed, &mut view, 40, 12));
        assert_eq!(shown[3..5], ["    ✦ Hidden", "    secret"]);
        // Folded again; Down from `start` into it opens it (its line's
        // `>` as written under the cursor).
        view.toggle_fold(text.find("> [!tip]").unwrap());
        for _ in 0..3 {
            ed.key(Key::Down, &mut clip);
        }
        let shown = rows(&drawn(&mut ed, &mut view, 40, 12));
        assert!(shown.contains(&"  > secret".to_owned()), "{shown:#?}");
    }

    /// Comments in live mode (MD16), as Obsidian's live preview draws
    /// them: as written and dimmed, the cursor away; nothing in them a
    /// heading, list, link or boxed table; a secret in one still covered.
    #[test]
    fn live_comments_are_shown_as_written() {
        let text = "before %%note **b**%% end\n\n%%\n# Gone\n- [[link]]\n| a | b |\n|---|---|\n\n\
                    > [!secret] S\n> zulu\n\n%%\n\nafter";
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let live = drawn(&mut ed, &mut View::live(), 73, 22);
        let shown = rows(&live);
        assert_eq!(
            shown[1..14],
            [
                "  before %%note **b**%% end",
                "",
                "  %%",
                "  # Gone",
                "  - [[link]]",
                "  | a | b |",
                "  |---|---|",
                "",
                "  > [!secret] S",
                "  •••••••• (click to show)",
                "",
                "  %%",
                "",
            ]
        );
        assert_eq!(shown[14], "  after");
        let dim = |word| {
            let (x, y) = find(&live, word).unwrap();
            live.cell(x, y).unwrap().style().mods.contains(Mods::DIM)
        };
        assert!(dim("note") && dim("Gone") && dim("[!secret]"));
        assert!(!dim("before") && !dim("end") && !dim("after"));
        assert!(!shown.concat().contains("zulu"));
        for (x, y) in (0..73).flat_map(|x| (0..22).map(move |y| (x, y))) {
            assert_eq!(live.cell(x, y).unwrap().link(), 0, "({x}, {y})");
        }
    }

    /// A folded callout first in a `[!secret]`'s body (MD22): the two
    /// folds start on the same line, and the secret's, the longer, wins;
    /// no line of the body after the callout is drawn.
    #[test]
    fn a_folded_callout_in_a_secret_hides_nothing_of_it() {
        let text = "> [!secret] PIN\n> > [!note]- inner\n> > yankee\n> zulu\n> xray\n\nafter";
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let live = drawn(&mut ed, &mut View::live(), 60, 12);
        let shown = rows(&live).concat();
        for word in ["inner", "yankee", "zulu", "xray"] {
            assert!(!shown.contains(word), "{word}: {:#?}", rows(&live));
        }
        assert!(shown.contains("after") && shown.contains("PIN"));
    }

    /// `[!secret]` in live mode (MD11): its body one fixed line in the
    /// viewer's row and column, the cursor away; no grapheme of the body
    /// on the screen, nor a link address in the grid, whatever the body
    /// holds; the cursor on its lines shows it; a press on the fixed line
    /// is the editor's, putting the cursor there.
    #[test]
    fn live_secrets_are_hidden_until_edited() {
        let body = "> ```\n> zulu\n> ```\n> [[yankee]] [x](https://xray.example)\n\
                    > | whiskey | v |\n> |---|---|\n> | 1 | 2 |\n> - victor\n> > [!tip] uniform\n";
        let text = format!("before\n\n> [!secret] PIN\n{body}\nafter\n\n> [!secret]\n> - tango");
        let page = crate::md::render::render(&text, crate::md::render::Kind::Markdown, 70, true);
        let mut viewer = Grid::new(70, 20);
        page.draw(&mut viewer, Rect::new(0, 0, 70, 20), 0);
        let mut ed = Editor::new(&text).unwrap();
        let mut view = View::live();
        let live = drawn(&mut ed, &mut view, 73, 22);
        let shown = rows(&live);
        assert_eq!(
            shown[1..10],
            [
                "  before",
                "",
                "    ⚿ PIN",
                "    •••••••• (click to show)",
                "",
                "  after",
                "",
                "    ⚿ Secret",
                "    •••••••• (click to show)",
            ]
        );
        for word in ["PIN", "after", "Secret"] {
            let seen = find(&viewer, word).map(|(x, y)| (x + GUTTER, y + 1));
            assert_eq!(find(&live, word), seen, "{word}");
        }
        let screen = shown.concat();
        for word in [
            "zulu", "yankee", "xray", "whiskey", "victor", "uniform", "tango", "•  ",
        ] {
            assert!(!screen.contains(word), "{word}: {shown:#?}");
        }
        for (x, y) in (0..73).flat_map(|x| (0..22).map(move |y| (x, y))) {
            assert_eq!(live.cell(x, y).unwrap().link(), 0, "({x}, {y})");
        }
        // A press on the fixed line: the editor's, the cursor goes in.
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 8, 4), Click::Editor);
        ed.jump_to(text.find("> ```").unwrap() + 2);
        let shown = rows(&drawn(&mut ed, &mut view, 73, 22));
        assert!(shown.iter().any(|r| r.contains("zulu")), "{shown:#?}");
        assert!(shown.iter().any(|r| r.contains("whiskey")), "{shown:#?}");
        // The other one stays hidden.
        assert!(!shown.concat().contains("tango"), "{shown:#?}");
    }

    /// Links in live mode (step LF3): a press on a link's text is for the
    /// caller to follow, an internal or a web one; on a link drawn as
    /// written (the cursor in it) it is the editor's; a web link's cells
    /// carry its address for the terminal.
    #[test]
    fn live_link_clicks_are_for_following() {
        let mut clip = Clipboard::default();
        let text = "a [[Note#Head|alias]] b [site](https://example.org)\nlast";
        let mut ed = Editor::new(text).unwrap();
        ed.key(Key::Down, &mut clip);
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 40, 4);
        assert_eq!(rows(&grid)[1], "  a alias b site");
        // `alias` at columns 4 to 8, `site` at 12 to 15.
        let wiki = view.mouse(&ed, MouseEvent::Press, 5, 1);
        let Click::Link {
            target, web: false, ..
        } = wiki
        else {
            panic!("{wiki:?}");
        };
        assert_eq!(&text[target], "Note#Head");
        let site = view.mouse(&ed, MouseEvent::Press, 13, 1);
        let Click::Link {
            target, web: true, ..
        } = site
        else {
            panic!("{site:?}");
        };
        // Told, the bottom line shows its address before the notice.
        ed.tell_web(target);
        let bottom = rows(&drawn(&mut ed, &mut view, 60, 4))[3].clone();
        assert!(
            bottom.starts_with("https://example.org  Web links"),
            "{bottom}"
        );
        drawn(&mut ed, &mut view, 40, 4);
        // Its release is the view's too, so the editor keeps any notice.
        assert_eq!(view.mouse(&ed, MouseEvent::Release, 13, 1), Click::Taken);
        assert_eq!(view.mouse(&ed, MouseEvent::Release, 13, 1), Click::Editor);
        // The web link's cells carry its address; the wiki link's none.
        let link = grid.cell(13, 1).unwrap().link();
        assert_eq!(grid.link_target(link), Some("https://example.org"));
        assert_eq!(grid.cell(5, 1).unwrap().link(), 0);
        // Beside a link, and on a link the cursor is in: the editor's.
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 10, 1), Click::Editor);
        ed.jump_to(5);
        drawn(&mut ed, &mut view, 40, 4);
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 5, 1), Click::Editor);
    }

    /// Markdown links to notes in live mode (LK4): drawn as their text in
    /// the link style, as the viewer draws them; a press on one is for
    /// the caller to follow, its target the path as written (decoded
    /// there); one to another file type is no link.
    #[test]
    fn live_markdown_links_are_note_links() {
        let mut clip = Clipboard::default();
        let text = "a [plan](work/My%20plan.md#Goals) b ![e](x.md) [p](p.png)\nlast";
        let mut ed = Editor::new(text).unwrap();
        ed.key(Key::Down, &mut clip);
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 50, 4);
        assert_eq!(rows(&grid)[1], "  a plan b e p");
        assert_eq!(grid.cell(4, 1).unwrap().style(), crate::md::render::LINK);
        assert_eq!(grid.cell(11, 1).unwrap().style(), crate::md::render::LINK);
        let Click::Link {
            target,
            web: false,
            markdown: true,
        } = view.mouse(&ed, MouseEvent::Press, 5, 1)
        else {
            panic!("no note link");
        };
        assert_eq!(&text[target], "work/My%20plan.md#Goals");
        view.mouse(&ed, MouseEvent::Release, 5, 1);
        let Click::Link { target, .. } = view.mouse(&ed, MouseEvent::Press, 11, 1) else {
            panic!("no embed link");
        };
        assert_eq!(&text[target], "x.md");
        view.mouse(&ed, MouseEvent::Release, 11, 1);
        assert_eq!(
            view.mouse(&ed, MouseEvent::Press, 13, 1),
            Click::Editor,
            "a file"
        );
        // A `[[link]]` says it is none.
        let mut wiki = Editor::new("[[plan]]\nx").unwrap();
        wiki.key(Key::Down, &mut clip);
        let mut view = View::live();
        drawn(&mut wiki, &mut view, 30, 4);
        let click = view.mouse(&wiki, MouseEvent::Press, 3, 1);
        assert!(
            matches!(
                click,
                Click::Link {
                    markdown: false,
                    ..
                }
            ),
            "{click:?}"
        );
    }

    /// Bare links in live mode (MD18): drawn as links, a press on one for
    /// the caller as a web link, its cells carrying its address (a `www.`
    /// one as `https://`); the cursor in one shows it as written, and a
    /// press there is the editor's.
    #[test]
    fn live_bare_links_are_web_links() {
        let mut clip = Clipboard::default();
        let text = "a www.a.org/x, b https://b.org.\nlast";
        let mut ed = Editor::new(text).unwrap();
        ed.key(Key::Down, &mut clip);
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 40, 4);
        assert_eq!(rows(&grid)[1], "  a www.a.org/x, b https://b.org.");
        let target = |x| grid.link_target(grid.cell(x, 1).unwrap().link());
        assert_eq!(target(4), Some("https://www.a.org/x"));
        assert_eq!(target(20), Some("https://b.org"));
        assert_eq!((target(15), target(32)), (None, None), "punctuation");
        assert_eq!(grid.cell(4, 1).unwrap().style(), crate::md::render::LINK);
        let Click::Link {
            target, web: true, ..
        } = view.mouse(&ed, MouseEvent::Press, 5, 1)
        else {
            panic!("no web link");
        };
        assert_eq!(&text[target], "www.a.org/x");
        drawn(&mut ed, &mut view, 40, 4);
        view.mouse(&ed, MouseEvent::Release, 5, 1);
        ed.jump_to(5);
        drawn(&mut ed, &mut view, 40, 4);
        assert_eq!(view.mouse(&ed, MouseEvent::Press, 5, 1), Click::Editor);
    }

    /// Display math in live mode (MD19), in a quote, a list item with no
    /// paragraph (its later lines' blanks are markup) and after text: the
    /// viewer's rows, its gutter left of them.
    #[test]
    fn live_math_rows_are_the_viewers() {
        for text in [
            "> $$\n> q_1\n> $$\n\nend",
            "- $$\n  q_1\n  $$\n\nend",
            "a\n$$\nq\n$$ b",
        ] {
            let page = crate::md::render::render(text, crate::md::render::Kind::Markdown, 40, true);
            let mut viewer = Grid::new(40, 6);
            page.draw(&mut viewer, Rect::new(0, 0, 40, 6), 0);
            let mut ed = Editor::new(text).unwrap();
            ed.jump_to(text.len());
            let live = drawn(&mut ed, &mut View::live(), 40 + GUTTER, 8);
            let gutter = " ".repeat(usize::from(GUTTER));
            let want: Vec<String> = rows(&viewer)[..4]
                .iter()
                .map(|r| {
                    if r.is_empty() {
                        String::new()
                    } else {
                        format!("{gutter}{r}")
                    }
                })
                .collect();
            assert_eq!(rows(&live)[1..5], want, "{text:?}");
        }
    }

    /// Task boxes (MD21): a press on one is the editor's to toggle, in
    /// live and plain mode, its drag and release then the view's in live
    /// mode; beside it, and on one under a hidden secret, the editor's.
    #[test]
    fn task_box_presses_toggle() {
        let text = "- [ ] a\n\n> [!secret]\n> - [ ] pin\n\nend";
        for live in [true, false] {
            let mut ed = Editor::new(text).unwrap();
            ed.jump_to(text.len());
            let mut view = if live { View::live() } else { View::default() };
            let grid = drawn(&mut ed, &mut view, 40, 8);
            let (x, y) = find(&grid, "[ ] a").unwrap();
            for dx in 0..3 {
                let click = view.mouse(&ed, MouseEvent::Press, x + dx, y);
                assert_eq!(click, Click::Task { at: 3 }, "live {live}, {dx}");
            }
            assert_eq!(
                view.mouse(&ed, MouseEvent::Release, x, y),
                if live { Click::Taken } else { Click::Editor }
            );
            assert_eq!(view.mouse(&ed, MouseEvent::Press, x + 4, y), Click::Editor);
            view.mouse(&ed, MouseEvent::Release, x + 4, y);
            if live {
                // Under the secret's fixed line: the box is not drawn.
                let (_, y) = find(&grid, "••••").unwrap();
                for x in 0..40 {
                    let click = view.mouse(&ed, MouseEvent::Press, x, y);
                    assert!(!matches!(click, Click::Task { .. }), "{x}");
                    view.mouse(&ed, MouseEvent::Release, x, y);
                }
            }
        }
    }

    /// Back from the viewer (Ctrl+E): the placed line on its row, in plain
    /// and live mode, the cursor left where it is, off screen or not.
    #[test]
    fn a_placed_screen_keeps_the_viewers_and_leaves_the_cursor() {
        let text: String = (1..=40).map(|i| format!("line {i}\n")).collect();
        let at = |n: usize| text.find(&format!("line {n}\n")).unwrap();
        for live in [false, true] {
            let mut ed = Editor::new(&text).unwrap();
            let mut view = if live { View::live() } else { View::default() };
            view.place(at(20), 2);
            let shown = rows(&drawn(&mut ed, &mut view, 30, 8));
            assert!(shown[3].ends_with("line 20"), "{live}: {shown:?}");
            assert!(shown[1].ends_with("line 18"), "{live}: {shown:?}");
            assert_eq!(ed.cursor(), 0, "{live}");
        }
    }

    /// The wheel scrolls the screen 3 rows, not past the last screen nor
    /// before the first row, the cursor left where it is; the screen keeps
    /// still until the cursor or the text changes: a click puts the cursor
    /// where it lands without a jump, a key brings the cursor back on
    /// screen. Plain and live mode alike.
    #[test]
    fn the_wheel_scrolls_the_screen_not_the_cursor() {
        let mut clip = Clipboard::default();
        let text: String = (1..=12).map(|i| format!("line {i}\n")).collect();
        for live in [false, true] {
            let mut ed = Editor::new(&text).unwrap();
            let mut view = if live { View::live() } else { View::default() };
            // 6 rows of text, from row 1.
            let top = |ed: &mut Editor, view: &mut View| rows(&drawn(ed, view, 30, 8))[1].clone();
            assert!(top(&mut ed, &mut view).ends_with("line 1"), "{live}");
            let wheel = |view: &mut View, ed: &Editor, down| {
                let event = if down {
                    MouseEvent::WheelDown
                } else {
                    MouseEvent::WheelUp
                };
                assert_eq!(view.mouse(ed, event, 10, 3), Click::Taken);
            };
            wheel(&mut view, &ed, true);
            assert!(top(&mut ed, &mut view).ends_with("line 4"), "{live}");
            assert_eq!(ed.cursor(), 0, "{live}");
            // 13 rows (the last one empty): the last screen starts at 8.
            for _ in 0..3 {
                wheel(&mut view, &ed, true);
            }
            assert!(top(&mut ed, &mut view).ends_with("line 8"), "{live}");
            wheel(&mut view, &ed, false);
            assert!(top(&mut ed, &mut view).ends_with("line 5"), "{live}");
            for _ in 0..3 {
                wheel(&mut view, &ed, false);
            }
            assert!(top(&mut ed, &mut view).ends_with("line 1"), "{live}");
            // Away again; a click lands where it is drawn, no jump.
            wheel(&mut view, &ed, true);
            top(&mut ed, &mut view);
            let at = view.position_at(ed.text(), 20, 2, false);
            ed.mouse(MouseEvent::Press, at, std::time::Instant::now());
            // Right of the row's text: its end.
            assert_eq!(
                ed.cursor(),
                text.find("line 5").unwrap() + "line 5".len(),
                "{live}"
            );
            assert!(top(&mut ed, &mut view).ends_with("line 4"), "{live}");
            // Away from the cursor, a key brings it back on screen.
            wheel(&mut view, &ed, true);
            wheel(&mut view, &ed, true);
            assert!(top(&mut ed, &mut view).ends_with("line 8"), "{live}");
            ed.key(Key::Up, &mut clip);
            let shown = rows(&drawn(&mut ed, &mut view, 30, 8));
            assert!(shown[1].ends_with("line 4"), "{live}: {shown:?}");
        }
    }

    /// Rows as in the viewer (step LV1), but blank lines as written (step
    /// BL1, as in Obsidian's live preview): a Setext underline and a code
    /// block's fences get no row while not edited, the fences coming back
    /// while the cursor is in the block; every blank line has a row, the
    /// cursor on it or not.
    #[test]
    fn live_skips_lines_the_viewer_has_no_row_for() {
        let mut clip = Clipboard::default();
        let (h1, _) = crate::md::render::heading_mark(pulldown_cmark::HeadingLevel::H1);
        let text = "\n\nA\n\n\n\nB\n\nTitle\n=====\n\n```\ncode\n```\nend\n\n";
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.find("end").unwrap());
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 30, 18);
        assert_eq!(
            rows(&grid)[1..17],
            [
                String::new(),
                String::new(),
                "  A".into(),
                String::new(),
                String::new(),
                String::new(),
                "  B".into(),
                String::new(),
                format!("  {h1}Title"),
                String::new(),
                "     code".into(),
                // The viewer's blank row after a code block (step LV2).
                String::new(),
                "    end".into(),
                // The blank line after `end`, then the empty last line.
                String::new(),
                String::new(),
                String::new(),
            ]
        );
        // Up into the code block: its fences show.
        ed.key(Key::Up, &mut clip);
        let grid = drawn(&mut ed, &mut view, 30, 18);
        let fences = rows(&grid).iter().filter(|r| r.trim() == "```").count();
        assert_eq!(fences, 2);
    }

    /// Enter on a blank line adds a row each time (step BL1): the lines
    /// it adds stay drawn once the cursor moves on.
    #[test]
    fn live_enter_on_a_blank_line_adds_a_row() {
        let mut clip = Clipboard::default();
        let mut ed = Editor::new("A\n\nB").unwrap();
        ed.jump_to(2);
        let mut view = View::live();
        let b_row = |ed: &mut Editor, view: &mut View| {
            let grid = drawn(ed, view, 30, 12);
            rows(&grid).iter().position(|r| r.trim() == "B")
        };
        let before = b_row(&mut ed, &mut view).unwrap();
        for added in 1..=3 {
            ed.key(Key::Enter, &mut clip);
            assert_eq!(b_row(&mut ed, &mut view), Some(before + added));
        }
        // The cursor away: the rows stay.
        ed.jump_to(0);
        assert_eq!(b_row(&mut ed, &mut view), Some(before + 3));
    }

    /// The viewer's blank rows while scrolling (step LV2): scrolled to the
    /// bottom, then up line by line, the rows shown are the viewer's, and
    /// the cursor is drawn on its line, never on a blank row.
    #[test]
    fn live_gap_rows_scroll_like_rows() {
        let mut clip = Clipboard::default();
        let (h1, _) = crate::md::render::heading_mark(pulldown_cmark::HeadingLevel::H1);
        let mut ed = Editor::new("a\n# H\nb\nc\nd").unwrap();
        for _ in 0..4 {
            ed.key(Key::Down, &mut clip);
        }
        let mut view = View::live();
        // Three rows of text.
        let shown = |ed: &mut Editor, view: &mut View| {
            let grid = drawn(ed, view, 30, 5);
            (
                rows(&grid)[1..4].to_vec(),
                cursor_cell(&grid).map(|(_, y)| y),
            )
        };
        assert_eq!(
            shown(&mut ed, &mut view),
            (
                vec!["    b".into(), "    c".into(), "    d".into()],
                Some(3)
            )
        );
        for _ in 0..3 {
            ed.key(Key::Up, &mut clip);
        }
        // Column 1 of `# H` is in its `# `: drawn as written.
        assert_eq!(
            shown(&mut ed, &mut view),
            (vec!["  # H".into(), String::new(), "    b".into()], Some(1))
        );
        ed.key(Key::Up, &mut clip);
        assert_eq!(
            shown(&mut ed, &mut view),
            (
                vec!["  a".into(), String::new(), format!("  {h1}H")],
                Some(1)
            )
        );
    }

    /// A table the cursor is not in gets the viewer's border rows (step
    /// LT2) and its lines boxed (step LT3): above it, between two body rows, below it (before a blank
    /// line, at the text's end); a click on one goes to the line below;
    /// the cursor entering the table, or a screen too narrow for the box,
    /// leaves it as written.
    #[test]
    fn live_tables_get_border_rows() {
        let mut clip = Clipboard::default();
        let body = |grid: &Grid, rows_shown: usize| rows(grid)[1..=rows_shown].to_vec();
        let text = "| a | b |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |\n\nend";
        let mut ed = Editor::new(text).unwrap();
        for _ in 0..5 {
            ed.key(Key::Down, &mut clip);
        }
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 30, 12);
        assert_eq!(
            body(&grid, 9),
            [
                "  ┌───┬───┐",
                "  │ a │ b │",
                "  ├───┼───┤",
                "  │ 1 │ 2 │",
                "  ├───┼───┤",
                "  │ 3 │ 4 │",
                "  └───┴───┘",
                "",
                "  end"
            ]
        );
        assert_eq!(view.position_at(text, 4, 1, false), Some(0));
        assert_eq!(view.position_at(text, 4, 7, false), Some(40));
        // The cursor in the table: as written.
        ed.key(Key::Up, &mut clip);
        ed.key(Key::Up, &mut clip);
        let grid = drawn(&mut ed, &mut view, 30, 12);
        assert_eq!(
            body(&grid, 3),
            ["  | a | b |", "  |---|---|", "  | 1 | 2 |"]
        );
        // Too narrow for the box: as written.
        let mut ed = Editor::new(text).unwrap();
        for _ in 0..5 {
            ed.key(Key::Down, &mut clip);
        }
        // The box takes 9 columns: as in the viewer, it fits 10 (the
        // last one kept for the cursor); in 9, a column would keep fewer
        // than 3.
        let grid = drawn(&mut ed, &mut View::live(), 10, 12);
        assert_eq!(body(&grid, 1), ["┌───┬───┐"]);
        let grid = drawn(&mut ed, &mut View::live(), 9, 12);
        assert_eq!(body(&grid, 1), ["| a | b"]);

        // After a heading (the viewer's blank row first), at the text's
        // end with or without a line break.
        let h1 = crate::md::render::heading_mark(pulldown_cmark::HeadingLevel::H1).0;
        for text in ["# H\n| a |\n|---|\n| 1 |", "# H\n| a |\n|---|\n| 1 |\n"] {
            let mut ed = Editor::new(text).unwrap();
            ed.key(Key::End, &mut clip);
            let grid = drawn(&mut ed, &mut View::live(), 30, 12);
            assert_eq!(
                body(&grid, 8),
                [
                    format!("  {h1}H").as_str(),
                    "",
                    "    ┌───┐",
                    "    │ a │",
                    "    ├───┤",
                    "    │ 1 │",
                    "    └───┘",
                    ""
                ],
                "{text:?}"
            );
        }
    }

    /// Boxed lines (step LT3): cells padded by their column's alignment
    /// between `│`s, styled, wide characters counted by columns, a short
    /// row's missing cell drawn empty, in a quote; a table without outer
    /// pipes; a click on padding lands at the cell's text's end.
    #[test]
    fn live_table_lines_are_boxed() {
        let mut clip = Clipboard::default();
        let text = "> | Name | Qty | Note |\n> |:--|--:|:-:|\n> | **apple** | 3 |\n\
                    > | 日本 | 120 | x |\n\nend";
        let mut ed = Editor::new(text).unwrap();
        for _ in 0..5 {
            ed.key(Key::Down, &mut clip);
        }
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 40, 12);
        assert_eq!(
            rows(&grid)[1..=9],
            [
                "  │ ┌───────┬─────┬──────┐",
                "  │ │ Name  │ Qty │ Note │",
                "  │ ├───────┼─────┼──────┤",
                "  │ │ apple │   3 │      │",
                "  │ ├───────┼─────┼──────┤",
                "  │ │ 日本  │ 120 │  x   │",
                "  │ └───────┴─────┴──────┘",
                "",
                "  end"
            ]
        );
        let (x, y) = find(&grid, "apple").unwrap();
        assert!(style_at(&grid, x, y).mods.contains(Mods::BOLD));
        // Right after `Name`: its padding, so its text's end. A click on
        // a cell's text lands there, in any column (step LW2); on the
        // `├─┼─┤` line, at that line's start.
        assert_eq!(view.position_at(text, 10, 2, false), Some(8));
        for word in ["120", "x", "日本"] {
            let (x, y) = find(&grid, word).unwrap();
            assert_eq!(
                view.position_at(text, x, y, false),
                text.find(word),
                "{word}"
            );
        }
        assert_eq!(view.position_at(text, 12, 3, false), text.find("> |:"));

        // Padding wider than `SPACES` (64 columns): the ` │ ` after it
        // stays at its column.
        let wide = format!("| a | b |\n|---|---|\n| {} | c |\n\nend", "x".repeat(70));
        let mut ed = Editor::new(&wide).unwrap();
        for _ in 0..4 {
            ed.key(Key::Down, &mut clip);
        }
        let grid = drawn(&mut ed, &mut View::live(), 90, 12);
        assert_eq!(rows(&grid)[2], format!("  │ a{} │ b │", " ".repeat(69)));

        let mut ed = Editor::new("a | b\n--|--\n1 | 2\n\nend").unwrap();
        for _ in 0..4 {
            ed.key(Key::Down, &mut clip);
        }
        let grid = drawn(&mut ed, &mut View::live(), 40, 12);
        assert_eq!(
            rows(&grid)[1..=5],
            [
                "  ┌───┬───┐",
                "  │ a │ b │",
                "  ├───┼───┤",
                "  │ 1 │ 2 │",
                "  └───┴───┘"
            ]
        );
    }

    /// Ctrl+E's anchor: the screen row the cursor's line starts on, as
    /// last drawn; negative when a long line starts above the screen.
    #[test]
    fn line_row_is_where_the_line_starts() {
        let mut clip = Clipboard::default();
        let text = "a\nb\nc\nd\ne\nf\ng";
        let mut ed = Editor::new(text).unwrap();
        for _ in 0..6 {
            ed.key(Key::Down, &mut clip);
        }
        let mut view = View::default();
        assert_eq!(view.line_row(text, 0), None, "before a frame");
        drawn(&mut ed, &mut view, 30, 5);
        assert_eq!(view.line_row(text, ed.cursor()), Some(2));
        assert_eq!(view.line_row(text, 8), Some(0));
        assert_eq!(view.line_row(text, 0), None, "off screen");
        // 100 columns in rows of 19: the cursor's row is the sixth, the
        // last of three shown.
        let long = "x".repeat(100);
        let mut ed = Editor::new(&long).unwrap();
        ed.jump_to(100);
        let mut view = View::default();
        drawn(&mut ed, &mut view, 22, 5);
        assert_eq!(view.line_row(&long, 100), Some(-3));
    }

    /// A table wider than the screen (step LW3): rows as the viewer draws
    /// them, its columns narrowed and its cells wrapped inside them; the
    /// view scrolls over a row's extra rows like any other; a click on
    /// one lands on the word drawn there.
    #[test]
    fn live_wide_tables_wrap_cells_as_the_viewer() {
        let text = "| Situation | What to do |\n|---|:-:|\n| A check fails | Fix it on \
                    **main**, commit, and redo section three. Nothing is tagged yet. |\n\
                    | Hashes differ | Nothing was signed. |\n\nend";
        // The viewer's page 40 wide; the editor's text area too, right of
        // the gutter and left of the kept column.
        let page = crate::md::render::render(text, crate::md::render::Kind::Markdown, 40, true);
        let mut viewer = Grid::new(40, 20);
        page.draw(&mut viewer, Rect::new(0, 0, 40, 20), 0);
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let mut view = View::live();
        let live = drawn(&mut ed, &mut view, 43, 22);
        let seen: Vec<String> = rows(&viewer).into_iter().take(13).collect();
        let shown: Vec<String> = rows(&live)[1..14]
            .iter()
            .map(|row| row.get(2..).unwrap_or("").to_owned())
            .collect();
        assert_eq!(shown, seen);
        assert!(seen.iter().any(|row| row.contains("tagged")), "{seen:#?}");
        // A click on a word in a cell's third line.
        let (x, y) = find(&live, "tagged").unwrap();
        assert_eq!(view.position_at(text, x, y, false), text.find("tagged"));
        // Fewer rows: the last ones, whatever row the top is.
        for height in 4..14usize {
            let grid = drawn(&mut ed, &mut View::live(), 43, height as u16 + 2);
            let tail = &rows(&live)[14 - height..14];
            assert_eq!(rows(&grid)[1..=height], *tail, "{height}");
        }
    }

    /// A mouse drag from a cell down past the table and back (step TD3):
    /// every frame boxed, the same rows, so the drag lands where the mouse
    /// is; on the line below, the selection covers the table's last row.
    #[test]
    fn dragging_over_a_live_table_keeps_it_boxed() {
        use crate::shell::keys::MouseEvent;
        let text = "| a | bb |\n|---|---|\n| c | d |\n\nbelow";
        let mut ed = Editor::new(text).unwrap();
        ed.set_live(true);
        let mut view = View::live();
        ed.jump_to(text.len());
        let boxed = rows(&drawn(&mut ed, &mut view, 30, 10));
        let (ax, ay) = find(&drawn(&mut ed, &mut view, 30, 10), "a │").unwrap();
        let (bx, by) = find(&drawn(&mut ed, &mut view, 30, 10), "below").unwrap();
        let now = std::time::Instant::now();
        let at = view.position_at(text, ax, ay, false);
        ed.mouse(MouseEvent::Press, at, now);
        for (x, y) in [(bx + 2, by), (ax, ay + 2), (bx + 2, by), (bx + 3, by)] {
            let at = view.position_at(ed.text(), x, y, true);
            ed.mouse(MouseEvent::Drag, at, now);
            let grid = drawn(&mut ed, &mut view, 30, 10);
            assert_eq!(rows(&grid)[..6], boxed[..6], "{:#?}", rows(&grid));
        }
        assert_eq!(
            ed.selection(),
            Some(text.find('a').unwrap()..text.len() - 2)
        );
    }

    /// Typing inside a boxed table (step TB1): the table stays boxed while
    /// the cursor is in a cell's text, drawn on the cell's character or
    /// right after its text, in an empty cell at its column's start; a
    /// selection is reversed in its cells, also one reaching out of the
    /// table, which stays boxed (step TD3: a drag over it flickered). On a
    /// hidden pipe it is drawn as written.
    #[test]
    fn live_tables_stay_boxed_while_edited() {
        let text = "| a | bb |  |\n|---|---|---|\n| c | d | e |\n\nend";
        let empty = live::parse(text, true).layout.tables[0].rows[0].1[2].start;
        let bb = text.find("bb").unwrap();
        let mut clip = Clipboard::default();
        let mut ed = Editor::new(text).unwrap();
        let mut view = View::live();
        ed.jump_to(text.len());
        let boxed = rows(&drawn(&mut ed, &mut view, 30, 10));
        assert!(boxed[1].contains('┌'), "{boxed:#?}");
        let (x, y) = find(&drawn(&mut ed, &mut view, 30, 10), "bb").unwrap();
        // On a character, after the text, in the empty cell.
        for (at, cell) in [
            (bb + 1, (x + 1, y)),
            (bb + 2, (x + 2, y)),
            (empty, (x + 5, y)),
        ] {
            ed.jump_to(at);
            let grid = drawn(&mut ed, &mut view, 30, 10);
            assert_eq!(rows(&grid), boxed, "{at}");
            assert_eq!(cursor_cell(&grid), Some(cell), "{at}");
        }
        // A click in the empty cell lands in it.
        assert_eq!(view.position_at(text, x + 5, y, false), Some(empty));
        // A selection inside a cell: blue there, still boxed.
        ed.jump_to(bb);
        ed.key(Key::ShiftRight, &mut clip);
        let grid = drawn(&mut ed, &mut view, 30, 10);
        assert_eq!(rows(&grid), boxed);
        assert!(style_at(&grid, x, y).bg == SELECTED_BG);
        // Reaching out of the table: still boxed, the cells it covers
        // blue.
        ed.key(Key::ShiftDown, &mut clip);
        ed.key(Key::ShiftDown, &mut clip);
        ed.key(Key::ShiftDown, &mut clip);
        assert!(ed.cursor() > text.find("\n\nend").unwrap());
        let grid = drawn(&mut ed, &mut view, 30, 10);
        assert_eq!(rows(&grid)[..6], boxed[..6]);
        let (cx, cy) = find(&grid, "│ c │").unwrap();
        assert!(style_at(&grid, cx + 2, cy).bg == SELECTED_BG);
        // The cursor on a hidden pipe: as written.
        ed.jump_to(0);
        let grid = drawn(&mut ed, &mut view, 30, 10);
        assert!(rows(&grid)[1].contains("| a | bb |"), "{:#?}", rows(&grid));
        // A cell drawing wider than measured (a tab, a spelled-out
        // character; found by the property test): as written, cursor or
        // not.
        for cell in ["a\tb", "\u{202e}x"] {
            let text = format!("| {cell} | b |\n|---|---|\n| c | d |\n\nend");
            let mut ed = Editor::new(&text).unwrap();
            ed.jump_to(text.len());
            let grid = drawn(&mut ed, &mut View::live(), 30, 10);
            assert!(!rows(&grid).concat().contains('┌'), "{:#?}", rows(&grid));
        }
    }

    /// Typing a space at a cell's end (step TB6, found by the property
    /// test) keeps the cursor in the cell, drawn after the space, and the
    /// table boxed at every key.
    #[test]
    fn live_spaces_typed_in_a_cell_keep_it_boxed() {
        let text = "| ab | c |\n|---|---|\n| d | e |\n\nend";
        let mut clip = Clipboard::default();
        let mut ed = Editor::new(text).unwrap();
        ed.set_live(true);
        let mut view = View::live();
        ed.jump_to(text.find("ab").unwrap() + 2);
        let (x, y) = cursor_cell(&drawn(&mut ed, &mut view, 30, 10)).unwrap();
        for (c, shift) in [(' ', 1), ('x', 2)] {
            ed.key(Key::Char(c), &mut clip);
            let grid = drawn(&mut ed, &mut view, 30, 10);
            assert!(
                rows(&grid).concat().contains('┌'),
                "{c:?}: {:#?}",
                rows(&grid)
            );
            assert_eq!(cursor_cell(&grid), Some((x + shift, y)), "{c:?}");
        }
        assert!(ed.text().starts_with("| ab x | c |"));
    }

    /// A short row's missing cell is no place in the row (steps TB1, TB5;
    /// found by the property test): the parser puts it past the row's
    /// line break, and the layout leaves it out, so the cursor there is on
    /// the next line, drawn once, there.
    #[test]
    fn live_missing_cells_hold_no_cursor() {
        let text = "|a|b|\n|-|-|\né(é\r\n\nend";
        let next = text.find("\r\n").unwrap() + 2;
        assert_eq!(live::parse(text, true).layout.tables[0].rows[1].1.len(), 1);
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(next);
        let grid = drawn(&mut ed, &mut View::live(), 11, 7);
        let (_, y) = cursor_cell(&grid).expect("drawn once");
        assert_eq!(rows(&grid)[usize::from(y)], "", "{:#?}", rows(&grid));
    }

    /// A wrapped cell holds the cursor on each of its rows (step TB1): it is
    /// drawn where the character is, the table as when not edited, and
    /// scrolling keeps that row on screen at any height.
    #[test]
    fn live_wrapped_cells_hold_the_cursor() {
        let text = "| Situation | What to do |\n|---|:-:|\n| A check fails | Fix it on \
                    **main**, commit, and redo section three. Nothing is tagged yet. |\n\
                    | Hashes differ | Nothing was signed. |\n\nend";
        let tagged = text.find("tagged").unwrap();
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let reference = rows(&drawn(&mut ed, &mut View::live(), 42, 22));
        ed.jump_to(tagged);
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 42, 22);
        assert_eq!(rows(&grid), reference);
        assert_eq!(cursor_cell(&grid), find(&grid, "tagged"));
        // Every height: the cursor's row shown, `tagged` on it.
        for height in 3..14u16 {
            let grid = drawn(&mut ed, &mut View::live(), 42, height + 2);
            let (x, y) = cursor_cell(&grid).unwrap_or_else(|| panic!("{height}"));
            assert_eq!(find(&grid, "tagged"), Some((x, y)), "{height}");
        }
        // Moving down a row keeps it shown as well.
        let mut clip = Clipboard::default();
        let mut view = View::live();
        drawn(&mut ed, &mut view, 42, 6);
        ed.jump_to(text.find("signed").unwrap());
        let grid = drawn(&mut ed, &mut view, 42, 6);
        assert_eq!(cursor_cell(&grid), find(&grid, "signed"));
        ed.key(Key::Left, &mut clip);
        let grid = drawn(&mut ed, &mut view, 42, 6);
        assert!(cursor_cell(&grid).is_some());
    }

    /// Markup revealed in a cell (step TB1) counts at its written width:
    /// its column widens and every row of the box stays aligned.
    #[test]
    fn live_revealed_markup_widens_its_column() {
        let text = "| **b** | c |\n|---|---|\n| d | e |\n\nend";
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.find('b').unwrap());
        let grid = drawn(&mut ed, &mut View::live(), 30, 10);
        let shown = rows(&grid);
        let table: Vec<&String> = shown
            .iter()
            .filter(|row| row.contains(['│', '┌', '├', '└']))
            .collect();
        assert!(
            table.iter().any(|row| row.contains("│ **b** │ c │")),
            "{shown:#?}"
        );
        let widths: Vec<usize> = table.iter().map(|row| row.chars().count()).collect();
        assert!(widths.windows(2).all(|w| w[0] == w[1]), "{shown:#?}");
    }

    /// Border rows scroll like rows (step LT2): the cursor's row last on
    /// screen counts them; the cursor entering the table drops them.
    #[test]
    fn live_border_rows_scroll_like_rows() {
        let mut clip = Clipboard::default();
        let mut ed = Editor::new("| a |\n|---|\n| 1 |\n\nend").unwrap();
        for _ in 0..4 {
            ed.key(Key::Down, &mut clip);
        }
        let mut view = View::live();
        let shown = |ed: &mut Editor, view: &mut View| {
            let grid = drawn(ed, view, 30, 5);
            (
                rows(&grid)[1..4].to_vec(),
                cursor_cell(&grid).map(|(_, y)| y),
            )
        };
        assert_eq!(
            shown(&mut ed, &mut view),
            (
                vec!["  └───┘".into(), String::new(), "  end".into()],
                Some(3)
            )
        );
        ed.key(Key::Up, &mut clip);
        assert_eq!(
            shown(&mut ed, &mut view),
            (
                vec!["  └───┘".into(), String::new(), "  end".into()],
                Some(2)
            )
        );
        ed.key(Key::Up, &mut clip);
        assert_eq!(
            shown(&mut ed, &mut view),
            (
                vec!["  | 1 |".into(), String::new(), "  end".into()],
                Some(1)
            )
        );
    }

    /// Same rows as the viewer (step LV3): a note shaped like a real one
    /// (a heading, a list, a paragraph, a fenced code block, inline code,
    /// subheadings, a link, a paragraph right before a list, a table,
    /// step LT4): every word
    /// is drawn in the viewer's row and column, the cursor away from them.
    #[test]
    fn live_rows_are_the_viewers() {
        let text = "# Heading\n\n- Item one\n- Item two\n\nThis is a **normal** paragraph \
                    with *italic* alpha:\n\n```rust\npub enum bravo {\n    charlie,\n}\n```\n\n\
                    Look delta `another` echo.\n\n## Subheading\n\n### Subsub\n\nThis is \
                    foxtrot [Monero](https://getmonero.org)\nI am golf testing:\n- \
                    [[hotel#^3y5wrv]]\n\n| Name | Qty |\n|:--|--:|\n| **india** | 3 |\n\
                    | juliet | 120 |\n\nmike ==kilo *lima*== end www.oscar.org/x.\n\n\
                    math $q_1 *r*$ then\n$$\nzeta_2\n$$\nphi [papa](sub/Papa%20note.md) end\n\nA long line wraps between words as in the \
                    viewer: november oscar papa quebec romeo sierra tango uniform victor \
                    whiskey xray yankee zulu.";
        let words = [
            "Heading",
            "one",
            "two",
            "normal",
            "alpha",
            "bravo",
            "charlie",
            "delta",
            "another",
            "Subheading",
            "Subsub",
            "foxtrot",
            "Monero",
            "golf",
            "hotel",
            // A boxed table (steps LT1 to LT3): its borders, cells padded
            // and aligned.
            "┌─",
            "Qty",
            "├─",
            "india",
            "  3 │",
            "juliet",
            "120",
            "└─",
            "mike",
            // A highlight (MD14): its marks hidden.
            "kilo",
            "lima",
            "end",
            "oscar",
            // Math (MD19): its marks hidden, a `$$` line no row.
            "q₁ *r*",
            "then",
            "zeta₂",
            "phi",
            // A Markdown link to a note (LK4): its text only.
            "papa end",
            // A paragraph over two rows of 70 columns: no word cut.
            "november",
            "sierra",
            "uniform",
            "victor",
            "whiskey",
            "zulu",
        ];
        let page = crate::md::render::render(text, crate::md::render::Kind::Markdown, 70, true);
        let mut viewer = Grid::new(70, 50);
        page.draw(&mut viewer, Rect::new(0, 0, 70, 50), 0);
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let live = drawn(&mut ed, &mut View::live(), 73, 52);
        for word in words {
            // The page alone: the pager puts its gutter left of it and
            // its title above.
            let seen = find(&viewer, word).map(|(x, y)| (x + GUTTER, y + 1));
            assert!(seen.is_some(), "{word} not in the viewer");
            assert_eq!(find(&live, word), seen, "{word}");
        }
        // Highlighted on the same background.
        let (x, y) = find(&live, "lima").unwrap();
        let (vx, vy) = find(&viewer, "lima").unwrap();
        let bg = crate::md::render::HIGHLIGHT_BG;
        assert_eq!(live.cell(x, y).unwrap().style().bg, bg);
        assert_eq!(viewer.cell(vx, vy).unwrap().style().bg, bg);
    }

    /// Frontmatter in live mode (MD4): every property drawn in the
    /// viewer's row and column, the cursor away; the cursor on a line
    /// shows it as written, and the fences.
    #[test]
    fn live_properties_are_the_viewers() {
        let text = "---\ntitle: Zebra\ntags: [job, \"a, b\"]\nup: \"[[plan|Pointer]]\"\n\
                    aliases:\n  - one\n  - \"two\"\n\nmap:\n  inner: 1\n---\n# Heading\n\nalpha\n";
        let words = [
            "Zebra", "job", "a, b", "Pointer", "aliases", "one", "two", "inner: 1", "Heading",
            "alpha",
        ];
        let page = crate::md::render::render(text, crate::md::render::Kind::Markdown, 70, true);
        let mut viewer = Grid::new(70, 30);
        page.draw(&mut viewer, Rect::new(0, 0, 70, 30), 0);
        let mut ed = Editor::new(text).unwrap();
        ed.jump_to(text.len());
        let mut view = View::live();
        let live = drawn(&mut ed, &mut view, 73, 32);
        for word in words {
            let seen = find(&viewer, word).map(|(x, y)| (x + GUTTER, y + 1));
            assert!(seen.is_some(), "{word} not in the viewer");
            assert_eq!(find(&live, word), seen, "{word}");
        }
        // The cursor on `up`: its line as written, and the closing fence;
        // the rows above stay where they were.
        ed.jump_to(text.find("up").unwrap());
        let shown = rows(&drawn(&mut ed, &mut view, 73, 32));
        assert_eq!(
            shown[1..4],
            [
                "  title    Zebra",
                "  tags     job, a, b",
                "  up: \"[[plan|Pointer]]\""
            ]
        );
        assert_eq!(shown[10], "  ---");
        // Drawn from the top, the opening fence too.
        let shown = rows(&drawn(&mut ed, &mut View::live(), 73, 32));
        assert_eq!(shown[1..3], ["  ---", "  title    Zebra"]);
    }

    /// Typing in a code block (live mode): its code stays yellow on gray,
    /// its fences show in the box, in the code style; the box widens as
    /// a line grows. Inline code being edited keeps the code style too.
    #[test]
    fn live_code_stays_styled_while_typed() {
        let mut clip = Clipboard::default();
        let mut ed = Editor::new("```\nab\n```\n\n`x` y").unwrap();
        // The cursor at the closing fence: in the block, off the code.
        ed.jump_to(7);
        let mut view = View::live();
        let grid = drawn(&mut ed, &mut view, 30, 8);
        // Rows: the fence, the code, the fence; the gutter's 2 columns
        // and the box's gray column first.
        assert_eq!(rows(&grid)[1..4], ["   ```", "   ab", "   ```"]);
        assert_eq!(style_at(&grid, 3, 1), CODE, "the opening fence");
        assert_eq!(style_at(&grid, 4, 2), CODE, "b");
        // The box: the gray column, `ab`, and one more.
        for x in [2, 5] {
            assert_eq!(style_at(&grid, x, 2).bg, CODE.bg, "({x}, 2)");
        }
        assert_eq!(style_at(&grid, 6, 2).bg, Color::Default);
        // A longer line: the box grows with it, the fences' rows too.
        for key in [Key::Up, Key::End, Key::Char('c'), Key::Char('d')] {
            ed.key(key, &mut clip);
        }
        let grid = drawn(&mut ed, &mut view, 30, 8);
        assert_eq!(rows(&grid)[2], "   abcd");
        assert_eq!(style_at(&grid, 6, 2), CODE, "d");
        assert_eq!(style_at(&grid, 7, 1).bg, CODE.bg, "the fence's row");
        assert_eq!(style_at(&grid, 8, 1).bg, Color::Default);
        // Inline code being edited: its backticks show, in the code style.
        ed.jump_to(ed.text().find("`x`").unwrap() + 1);
        let grid = drawn(&mut ed, &mut view, 30, 8);
        let row = rows(&grid).iter().position(|r| r.contains("`x`")).unwrap();
        let y = u16::try_from(row).unwrap();
        assert_eq!(style_at(&grid, 2, y), CODE, "the backtick");
    }

    /// A note with one table in it (step TB6): 1 to 3 columns, rows short
    /// and long, empty cells, escaped pipes, markup and wide characters,
    /// `\r\n` breaks, in a quote or not, text above and below (right
    /// below: a lazy row).
    fn table_note() -> impl Strategy<Value = String> {
        let cell = "[a-c é日*`]{0,5}|\\*\\*b\\*\\*|a\\\\\\|b";
        (
            1usize..4,
            prop::collection::vec(prop::collection::vec(cell, 0..5), 0..4),
            prop::collection::vec(cell, 3),
            prop::sample::select(vec!["", "> "]),
            prop::sample::select(vec!["\n", "\r\n"]),
            prop::sample::select(vec!["", "before\n\n", "before\n"]),
            prop::sample::select(vec!["", "\n\nafter", "\nafter"]),
        )
            .prop_map(|(columns, rows, head, quote, eol, above, below)| {
                let row = |cells: &[String]| {
                    let cells: Vec<&str> = cells.iter().map(String::as_str).collect();
                    format!("{quote}| {} |", cells.join(" | "))
                };
                let mut lines = vec![
                    row(&head[..columns]),
                    format!("{quote}|{}", "---|".repeat(columns)),
                ];
                lines.extend(rows.iter().map(|cells| row(cells)));
                format!("{above}{}{below}", lines.join(eol))
            })
    }

    proptest! {
        /// Typing inside boxed tables (step TB6): any table, any screen,
        /// any moves from a cell or outside the table: after every key
        /// that moves (keeps the text) the cursor is in a cell's text or
        /// off the table's lines, never on a hidden pipe or padding; after
        /// every key it is drawn exactly once.
        #[test]
        fn live_table_keys_keep_the_cursor_in_cells(
            text in table_note(),
            start in any::<prop::sample::Index>(),
            width in 12u16..60,
            height in 3u16..10,
            keys in prop::collection::vec(0u8..14, 1..16),
        ) {
            use crate::editor::cells::Cells;
            let mut clip = Clipboard::default();
            let mut ed = Editor::new(&text).unwrap();
            ed.set_live(true);
            // The start: a char boundary, moved into a cell if it is on
            // the table's lines.
            let mut at = start.index(text.len() + 1);
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            if let Some(cells) = Cells::around(&text, at) {
                at = cells
                    .nearest(&text, at)
                    .or_else(|| cells.cell_toward(at, true))
                    .unwrap_or(at);
            }
            ed.jump_to(at);
            let mut view = View::live();
            for k in keys {
                // `Key` is not `Clone` (a paste holds text): made here.
                let key = match k {
                    0 => Key::Left,
                    1 => Key::Right,
                    2 => Key::Up,
                    3 => Key::Down,
                    4 => Key::Home,
                    5 => Key::End,
                    6 => Key::Tab,
                    7 => Key::BackTab,
                    8 => Key::ShiftLeft,
                    9 => Key::ShiftRight,
                    10 => Key::ShiftUp,
                    11 => Key::ShiftDown,
                    12 => Key::PageUp,
                    _ => Key::PageDown,
                };
                let before = ed.text().to_owned();
                let tab_in_table = k == 6 && Cells::around(&before, ed.cursor()).is_some();
                ed.key(key, &mut clip);
                let text = ed.text();
                let cursor = ed.cursor();
                // A move, or Tab in a table, which may add cells or a row
                // (step TC1); not typing (Tab outside a table types a tab,
                // and typing may leave the cursor anywhere).
                let moved = text == before || tab_in_table;
                if let Some(cells) = Cells::around(text, cursor).filter(|_| moved) {
                    prop_assert!(
                        cells.cell_at(cursor).is_some(),
                        "key {k} left the cursor at {cursor} on a pipe or padding"
                    );
                }
                // With a selection the look stays styled (step S2): its
                // end may be on a hidden pipe.
                let grid = drawn(&mut ed, &mut view, width, height);
                let drawn = cursor_cell(&grid).is_some() || ed.selection().is_some();
                prop_assert!(drawn, "key {k}: {:#?}", rows(&grid));
            }
        }
    }
}
