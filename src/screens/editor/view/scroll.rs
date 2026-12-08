//! Scrolling: the row a line starts on, the line at the top of the
//! screen, placing the cursor's line, the wheel, the scrollbar and its
//! measure, and keeping the cursor on screen after a key.

use super::*;
use crate::notes::model::lines;

/// What lays the rows out, besides the text: the measure is walked anew
/// when it changes, or when the text is edited (`Measure::clear`).
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Layout {
    pub len: usize,
    pub width: usize,
    /// Live mode, and its sections indented (the readable column off).
    pub live: bool,
    pub indented: bool,
    /// Live mode's folds, as the frame's `Look` kept them.
    pub folds: Vec<usize>,
    /// Live mode only: the cursor and the selection, which show the
    /// markup they touch as written. `None` in plain mode, where they
    /// change no row.
    pub cursor: Option<(usize, Option<Range<usize>>)>,
}

/// The scrollbar's measure (step SS1): where every row of the text
/// starts, in order, as a frame laid them out. Rows, as the viewer
/// measures, so the thumb keeps its length and stays under the mouse
/// while the screen scrolls; walked once per layout (`Layout`), not per
/// frame: about 50 ms per MiB of prose in a release build, linear in the
/// rows for every kind (fences, tables, folds, secrets). Kept for notes
/// up to `LIVE_MAX` only: 8 bytes a row and at most about a row a byte,
/// so 8 MiB for 1 MiB of blank lines, the most rows a note can have.
#[derive(Default)]
pub(super) struct Measure {
    layout: Option<Layout>,
    starts: Vec<RowStart>,
}

/// The order rows come in: by the line or byte they start at, a line's
/// drawn rows (by their place) before its text.
fn order(start: RowStart) -> (usize, bool, usize) {
    (
        start.line(),
        !start.is_drawn(),
        start.ordinal().unwrap_or(0),
    )
}

impl Measure {
    /// Dropped: the text changed, or no bar is drawn.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// The rows of `text` as `live` lays them out, walked again only if
    /// `layout` differs from the last one's. From the text's first row,
    /// as `View::scroll` puts it.
    pub(super) fn update(&mut self, layout: Layout, text: &str, live: &Look) {
        if self.layout.as_ref() == Some(&layout) {
            return;
        }
        let width = layout.width;
        let first = match row_start(text, RowStart::text(0), width, live) {
            start if start == RowStart::text(0) => live.first_row(0),
            start => start,
        };
        self.starts.clear();
        self.starts
            .extend(rows(text, first, width, live).map(|(start, _)| start));
        self.layout = Some(layout);
    }

    /// How many rows the text has.
    pub(super) fn rows(&self) -> usize {
        self.starts.len()
    }

    /// The number of the row `top` starts (from 0), or of the first row
    /// after it if none starts there.
    pub(super) fn index(&self, top: RowStart) -> usize {
        self.starts
            .partition_point(|&start| order(start) < order(top))
    }

    /// Where row `index` starts, the last row's start past the end.
    pub(super) fn start(&self, index: usize) -> Option<RowStart> {
        self.starts
            .get(index)
            .or_else(|| self.starts.last())
            .copied()
    }
}

impl View {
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
    pub(super) fn wheel(&mut self, text: &str, down: bool) {
        self.scroll_rows(text, WHEEL_ROWS, down);
    }

    /// A press on the scrollbar's track: a screen down or up, as the
    /// wheel scrolls, the cursor staying where it is.
    pub(super) fn page(&mut self, text: &str, down: bool) {
        let rows = self.area.map_or(1, |area| usize::from(area.height));
        self.scroll_rows(text, rows, down);
    }

    /// A drag of the scrollbar's thumb: row `index` of the measure on
    /// top (the bar never asks past the last screen); the cursor stays
    /// where it is.
    pub(super) fn scroll_to(&mut self, index: usize) {
        if let Some(top) = self.measure.start(index) {
            self.top = top;
        }
    }

    /// `count` rows down (not past the last screen) or up (not before the
    /// text's first row), as the last frame laid the rows out.
    fn scroll_rows(&mut self, text: &str, count: usize, down: bool) {
        let Some(area) = self.area else { return };
        if !text.is_char_boundary(self.top.line()) {
            return;
        }
        let (width, height) = (usize::from(area.width), usize::from(area.height));
        let live = &self.look;
        let shown = self::rows(text, self.top, width, live);
        if down {
            let starts: Vec<RowStart> = shown.take(height + count).map(|(s, _)| s).collect();
            let step = starts.len().saturating_sub(height).min(count);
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
            self.top = top_for(text, anchor, width, drawn + count + 1, live);
        }
    }

    /// Moves `top` so the cursor's row is on screen.
    pub(super) fn scroll(&mut self, text: &str, cursor: usize, width: usize, rows: usize) {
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
