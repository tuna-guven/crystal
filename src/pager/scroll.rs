//! Scrolling and folding: which lines a fold hides, stepping over them,
//! the largest scroll, keeping a line on screen, and folding or unfolding
//! the section at the top (decision 0052).

use super::*;
use crate::md::render::{Page, Section};

impl Pager {
    /// The folded sections that hide `line`: those it is inside, below
    /// their heading.
    pub(super) fn hiding(&self, line: usize) -> impl Iterator<Item = Section> + '_ {
        let sections = self.page.as_ref().map_or(&[][..], Page::sections);
        self.folded
            .iter()
            .filter_map(|&i| sections.get(i).copied())
            .filter(move |s| s.line < line && line < s.end)
    }

    /// The first shown line after `line`: past every fold in the way.
    pub(super) fn next_shown(&self, line: usize) -> Option<usize> {
        let mut next = line + 1;
        while next < self.lines() {
            match self.hiding(next).map(|s| s.end).max() {
                Some(end) => next = end,
                None => return Some(next),
            }
        }
        None
    }

    /// The last shown line before `line`: a folded heading stands for
    /// the lines it hides.
    pub(super) fn prev_shown(&self, line: usize) -> Option<usize> {
        let mut prev = line.checked_sub(1)?;
        while let Some(heading) = self.hiding(prev).map(|s| s.line).min() {
            prev = heading;
        }
        Some(prev)
    }

    /// `count` shown lines on from `line` (or back), stopping at the ends.
    pub(super) fn step(&self, mut line: usize, count: usize, forward: bool) -> usize {
        for _ in 0..count {
            let next = if forward {
                self.next_shown(line)
            } else {
                self.prev_shown(line)
            };
            match next {
                Some(next) => line = next,
                None => break,
            }
        }
        line
    }

    /// `line` if it is shown, else the folded heading hiding it.
    pub(super) fn shown_at(&self, line: usize) -> usize {
        match self.hiding(line).map(|s| s.line).min() {
            Some(heading) => self.shown_at(heading),
            None => line,
        }
    }

    /// The last shown line (0 for an empty page).
    pub(super) fn last_shown(&self) -> usize {
        self.prev_shown(self.lines()).unwrap_or(0)
    }

    /// The highest scroll: the last screen is full, if the page is long
    /// enough to fill it.
    pub(super) fn max_scroll(&self) -> usize {
        self.step(self.last_shown(), self.rows - 1, false)
    }

    /// Scrolls `count` shown lines down (or up), within the page.
    pub(super) fn scroll_by(&mut self, count: usize, down: bool) {
        self.scroll = self.step(self.scroll, count, down).min(self.max_scroll());
    }

    /// Scrolls as little as needed to show shown line `line`.
    pub(super) fn show_line(&mut self, line: usize) {
        if line < self.scroll {
            self.scroll = line;
        } else if self.step(self.scroll, self.rows - 1, true) < line {
            self.scroll = self.step(line, self.rows - 1, false);
        }
        self.scroll = self.scroll.min(self.max_scroll());
    }

    /// The shown lines on the screen, from the top row down.
    pub(super) fn on_screen(&self) -> impl Iterator<Item = usize> + '_ {
        let top = Some(self.scroll).filter(|&line| line < self.lines());
        std::iter::successors(top, |&line| self.next_shown(line)).take(self.rows)
    }

    /// Tab: folds the section the top row is in (the innermost one whose
    /// heading is at or above it), else the first heading on the screen;
    /// or unfolds it.
    pub(super) fn fold(&mut self) {
        let Some(page) = &self.page else { return };
        let sections = page.sections();
        let top = self.scroll;
        let i = sections
            .iter()
            .rposition(|s| s.line <= top && top < s.end)
            .or_else(|| {
                self.on_screen()
                    .find_map(|line| sections.iter().position(|s| s.line == line))
            });
        match i {
            Some(i) => self.toggle(i),
            None => self.notice = Some("No heading here to fold."),
        }
    }

    /// Folds section `i` (an index into the page's sections), or unfolds
    /// it.
    pub(super) fn toggle(&mut self, i: usize) {
        match self.folded.iter().position(|&f| f == i) {
            Some(at) => {
                self.folded.swap_remove(at);
            }
            None => self.folded.push(i),
        }
        // A fold over the top row: its heading becomes the top.
        self.scroll = self.shown_at(self.scroll).min(self.max_scroll());
    }

    /// Opens every fold hiding `line`, so it can be shown.
    pub(super) fn unfold_to(&mut self, line: usize) {
        let sections = self.page.as_ref().map_or(&[][..], Page::sections);
        self.folded.retain(|&i| {
            sections
                .get(i)
                .is_some_and(|s| !(s.line < line && line < s.end))
        });
    }
}
