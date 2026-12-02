//! Opening and closing the containers a line sits in, as the viewer
//! nests them: lists, quotes and callouts (with their tint), code blocks,
//! headings and their sections. Containers are a stack, never recursion.

use std::ops::Range;

use pulldown_cmark::{Tag, TagEnd};

use super::*;
use crate::md::callout::callout;
use crate::md::render::{QUOTE_BAR, heading_mark};
use crate::ui::grid::{Color, Mods, Style};

impl<'a> Builder<'a> {
    /// A block starts (the viewer's `start_block`): after another, with no
    /// blank line between them in the note, its first line gets a gap, on
    /// the tint of the callouts open before the block (CB12).
    pub(super) fn block(&mut self) {
        if self.ended {
            self.gap_next = !self.blank_since && !self.layout.lines.is_empty();
            self.gap_fill_next = None;
            if self.gap_next {
                self.gap_fill_next = self.tint();
            }
            self.ended = false;
        }
    }

    /// The innermost open callout's tint, as `prefix` finds it.
    pub(super) fn tint(&self) -> Option<Color> {
        self.containers
            .iter()
            .take(MAX_LEVELS)
            .filter_map(|c| match c {
                Container::Callout(t) => Some(*t),
                _ => None,
            })
            .next_back()
    }

    pub(super) fn open(&mut self, tag: &Tag<'_>, at: usize) {
        match tag {
            // A callout on its tint (CB4); a foldable one is recorded
            // (MD10).
            Tag::BlockQuote(_) => {
                let found = callout(self.text, at);
                self.containers.push(match &found {
                    Some(c) => Container::Callout(c.look.tint()),
                    None => Container::Quote(QUOTE_BAR),
                });
                let fold = found.and_then(|c| c.fold);
                self.callouts.push(fold.map(|open| {
                    let line = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
                    self.layout.callouts.push((line, at, !open));
                    self.layout.callouts.len() - 1
                }));
            }
            Tag::List(first) => self.containers.push(Container::List(first.is_some())),
            Tag::Item => {
                let numbered = matches!(self.containers.last(), Some(Container::List(true)));
                self.containers.push(Container::Item {
                    // Dimmed, as the viewer's.
                    marker: (!numbered).then_some(("• ", Style::PLAIN.mods(Mods::DIM))),
                    number: at,
                    width: 2,
                    shown: false,
                });
            }
            Tag::FootnoteDefinition(_) => self.containers.push(Container::Note {
                at,
                width: 2,
                shown: false,
            }),
            Tag::Heading { level, .. } => {
                // Only a heading outside quotes and lists opens a section,
                // and none in a comment.
                if self.containers.is_empty() && !self.commented {
                    self.section = self.sectioned(2 * (*level as u16 - 1));
                    let line = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
                    self.layout.headings.push((line, *level as u8));
                }
                self.hide_bare = true;
                self.heading = Some(false);
                self.containers.push(Container::Item {
                    marker: Some(heading_mark(*level)),
                    number: at,
                    width: 2,
                    shown: false,
                });
            }
            _ => {}
        }
    }

    /// A section's indent of `columns`, or 0 without `indent_sections`.
    pub(super) fn sectioned(&self, columns: u16) -> u16 {
        if self.indent_sections { columns } else { 0 }
    }

    pub(super) fn close(&mut self, tag: TagEnd, range: &Range<usize>) {
        match tag {
            TagEnd::BlockQuote(_) => {
                self.containers.pop();
                if let Some(Some(i)) = self.callouts.pop() {
                    self.layout.callouts[i].1 = range.end;
                }
            }
            TagEnd::List(_) | TagEnd::Item | TagEnd::FootnoteDefinition => {
                self.containers.pop();
            }
            TagEnd::Heading(level) => {
                self.heading = None;
                self.containers.pop();
                self.hide_bare = false;
                if self.containers.is_empty() && !self.commented {
                    self.section = self.sectioned(2 * level as u16);
                }
            }
            TagEnd::TableCell => {
                // A missing column's cell: empty, at the row's very end
                // (a real empty cell, `||`, lies before it).
                let missing = range.is_empty() && range.start >= self.row_end;
                let row = self.table.as_mut().and_then(|t| t.rows.last_mut());
                if let Some((_, cells)) = row.filter(|_| !missing) {
                    cells.push(trimmed(self.text, range));
                }
            }
            TagEnd::Table => {
                if let Some(mut table) = self.table.take() {
                    table.lines.end = self.layout.lines.len();
                    self.layout.tables.push(table);
                }
            }
            TagEnd::CodeBlock => {
                if let Some(first) = self.code.take().filter(|&i| i != usize::MAX) {
                    let lines = &mut self.layout.lines[first..];
                    // The fences do not count, as the viewer has none.
                    let widest = lines
                        .iter()
                        .filter(|line| !line.skip)
                        .map(|line| code_width(self.text, line))
                        .max()
                        .unwrap_or(0);
                    let widest = u16::try_from(widest).unwrap_or(u16::MAX);
                    for line in lines {
                        line.code = Some(widest);
                    }
                }
                self.hide_bare = false;
            }
            _ => {}
        }
    }
}
