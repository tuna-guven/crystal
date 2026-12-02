//! The status line, the one widget the viewer and the editor share
//! (decision 0031). It draws only inside the area it is given, through
//! `Grid::put_str`, so every text is checked by the grid and clipped.

use super::grid::{Grid, Style, display_width};
use super::layout::Rect;

/// Fills the first row of `area` with `style`, `left` at the start and
/// `right` at the end.
/// When they do not fit, `right` wins: it holds the state (locked,
/// unsaved) that must stay visible; then `left`.
pub fn status_line(grid: &mut Grid, area: Rect, left: &str, right: &str, style: Style) {
    if area.is_empty() {
        return;
    }
    let row = Rect::new(area.x, area.y, area.width, 1);
    grid.fill(row, style);
    let right_width = u16::try_from(display_width(right))
        .unwrap_or(u16::MAX)
        .min(area.width);
    let right_x = area.right() - right_width;
    grid.put_str(right_x, area.y, right, style, right_width);
    let gap = u16::from(right_width > 0);
    let room = (right_x - area.x).saturating_sub(gap);
    grid.put_str(area.x, area.y, left, style, room);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::grid::Color;

    fn rows(grid: &Grid) -> Vec<String> {
        (0..grid.height())
            .map(|y| {
                (0..grid.width())
                    .map(|x| grid.cell(x, y).unwrap().symbol())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn status_line_keeps_the_right_side() {
        let style = Style::PLAIN.bg(Color::Blue);
        let mut grid = Grid::new(16, 1);
        let area = grid.area();
        status_line(&mut grid, area, "diary", "unsaved", style);
        assert_eq!(rows(&grid), ["diary    unsaved"]);
        assert!((0..16).all(|x| grid.cell(x, 0).unwrap().style() == style));
        let mut narrow = Grid::new(10, 1);
        let area = narrow.area();
        status_line(&mut narrow, area, "a long name", "unsaved", style);
        assert_eq!(rows(&narrow), ["a  unsaved"]);
        let mut tiny = Grid::new(4, 1);
        let area = tiny.area();
        status_line(&mut tiny, area, "name", "unsaved", style);
        assert_eq!(rows(&tiny), ["unsa"]);
    }

    #[test]
    fn status_line_never_draws_outside_its_area() {
        // Draw into a 4x3 area in the middle of a 10x7 grid, with hostile
        // and wide text; the frame around it stays blank.
        let hostile = "日本\u{1b}[2J\u{202E}語 long text that wraps";
        let area = Rect::new(3, 2, 4, 3);
        let mut grid = Grid::new(10, 7);
        status_line(&mut grid, area, hostile, hostile, Style::PLAIN);
        for y in 0..7 {
            for x in 0..10 {
                let inside = (3..7).contains(&x) && (2..5).contains(&y);
                let cell = grid.cell(x, y).unwrap();
                if !inside {
                    assert_eq!(cell.symbol(), " ", "at ({x}, {y})");
                }
                assert!(!cell.symbol().contains(crate::ui::grid::is_forbidden));
            }
        }
    }
}
