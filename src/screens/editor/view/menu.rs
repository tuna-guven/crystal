//! The block menu (decision 0085, `editor::menu`), drawn over the frame
//! after it (`View::draw_menu`), like the list of link suggestions: a
//! gray box of the main entries with its top left at the cell right
//! clicked, moved left and up to fit; the submenu shown beside it, right
//! of it or else left of it, its first row level with its main entry;
//! under both (or else above them), the highlighted entry's description
//! in italics. Each entry shows what it makes: a heading in its level's
//! icon and style (`heading_mark`), a callout on its tint with its icon
//! and its title's style (`md::callout::look`); the highlight is
//! reversed. A submenu too tall for the screen shows the rows around its
//! highlight. All of it is fixed text, put through `Grid::put_str`.
//!
//! The boxes stay in the text's rows (not over the name or the key
//! line); a menu that does not fit is not drawn, and Esc still closes
//! it. Where the boxes were drawn is kept (`View::menu`) only so the
//! mouse finds the entry under a cell (`View::menu_at`), and only for
//! the menu drawn: keys and clicks read together, before the next frame,
//! can have moved or reopened it, and a click then hits nothing rather
//! than an entry it was not on.
//!
//! Sums of rows or columns are checked: a terminal may be 65535 cells
//! wide or tall, and an overflow would panic (release builds check).

use pulldown_cmark::HeadingLevel;

use super::View;
use crate::md::callout;
use crate::md::render::{CODE_BG, heading_mark};
use crate::screens::editor::Editor;
use crate::screens::editor::menu::{Entry, GRID, Hit, Kind, MAIN, Menu, Sample};
use crate::ui::grid::{Color, Grid, Mods, Style, display_width};
use crate::ui::layout::Rect;

/// The boxes' rows: the suggestion list's gray and foreground.
const BOX: Style = Style::PLAIN.fg(Color::Indexed(255)).bg(CODE_BG);
const DESCRIPTION: Style = BOX.mods(Mods::ITALIC);
/// After a main entry that has a submenu, at the box's right edge.
const ARROW: &str = "▸";
/// The description's least width, and its most rows.
const DESCRIPTION_WIDTH: u16 = 30;
const DESCRIPTION_ROWS: usize = 3;
/// The table grid's cells (steps TF7 to TF10): empty, and picked (up to
/// the size under the mouse or set by keys).
const SQUARE: &str = "□";
const PICKED: &str = "■";
/// The grid's box: a space, then each cell and the space after it; its
/// rows, then the size's row.
const GRID_WIDTH: u16 = 1 + 2 * GRID as u16;
const GRID_ROWS: u16 = GRID as u16 + 1;

/// Where the last frame drew the menu: the cell it opened at, the main
/// box, the submenu's box with the index of the entry on its first row
/// and of the main entry it belongs to, and the table grid's box with
/// the main entry it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    at: (u16, u16),
    main: Rect,
    sub: Option<(Rect, usize, usize)>,
    grid: Option<(Rect, usize)>,
}

/// Where a box `width` by `rows` goes beside `main`: right of it, else
/// left, else at the screen's right edge; its first row level with main
/// entry `entry`, moved up to end by `bottom`.
fn beside(screen: Rect, main: Rect, width: u16, rows: u16, entry: usize, bottom: u16) -> Rect {
    let fits_right = main
        .right()
        .checked_add(width)
        .is_some_and(|end| end <= screen.right());
    let x = if fits_right {
        main.right()
    } else if main.x >= width {
        main.x - width
    } else {
        screen.right() - width
    };
    let level = main.y + u16::try_from(entry).unwrap_or(0);
    Rect::new(x, level.min(bottom - rows), width, rows)
}

impl View {
    /// Draws the editor's block menu over the frame `draw` just made (see
    /// the module comment). Nothing when it is closed or does not fit.
    pub fn draw_menu(&mut self, grid: &mut Grid, editor: &Editor) {
        self.menu = None;
        let (Some(menu), Some(area)) = (editor.menu(), self.area) else {
            return;
        };
        let screen = grid.area();
        let (top, bottom) = (area.y, area.bottom());
        let height = bottom.saturating_sub(top);
        let width = box_width(&MAIN, true);
        let rows = u16::try_from(MAIN.len()).unwrap_or(u16::MAX);
        if width > screen.width || rows > height {
            return;
        }
        let x = menu.at.0.min(screen.right() - width);
        let y = menu.at.1.clamp(top, bottom - rows);
        let main = Rect::new(x, y, width, rows);
        for (row, (i, entry)) in (y..y + rows).zip(MAIN.iter().enumerate()) {
            draw_entry(grid, Rect::new(x, row, width, 1), entry, i == menu.main);
        }
        let sub = menu.submenu().and_then(|entries| {
            let width = box_width(entries, false);
            let rows = u16::try_from(entries.len()).unwrap_or(u16::MAX).min(height);
            if width > screen.width || rows == 0 {
                return None;
            }
            let Rect { x, y, .. } = beside(screen, main, width, rows, menu.main, bottom);
            // The highlight stays in view when not every row fits.
            let first = menu
                .sub
                .map_or(0, |h| (h + 1).saturating_sub(usize::from(rows)));
            for (row, i) in (y..y + rows).zip(first..) {
                let entry = entries.get(i)?;
                draw_entry(
                    grid,
                    Rect::new(x, row, width, 1),
                    entry,
                    menu.sub == Some(i),
                );
            }
            Some((Rect::new(x, y, width, rows), first, menu.main))
        });
        // Table's grid, when it is shown and fits.
        let table =
            (menu.grid_shown() && GRID_WIDTH <= screen.width && GRID_ROWS <= height).then(|| {
                let rect = beside(screen, main, GRID_WIDTH, GRID_ROWS, menu.main, bottom);
                draw_grid(grid, rect, menu.grid);
                (rect, menu.main)
            });
        self.menu = Some(Shown {
            at: menu.at,
            main,
            sub,
            grid: table,
        });
        // The description, under (or else above) all the boxes.
        let boxes = [Some(main), sub.map(|s| s.0), table.map(|t| t.0)];
        let boxes = boxes.iter().flatten();
        let left = boxes.clone().map(|b| b.x).min().unwrap_or(main.x);
        let right = boxes
            .clone()
            .map(|b| b.right())
            .max()
            .unwrap_or(main.right());
        let high = boxes.clone().map(|b| b.y).min().unwrap_or(main.y);
        let low = boxes.map(|b| b.bottom()).max().unwrap_or(main.bottom());
        let width = (right - left).max(DESCRIPTION_WIDTH).min(screen.width);
        let lines = wrap(menu.described().description, usize::from(width - 2));
        let rows = u16::try_from(lines.len()).unwrap_or(u16::MAX);
        let y = if low.checked_add(rows).is_some_and(|end| end <= bottom) {
            low
        } else if top.checked_add(rows).is_some_and(|start| high >= start) {
            high - rows
        } else {
            return;
        };
        let x = left.min(screen.right() - width);
        for (row, line) in (y..y + rows).zip(lines) {
            grid.fill(Rect::new(x, row, width, 1), DESCRIPTION);
            grid.put_str(x + 1, row, line, DESCRIPTION, width - 2);
        }
    }

    /// The entry of `menu` (the editor's open one) drawn at the cell
    /// (`column`, `row`) in the last frame, if any: a main entry, or one
    /// of the submenu shown. Nothing if the last frame drew another menu
    /// (opened at another cell), or a submenu `menu` no longer shows.
    pub fn menu_at(&self, menu: Option<&Menu>, column: u16, row: u16) -> Option<Hit> {
        let (shown, menu) = (self.menu?, menu?);
        if shown.at != menu.at {
            return None;
        }
        let inside =
            |r: Rect| (r.x..r.right()).contains(&column) && (r.y..r.bottom()).contains(&row);
        if inside(shown.main) {
            return Some(Hit::Main(usize::from(row - shown.main.y)));
        }
        // The table grid's cells: each with the space after it; the
        // size's row below them is no cell.
        if let Some((table, owner)) = shown.grid
            && menu.grid_shown()
            && menu.main == owner
            && inside(table)
        {
            let r = usize::from(row - table.y);
            let c = usize::from((column - table.x).saturating_sub(1) / 2).min(GRID - 1);
            return (r < GRID).then_some(Hit::Grid(c, r));
        }
        let (sub, first, owner) = shown.sub?;
        let same = menu.open && menu.main == owner;
        (same && inside(sub)).then(|| Hit::Sub(first + usize::from(row - sub.y)))
    }
}

/// The table grid in `rect` (`GRID_WIDTH` by `GRID_ROWS`): its cells,
/// picked up to `size` (columns, rows), and under them the size, or
/// what to do when none is picked yet.
fn draw_grid(grid: &mut Grid, rect: Rect, size: Option<(usize, usize)>) {
    let (columns, rows) = size.unwrap_or((0, 0));
    grid.fill(rect, BOX);
    for (r, y) in (rect.y..rect.y + GRID_ROWS - 1).enumerate() {
        for c in 0..GRID {
            let picked = c < columns && r < rows;
            let (square, style) = if picked {
                (PICKED, BOX.mods(Mods::BOLD))
            } else {
                (SQUARE, BOX)
            };
            let x = rect.x + 1 + 2 * u16::try_from(c).unwrap_or(0);
            grid.put_str(x, y, square, style, 1);
        }
    }
    let label = match size {
        Some((columns, rows)) => format!("{columns} × {rows}"),
        None => "Pick a size".to_owned(),
    };
    grid.put_str(rect.x + 1, rect.bottom() - 1, &label, BOX, GRID_WIDTH - 1);
}

/// An entry's icon (if any) and style, before the highlight.
fn look(entry: &Entry) -> (&'static str, Style) {
    match entry.sample {
        Sample::Plain => ("", BOX),
        Sample::Heading(level) => {
            let level = match level {
                1 => HeadingLevel::H1,
                2 => HeadingLevel::H2,
                3 => HeadingLevel::H3,
                4 => HeadingLevel::H4,
                5 => HeadingLevel::H5,
                _ => HeadingLevel::H6,
            };
            let (icon, style) = heading_mark(level);
            (icon, style.bg(CODE_BG))
        }
        Sample::Callout(name) => {
            let look = callout::look(name);
            (look.icon, look.title().bg(look.tint()))
        }
    }
}

/// Columns for the entries: a space each side, the icon (and the space
/// after a callout's), the label, and with `arrows` room for ` ▸`.
fn box_width(entries: &[Entry], arrows: bool) -> u16 {
    let widest = entries
        .iter()
        .map(|entry| {
            let (icon, _) = look(entry);
            let gap = usize::from(matches!(entry.sample, Sample::Callout(_)));
            display_width(icon) + gap + display_width(entry.label)
        })
        .max()
        .unwrap_or(0);
    let arrow = if arrows { 1 + display_width(ARROW) } else { 0 };
    u16::try_from(widest + 2 + arrow).unwrap_or(u16::MAX)
}

/// One entry on the row `row` (one row high), reversed if highlighted.
fn draw_entry(grid: &mut Grid, row: Rect, entry: &Entry, highlighted: bool) {
    let (icon, mut style) = look(entry);
    if highlighted {
        style = style.mods(style.mods.union(Mods::REVERSED));
    }
    grid.fill(row, style);
    let mut column = row.x + 1;
    let mut left = row.width.saturating_sub(2);
    let gap = if matches!(entry.sample, Sample::Callout(_)) {
        " "
    } else {
        ""
    };
    for part in [icon, gap, entry.label] {
        let used = grid.put_str(column, row.y, part, style, left);
        column += used;
        left -= used;
    }
    if matches!(entry.kind, Kind::Sub(_)) {
        grid.put_str(row.right() - 2, row.y, ARROW, style, 1);
    }
}

/// `text` (one line of words) in lines of at most `width` columns, at
/// most `DESCRIPTION_ROWS` of them; a word longer than a line is cut by
/// `put_str`, and words past the last row are left out.
fn wrap(text: &str, width: usize) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text.trim();
    while !rest.is_empty() && lines.len() < DESCRIPTION_ROWS {
        let mut end = rest.len();
        if display_width(rest) > width {
            // The last space whose words before it fit, else the first.
            end = rest
                .char_indices()
                .rev()
                .find(|&(i, c)| c == ' ' && display_width(&rest[..i]) <= width)
                .map(|(i, _)| i)
                .or_else(|| rest.find(' '))
                .unwrap_or(rest.len());
        }
        lines.push(&rest[..end]);
        rest = rest[end..].trim_start();
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::super::tests::drawn;
    use super::*;
    use crate::screens::shell::keys::{Key, MouseEvent};

    /// The text of row `y` from column `x`, `width` columns.
    fn text_at(grid: &Grid, x: u16, y: u16, width: u16) -> String {
        (x..x + width)
            .map(|x| grid.cell(x, y).unwrap().symbol())
            .collect()
    }

    /// A live editor on `text` with the menu opened at `cell`, and its
    /// frame with the menu drawn.
    fn menu_drawn(text: &str, cell: (u16, u16), width: u16, height: u16) -> (Editor, View, Grid) {
        let mut ed = Editor::new(text).unwrap();
        ed.set_live(true);
        ed.open_menu(0, cell);
        let mut view = View::live();
        let mut grid = drawn(&mut ed, &mut view, width, height);
        view.draw_menu(&mut grid, &ed);
        (ed, view, grid)
    }

    #[test]
    fn the_main_box_opens_at_the_click() {
        let (ed, view, grid) = menu_drawn("a", (3, 2), 60, 20);
        let width = box_width(&MAIN, true);
        assert_eq!(width, 14);
        assert_eq!(text_at(&grid, 3, 2, width), " Heading    ▸ ");
        assert_eq!(text_at(&grid, 3, 4, width), " Table        ");
        assert_eq!(text_at(&grid, 3, 9, width), " Divider      ");
        assert!(
            grid.cell(3, 2)
                .unwrap()
                .style()
                .mods
                .contains(Mods::REVERSED)
        );
        assert_eq!(grid.cell(3, 3).unwrap().style(), BOX);
        // The description of the highlighted entry under it.
        assert_eq!(
            text_at(&grid, 3, 10, 30).trim_end(),
            " A section title, six levels"
        );
        assert_eq!(text_at(&grid, 3, 11, 30).trim_end(), " deep.");
        assert_eq!(view.menu_at(ed.menu(), 3, 2), Some(Hit::Main(0)));
        assert_eq!(view.menu_at(ed.menu(), 16, 9), Some(Hit::Main(7)));
        assert_eq!(view.menu_at(ed.menu(), 17, 2), None);
        assert_eq!(view.menu_at(ed.menu(), 3, 10), None);
    }

    /// Callout's submenu beside the main box, each type on its tint with
    /// its icon; near the right edge it goes left of the main box; near
    /// the bottom both move up.
    #[test]
    fn submenus_show_what_they_make() {
        let (mut ed, mut view, _) = menu_drawn("a", (0, 1), 60, 24);
        ed.menu_mouse(MouseEvent::Move, Some(Hit::Main(3)));
        let mut grid = drawn(&mut ed, &mut view, 60, 24);
        view.draw_menu(&mut grid, &ed);
        // Its first row level with Callout (row 1 + 3).
        assert_eq!(text_at(&grid, 14, 4, 12), " ✎ Note     ");
        assert_eq!(text_at(&grid, 14, 11, 12), " ⚠ Warning  ");
        let warning = callout::look("warning");
        assert_eq!(grid.cell(15, 11).unwrap().style().bg, warning.tint());
        assert_eq!(grid.cell(15, 11).unwrap().style().fg, warning.color);
        assert_eq!(view.menu_at(ed.menu(), 14, 11), Some(Hit::Sub(7)));
        // Headings in their styles.
        ed.menu_mouse(MouseEvent::Move, Some(Hit::Main(0)));
        ed.menu_mouse(MouseEvent::Move, Some(Hit::Sub(1)));
        let mut grid = drawn(&mut ed, &mut view, 60, 24);
        view.draw_menu(&mut grid, &ed);
        assert_eq!(text_at(&grid, 14, 2, 14), " ○ H2 heading ");
        let h2 = grid.cell(16, 2).unwrap().style();
        assert_eq!(
            (h2.fg, h2.bg),
            (heading_mark(HeadingLevel::H2).1.fg, CODE_BG)
        );
        assert!(h2.mods.contains(Mods::REVERSED.union(Mods::BOLD)));
        // The highlighted heading's description under the boxes.
        assert_eq!(
            text_at(&grid, 0, 9, 30).trim_end(),
            " A main section of the note."
        );
        // At the right edge, the submenu goes left of the main box.
        let (mut ed, mut view, _) = menu_drawn("a", (55, 1), 60, 24);
        ed.menu_mouse(MouseEvent::Move, Some(Hit::Main(1)));
        let mut grid = drawn(&mut ed, &mut view, 60, 24);
        view.draw_menu(&mut grid, &ed);
        let width = box_width(&MAIN, true);
        assert_eq!(text_at(&grid, 60 - width, 1, 9), " Heading ");
        let Kind::Sub(lists) = MAIN[1].kind else {
            panic!("List has a submenu");
        };
        let sub = box_width(lists, false);
        assert_eq!(text_at(&grid, 60 - width - sub, 2, sub), " Bulleted list ");
        // At the bottom: moved up into the text's rows.
        let (_, view, _) = menu_drawn("a", (0, 22), 60, 24);
        let main = view.menu.map(|shown| shown.main).unwrap();
        assert!(main.y < 22 && main.bottom() <= 23, "{main:?}");
    }

    /// The submenu too tall for the screen: the rows around the
    /// highlight; a screen too small for the main box draws nothing.
    #[test]
    fn small_screens() {
        let (mut ed, mut view, _) = menu_drawn("a", (0, 1), 60, 12);
        ed.menu_key(&Key::Down);
        ed.menu_key(&Key::Down);
        ed.menu_key(&Key::Down);
        ed.menu_key(&Key::Right);
        for _ in 0..12 {
            ed.menu_key(&Key::Down);
        }
        let mut grid = drawn(&mut ed, &mut view, 60, 12);
        view.draw_menu(&mut grid, &ed);
        let Some(Shown {
            sub: Some((sub, first, _)),
            ..
        }) = view.menu
        else {
            panic!("no submenu");
        };
        assert_eq!(first + usize::from(sub.height), 13);
        assert_eq!(
            view.menu_at(ed.menu(), sub.x, sub.bottom() - 1),
            Some(Hit::Sub(12)),
            "the highlight on the last row"
        );
        let (_, view, grid) = menu_drawn("a", (0, 1), 60, 6);
        assert_eq!(view.menu, None);
        assert!(!text_at(&grid, 0, 1, 20).contains("Heading"));
    }

    /// A click read with a key or another click before the next frame:
    /// on a submenu the menu no longer shows, or on a menu opened at
    /// another cell, it hits nothing.
    #[test]
    fn stale_frames_hit_nothing() {
        let (mut ed, mut view, _) = menu_drawn("a", (0, 1), 60, 24);
        ed.menu_mouse(MouseEvent::Move, Some(Hit::Main(3)));
        let mut grid = drawn(&mut ed, &mut view, 60, 24);
        view.draw_menu(&mut grid, &ed);
        assert_eq!(view.menu_at(ed.menu(), 14, 11), Some(Hit::Sub(7)));
        // Down: Quote highlighted, Callout's submenu gone, not yet drawn.
        ed.menu_key(&Key::Down);
        assert_eq!(view.menu_at(ed.menu(), 14, 11), None);
        assert_eq!(view.menu_at(ed.menu(), 0, 2), Some(Hit::Main(1)));
        // List's submenu where Callout's was drawn: still nothing there.
        for _ in 0..3 {
            ed.menu_key(&Key::Up);
        }
        ed.menu_key(&Key::Right);
        assert_eq!(ed.menu().map(|m| (m.main, m.open)), Some((1, true)));
        assert_eq!(view.menu_at(ed.menu(), 14, 4), None);
        // Opened again at another cell: the old boxes are not its.
        ed.open_menu(0, (20, 5));
        assert_eq!(view.menu_at(ed.menu(), 0, 2), None);
        assert_eq!(view.menu_at(None, 0, 2), None);
    }

    /// A terminal 65535 cells wide or tall: the boxes at its right and
    /// bottom edges, no overflow.
    #[test]
    fn the_largest_screens() {
        for (width, height, cell) in [
            (u16::MAX, 30, (u16::MAX - 1, 1)),
            (40, u16::MAX, (0, u16::MAX - 2)),
        ] {
            let mut ed = Editor::new("a").unwrap();
            ed.set_live(true);
            ed.open_menu(0, cell);
            // Callout's submenu, then Table's grid.
            for main in [3, 2] {
                ed.menu_mouse(MouseEvent::Move, Some(Hit::Main(main)));
                let mut view = View::live();
                let mut grid = Grid::new(width, height);
                // The text's area as `draw` would set it, to the last row.
                view.area = Some(Rect::new(0, 1, width, height - 1));
                view.draw_menu(&mut grid, &ed);
                let shown = view.menu.expect("drawn");
                assert!(shown.main.right() <= width && shown.main.bottom() <= height);
                if main == 2 {
                    let (table, _) = shown.grid.expect("the grid");
                    assert!(table.right() <= width && table.bottom() <= height);
                }
            }
        }
    }

    /// Table's grid (steps TF7 to TF10): beside the main box, level with
    /// Table; `■` up to the size under the mouse, the size below; its
    /// cells hit as (column, row), each with the space after it; the
    /// size's row hits nothing; a key moving off Table makes its old
    /// cells no hit.
    #[test]
    fn the_table_grid_picks_a_size() {
        let (mut ed, mut view, _) = menu_drawn("a", (0, 1), 60, 24);
        ed.menu_mouse(MouseEvent::Move, Some(Hit::Main(2)));
        let mut grid = drawn(&mut ed, &mut view, 60, 24);
        view.draw_menu(&mut grid, &ed);
        // Level with Table, the third row of the main box (row 1 + 2).
        assert_eq!(text_at(&grid, 14, 3, 13), " □ □ □ □ □ □ ");
        assert_eq!(text_at(&grid, 14, 9, 13).trim_end(), " Pick a size");
        assert_eq!(
            view.menu_at(ed.menu(), 14 + 1 + 2 * 2, 4),
            Some(Hit::Grid(2, 1))
        );
        assert_eq!(view.menu_at(ed.menu(), 14, 3), Some(Hit::Grid(0, 0)));
        assert_eq!(view.menu_at(ed.menu(), 26, 8), Some(Hit::Grid(5, 5)));
        assert_eq!(view.menu_at(ed.menu(), 15, 9), None, "the size's row");
        ed.menu_mouse(MouseEvent::Move, Some(Hit::Grid(2, 1)));
        let mut grid = drawn(&mut ed, &mut view, 60, 24);
        view.draw_menu(&mut grid, &ed);
        for y in [3, 4] {
            assert_eq!(text_at(&grid, 14, y, 13), " ■ ■ ■ □ □ □ ");
        }
        assert_eq!(text_at(&grid, 14, 5, 13), " □ □ □ □ □ □ ");
        assert_eq!(text_at(&grid, 14, 9, 13).trim_end(), " 3 × 2");
        assert!(grid.cell(15, 3).unwrap().style().mods.contains(Mods::BOLD));
        // The description under the boxes: the grid's bottom is row 10.
        assert_eq!(
            text_at(&grid, 0, 10, 30).trim_end(),
            " Pick its size: columns by"
        );
        // Keys now size the grid (↓: 3 × 3); ← at one column leaves it:
        // its cells are no hit before the next frame.
        ed.menu_key(&Key::Down);
        assert_eq!(ed.menu().and_then(|m| m.grid), Some((3, 3)));
        for _ in 0..3 {
            ed.menu_key(&Key::Left);
        }
        assert_eq!(view.menu_at(ed.menu(), 16, 4), None);
    }

    #[test]
    fn descriptions_wrap_by_words() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("one two three", 100), ["one two three"]);
        assert_eq!(wrap("a b c d", 1), ["a", "b", "c"]);
        assert_eq!(wrap("longword x", 4), ["longword", "x"]);
        assert!(wrap("", 10).is_empty());
    }
}
