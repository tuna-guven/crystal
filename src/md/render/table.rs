//! Boxed tables: column widths that fit the room (`fit_columns`, also
//! used by the editor's live tables), borders, and cells wrapped inside
//! their column; a table too narrow for its columns is drawn row by row.

use pulldown_cmark::Alignment;

use super::*;
use crate::ui::grid::{Style, display_width};

/// Column widths for a boxed table with `room` columns for cell text, from
/// each column's `natural` width (its widest cell). If all fit, each keeps
/// its width. Else the columns that fit their share of what is left keep
/// theirs, and the wider ones split the rest evenly (the widest getting the
/// odd columns). `None` if that leaves one of them fewer than `MIN_CELL`.
#[expect(
    clippy::indexing_slicing,
    reason = "order holds the indices of natural (and widths), and i < order.len()"
)]
pub fn fit_columns(natural: &[usize], room: usize) -> Option<Vec<usize>> {
    if natural.iter().sum::<usize>() <= room {
        return Some(natural.to_vec());
    }
    let mut order: Vec<usize> = (0..natural.len()).collect();
    order.sort_by_key(|&c| natural[c]);
    let mut widths = natural.to_vec();
    let mut left = room;
    for (i, &c) in order.iter().enumerate() {
        let wide = &order[i..];
        let share = left / wide.len();
        if natural[c] <= share {
            left -= natural[c];
            continue;
        }
        // This column and every wider one are over their share: they
        // split what is left.
        if share < MIN_CELL {
            return None;
        }
        let odd = left % wide.len();
        for (k, &c) in wide.iter().enumerate() {
            widths[c] = share + usize::from(k >= wide.len() - odd);
        }
        break;
    }
    Some(widths)
}

impl<'s> Builder<'s> {
    /// Draws the table read so far, boxed: every column as wide as its
    /// widest cell, cells padded by their column's alignment with one
    /// blank on each side, a border around the table and a rule between
    /// rows (`┌─┬─┐`, `│`, `├─┼─┤`, `└─┴─┘`). A table wider than the
    /// screen is narrowed by `fit_columns`: each cell wraps inside its
    /// column, a row is as tall as its tallest cell, and shorter cells are
    /// padded. Only if a column would keep fewer than `MIN_CELL` columns is
    /// the table drawn unpadded and unboxed, each row wrapping like a
    /// paragraph, `│` between cells, under a full-width rule after the
    /// header. Cells keep their runs (styles, `[[links]]`); padding and
    /// borders are fixed text, so no note text is copied.
    #[expect(
        clippy::indexing_slicing,
        reason = "lines has one iterator per column of widths"
    )]
    pub(super) fn draw_table(&mut self) {
        let Some(table) = self.table.take() else {
            return;
        };
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        if columns == 0 {
            return;
        }
        let mut natural = vec![0; columns];
        for row in &table.rows {
            for (width, cell) in natural.iter_mut().zip(row) {
                *width = (*width).max(self.cell_width(cell));
            }
        }
        let screen = match self.prefix_width() {
            w if w >= self.width => self.width,
            w => self.width - w,
        };
        // `│ ` before each cell, ` ` after it, and the closing `│`.
        let widths = usize::from(screen)
            .checked_sub(3 * columns + 1)
            .and_then(|room| fit_columns(&natural, room));
        let Some(widths) = widths else {
            self.draw_wrapped_table(table, columns);
            return;
        };
        let rows = table.rows.len();
        self.border(&widths, "┌─", "─┬─", "─┐");
        for (i, row) in table.rows.into_iter().enumerate() {
            // Each cell as lines of its column's width.
            let mut cells = row.into_iter();
            let mut lines: Vec<std::vec::IntoIter<Vec<Run>>> = Vec::with_capacity(columns);
            for &width in &widths {
                let cell = cells.next().unwrap_or_default();
                let mut wrapped = if cell.is_empty() {
                    Vec::new()
                } else if self.cell_width(&cell) <= width {
                    vec![cell]
                } else {
                    // At most the screen's width, so it fits a u16.
                    let room = u16::try_from(width).unwrap_or(u16::MAX);
                    self.wrap_runs(&cell, room)
                };
                for line in &mut wrapped {
                    self.trim_end(line);
                }
                lines.push(wrapped.into_iter());
            }
            let height = lines.iter().map(ExactSizeIterator::len).max().unwrap_or(0);
            for _ in 0..height.max(1) {
                for (c, &width) in widths.iter().enumerate() {
                    self.decorate(Text::Fixed(if c == 0 { "│ " } else { " │ " }), QUOTE_BAR);
                    let line = lines[c].next().unwrap_or_default();
                    let room = width.saturating_sub(self.cell_width(&line));
                    let before = match table.aligns.get(c) {
                        Some(Alignment::Right) => room,
                        Some(Alignment::Center) => room / 2,
                        _ => 0,
                    };
                    self.repeat(SPACES, before, PLAIN);
                    self.content.extend(line);
                    self.repeat(SPACES, room - before, PLAIN);
                }
                self.decorate(Text::Fixed(" │"), QUOTE_BAR);
                self.flush();
            }
            if i + 1 < rows {
                self.border(&widths, "├─", "─┼─", "─┤");
            }
        }
        self.border(&widths, "└─", "─┴─", "─┘");
    }

    /// One border line of a boxed table: `left`, then each column's
    /// dashes, `mid` between columns, and `right`.
    pub(super) fn border(
        &mut self,
        widths: &[usize],
        left: &'static str,
        mid: &'static str,
        right: &'static str,
    ) {
        for (c, &width) in widths.iter().enumerate() {
            self.decorate(Text::Fixed(if c == 0 { left } else { mid }), QUOTE_BAR);
            self.repeat(DASHES, width, QUOTE_BAR);
        }
        self.decorate(Text::Fixed(right), QUOTE_BAR);
        self.flush();
    }

    /// A table wider than the screen: rows wrap like paragraphs, cells
    /// parted by `│`, a full-width rule under the header.
    pub(super) fn draw_wrapped_table(&mut self, table: Table, columns: usize) {
        for (i, row) in table.rows.into_iter().enumerate() {
            if i == table.head && i > 0 {
                self.decorate(Text::Rule, QUOTE_BAR);
                self.flush();
            }
            // A short row still gets its `│`s, as in a boxed table.
            let mut cells = row.into_iter();
            for c in 0..columns {
                if c > 0 {
                    self.decorate(Text::Fixed(" │ "), QUOTE_BAR);
                }
                self.content.extend(cells.next().unwrap_or_default());
            }
            self.flush();
        }
    }

    /// The columns `cell` takes on screen.
    pub(super) fn cell_width(&self, cell: &[Run]) -> usize {
        cell.iter()
            .map(|run| display_width(self.text_of(&run.text)))
            .sum()
    }

    /// `count` characters of `fill` (one-character-wide, all the same).
    pub(super) fn repeat(&mut self, fill: &'static str, mut count: usize, style: Style) {
        let char_len = fill.len() / fill.chars().count();
        let most = fill.chars().count();
        while count > 0 {
            let n = count.min(most);
            self.decorate(Text::Fixed(&fill[..n * char_len]), style);
            count -= n;
        }
    }
}
