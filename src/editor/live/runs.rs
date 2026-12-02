//! The run list `parse` builds, in text order (`Runs`): shown, hidden
//! and replaced ranges of the editor's own text, fence lines, gaps and
//! the elements the cursor reveals; and the styles code and nested tags
//! add.

use std::ops::Range;

use super::*;
use crate::md::Frontmatter;
use crate::md::render::CODE;
use crate::ui::grid::{Mods, Style};

pub(super) fn add(style: Style, mods: Mods) -> Style {
    style.mods(style.mods.union(mods))
}

/// Inline code: the viewer's code style, kept bold or crossed out by an
/// outer tag.
pub(super) fn code(outer: Style) -> Style {
    CODE.mods(outer.mods)
}

/// The runs built so far, up to `pos`, and the elements found.
pub(super) struct Runs<'a> {
    pub(super) text: &'a str,
    pub(super) runs: Vec<Run>,
    pub(super) elements: Vec<Range<usize>>,
    pub(super) code: Vec<Range<usize>>,
    pub(super) pos: usize,
}

impl Runs<'_> {
    /// Records an element, without its final line break.
    pub(super) fn element(&mut self, range: Range<usize>) -> Option<Range<usize>> {
        let range = self.trimmed(range)?;
        self.elements.push(range.clone());
        Some(range)
    }

    /// The frontmatter `f`'s fences, as elements (no line break), and the
    /// range they are shown in, as a fenced code block's (`fenced`).
    pub(super) fn fences(&mut self, f: &Frontmatter) -> (Range<usize>, Vec<Range<usize>>) {
        let close = f.inner.end..f.all.end;
        let fences: Vec<Range<usize>> = [0..f.inner.start, close]
            .into_iter()
            .filter_map(|r| self.element(r))
            .collect();
        let end = fences.last().map_or(f.all.end, |r| r.end);
        (f.all.start..end, fences)
    }

    /// Records code (a block or an inline span), without its line break.
    pub(super) fn code(&mut self, range: Range<usize>) {
        if let Some(range) = self.trimmed(range) {
            self.code.push(range);
        }
    }

    /// `range` without a final line break; `None` if nothing is left.
    pub(super) fn trimmed(&self, range: Range<usize>) -> Option<Range<usize>> {
        let end = range.start
            + self.text[range.clone()]
                .trim_end_matches(['\n', '\r'])
                .len();
        (range.start < end).then_some(range.start..end)
    }

    /// Adds `range` (its part past `pos`), joined to the last run when
    /// drawn alike.
    pub(super) fn push(&mut self, range: Range<usize>, show: Show, style: Style) {
        let range = range.start.max(self.pos)..range.end;
        if range.is_empty() {
            return;
        }
        self.pos = range.end;
        if let Some(last) = self.runs.last_mut()
            && last.range.end == range.start
            && last.style == style
            && last.show == show
            && show.columns().is_none()
        {
            last.range.end = range.end;
            return;
        }
        self.runs.push(Run { range, show, style });
    }

    /// Hides `range`, except its line breaks, which stay shown.
    pub(super) fn hide(&mut self, range: Range<usize>) {
        let mut start = range.start.max(self.pos);
        while start < range.end {
            let piece = &self.text[start..range.end];
            match piece.find(['\n', '\r']) {
                Some(0) => {
                    let len = if piece.starts_with("\r\n") { 2 } else { 1 };
                    self.push(start..start + len, Show::Text, Style::PLAIN);
                    start += len;
                }
                Some(i) => {
                    self.push(start..start + i, Show::Hidden, Style::PLAIN);
                    start += i;
                }
                None => {
                    self.push(start..range.end, Show::Hidden, Style::PLAIN);
                    start = range.end;
                }
            }
        }
    }

    /// The markup from `pos` to `end`: hidden inside `frame` if it hides
    /// markup, else shown as written.
    pub(super) fn gap(&mut self, end: usize, frame: Frame) {
        if frame.hide {
            self.hide(self.pos..end);
        } else {
            self.push(self.pos..end, Show::Text, Style::PLAIN);
        }
    }
}
