//! Scrolling and folding: which lines a fold hides, stepping over them,
//! the largest scroll, keeping a line on screen, and folding or unfolding
//! the section at the top (decision 0052).
//!
//! The folds' hidden lines are kept as merged runs (`refold`, step VF1):
//! a run's line before its start is the heading of its first fold, and
//! shown (an earlier fold hiding it would have merged into the run), and
//! the line at its end is shown (a fold hiding it would have too). So a
//! step over folds is one binary search, whatever their number; a note
//! of many `[!type]-` callouts starts with as many folds.

use super::*;
use crate::md::render::{Page, Section};

/// The first of `sections` (in line order) whose heading is on `line`.
pub(super) fn section_on(sections: &[Section], line: usize) -> Option<usize> {
    let i = sections.partition_point(|s| s.line < line);
    sections.get(i).filter(|s| s.line == line).map(|_| i)
}

impl Pager {
    /// Makes the hidden runs again from `folded` and the page, and puts
    /// `folded` in order without repeats: after every change to either.
    pub(super) fn refold(&mut self) {
        self.folded.sort_unstable();
        self.folded.dedup();
        let sections = self.page.as_ref().map_or(&[][..], Page::sections);
        let lines = self.lines();
        let mut folds: Vec<(usize, usize)> = self
            .folded
            .iter()
            .filter_map(|&i| sections.get(i))
            .map(|s| (s.line + 1, s.end.min(lines)))
            .filter(|(start, end)| start < end)
            .collect();
        folds.sort_unstable();
        self.runs.clear();
        for (start, end) in folds {
            match self.runs.last_mut() {
                Some(last) if start <= last.end => last.end = last.end.max(end),
                _ => self.runs.push(start..end),
            }
        }
    }

    /// Whether section `i` is folded.
    pub(super) fn is_folded(&self, i: usize) -> bool {
        self.folded.binary_search(&i).is_ok()
    }

    /// Whether a folded section's heading is on `line`.
    pub(super) fn folded_on(&self, line: usize) -> bool {
        let sections = self.page.as_ref().map_or(&[][..], Page::sections);
        section_on(sections, line).is_some_and(|first| {
            (first..sections.len())
                .take_while(|&i| sections.get(i).is_some_and(|s| s.line == line))
                .any(|i| self.is_folded(i))
        })
    }

    /// The hidden run holding `line`, if any.
    fn run_at(&self, line: usize) -> Option<&std::ops::Range<usize>> {
        let i = self.runs.partition_point(|run| run.end <= line);
        self.runs.get(i).filter(|run| run.start <= line)
    }

    /// The first shown line after `line`: past the fold in the way.
    pub(super) fn next_shown(&self, line: usize) -> Option<usize> {
        let next = line + 1;
        let next = self.run_at(next).map_or(next, |run| run.end);
        (next < self.lines()).then_some(next)
    }

    /// The last shown line before `line`: a folded heading stands for
    /// the lines it hides.
    pub(super) fn prev_shown(&self, line: usize) -> Option<usize> {
        let prev = line.checked_sub(1)?;
        Some(self.shown_at(prev))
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
        // A run starts one line after a heading: never at 0.
        self.run_at(line)
            .map_or(line, |run| run.start.saturating_sub(1))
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

    /// The scrollbar's measure: the top row's place among the shown
    /// lines (from 0), and how many lines are shown, a folded section
    /// counting as its heading.
    pub(super) fn shown_index(&self) -> (usize, usize) {
        let (mut before, mut hidden) = (0, 0);
        for run in &self.runs {
            hidden += run.len();
            before += run.end.min(self.scroll).saturating_sub(run.start);
        }
        (
            self.scroll.saturating_sub(before),
            self.lines().saturating_sub(hidden),
        )
    }

    /// Puts shown line `index` (from 0, as `shown_index` counts) on the
    /// top row, within the page: where a drag of the scrollbar's thumb
    /// goes. Each hidden run at or before the line pushes it past.
    pub(super) fn scroll_to_index(&mut self, index: usize) {
        let mut line = index;
        for run in &self.runs {
            if run.start > line {
                break;
            }
            line += run.len();
        }
        let last = self.lines().saturating_sub(1);
        self.scroll = self.shown_at(line.min(last)).min(self.max_scroll());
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
            .or_else(|| self.on_screen().find_map(|line| section_on(sections, line)));
        match i {
            Some(i) => self.toggle(i),
            None => self.notice = Some("No heading here to fold."),
        }
    }

    /// Folds section `i` (an index into the page's sections), or unfolds
    /// it.
    pub(super) fn toggle(&mut self, i: usize) {
        match self.folded.binary_search(&i) {
            Ok(at) => {
                self.folded.remove(at);
            }
            Err(at) => self.folded.insert(at, i),
        }
        self.refold();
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
        self.refold();
    }
}
