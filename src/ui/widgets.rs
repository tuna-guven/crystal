//! The widgets the viewer and the editor share (decision 0031): the
//! status line and the scrollbar. They draw only inside the area they are
//! given, through `Grid::put_str`, so every text is checked by the grid
//! and clipped.

use super::grid::{Grid, Mods, Style, display_width};
use super::layout::Rect;

/// The scrollbar's arrows and track: dimmed, in the terminal's color.
const TRACK: Style = Style::PLAIN.mods(Mods::DIM);
/// Its thumb: the terminal's own text color, so it stands out on a light
/// theme as on a dark one.
const THUMB: Style = Style::PLAIN;

/// A scrollbar, one column: `↑` on its first row, `↓` on its last, a thin
/// track between them and a thick thumb on it. Positions are in the
/// caller's units (the viewer's shown lines, the editor's bytes): `first`
/// is the first one on screen, `shown` how many are, `total` how many
/// there are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Bar {
    area: Rect,
    /// The thumb's first row and its length, from the track's first row.
    top: u16,
    len: u16,
    /// The most `first` can be: `total - shown`.
    span: usize,
}

/// What a press on the bar hit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    /// `↑` or `↓`: a step, as the wheel.
    Up,
    Down,
    /// The track above or below the thumb: a screen.
    PageUp,
    PageDown,
    /// The thumb, this many rows below its first: a drag holds it there.
    Thumb(u16),
}

/// `value * num / den`, rounded to the nearest; `den` is not 0. In u128,
/// so no product overflows.
fn scale(value: usize, num: usize, den: usize) -> usize {
    let (value, num, den) = (value as u128, num as u128, den as u128);
    usize::try_from((value * num * 2 + den) / (den * 2)).unwrap_or(usize::MAX)
}

impl Bar {
    /// The bar for `area` (its first column), or `None` when it is not
    /// needed (everything is shown) or has no room (fewer than four rows:
    /// two arrows and a track the thumb can move on).
    pub fn new(area: Rect, first: usize, shown: usize, total: usize) -> Option<Self> {
        if shown >= total || area.width == 0 || area.height < 4 {
            return None;
        }
        let area = Rect::new(area.x, area.y, 1, area.height);
        let track = usize::from(area.height - 2);
        // As long as the share shown, but never all of the track, so the
        // thumb shows where it is.
        let len = scale(track, shown, total).clamp(1, track - 1);
        let room = track - len;
        let span = total - shown;
        let first = first.min(span);
        // At the track's ends only at the text's ends: a thumb at the top
        // means nothing is above.
        let mut top = scale(room, first, span);
        if room >= 2 && 0 < first && first < span {
            top = top.clamp(1, room - 1);
        }
        Some(Self {
            area,
            top: u16::try_from(top).unwrap_or(0),
            len: u16::try_from(len).unwrap_or(1),
            span,
        })
    }

    /// The track's first row on screen.
    const fn track_y(self) -> u16 {
        self.area.y + 1
    }

    /// The thumb's rows on screen.
    fn thumb(self) -> std::ops::Range<u16> {
        let y = self.track_y() + self.top;
        y..y + self.len
    }

    pub fn draw(self, grid: &mut Grid) {
        let (x, last) = (self.area.x, self.area.bottom() - 1);
        grid.put_str(x, self.area.y, "↑", TRACK, 1);
        for y in self.track_y()..last {
            let (symbol, style) = if self.thumb().contains(&y) {
                ("┃", THUMB)
            } else {
                ("│", TRACK)
            };
            grid.put_str(x, y, symbol, style, 1);
        }
        grid.put_str(x, last, "↓", TRACK, 1);
    }

    /// What a press at (`column`, `row`) hit, `None` off the bar.
    pub fn hit(self, column: u16, row: u16) -> Option<Hit> {
        if column != self.area.x || !(self.area.y..self.area.bottom()).contains(&row) {
            return None;
        }
        let thumb = self.thumb();
        Some(if row == self.area.y {
            Hit::Up
        } else if row == self.area.bottom() - 1 {
            Hit::Down
        } else if row < thumb.start {
            Hit::PageUp
        } else if row >= thumb.end {
            Hit::PageDown
        } else {
            Hit::Thumb(row - thumb.start)
        })
    }

    /// The `first` that puts the thumb's top at `row`, less `grab` rows
    /// (a drag holding it `grab` rows below its top): from 0 with the
    /// thumb at the track's top to `total - shown` at its bottom, and at
    /// its bottom only (`at_end`).
    pub fn first_at(self, row: u16, grab: u16) -> usize {
        let room = self.area.height - 2 - self.len;
        let top = row.saturating_sub(self.track_y()).saturating_sub(grab);
        scale(usize::from(top.min(room)), self.span, usize::from(room))
    }

    /// Whether `first` (from `first_at`) is the thumb at the track's
    /// bottom: the end, also where the last screen holds fewer units than
    /// this one (the editor's bytes).
    pub const fn at_end(self, first: usize) -> bool {
        first >= self.span
    }
}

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
    fn bar_shows_where_the_screen_is() {
        let column = Rect::new(9, 1, 3, 12);
        // Everything shown, or no room: no bar.
        assert_eq!(Bar::new(column, 0, 50, 50), None);
        assert_eq!(Bar::new(column, 0, 60, 50), None);
        assert_eq!(Bar::new(Rect::new(9, 1, 3, 3), 0, 10, 50), None);
        assert_eq!(Bar::new(Rect::new(9, 1, 0, 12), 0, 10, 50), None);
        // 10 rows of track; a fifth shown: a thumb of 2 rows.
        let bar = Bar::new(column, 0, 10, 50).unwrap();
        let mut grid = Grid::new(12, 14);
        bar.draw(&mut grid);
        let drawn: Vec<&str> = (0..14).map(|y| grid.cell(9, y).unwrap().symbol()).collect();
        assert_eq!(
            drawn,
            [
                " ", "↑", "┃", "┃", "│", "│", "│", "│", "│", "│", "│", "│", "↓", " "
            ]
        );
        assert_eq!(grid.cell(9, 2).unwrap().style(), THUMB);
        assert_eq!(grid.cell(9, 4).unwrap().style(), TRACK);
        // Only its own column.
        assert!((0..14).all(|y| grid.cell(10, y).unwrap().symbol() == " "));
        // At the end: the thumb at the track's bottom.
        let end = Bar::new(column, 40, 10, 50).unwrap();
        assert_eq!(end.thumb(), 10..12);
        // Past it, as at it.
        assert_eq!(Bar::new(column, 99, 10, 50), Some(end));
        // A step from either end leaves the thumb off that end.
        assert_eq!(Bar::new(column, 1, 10, 50).unwrap().thumb(), 3..5);
        assert_eq!(Bar::new(column, 39, 10, 50).unwrap().thumb(), 9..11);
    }

    #[test]
    fn bar_hits_and_drags() {
        let bar = Bar::new(Rect::new(9, 1, 1, 12), 20, 10, 50).unwrap();
        assert_eq!(bar.thumb(), 6..8);
        assert_eq!(bar.hit(9, 1), Some(Hit::Up));
        assert_eq!(bar.hit(9, 12), Some(Hit::Down));
        assert_eq!(bar.hit(9, 2), Some(Hit::PageUp));
        assert_eq!(bar.hit(9, 5), Some(Hit::PageUp));
        assert_eq!(bar.hit(9, 6), Some(Hit::Thumb(0)));
        assert_eq!(bar.hit(9, 7), Some(Hit::Thumb(1)));
        assert_eq!(bar.hit(9, 8), Some(Hit::PageDown));
        assert_eq!(bar.hit(9, 0), None);
        assert_eq!(bar.hit(9, 13), None);
        assert_eq!(bar.hit(8, 6), None);
        // Dragged to the track's top or past it: the start; to its bottom
        // or past it: the end; held by the thumb's second row.
        assert_eq!(bar.first_at(2, 0), 0);
        assert_eq!(bar.first_at(0, 1), 0);
        assert_eq!(bar.first_at(11, 1), 40);
        assert_eq!(bar.first_at(u16::MAX, 0), 40);
        assert!(bar.at_end(40) && !bar.at_end(39));
        // Halfway down the 8 rows it moves on: halfway.
        assert_eq!(bar.first_at(6, 0), 20);
    }

    proptest::proptest! {
        /// The thumb stays on the track (rows 2 to `height` here, the
        /// arrows on 1 and `height`), never fills it, and is at its top
        /// only at the start and at its bottom only at the end; with as
        /// many positions as rows to move on, a drag to where the thumb is
        /// drawn lands where it is drawn.
        #[test]
        fn bar_thumb_stays_on_the_track(
            height in 0u16..60,
            first in 0usize..10_000,
            shown in 0usize..10_000,
            total in 0usize..10_000,
        ) {
            let Some(bar) = Bar::new(Rect::new(0, 1, 1, height), first, shown, total) else {
                proptest::prop_assert!(shown >= total || height < 4);
                return Ok(());
            };
            let thumb = bar.thumb();
            proptest::prop_assert!(thumb.start >= 2 && thumb.end <= height);
            proptest::prop_assert!(!thumb.is_empty() && thumb.end - thumb.start < height - 2);
            let (span, room) = (total - shown, usize::from(height - 2 - bar.len));
            if room >= 2 {
                proptest::prop_assert_eq!(thumb.start == 2, first == 0);
                proptest::prop_assert_eq!(thumb.end == height, first >= span);
            }
            if span >= room {
                let again = bar.first_at(thumb.start, 0);
                proptest::prop_assert_eq!(Bar::new(bar.area, again, shown, total), Some(bar));
            }
        }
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
