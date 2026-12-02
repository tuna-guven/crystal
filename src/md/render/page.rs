//! The rendered page (`Page`): its lines, links, sections and numbers,
//! and drawing one line into the grid. Read-only once `render_shown` has
//! built it; every text it draws is `SafeText` or a fixed string.

use super::*;
use crate::ui::grid::{Grid, Mods, Style};

impl Page {
    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }

    #[expect(
        clippy::indexing_slicing,
        reason = "callers pass index < line_count(); line_starts ascend within runs"
    )]
    pub(super) fn line(&self, index: usize) -> &[Run] {
        let start = self.line_starts[index];
        let end = self
            .line_starts
            .get(index + 1)
            .copied()
            .unwrap_or(self.runs.len());
        &self.runs[start..end]
    }

    #[expect(
        clippy::indexing_slicing,
        reason = "a Text::Extra names an entry the builder pushed to extra"
    )]
    pub(super) fn text_of<'a>(&'a self, text: &'a Text) -> &'a str {
        match text {
            Text::Source(r) => &self.source.as_str()[r.clone()],
            Text::Extra(i, r) => &self.extra[*i].as_str()[r.clone()],
            Text::Fixed(s) => s,
            Text::Rule => "",
        }
    }

    /// A clickable link's address (`LinkTarget::Web`), as drawn into the
    /// terminal's escape sequence.
    pub fn url(&self, index: u32) -> Option<&str> {
        self.urls.get(index as usize).map(|url| self.text_of(url))
    }

    /// The note line (from 1) that starts on line `index`, if one does:
    /// `None` for a wrapped line, a blank and a table border. Where the
    /// editor goes back to from the viewer (`Pager::top_line`); the pager
    /// copies by `note_line`.
    pub fn number(&self, index: usize) -> Option<u32> {
        self.numbers
            .get(index)
            .copied()
            .filter(|&n| n > 0 && n & CONTINUES == 0)
    }

    /// The note line (from 1) line `index` shows: the one starting on it,
    /// or the one a wrapped line continues. `None` for a line holding no
    /// note text (a blank, a table border).
    pub fn note_line(&self, index: usize) -> Option<u32> {
        self.numbers
            .get(index)
            .map(|&n| n & !CONTINUES)
            .filter(|&n| n > 0)
    }

    /// How many `[[links]]` the page has.
    pub fn link_count(&self) -> usize {
        self.links.len()
    }

    /// Link `index`'s target as written (sanitized).
    pub fn link_target(&self, index: usize) -> &str {
        self.links
            .get(index)
            .map_or("", |link| self.text_of(&link.target))
    }

    /// Whether link `index` is a Markdown link to a note (LK3): its
    /// target a decoded path.
    pub fn link_markdown(&self, index: usize) -> bool {
        self.links.get(index).is_some_and(|link| link.markdown)
    }

    /// Whether link `index` is a footnote's number (MD5), and the line it
    /// leads to on this page: `Some(None)` for one that leads nowhere.
    pub fn footnote_jump(&self, index: usize) -> Option<Option<usize>> {
        let link = self.links.get(index)?;
        link.foot.map(|_| link.jump)
    }

    /// The `[!secret]` link `index` shows (MD11), if it is a hidden
    /// secret's line.
    pub fn link_secret(&self, index: usize) -> Option<usize> {
        self.links.get(index).and_then(|link| link.secret)
    }

    /// The first line link `index` is drawn on.
    pub fn link_line(&self, index: usize) -> Option<usize> {
        self.links.get(index).and_then(|link| link.line)
    }

    /// The line of the first heading with this text, ignoring case.
    pub fn heading_line(&self, heading: &str) -> Option<usize> {
        self.headings
            .iter()
            .find(|(text, _)| eq_ci(text, heading))
            .map(|(_, line)| *line)
    }

    /// The sections, in page order.
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }

    /// The line of the block with this id.
    pub fn block_line(&self, id: &str) -> Option<usize> {
        self.blocks
            .iter()
            .find(|(block, _)| block.as_str() == id)
            .map(|(_, line)| *line)
    }

    /// Draws line `index` at (x, y), at most `width` columns, with link
    /// `selected` (if any) reversed, and adds the links drawn to
    /// `clickable`. Returns the columns used.
    pub fn draw_line(
        &self,
        grid: &mut Grid,
        (x, y): (u16, u16),
        width: u16,
        index: usize,
        selected: Option<usize>,
        clickable: &mut Vec<Clickable>,
    ) -> u16 {
        let selected = selected.and_then(|s| u32::try_from(s).ok());
        let mut used = 0;
        for run in self.line(index) {
            let x = x.saturating_add(used);
            let room = width - used;
            let style = if run.link.is_some() && run.link == selected {
                run.style.mods(run.style.mods | Mods::REVERSED)
            } else {
                run.style
            };
            let columns = match run.text {
                Text::Rule => {
                    for i in 0..room {
                        grid.put_str(x + i, y, "─", style, 1);
                    }
                    room
                }
                ref text => grid.put_str(x, y, self.text_of(text), style, room),
            };
            // A clickable link's cells carry its target; the grid checks
            // it again.
            if let Some(url) = run.url.and_then(|u| self.urls.get(u as usize)) {
                let link = grid.add_link(self.text_of(url));
                grid.set_link(x, y, columns, link);
            }
            let target = match (run.link, run.url) {
                (Some(link), _) => Some(LinkTarget::Note(link as usize)),
                (None, Some(url)) => Some(LinkTarget::Web(url)),
                (None, None) => None,
            };
            if let Some(target) = target.filter(|_| columns > 0) {
                clickable.push(Clickable {
                    y,
                    x,
                    columns,
                    target,
                });
            }
            used += columns;
        }
        // A callout's tint to the right edge, after the text: the columns
        // returned stay the text's, so a fold's ` …` still follows it.
        if let Some(tint) = self.fills.get(index).copied().flatten() {
            let fill = Style::PLAIN.bg(tint);
            for i in used..width {
                grid.put_str(x.saturating_add(i), y, " ", fill, 1);
            }
        }
        used
    }

    /// Draws the lines from `scroll` down into `area`.
    #[cfg(test)]
    pub fn draw(&self, grid: &mut Grid, area: Rect, scroll: usize) {
        for (y, index) in (area.y..area.bottom()).zip(scroll..self.line_count()) {
            self.draw_line(grid, (area.x, y), area.width, index, None, &mut Vec::new());
        }
    }
}
