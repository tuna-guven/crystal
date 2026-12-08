//! Drawing the viewer: the title row, the gutter with its heading
//! markers, the page's lines from the scroll position (folded sections
//! left out), the selected link reversed, the backlinks list, and the key
//! line or a notice.

use super::*;
use crate::md::render::{Page, kind_of, render_shown, shown};
use crate::notes::index::Notes;
use crate::notes::settings::Settings;
use crate::ui::grid::{Grid, Mods, Style};
use crate::ui::layout::Rect;
use crate::ui::widgets::{Bar, status_line};

/// Draws `notice` on the bottom line; after a click on a web link
/// (`WEB_LINK`), the link's address `web` before it, checked again, so a
/// deceptive link text is seen (decision 0054). The editor's live mode
/// draws its notices the same.
pub fn put_notice(grid: &mut Grid, bottom: Rect, notice: &str, web: Option<&str>) {
    let mut used = 0;
    if notice == WEB_LINK
        && let Some(url) = web.filter(|url| crate::md::link::clickable(url))
    {
        used = grid.put_str(
            bottom.x,
            bottom.y,
            url,
            NOTICE.mods(Mods::BOLD),
            bottom.width,
        );
        used += grid.put_str(bottom.x + used, bottom.y, "  ", NOTICE, bottom.width - used);
    }
    grid.put_str(
        bottom.x + used,
        bottom.y,
        notice,
        NOTICE,
        bottom.width - used,
    );
}

impl Pager {
    /// The title row, the note, the key line.
    /// Draws the pager. `editor_text` is the editor's current text while
    /// this pager previews it, else `None`. The note goes in a centered
    /// column no wider than `settings`' readable line length; the title
    /// and the key line keep the full width.
    pub fn draw(
        &mut self,
        grid: &mut Grid,
        notes: &Notes,
        editor_text: Option<&str>,
        settings: Settings,
    ) {
        let area = grid.area();
        let (top, rest) = area.split_top(1);
        let (body, bottom) = rest.split_bottom(1);
        // The scrollbar's column, at the right edge: kept even while no
        // bar shows, so the text never moves when one does.
        let (screen, bar_area) = body.split_left(body.width.saturating_sub(1));
        // In the readable column no section is indented, so the text is
        // centered as it is (decision 0078).
        let body = settings.readable_column(screen, GUTTER);
        let kept = kept_column(screen, body);
        let width = body.width.saturating_sub(GUTTER).saturating_sub(kept);
        let indented = settings.readable.is_none();
        self.rows = usize::from(body.height).max(1);
        // What the mouse can point at: only what this frame draws.
        self.drawn.clear();
        self.clickable.clear();
        self.bar = None;
        let previewing = self.preview == Some(self.note) && editor_text.is_some();
        // A note just opened: its `[!type]-` callouts start folded (MD9).
        let opened = self.page.is_none();
        let stale = std::mem::take(&mut self.stale);
        if self.page.is_none() || stale || self.width != width || self.indented != indented {
            let note = notes.note(self.note);
            let text = match editor_text {
                Some(text) if previewing => text,
                _ => note.body.as_str(),
            };
            let kind = kind_of(note.title.as_str());
            self.page = Some(render_shown(text, kind, width, indented, &self.secrets));
            self.width = width;
            self.indented = indented;
            self.selected = None;
            // Sections do not depend on the width; a fold past the end
            // (a shorter preview) is dropped.
            let count = self.page.as_ref().map_or(0, |p| p.sections().len());
            self.folded.retain(|&i| i < count);
            if opened {
                let sections = self.page.as_ref().map_or(&[][..], Page::sections);
                let folded = sections
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.callout == Some(true));
                self.folded.extend(folded.map(|(i, _)| i));
            }
            // The lines may have moved (a new width): the runs again.
            self.refold();
        }
        if let (Some(jump), Some(page)) = (self.jump.take(), &self.page) {
            let line = match &jump {
                Jump::Heading(h) => page.heading_line(h),
                Jump::Block(id) => page.block_line(id),
                Jump::Line(n, _) => (0..page.line_count())
                    .find(|&i| page.note_line(i).is_some_and(|l| l as usize >= *n)),
            };
            match (line, &jump) {
                (Some(line), Jump::Line(_, row)) => {
                    self.scroll = line.saturating_add_signed(-row);
                }
                (Some(line), _) => {
                    self.unfold_to(line);
                    self.scroll = line;
                }
                // Past the last line: the page's end, without a word.
                (None, Jump::Line(..)) => self.scroll = usize::MAX,
                (None, _) => self.notice = Some("That heading or block is not on the page."),
            }
        }
        // After a resize or re-render, the top row is a shown line, and
        // the last screen is full.
        let last = self.lines().saturating_sub(1);
        self.scroll = self.shown_at(self.scroll.min(last)).min(self.max_scroll());

        grid.fill(top, TITLE);
        let marker = if previewing { "preview " } else { "" };
        let title = Rect::new(top.x + 1, top.y, top.width.saturating_sub(1), 1);
        let (name, _) = shown(notes.name(self.note));
        status_line(grid, title, name, marker, TITLE);
        if let Some(list) = &self.backlinks {
            grid.put_str(
                body.x,
                body.y,
                "Linked from (Enter opens, Esc closes):",
                HINT,
                body.width,
            );
            for (row, (i, &note)) in (body.y + 1..body.bottom()).zip(list.notes.iter().enumerate())
            {
                let style = if i == list.selected {
                    SELECTED
                } else {
                    Style::PLAIN
                };
                grid.fill(Rect::new(body.x, row, body.width, 1), style);
                // The shown name, its type dimmed after it (decision 0038).
                let (name, kind) = shown(notes.name(note));
                let room = body.width.saturating_sub(1);
                let used = grid.put_str(body.x + 1, row, name, style, room);
                let dim = style.mods(style.mods | Mods::DIM);
                grid.put_str(body.x + 1 + used, row, kind.label(), dim, room - used);
            }
        } else if let Some(page) = &self.page {
            // The gutter on the left, a gray `>` on each heading that opens
            // a section; the note in the rest.
            let (gutter, text_area) = body.split_left(GUTTER);
            let mut line = Some(self.scroll).filter(|&l| l < page.line_count());
            self.top_row = body.y;
            for y in body.y..body.bottom() {
                let Some(index) = line else { break };
                self.drawn.push(index);
                // By binary search, not a scan of every section per row
                // (step VF2).
                let section = scroll::section_on(page.sections(), index);
                if let Some(i) = section.filter(|_| self.hover == Some(y)) {
                    let mark = if self.is_folded(i) { ">" } else { "v" };
                    grid.put_str(gutter.x, y, mark, MARKER, gutter.width);
                }
                let x = text_area.x;
                let used = page.draw_line(
                    grid,
                    (x, y),
                    width,
                    index,
                    self.selected,
                    &mut self.clickable,
                );
                let folded = self.folded_on(index);
                // On the background under it: a folded callout's tint
                // (CB3c), with no gap in its box.
                if folded {
                    let bg = grid.cell(x + used, y).map(|c| c.style().bg);
                    let style = bg.map_or(HINT, |bg| HINT.bg(bg));
                    grid.put_str(x + used, y, " …", style, width - used);
                }
                line = self.next_shown(index);
            }
            // The scrollbar, in shown lines: a folded section counts as
            // its heading.
            let (first, total) = self.shown_index();
            self.bar = Bar::new(bar_area, first, self.rows, total);
            if let Some(bar) = self.bar {
                bar.draw(grid);
            }
        }
        match self.notice {
            Some(notice) => put_notice(
                grid,
                bottom,
                notice,
                self.web.as_deref().map(String::as_str),
            ),
            None => {
                grid.put_str(bottom.x, bottom.y, HINTS, HINT, bottom.width);
            }
        }
    }
}
