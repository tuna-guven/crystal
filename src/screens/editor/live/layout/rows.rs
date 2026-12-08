//! Each line's layout: the text between events, paragraphs and their
//! hanging lines, bare links (MD18), and the prefix that stands in for the
//! line's leading markup, interned so equal prefixes share one entry.

use std::ops::Range;

use super::*;
use crate::md::render::CODE;
use crate::ui::grid::{Color, Style, display_width};

/// `range` without the spaces and tabs around its text (a table cell).
/// An empty cell's text is empty, after its first space when it starts
/// with one (step TC1): the cursor sits there, so what is typed into
/// `|  |` reads `| x |`, as in a table written by hand.
pub(super) fn trimmed(text: &str, range: &Range<usize>) -> Range<usize> {
    let cell = &text[range.clone()];
    if cell.trim_matches([' ', '\t']).is_empty() {
        let at = range.start + usize::from(cell.starts_with(' '));
        return at..at;
    }
    let start = range.start + (cell.len() - cell.trim_start_matches([' ', '\t']).len());
    let end = range.end - (cell.len() - cell.trim_end_matches([' ', '\t']).len());
    start..end
}

/// `width` spaces (at most `SPACES`).
pub(super) fn spaces(width: u16) -> &'static str {
    &SPACES[..usize::from(width).min(SPACES.len())]
}

/// A code line's width after its markup, a tab as `TAB` columns.
pub(super) fn code_width(text: &str, line: &Line) -> usize {
    let end = text[line.markup.end..]
        .find('\n')
        .map_or(text.len(), |i| line.markup.end + i);
    // A fence line is markup only: no width.
    text[line.markup.end..end]
        .trim_end_matches('\r')
        .split('\t')
        .map(display_width)
        .sum::<usize>()
        + TAB * text[line.markup.end..end].matches('\t').count()
}

impl<'a> Builder<'a> {
    /// Content over `range`: its first line ends its markup there; any
    /// later line it starts (a code block's text) starts with content.
    pub(super) fn content(&mut self, range: &Range<usize>) {
        self.before(range.start);
        if self.next <= range.start {
            self.line(range.start);
        }
        while self.next < range.end && self.next < self.text.len() {
            let start = self.next;
            self.line(start);
        }
    }

    /// A paragraph (or inline code or math) over `range`: as `content`,
    /// but a later line's leading
    /// blanks (and `>`s in a quote) are markup, as the parser strips them
    /// and the viewer draws none (a footnote's `    more`, MD7).
    pub(super) fn paragraph(&mut self, range: &Range<usize>) {
        self.before(range.start);
        if self.next <= range.start {
            self.line(range.start);
        }
        let quoted = self
            .containers
            .iter()
            .any(|c| matches!(c, Container::Quote(_) | Container::Callout(_)));
        while self.next < range.end && self.next < self.text.len() {
            let start = self.next;
            let line = &self.text[start..self.next_end];
            let content = line.len()
                - line
                    .trim_start_matches(|c| c == ' ' || c == '\t' || (quoted && c == '>'))
                    .len();
            self.line(start + content);
        }
    }

    /// Lays out, markup only, every line that ends before `at`'s line.
    pub(super) fn before(&mut self, at: usize) {
        while self.next <= self.text.len() && self.next_end < at {
            self.bare();
        }
    }

    /// Lays out, markup only, every line that starts before `end`.
    pub(super) fn upto(&mut self, end: usize) {
        while self.next < end && self.next <= self.text.len() {
            self.bare();
        }
    }

    /// Where the line starting at `start` ends (its line break, or the
    /// text's end).
    pub(super) fn end_of(&self, start: usize) -> usize {
        self.text[start.min(self.text.len())..]
            .find('\n')
            .map_or(self.text.len(), |i| start + i)
    }

    /// Lays out the next line, which has no content.
    pub(super) fn bare(&mut self) {
        let start = self.next;
        let end = self.next_end;
        let line = self.text[start..end].trim_end_matches('\r');
        let quoted = self
            .containers
            .iter()
            .any(|c| matches!(c, Container::Quote(_) | Container::Callout(_)));
        // A heading's bare line (a Setext underline, an empty heading) is
        // markup whole; a fence only up to its backticks, so shown while
        // the cursor is in its block it sits in the gray box like code.
        let markup = if self.hide_bare && self.code.is_none() {
            line.len()
        } else {
            line.len()
                - line
                    .trim_start_matches(|c| c == ' ' || c == '\t' || (quoted && c == '>'))
                    .len()
        };
        let skip = self.hide_bare && (self.code.is_some() || self.heading == Some(true));
        if !skip {
            self.blank_since = line[markup..].trim().is_empty();
        }
        self.push(start, start + markup, false, skip);
    }

    /// Lays out the next line, whose content starts at `content`.
    pub(super) fn line(&mut self, content: usize) {
        let start = self.next;
        // A numbered item's first line shows its number as written.
        let mut markup_end = content;
        for container in &mut self.containers {
            if let Container::Item {
                marker: None,
                number,
                width,
                shown: false,
            } = container
                && (start..content).contains(number)
            {
                markup_end = markup_end.min(*number);
                *width =
                    u16::try_from(display_width(&self.text[*number..content])).unwrap_or(u16::MAX);
            }
        }
        for container in &self.containers {
            if let Container::Note {
                at, shown: false, ..
            } = container
                && (start..content).contains(at)
            {
                markup_end = markup_end.min(*at);
            }
        }
        self.blank_since = false;
        self.push(start, markup_end, true, false);
    }

    /// Adds the line starting at `start` with markup up to `markup_end`;
    /// `content` marks its item markers as shown.
    pub(super) fn push(&mut self, start: usize, markup_end: usize, content: bool, skip: bool) {
        if self.heading.is_some() {
            self.heading = Some(true);
        }
        self.prefix(content);
        let first = self.intern();
        let fill = self.prefix(false);
        let rest = self.intern();
        if self.code == Some(usize::MAX) {
            self.code = Some(self.layout.lines.len());
        }
        self.layout.lines.push(Line {
            markup: start..markup_end,
            first,
            rest,
            section: self.section,
            skip,
            gap: std::mem::take(&mut self.gap_next),
            code: None,
            fill,
            gap_fill: self.gap_fill_next.take(),
        });
        self.next = self.next_end + 1;
        self.next_end = self.end_of(self.next);
    }

    /// Builds the prefix of a row in `scratch`: on a line's first row
    /// (`first`), an item's marker not shown yet is shown, and then counts
    /// as shown. Every piece after a callout's column is on its tint
    /// (CB4); the innermost callout's tint is returned.
    pub(super) fn prefix(&mut self, first: bool) -> Option<Color> {
        let pieces = &mut self.scratch;
        pieces.clear();
        if self.section > 0 {
            pieces.push((spaces(self.section), Style::PLAIN));
        }
        let mut tint = None;
        for container in self.containers.iter_mut().take(MAX_LEVELS) {
            match container {
                Container::Quote(bar) => pieces.push(("│ ", on(*bar, tint))),
                Container::Callout(t) => {
                    tint = Some(*t);
                    pieces.push(("  ", on(Style::PLAIN, tint)));
                }
                Container::List(_) => {}
                Container::Item {
                    marker,
                    width,
                    shown,
                    ..
                } => match marker {
                    Some((text, style)) if first && !*shown => {
                        pieces.push((text, on(*style, tint)));
                        *shown = true;
                    }
                    // A number is drawn as written on its first line.
                    None if first && !*shown => *shown = true,
                    _ => pieces.push((spaces(*width), on(Style::PLAIN, tint))),
                },
                // Its number is drawn by the runs, on its first line.
                Container::Note { width, shown, .. } => {
                    if first && !*shown {
                        *shown = true;
                    } else {
                        pieces.push((spaces(*width), on(Style::PLAIN, tint)));
                    }
                }
            }
        }
        if self.code.is_some() {
            pieces.push((" ", CODE));
        }
        tint
    }

    /// Stores `scratch`, sharing it with the last prefix when the same.
    pub(super) fn intern(&mut self) -> Range<u32> {
        if self.layout.prefix(&self.last) == self.scratch.as_slice() {
            return self.last.clone();
        }
        let start = u32::try_from(self.layout.pieces.len()).unwrap_or(u32::MAX);
        self.layout.pieces.extend_from_slice(&self.scratch);
        let end = u32::try_from(self.layout.pieces.len()).unwrap_or(u32::MAX);
        self.last = start..end;
        start..end
    }
}
