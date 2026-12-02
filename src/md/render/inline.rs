//! Inline pieces of a text event: highlight marks, inline footnotes,
//! comments left out, and a callout's title line and icon (MD6, MD8,
//! MD11, MD13, MD15).

use std::ops::Range;

use pulldown_cmark::{Event, Tag, TagEnd};

use super::*;
use crate::md::callout::SECRET_LINE;
use crate::md::footnotes::{Inline, superscript};
use crate::ui::grid::Mods;

impl<'s> Builder<'s> {
    /// A callout's first line (MD8): its `[!type]` and a fold sign left
    /// out, its title bold in the callout's color, or its type's label if
    /// it has none; the title ends with the line. Whether it took the
    /// event.
    pub(super) fn callout_title(&mut self, event: &Event<'_>, range: &Range<usize>) -> bool {
        let Some(title) = &self.title else {
            return false;
        };
        let (start, end) = (title.title.start, title.title.end);
        let ends = match event {
            Event::Start(Tag::Paragraph) => return false,
            Event::End(TagEnd::Paragraph | TagEnd::BlockQuote(_)) => true,
            Event::SoftBreak | Event::HardBreak => range.start >= end,
            _ => false,
        };
        if ends {
            self.end_title();
            return false;
        }
        // The marker and the blanks after it.
        if range.end <= start {
            return true;
        }
        let style = title.style;
        let mut push = false;
        if let Some(t) = self.title.as_mut() {
            push = !t.styled;
            t.styled = true;
            t.drawn |= matches!(event, Event::Text(_) | Event::Code(_));
        }
        if push {
            self.title_icon();
            self.push_style(|_| style);
        }
        // Text running from the marker into the title: its title part.
        if let Event::Text(t) = event
            && range.start < start
        {
            let written = &self.source.as_str()[range.clone()];
            if written == &**t {
                self.written(start..range.end);
                return true;
            }
        }
        false
    }

    /// A callout's icon and a blank, before its title (CB3).
    pub(super) fn title_icon(&mut self) {
        if let Some(t) = &self.title {
            let (icon, style) = (t.icon, t.style);
            self.decorate(Text::Fixed(icon), style);
            self.decorate(Text::Fixed(" "), PLAIN);
        }
    }

    /// The callout title being read ends: its label if it had no text,
    /// after the icon if nothing of the title drew it.
    pub(super) fn end_title(&mut self) {
        if !self.title.as_ref().is_none_or(|t| t.styled) {
            self.title_icon();
        }
        if let Some(title) = self.title.take() {
            if !title.drawn {
                self.add_at(title.label, title.style, Some(title.title.start));
            }
            if title.styled {
                self.pop_style();
            }
        }
    }

    /// A hidden `[!secret]`'s body (MD11): after its title's row, one
    /// fixed line, a link that shows it; no text of the body, no number.
    pub(super) fn secret_line(&mut self, n: usize) {
        self.flush();
        self.current_link = u32::try_from(self.page_links.len()).ok();
        let mut link = PageLink::note(Text::Fixed(""));
        link.secret = Some(n);
        self.page_links.push(link);
        self.add_at(Text::Fixed(SECRET_LINE), DIM, None);
        self.current_link = None;
        self.flush();
    }

    /// Text written as is at `range`: its highlight marks (MD13) left out,
    /// the text between them on the highlight background; each piece an
    /// inline footnote's markup or text.
    #[expect(clippy::indexing_slicing, reason = "i < marks.len() by the loop")]
    pub(super) fn written(&mut self, range: Range<usize>) {
        let first = self.marks.partition_point(|m| m.at < range.start);
        let mut at = range.start;
        for i in first..self.marks.len() {
            let mark = self.marks[i];
            if mark.at >= range.end {
                break;
            }
            self.piece(at..mark.at);
            if mark.open {
                self.push_style(|s| s.bg(HIGHLIGHT_BG));
            } else {
                self.pop_style();
            }
            at = mark.at + 2;
        }
        self.piece(at..range.end);
    }

    /// A piece of written text, its parts in a comment (MD15) hidden.
    pub(super) fn piece(&mut self, range: Range<usize>) {
        let mut at = range.start;
        let mut i = self.comments.partition_point(|c| c.end <= at);
        while let Some(c) = self.comments.get(i).cloned()
            && c.start < range.end
        {
            self.part(at..c.start.max(at), false);
            let end = c.end.min(range.end);
            self.part(c.start.max(at)..end, true);
            at = end;
            i += 1;
        }
        self.part(at..range.end, false);
    }

    /// Part of a piece: an inline footnote's markup, text, or a bare link
    /// (MD17); drawn only if not `hide`, though its style still begins or
    /// ends.
    pub(super) fn part(&mut self, range: Range<usize>, hide: bool) {
        if range.is_empty() {
            return;
        }
        self.hiding = hide;
        let mut at = range.start;
        let mut i = self.bare.partition_point(|b| b.range.end <= at);
        while let Some(bare) = self.bare.get(i).cloned()
            && bare.range.end <= range.end
        {
            i += 1;
            // One lies wholly in a part: no mark or comment is in it.
            if bare.range.start < at {
                continue;
            }
            self.text_part(at..bare.range.start);
            // Its target as `md::bare` checked it: a `www.` one opens as
            // `https://`.
            let target = match bare.www {
                true => self.extra_text(&bare.target(self.source.as_str())),
                false => Text::Source(bare.range.clone()),
            };
            self.current_url = u32::try_from(self.urls.len()).ok();
            self.urls.push(target);
            let style = LINK.mods(self.style().mods | Mods::UNDERLINED);
            self.add(Text::Source(bare.range.clone()), style);
            self.current_url = None;
            at = bare.range.end;
        }
        self.text_part(at..range.end);
        self.hiding = false;
    }

    /// Text, or an inline footnote's markup.
    pub(super) fn text_part(&mut self, range: Range<usize>) {
        if !range.is_empty() && !self.inline_footnote(&range) {
            let style = self.style();
            self.add(Text::Source(range), style);
        }
    }

    /// An inline footnote's markup (MD6) in the text event at `range`,
    /// drawn as `¹(text)`: the `^` ending the event is left out, its `[`
    /// becomes the number and a dimmed `(`, its `]` a dimmed `)`; the text
    /// between is dimmed. Whether it took the event.
    pub(super) fn inline_footnote(&mut self, range: &Range<usize>) -> bool {
        let list = self.footnotes.inline();
        let find = |at: usize, of: fn(&Inline) -> usize| {
            let i = list.partition_point(|f| of(f) < at);
            list.get(i).filter(|f| of(f) == at).copied()
        };
        if let Some(f) = range
            .end
            .checked_sub(1)
            .and_then(|at| find(at, |f| f.caret))
        {
            if range.start < f.caret {
                let style = self.style();
                self.add(Text::Source(range.start..f.caret), style);
            }
        } else if let Some(f) = find(range.start, |f| f.open) {
            let number = self.extra_text(&superscript(f.number));
            let style = self.style();
            self.add(number, style);
            self.add(Text::Fixed("("), DIM);
            self.push_style(|s| s.mods(s.mods | Mods::DIM));
        } else if find(range.start, |f| f.close).is_some() {
            self.pop_style();
            self.add(Text::Fixed(")"), DIM);
        } else {
            return false;
        }
        true
    }
}
