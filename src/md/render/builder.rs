//! The builder's core: setting up, the style stack, adding text and runs,
//! the event loop over the parser's events (`markdown`, `event`), and the
//! frontmatter properties. Inline pieces are in `inline`, block starts and
//! ends in `blocks`, tables in `table`, line layout in `layout`.

use std::ops::Range;

use pulldown_cmark::{CowStr, Event, Tag, TagEnd};
use zeroize::Zeroizing;

use super::*;
use crate::md::bare::links;
use crate::md::comment::{comments, hidden};
use crate::md::footnotes::{Numbers, superscript};
use crate::md::highlight::marks;
use crate::md::props::{Part, link, rows, widest};
use crate::md::safe::{SafeText, sanitize};
use crate::md::tex::{Out, pieces};
use crate::md::{events, heading_text, math_fence, push_wiped};
use crate::notes::model::lines;
use crate::ui::grid::{Style, display_width};

impl<'s> Builder<'s> {
    /// A section's indent of `columns`, or 0 without `indent_sections`.
    pub(super) fn sectioned(&self, columns: u16) -> u16 {
        if self.indent_sections { columns } else { 0 }
    }

    pub(super) fn new(source: &'s SafeText, width: u16) -> Self {
        Self {
            source,
            extra: Vec::new(),
            runs: Vec::new(),
            line_starts: Vec::new(),
            width,
            containers: Vec::new(),
            content: Vec::new(),
            styles: vec![PLAIN],
            links: Vec::new(),
            embeds: Vec::new(),
            blank: false,
            current_link: None,
            current_url: None,
            urls: Vec::new(),
            page_links: Vec::new(),
            headings: Vec::new(),
            heading: None,
            footnotes: Numbers::default(),
            marks: Vec::new(),
            comments: Vec::new(),
            hiding: false,
            bare: Vec::new(),
            title: None,
            callouts: Vec::new(),
            shown_secrets: Vec::new(),
            secrets: 0,
            secret: None,
            range: 0..0,
            blocks: Vec::new(),
            table: None,
            section_indent: 0,
            indent_sections: true,
            sections: Vec::new(),
            at: 0,
            numbers: Vec::new(),
            last_number: 0,
            lines: lines::Counter::default(),
            fills: Vec::new(),
        }
    }

    #[expect(
        clippy::indexing_slicing,
        reason = "a Text::Extra names an entry the builder pushed to extra"
    )]
    pub(super) fn text_of(&self, text: &Text) -> &str {
        match text {
            Text::Source(r) => &self.source.as_str()[r.clone()],
            Text::Extra(i, r) => &self.extra[*i].as_str()[r.clone()],
            Text::Fixed(s) => s,
            Text::Rule => "",
        }
    }

    /// Frontmatter as properties (decision 0080), one row per line, as
    /// `props::rows` says, so live mode draws the same (MD4): the key
    /// dimmed and padded to the widest key (at most `KEY_MAX` columns),
    /// then its values, comma-separated, a list's items each on a row of
    /// its own at the values' column; a line Crystal does not read
    /// dimmed, as written. `inner` is the frontmatter's text.
    pub(super) fn properties(&mut self, inner: Range<usize>) {
        let text = &self.source.as_str()[inner.clone()];
        let rows = rows(text);
        let widest = widest(text, &rows);
        let at = |r: &Range<usize>| inner.start + r.start..inner.start + r.end;
        self.start_block();
        let mut line_end = None;
        for row in rows {
            if let Some(end) = line_end {
                self.add_at(Text::Fixed("\n"), PLAIN, Some(end));
            }
            line_end = Some(at(&row.line).end);
            if row.item {
                self.repeat(SPACES, widest + 2, PLAIN);
            }
            let mut parts = row.parts.iter().peekable();
            while let Some((part, range)) = parts.next() {
                let source = self.source.as_str();
                match part {
                    Part::Key => {
                        self.add(Text::Source(at(range)), DIM);
                        if parts.peek().is_some() {
                            let width = display_width(&source[at(range)]);
                            self.repeat(SPACES, widest.saturating_sub(width) + 2, PLAIN);
                        }
                    }
                    Part::Sep | Part::Raw => self.add(Text::Source(at(range)), DIM),
                    // A `[[link]]` value is a link, as in the text.
                    Part::Value => match link(&source[inner.clone()], range.clone()) {
                        Some(l) => {
                            let target = Text::Source(at(&l.target));
                            self.current_link = u32::try_from(self.page_links.len()).ok();
                            self.page_links.push(PageLink::note(target));
                            self.add(Text::Source(at(&l.shown)), LINK);
                            self.current_link = None;
                        }
                        None => self.add(Text::Source(at(range)), PLAIN),
                    },
                }
            }
        }
        self.flush();
        self.blank = true;
    }

    /// A trailing ` ^id` on the block: hidden, and its line recorded.
    pub(super) fn take_block_id(&mut self) {
        let Some(Run {
            text: Text::Source(range),
            ..
        }) = self.content.last()
        else {
            return;
        };
        let range = range.clone();
        let text = &self.source.as_str()[range.clone()];
        if let Some((cut, id)) = block_id(text) {
            self.blocks
                .push((Zeroizing::new(id.to_owned()), self.line_starts.len()));
            if let Some(Run {
                text: Text::Source(r),
                ..
            }) = self.content.last_mut()
            {
                r.end = range.start + cut;
            }
        }
    }

    pub(super) fn style(&self) -> Style {
        self.styles.last().copied().unwrap_or(PLAIN)
    }

    pub(super) fn push_style(&mut self, f: impl FnOnce(Style) -> Style) {
        let style = f(self.style());
        self.styles.push(style);
    }

    pub(super) fn pop_style(&mut self) {
        if self.styles.len() > 1 {
            self.styles.pop();
        }
    }

    /// Event text as a run: a range of the sanitized source if the parser
    /// borrowed it from there, else sanitized again on its own.
    pub(super) fn text(&mut self, text: &CowStr<'_>) -> Text {
        let source = self.source.as_str();
        let base = source.as_ptr() as usize;
        let at = text.as_ptr() as usize;
        if let CowStr::Borrowed(_) = text
            && at >= base
            && at + text.len() <= base + source.len()
        {
            let start = at - base;
            return Text::Source(start..start + text.len());
        }
        let safe = sanitize(text);
        let len = safe.as_str().len();
        self.extra.push(safe);
        Text::Extra(self.extra.len() - 1, 0..len)
    }

    /// Footnote `foot`'s number in superscript and a trailing space for a
    /// definition, as a page link it makes current.
    pub(super) fn footnote_link(&mut self, foot: Foot) -> Text {
        let n = match foot {
            Foot::Reference(n) | Foot::Definition(n) => n,
        };
        let mut number = superscript(n);
        if let Foot::Definition(_) = foot {
            number.push(' ');
        }
        self.current_link = u32::try_from(self.page_links.len()).ok();
        let mut link = PageLink::note(Text::Fixed(""));
        link.foot = Some(foot);
        self.page_links.push(link);
        self.extra_text(&number)
    }

    /// `text`, the renderer's own (a footnote's number), as a run.
    pub(super) fn extra_text(&mut self, text: &str) -> Text {
        let safe = sanitize(text);
        let len = safe.as_str().len();
        self.extra.push(safe);
        Text::Extra(self.extra.len() - 1, 0..len)
    }

    /// Note text, or the renderer's text standing for it (a task box, an
    /// image's `[image: `): numbered by where it begins, or else by the
    /// event it comes from.
    pub(super) fn add(&mut self, text: Text, style: Style) {
        let at = match &text {
            Text::Source(r) => r.start,
            _ => self.at,
        };
        self.add_at(text, style, Some(at));
    }

    /// Text the renderer adds around the note's (table borders, padding,
    /// separators): never numbered.
    pub(super) fn decorate(&mut self, text: Text, style: Style) {
        self.add_at(text, style, None);
    }

    pub(super) fn add_at(&mut self, text: Text, style: Style, at: Option<usize>) {
        if self.hiding {
            return;
        }
        let link = self.current_link;
        self.content.push(Run {
            text,
            style,
            link,
            url: self.current_url,
            at,
        });
    }

    pub(super) fn markdown(&mut self) {
        // The parser borrows the sanitized text for 's, apart from `self`.
        let source: &'s SafeText = self.source;
        self.footnotes = Numbers::new(source.as_str());
        self.marks = marks(source.as_str());
        self.comments = comments(source.as_str());
        self.bare = links(source.as_str());
        let mut frontmatter = false;
        for (event, range) in events(source.as_str()) {
            self.at = range.start;
            // A hidden secret: every event reaching into its body is left
            // out, by where it is written, whatever the parser made of it
            // (a Setext title, inline code or a link running on); its line
            // is drawn at its end.
            if let Some((quote, n, body)) = self.secret.clone() {
                if matches!(event, Event::End(TagEnd::BlockQuote(_))) && range == quote {
                    self.secret = None;
                    self.end_title();
                    self.secret_line(n);
                } else if range.end >= body {
                    continue;
                }
            }
            self.range = range.clone();
            // Frontmatter is drawn as properties, from its own text.
            match (&event, frontmatter) {
                (Event::Start(Tag::MetadataBlock(_)), _) => {
                    frontmatter = true;
                    continue;
                }
                (Event::Text(_), true) => {
                    self.properties(range);
                    continue;
                }
                (Event::End(TagEnd::MetadataBlock(_)), true) => {
                    frontmatter = false;
                    continue;
                }
                _ => {}
            }
            // A heading's text as the index reads it, not as drawn. Its
            // source is at least as long (entities only shrink).
            if let Event::Start(Tag::Heading { .. }) = event {
                self.heading = Some(Zeroizing::new(String::with_capacity(range.len())));
            } else if let (Some(h), Some(text)) = (&mut self.heading, heading_text(&event)) {
                push_wiped(h, text);
            }
            // A comment (MD15): an event wholly inside it is left out, a
            // tag with its contents; a table's rows and cells go with the
            // table. Written text goes on, its commented part hidden, so a
            // highlight's or an inline footnote's style still ends.
            let written = matches!(&event, Event::Text(t) if source.as_str().get(range.clone()) == Some(&**t));
            let row = matches!(
                event,
                Event::Start(Tag::TableHead | Tag::TableRow | Tag::TableCell)
                    | Event::End(TagEnd::TableHead | TagEnd::TableRow | TagEnd::TableCell)
            );
            if row && self.table.is_none()
                || !row && !written && hidden(&self.comments, source.as_str(), &range)
            {
                continue;
            }
            if self.title.is_some() && self.callout_title(&event, &range) {
                continue;
            }
            if written {
                self.written(range);
                continue;
            }
            self.event(event);
        }
        self.flush();
    }

    pub(super) fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(t) => {
                let run = self.text(&t);
                let style = self.style();
                self.add(run, style);
            }
            // Inline code: no padding, as a padding space could be where
            // the line wraps. Bold or crossed out by an outer tag, as in
            // Obsidian and live mode (`editor::live::code`).
            Event::Code(t) => {
                let run = self.text(&t);
                let style = CODE.mods(self.style().mods);
                self.add(run, style);
            }
            Event::Html(t) | Event::InlineHtml(t) => {
                let run = self.text(&t);
                self.add(run, DIM);
            }
            // A footnote reference: its number in superscript, a link to
            // its definition (MD5); as written if it has none.
            Event::FootnoteReference(t) => match self.footnotes.number(&t) {
                Some(n) => {
                    let saved = (self.current_link, self.current_url.take());
                    let number = self.footnote_link(Foot::Reference(n));
                    self.add(number, LINK);
                    (self.current_link, self.current_url) = saved;
                }
                None => {
                    let run = self.text(&t);
                    let style = self.style();
                    self.add(run, style);
                }
            },
            // Math (MD19): its TeX in the code style as inline code is
            // drawn, common commands as Unicode (MD20); a `$$` alone on its
            // line (`math_fence`) adds no row.
            Event::InlineMath(ref t) | Event::DisplayMath(ref t) => {
                let marks = if matches!(event, Event::DisplayMath(_)) {
                    2
                } else {
                    1
                };
                let source = self.source.as_str();
                let style = CODE.mods(self.style().mods);
                let range = self.range.clone();
                let delimited = source.get(range.clone()).is_some_and(|w| {
                    w.len() >= 2 * marks
                        && w.bytes()
                            .take(marks)
                            .chain(w.bytes().rev().take(marks))
                            .all(|b| b == b'$')
                });
                if !delimited {
                    let run = self.text(t);
                    self.add(run, style);
                    return;
                }
                // Common TeX as Unicode (MD20), from the note's own text.
                let fence = |at: usize| marks == 2 && math_fence(source, at);
                let (mut open, mut close) = (range.start + marks, range.end - marks);
                // A fence's line break goes, and the next line's (or the
                // closing line's) blanks and `>`s with it.
                let lead = |c: char| matches!(c, ' ' | '\t' | '>');
                if fence(range.start) {
                    let after = &source[open..close];
                    if let Some(rest) = ["\r\n", "\n"]
                        .into_iter()
                        .find_map(|b| after.strip_prefix(b))
                    {
                        open = close - rest.trim_start_matches(lead).len();
                    }
                }
                if fence(close) {
                    let before = source[open..close].trim_end_matches(lead);
                    if let Some(rest) = ["\r\n", "\n"]
                        .into_iter()
                        .find_map(|b| before.strip_suffix(b))
                    {
                        close = open + rest.len();
                    }
                }
                for piece in pieces(source, open..close) {
                    match piece.out {
                        Out::Text => self.add(Text::Source(piece.range), style),
                        Out::Hidden => {}
                        Out::Symbol(s) => {
                            self.add_at(Text::Fixed(s), style, Some(piece.range.start))
                        }
                    }
                }
            }
            // A line break in the note stays one on screen, as in
            // Obsidian's reading view, so every line of the note starts a
            // row and has its number.
            Event::SoftBreak => self.add(Text::Fixed("\n"), PLAIN),
            Event::HardBreak => self.add(Text::Fixed("\n"), PLAIN),
            Event::Rule => {
                self.start_block();
                self.add(Text::Rule, QUOTE_BAR);
                self.flush();
                self.blank = true;
            }
            Event::TaskListMarker(done) => {
                let mark = if done { "[x] " } else { "[ ] " };
                self.add(Text::Fixed(mark), DIM);
            }
        }
    }
}
