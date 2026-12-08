//! Drawing one frame of the editor: the title, the gutter, each row of
//! text grapheme by grapheme (`draw_row`, `put_grapheme`), the selection
//! band, the gaps live mode leaves, and the key line. Every grapheme goes
//! through `glyph`, so nothing hidden reaches the terminal (decision 0037).

use unicode_segmentation::UnicodeSegmentation;
use zeroize::Zeroizing;

use super::*;
use crate::md::render::CODE;
use crate::notes::model::lines;
use crate::notes::settings::Settings;
use crate::screens::editor::Editor;
use crate::screens::editor::live::layout::on;
use crate::screens::editor::suggest::Source;
use crate::screens::pager::{GUTTER, MARKER, NOTICE, kept_column, put_notice};
use crate::ui::grid::{Color, Grid, Mods, Style, display_width};
use crate::ui::layout::Rect;
use crate::ui::widgets::status_line;

/// Draws the grapheme at `at`, which starts `column` columns into its
/// row, as `live` says (`glyph::put`): its show and, on a web link, the
/// address the terminal opens. Returns the columns it took.
#[allow(clippy::too_many_arguments)]
pub(super) fn put_grapheme(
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
pub(super) fn drawn_style(editor: &Editor, live: &Look, at: usize) -> Style {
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
pub(super) fn draw_gap(grid: &mut Grid, area: Rect, live: &Look, next: RowStart) {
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
pub(super) struct Drew {
    cursor: Option<u16>,
    end: Option<u16>,
}

/// Draws one row: its graphemes, the selection, and the cursor (after the
/// last grapheme when it sits at the line's end), each grapheme as `live`
/// says. Returns the column the cursor was drawn at, if on this row.
pub(super) fn draw_row(
    grid: &mut Grid,
    area: Rect,
    editor: &Editor,
    row: &Row,
    live: &Look,
) -> Drew {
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

impl View {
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
        // The bar's rows are walked again for the new text.
        if edited {
            self.measure.clear();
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
        self.bar = None;

        let live = self.live && editor.text().len() <= LIVE_MAX;
        // The viewer's column, sections unindented in it as there, so
        // Ctrl+E does not move the text sideways.
        let indented = settings.readable.is_none();
        // The editor's kept parse (step PT8): parsed again only after an
        // edit, or when the readable column turns on or off.
        let parsed = live.then(|| editor.parsed(indented));
        // The scrollbar's column, at the right edge, as in the viewer:
        // kept even while no bar shows, so the text never moves.
        let (screen, bar_area) = body.split_left(body.width.saturating_sub(1));
        let body = match &parsed {
            Some(_) => settings.readable_column(screen, GUTTER),
            None => screen,
        };
        // The column right of the text, for the cursor after a full row:
        // the margin right of the readable column, or the text's last
        // column, kept free as in the viewer (`kept_column`).
        let kept = kept_column(screen, body);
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
            self.look = Look::new(&parsed, text, cursor, &selection, &mut self.folds, width);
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
        // The scrollbar, in rows of the whole text, laid out as this
        // frame; none for a note over `LIVE_MAX` (see `view.rs`).
        if text.len() > LIVE_MAX {
            self.measure.clear();
            return;
        }
        let layout = Layout {
            len: text.len(),
            width,
            live,
            indented,
            folds: self.folds.clone(),
            cursor: live.then(|| (editor.cursor(), editor.selection())),
        };
        self.measure.update(layout, text, &self.look);
        let first = self.measure.index(self.top);
        self.bar = Bar::new(bar_area, first, rows, self.measure.rows());
        if let Some(bar) = self.bar {
            bar.draw(grid);
        }
    }

    /// The selection drawn as one band, as in Claude Code (only its look:
    /// what is copied is the selected text): blue edge to edge on a row it
    /// runs through, from its start to the right edge on its first row,
    /// from the left edge to its end on its last. Where the mouse pressed
    /// and is now, right of the text, the band starts and ends there.
    /// `ends`: where each text row's text ends.
    pub(super) fn band(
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
}
